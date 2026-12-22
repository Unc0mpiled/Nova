//! Cross-platform process attachment and memory operations for Nova.
//!
//! The operating system enforces whether the current user may open a process.
//! This module does not attempt to bypass process protections or elevate rights.

use crate::value::Value;
use std::collections::HashMap;
use std::sync::{
    Mutex, OnceLock,
    atomic::{AtomicU64, Ordering},
};

const MAX_TRANSFER: usize = 16 * 1024 * 1024;
const MAX_REGIONS: usize = 65_536;

#[cfg(windows)]
use std::ffi::c_void;

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    #[link_name = "OpenProcess"]
    fn open_process(access: u32, inherit_handle: i32, process_id: u32) -> *mut c_void;
    #[link_name = "CloseHandle"]
    fn close_handle(handle: *mut c_void) -> i32;
    #[link_name = "ReadProcessMemory"]
    fn read_process_memory(
        process: *mut c_void,
        address: *const c_void,
        buffer: *mut c_void,
        size: usize,
        bytes_read: *mut usize,
    ) -> i32;
    #[link_name = "WriteProcessMemory"]
    fn write_process_memory(
        process: *mut c_void,
        address: *const c_void,
        buffer: *const c_void,
        size: usize,
        bytes_written: *mut usize,
    ) -> i32;
    #[link_name = "VirtualQueryEx"]
    fn virtual_query_ex(
        process: *mut c_void,
        address: *const c_void,
        information: *mut MemoryBasicInformation,
        information_size: usize,
    ) -> usize;
    #[link_name = "GetLastError"]
    fn get_last_error() -> u32;
}

#[cfg(windows)]
const PROCESS_VM_OPERATION: u32 = 0x0008;
#[cfg(windows)]
const PROCESS_VM_READ: u32 = 0x0010;
#[cfg(windows)]
const PROCESS_VM_WRITE: u32 = 0x0020;
#[cfg(windows)]
const PROCESS_QUERY_INFORMATION: u32 = 0x0400;

#[cfg(windows)]
struct ProcessBackend {
    handle: *mut c_void,
}

#[cfg(windows)]
// Handles are only accessed while the registry mutex is held.
unsafe impl Send for ProcessBackend {}

#[cfg(windows)]
impl Drop for ProcessBackend {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            // SAFETY: this handle was returned by OpenProcess and is closed once here.
            unsafe {
                let _ = close_handle(self.handle);
            }
            self.handle = std::ptr::null_mut();
        }
    }
}

#[cfg(target_os = "linux")]
struct ProcessBackend {
    maps: std::fs::File,
}

#[cfg(not(any(windows, target_os = "linux")))]
struct ProcessBackend;

struct AttachedProcess {
    pid: u32,
    name: String,
    backend: ProcessBackend,
}

static ATTACHED: OnceLock<Mutex<HashMap<u64, AttachedProcess>>> = OnceLock::new();
static NEXT_HANDLE: AtomicU64 = AtomicU64::new(1);

fn registry() -> &'static Mutex<HashMap<u64, AttachedProcess>> {
    ATTACHED.get_or_init(|| Mutex::new(HashMap::new()))
}

fn process_handle(value: &Value, function: &str) -> Result<u64, String> {
    match value {
        Value::ProcessHandle(id) => Ok(*id),
        other => Err(format!(
            "Memory.{} expects a ProcessHandle, received {}.",
            function,
            other.type_name()
        )),
    }
}

fn dictionary_field<'a>(value: &'a Value, field: &str) -> Option<&'a Value> {
    let Value::Dictionary(entries) = value else {
        return None;
    };
    entries.iter().find_map(|(key, value)| {
        if matches!(key, Value::String(name) if name.as_str() == field) {
            Some(value)
        } else {
            None
        }
    })
}

fn normalize_process_name(value: &str) -> String {
    let leaf = value.rsplit(['/', '\\']).next().unwrap_or(value).trim();
    let normalized = leaf.to_lowercase();
    normalized
        .strip_suffix(".exe")
        .unwrap_or(&normalized)
        .to_string()
}

fn resolve_target(target: &Value) -> Result<(u32, String), String> {
    match target {
        Value::Int(pid) => {
            let pid = u32::try_from(*pid)
                .ok()
                .filter(|pid| *pid != 0)
                .ok_or("Memory.attach expects a positive process ID.")?;
            let name = super::stdlib_extra::call("Process", "list", &[])
                .ok()
                .and_then(|value| match value {
                    Value::List(entries) => entries.into_iter().find_map(|entry| {
                        let matches_pid = matches!(
                            dictionary_field(&entry, "pid"),
                            Some(Value::Int(candidate)) if *candidate == pid as i64
                        );
                        if matches_pid {
                            dictionary_field(&entry, "name").map(Value::to_string_value)
                        } else {
                            None
                        }
                    }),
                    _ => None,
                })
                .unwrap_or_else(|| format!("PID {}", pid));
            Ok((pid, name))
        }
        Value::String(query) if !query.trim().is_empty() => {
            let wanted = normalize_process_name(query);
            let processes = super::stdlib_extra::call("Process", "list", &[])?;
            let Value::List(entries) = processes else {
                return Err("Process.list returned an unexpected value.".into());
            };
            let matches: Vec<(u32, String)> = entries
                .iter()
                .filter_map(|entry| {
                    let name = dictionary_field(entry, "name")?.to_string_value();
                    if normalize_process_name(&name) != wanted {
                        return None;
                    }
                    let pid = match dictionary_field(entry, "pid")? {
                        Value::Int(pid) => u32::try_from(*pid).ok()?,
                        _ => return None,
                    };
                    Some((pid, name))
                })
                .collect();
            match matches.len() {
                0 => Err(format!(
                    "Memory.attach could not find a running process named '{}'.",
                    query
                )),
                1 => Ok(matches.into_iter().next().unwrap()),
                _ => {
                    let pids = matches
                        .iter()
                        .map(|(pid, _)| pid.to_string())
                        .collect::<Vec<_>>()
                        .join(", ");
                    Err(format!(
                        "Memory.attach matched multiple '{}' processes (PIDs: {}). \
                         Attach by PID instead.",
                        query, pids
                    ))
                }
            }
        }
        Value::String(_) => Err("Memory.attach process name cannot be empty.".into()),
        other => Err(format!(
            "Memory.attach expects a process name or PID, received {}.",
            other.type_name()
        )),
    }
}

fn open_backend(pid: u32) -> Result<ProcessBackend, String> {
    #[cfg(windows)]
    {
        let access =
            PROCESS_QUERY_INFORMATION | PROCESS_VM_OPERATION | PROCESS_VM_READ | PROCESS_VM_WRITE;
        // SAFETY: OpenProcess is called with a numeric PID and documented access flags.
        let handle = unsafe { open_process(access, 0, pid) };
        if handle.is_null() {
            // SAFETY: GetLastError has no preconditions.
            let code = unsafe { get_last_error() };
            return Err(format!(
                "Memory.attach could not open PID {} (Windows error {}). \
                 The process may have exited or Windows may deny the requested access.",
                pid, code
            ));
        }
        Ok(ProcessBackend { handle })
    }

    #[cfg(target_os = "linux")]
    {
        use std::fs::OpenOptions;

        let maps_path = format!("/proc/{}/maps", pid);
        let maps = OpenOptions::new()
            .read(true)
            .open(&maps_path)
            .map_err(|error| {
                format!(
                    "MemoryError.NoSuchProcess({}): cannot open {}: {}.",
                    pid, maps_path, error
                )
            })?;

        // Opening maps validates that the PID exists and gives the attachment
        // lifecycle a descriptor that is closed automatically by detach().
        // process_vm_readv/writev perform the actual transfers and let the kernel
        // apply ptrace access checks at the time of each operation.
        Ok(ProcessBackend { maps })
    }

    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = pid;
        Err(
            "External process memory access is currently supported on Windows and Linux only."
                .into(),
        )
    }
}

/// Information about an attached process whose OS handle is owned by the
/// process registry. Used by the native Windows API module.
#[cfg(windows)]
pub(crate) struct RawProcessHandle {
    pub handle: *mut std::ffi::c_void,
    pub pid: u32,
    pub name: String,
}

/// Registers an already-opened Windows process handle in the shared process
/// registry so it can be used with both `Memory.*` and `Windows.*` functions.
#[cfg(windows)]
pub(crate) fn register_windows_process(
    pid: u32,
    name: String,
    handle: *mut std::ffi::c_void,
) -> Result<Value, String> {
    let id = NEXT_HANDLE.fetch_add(1, Ordering::Relaxed);
    if id == 0 || id > i64::MAX as u64 {
        // SAFETY: the caller transferred ownership of this OpenProcess/CreateProcess handle.
        unsafe {
            let _ = close_handle(handle);
        }
        return Err("Process handle ID space has been exhausted.".into());
    }
    registry()
        .lock()
        .map_err(|_| "Memory process registry is unavailable.")?
        .insert(
            id,
            AttachedProcess {
                pid,
                name,
                backend: ProcessBackend { handle },
            },
        );
    Ok(Value::ProcessHandle(id))
}

/// Returns the raw Windows handle and metadata for an attached ProcessHandle.
#[cfg(windows)]
pub(crate) fn raw_process(value: &Value) -> Result<RawProcessHandle, String> {
    let Value::ProcessHandle(id) = value else {
        return Err(format!(
            "Expected a ProcessHandle, received {}.",
            value.type_name()
        ));
    };
    let entries = registry()
        .lock()
        .map_err(|_| "Memory process registry is unavailable.")?;
    let process = entries
        .get(id)
        .ok_or("ProcessHandle is detached or invalid.")?;
    Ok(RawProcessHandle {
        handle: process.backend.handle,
        pid: process.pid,
        name: process.name.clone(),
    })
}

pub fn attach(target: &Value) -> Result<Value, String> {
    let (pid, name) = resolve_target(target)?;
    let backend = open_backend(pid)?;
    let id = NEXT_HANDLE.fetch_add(1, Ordering::Relaxed);
    if id == 0 || id > i64::MAX as u64 {
        return Err("Process handle ID space has been exhausted.".into());
    }
    registry()
        .lock()
        .map_err(|_| "Memory process registry is unavailable.")?
        .insert(id, AttachedProcess { pid, name, backend });
    Ok(Value::ProcessHandle(id))
}

pub fn detach(value: &Value) -> Result<Value, String> {
    let id = process_handle(value, "detach")?;
    let removed = registry()
        .lock()
        .map_err(|_| "Memory process registry is unavailable.")?
        .remove(&id);
    if removed.is_none() {
        return Err(
            "MemoryError.NotAttached: process handle is already detached or invalid.".into(),
        );
    }
    // Removing the entry drops the OS handle/file immediately.
    Ok(Value::None)
}

pub fn is_attached(value: &Value) -> Result<bool, String> {
    let id = process_handle(value, "is_attached")?;
    Ok(registry()
        .lock()
        .map_err(|_| "Memory process registry is unavailable.")?
        .contains_key(&id))
}

pub fn process_info(value: &Value) -> Result<Value, String> {
    let id = process_handle(value, "process_info")?;
    let entries = registry()
        .lock()
        .map_err(|_| "Memory process registry is unavailable.")?;
    let process = entries
        .get(&id)
        .ok_or("MemoryError.NotAttached: process handle is detached or invalid.")?;
    Ok(Value::Dictionary(vec![
        ("pid".into(), Value::Int(process.pid as i64)),
        ("name".into(), Value::String(process.name.clone())),
        ("attached".into(), Value::Bool(true)),
        ("handle_id".into(), Value::Int(id as i64)),
    ]))
}

pub fn read_bytes(value: &Value, address: i64, length: usize) -> Result<Vec<u8>, String> {
    let id = process_handle(value, "read")?;
    if address < 0 {
        return Err("Memory.read address must be nonnegative.".into());
    }
    if length > MAX_TRANSFER {
        return Err(format!(
            "Memory.read is limited to {} bytes per operation.",
            MAX_TRANSFER
        ));
    }
    let address = usize::try_from(address)
        .map_err(|_| "Memory.read address is outside this platform's address range.")?;
    address
        .checked_add(length)
        .ok_or("Memory.read address range overflowed.")?;

    let entries = registry()
        .lock()
        .map_err(|_| "Memory process registry is unavailable.")?;
    let process = entries
        .get(&id)
        .ok_or("MemoryError.NotAttached: process handle is detached or invalid.")?;
    if length == 0 {
        return Ok(Vec::new());
    }
    let mut bytes = vec![0u8; length];

    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = process;
        let _ = bytes;
        return Err(
            "External process memory access is currently supported on Windows and Linux only."
                .into(),
        );
    }

    #[cfg(windows)]
    {
        let mut transferred = 0usize;
        // SAFETY: the OS validates the target address and process access; the output
        // buffer is allocated by this process and is valid for `length` bytes.
        let success = unsafe {
            read_process_memory(
                process.backend.handle,
                address as *const c_void,
                bytes.as_mut_ptr().cast(),
                length,
                &mut transferred,
            )
        };
        if success == 0 || transferred != length {
            // SAFETY: GetLastError has no preconditions.
            let code = unsafe { get_last_error() };
            return Err(format!(
                "Memory.read failed for PID {} at 0x{:X}: transferred {} of {} bytes \
                 (Windows error {}).",
                process.pid, address, transferred, length, code
            ));
        }
    }

    #[cfg(target_os = "linux")]
    {
        let mut transferred = 0usize;
        for _ in 0..8 {
            let remaining = length - transferred;
            let local = libc::iovec {
                // SAFETY: transferred is always <= length, so this pointer is
                // within the allocated output Vec and has `remaining` bytes.
                iov_base: unsafe { bytes.as_mut_ptr().add(transferred) }.cast(),
                iov_len: remaining,
            };
            let remote = libc::iovec {
                iov_base: (address + transferred) as *mut libc::c_void,
                iov_len: remaining,
            };
            // SAFETY: both iovecs describe valid local storage or the requested
            // remote address. The kernel validates access to the target process.
            let count = unsafe {
                libc::process_vm_readv(process.pid as libc::pid_t, &local, 1, &remote, 1, 0)
            };
            if count < 0 {
                return Err(format!(
                    "Memory.read failed for PID {} at 0x{:X} after {} of {} bytes: {}.",
                    process.pid,
                    address,
                    transferred,
                    length,
                    std::io::Error::last_os_error()
                ));
            }
            if count == 0 {
                break;
            }
            transferred = transferred.saturating_add(count as usize);
            if transferred >= length {
                return Ok(bytes);
            }
        }
        return Err(format!(
            "MemoryError.PartialRead({}, {}, {}): process_vm_readv transferred only part of the request.",
            address, transferred, length
        ));
    }

    Ok(bytes)
}

pub fn write_bytes(value: &Value, address: i64, bytes: &[u8]) -> Result<(), String> {
    let id = process_handle(value, "write")?;
    if address < 0 {
        return Err("Memory.write address must be nonnegative.".into());
    }
    if bytes.len() > MAX_TRANSFER {
        return Err(format!(
            "Memory.write is limited to {} bytes per operation.",
            MAX_TRANSFER
        ));
    }
    let address = usize::try_from(address)
        .map_err(|_| "Memory.write address is outside this platform's address range.")?;
    address
        .checked_add(bytes.len())
        .ok_or("Memory.write address range overflowed.")?;

    let entries = registry()
        .lock()
        .map_err(|_| "Memory process registry is unavailable.")?;
    let process = entries
        .get(&id)
        .ok_or("MemoryError.NotAttached: process handle is detached or invalid.")?;

    if bytes.is_empty() {
        return Ok(());
    }

    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = process;
        return Err(
            "External process memory access is currently supported on Windows and Linux only."
                .into(),
        );
    }

    #[cfg(windows)]
    {
        let mut transferred = 0usize;
        // SAFETY: the OS validates the target address and process access; `bytes`
        // remains alive and readable for the duration of this call.
        let success = unsafe {
            write_process_memory(
                process.backend.handle,
                address as *const c_void,
                bytes.as_ptr().cast(),
                bytes.len(),
                &mut transferred,
            )
        };
        if success == 0 || transferred != bytes.len() {
            // SAFETY: GetLastError has no preconditions.
            let code = unsafe { get_last_error() };
            return Err(format!(
                "Memory.write failed for PID {} at 0x{:X}: transferred {} of {} bytes \
                 (Windows error {}).",
                process.pid,
                address,
                transferred,
                bytes.len(),
                code
            ));
        }
    }

    #[cfg(target_os = "linux")]
    {
        let mut transferred = 0usize;
        for _ in 0..8 {
            let remaining = bytes.len() - transferred;
            let local = libc::iovec {
                // SAFETY: transferred is always <= bytes.len(), so this pointer
                // addresses the untransferred suffix of the input slice.
                iov_base: unsafe { bytes.as_ptr().add(transferred) as *mut libc::c_void },
                iov_len: remaining,
            };
            let remote = libc::iovec {
                iov_base: (address + transferred) as *mut libc::c_void,
                iov_len: remaining,
            };
            // SAFETY: both iovecs describe valid local storage or the requested
            // remote address. The kernel validates access to the target process.
            let count = unsafe {
                libc::process_vm_writev(process.pid as libc::pid_t, &local, 1, &remote, 1, 0)
            };
            if count < 0 {
                return Err(format!(
                    "Memory.write failed for PID {} at 0x{:X} after {} of {} bytes: {}.",
                    process.pid,
                    address,
                    transferred,
                    bytes.len(),
                    std::io::Error::last_os_error()
                ));
            }
            if count == 0 {
                break;
            }
            transferred = transferred.saturating_add(count as usize);
            if transferred >= bytes.len() {
                return Ok(());
            }
        }
        return Err(format!(
            "MemoryError.PartialWrite({}, {}, {}): process_vm_writev transferred only part of the request.",
            address,
            transferred,
            bytes.len()
        ));
    }

    Ok(())
}

#[derive(Clone, Copy, Default)]
struct RegionFilters {
    readable: Option<bool>,
    writable: Option<bool>,
    executable: Option<bool>,
    anonymous: Option<bool>,
    file_backed: Option<bool>,
}

impl RegionFilters {
    fn from_value(value: Option<&Value>) -> Result<Self, String> {
        let Some(value) = value else {
            return Ok(Self::default());
        };
        let Value::Dictionary(entries) = value else {
            return Err("Memory.get_regions named filters must be Boolean options.".into());
        };

        let mut filters = Self::default();
        for (key, value) in entries {
            let Value::String(key) = key else {
                return Err("Memory.get_regions filter names must be Strings.".into());
            };
            let Value::Bool(flag) = value else {
                return Err(format!(
                    "Memory.get_regions filter '{}' must be Boolean.",
                    key
                ));
            };
            let slot = match key.as_str() {
                "readable" => &mut filters.readable,
                "writable" => &mut filters.writable,
                "executable" => &mut filters.executable,
                "anonymous" => &mut filters.anonymous,
                "file_backed" => &mut filters.file_backed,
                _ => {
                    return Err(format!(
                        "Memory.get_regions does not recognize filter '{}'.",
                        key
                    ));
                }
            };
            if slot.replace(*flag).is_some() {
                return Err(format!(
                    "Memory.get_regions filter '{}' was supplied more than once.",
                    key
                ));
            }
        }
        Ok(filters)
    }

    fn matches(
        &self,
        readable: bool,
        writable: bool,
        executable: bool,
        anonymous: bool,
        file_backed: bool,
    ) -> bool {
        self.readable.is_none_or(|wanted| wanted == readable)
            && self.writable.is_none_or(|wanted| wanted == writable)
            && self.executable.is_none_or(|wanted| wanted == executable)
            && self.anonymous.is_none_or(|wanted| wanted == anonymous)
            && self.file_backed.is_none_or(|wanted| wanted == file_backed)
    }
}

struct ParsedRegion {
    base: u64,
    end: u64,
    size: u64,
    offset: u64,
    dev: String,
    inode: u64,
    path: String,
    readable: bool,
    writable: bool,
    executable: bool,
    shared: bool,
    permissions: String,
}

#[allow(dead_code)]
fn take_maps_token<'a>(line: &'a str, cursor: &mut usize) -> Option<&'a str> {
    let bytes = line.as_bytes();
    while *cursor < bytes.len() && bytes[*cursor].is_ascii_whitespace() {
        *cursor += 1;
    }
    let start = *cursor;
    while *cursor < bytes.len() && !bytes[*cursor].is_ascii_whitespace() {
        *cursor += 1;
    }
    (*cursor > start).then(|| &line[start..*cursor])
}

#[allow(dead_code)]
fn parse_linux_maps_line(line: &str) -> Option<ParsedRegion> {
    let mut cursor = 0;
    let range = take_maps_token(line, &mut cursor)?;
    let permissions = take_maps_token(line, &mut cursor)?;
    let offset = take_maps_token(line, &mut cursor)?;
    let dev = take_maps_token(line, &mut cursor)?;
    let inode = take_maps_token(line, &mut cursor)?;

    // The pathname is the remainder after the five fixed columns. Preserve its
    // internal and trailing whitespace; only the column separator is skipped.
    let bytes = line.as_bytes();
    while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
        cursor += 1;
    }
    let path = line.get(cursor..)?.to_string();

    let (base_text, end_text) = range.split_once('-')?;
    let base = u64::from_str_radix(base_text, 16).ok()?;
    let end = u64::from_str_radix(end_text, 16).ok()?;
    let size = end.checked_sub(base)?;
    let offset = u64::from_str_radix(offset, 16).ok()?;
    let inode = inode.parse::<u64>().ok()?;
    let permission_bytes = permissions.as_bytes();
    let readable = permission_bytes.first() == Some(&b'r');
    let writable = permission_bytes.get(1) == Some(&b'w');
    let executable = permission_bytes.get(2) == Some(&b'x');
    let shared = permission_bytes.get(3) == Some(&b's');

    Some(ParsedRegion {
        base,
        end,
        size,
        offset,
        dev: dev.to_string(),
        inode,
        path,
        readable,
        writable,
        executable,
        shared,
        permissions: permissions.to_string(),
    })
}

fn region_value(region: &ParsedRegion) -> Option<Value> {
    let base = i64::try_from(region.base).ok()?;
    let end = i64::try_from(region.end).ok()?;
    let size = i64::try_from(region.size).ok()?;
    let offset = i64::try_from(region.offset).ok()?;
    let inode = i64::try_from(region.inode).ok()?;
    let anonymous = region.path.is_empty();
    Some(Value::Dictionary(vec![
        ("base".into(), Value::Int(base)),
        ("end".into(), Value::Int(end)),
        ("size".into(), Value::Int(size)),
        ("offset".into(), Value::Int(offset)),
        ("dev".into(), Value::String(region.dev.clone())),
        ("inode".into(), Value::Int(inode)),
        ("path".into(), Value::String(region.path.clone())),
        ("readable".into(), Value::Bool(region.readable)),
        ("writable".into(), Value::Bool(region.writable)),
        ("executable".into(), Value::Bool(region.executable)),
        ("anonymous".into(), Value::Bool(anonymous)),
        ("file_backed".into(), Value::Bool(!anonymous)),
        // Retain the previous fields for compatibility with existing scripts.
        ("shared".into(), Value::Bool(region.shared)),
        (
            "permissions".into(),
            Value::String(region.permissions.clone()),
        ),
    ]))
}

pub fn get_regions(value: &Value, filter_value: Option<&Value>) -> Result<Value, String> {
    let id = process_handle(value, "get_regions")?;
    let filters = RegionFilters::from_value(filter_value)?;
    let mut entries = registry()
        .lock()
        .map_err(|_| "Memory process registry is unavailable.")?;
    let process = entries
        .get_mut(&id)
        .ok_or("MemoryError.NotAttached: process handle is detached or invalid.")?;

    #[cfg(target_os = "linux")]
    {
        use std::io::{Read, Seek, SeekFrom};

        process
            .backend
            .maps
            .seek(SeekFrom::Start(0))
            .map_err(|error| format!("Memory.get_regions could not rewind maps: {}.", error))?;
        let mut contents = String::new();
        process
            .backend
            .maps
            .read_to_string(&mut contents)
            .map_err(|error| format!("Memory.get_regions could not read maps: {}.", error))?;

        let mut regions = Vec::new();
        let mut parsed_count = 0usize;
        for line in contents.lines() {
            let Some(region) = parse_linux_maps_line(line) else {
                continue;
            };
            parsed_count += 1;
            if filters.matches(
                region.readable,
                region.writable,
                region.executable,
                region.path.is_empty(),
                !region.path.is_empty(),
            ) {
                if let Some(value) = region_value(&region) {
                    regions.push(value);
                }
            }
            if parsed_count >= MAX_REGIONS {
                break;
            }
        }
        return Ok(Value::List(regions));
    }

    #[cfg(windows)]
    {
        let mut regions = Vec::new();
        let mut address = 0usize;
        for _ in 0..MAX_REGIONS {
            let mut information = MemoryBasicInformation::default();
            // SAFETY: the struct is correctly sized and writable; the OS reads only
            // the process handle and query address supplied here.
            let returned = unsafe {
                virtual_query_ex(
                    process.backend.handle,
                    address as *const c_void,
                    &mut information,
                    std::mem::size_of::<MemoryBasicInformation>(),
                )
            };
            if returned == 0 || information.region_size == 0 {
                break;
            }
            let base = information.base_address as usize;
            let size = information.region_size;
            let end = match base.checked_add(size) {
                Some(end) => end,
                None => break,
            };
            if information.state == 0x1000 {
                let protection = information.protect & 0xFF;
                let guarded = information.protect & 0x100 != 0;
                let readable =
                    !guarded && matches!(protection, 0x02 | 0x04 | 0x08 | 0x20 | 0x40 | 0x80);
                let writable = !guarded && matches!(protection, 0x04 | 0x08 | 0x40 | 0x80);
                let executable = !guarded && matches!(protection, 0x10 | 0x20 | 0x40 | 0x80);
                let region = ParsedRegion {
                    base: base as u64,
                    end: end as u64,
                    size: size as u64,
                    offset: 0,
                    dev: String::new(),
                    inode: 0,
                    path: String::new(),
                    readable,
                    writable,
                    executable,
                    shared: false,
                    permissions: format!(
                        "{}{}{}",
                        if readable { 'r' } else { '-' },
                        if writable { 'w' } else { '-' },
                        if executable { 'x' } else { '-' }
                    ),
                };
                if filters.matches(readable, writable, executable, true, false) {
                    if let Some(value) = region_value(&region) {
                        regions.push(value);
                    }
                }
            }
            if end <= address {
                break;
            }
            address = end;
        }
        Ok(Value::List(regions))
    }

    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = process;
        Err("Memory.get_regions is currently supported on Windows and Linux only.".into())
    }
}

#[cfg(windows)]
#[allow(dead_code)]
#[repr(C)]
struct MemoryBasicInformation {
    base_address: *mut c_void,
    allocation_base: *mut c_void,
    allocation_protect: u32,
    partition_id: u16,
    region_size: usize,
    state: u32,
    protect: u32,
    kind: u32,
}

#[cfg(windows)]
impl Default for MemoryBasicInformation {
    fn default() -> Self {
        Self {
            base_address: std::ptr::null_mut(),
            allocation_base: std::ptr::null_mut(),
            allocation_protect: 0,
            partition_id: 0,
            region_size: 0,
            state: 0,
            protect: 0,
            kind: 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn process_name_normalization_handles_paths_and_extensions() {
        assert_eq!(normalize_process_name("sample.exe"), "sample");
        assert_eq!(normalize_process_name("C:\\Apps\\Sample.EXE"), "sample");
        assert_eq!(normalize_process_name("Sample.ExE"), "sample");
        assert_eq!(normalize_process_name("/usr/bin/sample"), "sample");
    }

    #[test]
    fn linux_maps_parser_preserves_columns_and_path_spacing() {
        let region = parse_linux_maps_line(
            "00001000-00002000 rw-p 00000040 08:01 12345 /tmp/a mapped file  ",
        )
        .expect("well-formed maps line should parse");

        assert_eq!(region.base, 0x1000);
        assert_eq!(region.end, 0x2000);
        assert_eq!(region.size, 0x1000);
        assert_eq!(region.offset, 0x40);
        assert_eq!(region.dev, "08:01");
        assert_eq!(region.inode, 12345);
        assert_eq!(region.path, "/tmp/a mapped file  ");
        assert!(region.readable);
        assert!(region.writable);
        assert!(!region.executable);
        assert!(!region.shared);
    }

    #[test]
    fn linux_maps_parser_marks_empty_paths_anonymous() {
        let region = parse_linux_maps_line("7f000000-7f001000 r-xp 00000000 00:00 0")
            .expect("anonymous maps line should parse");
        assert!(region.path.is_empty());
        assert!(region.readable);
        assert!(!region.writable);
        assert!(region.executable);
    }

    #[test]
    fn linux_maps_parser_skips_lines_with_too_few_columns() {
        assert!(parse_linux_maps_line("1000-2000 rw-p 0 08:01").is_none());
        assert!(parse_linux_maps_line("not-a-range rw-p 0 08:01 3").is_none());
    }

    #[test]
    fn region_filters_match_explicit_true_and_false_values() {
        let filters = RegionFilters::from_value(Some(&Value::Dictionary(vec![
            (Value::String("writable".into()), Value::Bool(true)),
            (Value::String("executable".into()), Value::Bool(false)),
        ])))
        .expect("boolean filter options should parse");

        assert!(filters.matches(true, true, false, true, false));
        assert!(!filters.matches(true, false, false, true, false));
        assert!(!filters.matches(true, true, true, true, false));
    }
}
