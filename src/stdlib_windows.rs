//! Narrow, process-local Windows API integration for Nova.
use crate::value::Value;
use std::ffi::{OsStr, c_void};
use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentProcessId() -> u32;
    fn GetCurrentThreadId() -> u32;
    fn CreateToolhelp32Snapshot(flags: u32, process_id: u32) -> *mut c_void;
    fn Process32FirstW(snapshot: *mut c_void, entry: *mut ProcessEntry32W) -> i32;
    fn Process32NextW(snapshot: *mut c_void, entry: *mut ProcessEntry32W) -> i32;
    fn CloseHandle(handle: *mut c_void) -> i32;
    fn OpenProcess(access: u32, inherit: i32, process_id: u32) -> *mut c_void;
    fn IsWow64Process(process: *mut c_void, wow64: *mut i32) -> i32;
    fn GetModuleHandleW(name: *const u16) -> *mut c_void;
    fn GetModuleFileNameW(module: *mut c_void, filename: *mut u16, size: u32) -> u32;
    fn GetNativeSystemInfo(info: *mut SystemInfo);
    fn GetVersion() -> u32;
    fn GetLastError() -> u32;
    fn VirtualAlloc(
        address: *mut c_void,
        size: usize,
        allocation_type: u32,
        protect: u32,
    ) -> *mut c_void;
    fn VirtualFree(address: *mut c_void, size: usize, free_type: u32) -> i32;
    fn LoadLibraryW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const i8) -> *mut c_void;
    fn FreeLibrary(module: *mut c_void) -> i32;
}

const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
const INVALID_HANDLE_VALUE: isize = -1;

#[repr(C)]
struct ProcessEntry32W {
    size: u32,
    usage: u32,
    process_id: u32,
    default_heap_id: usize,
    module_id: u32,
    threads: u32,
    parent_process_id: u32,
    base_priority: i32,
    flags: u32,
    executable: [u16; 260],
}

#[repr(C)]
struct SystemInfo {
    processor_architecture: u16,
    reserved: u16,
    page_size: u32,
    minimum_application_address: *mut c_void,
    maximum_application_address: *mut c_void,
    active_processor_mask: usize,
    number_of_processors: u32,
    processor_type: u32,
    allocation_granularity: u32,
    processor_level: u16,
    processor_revision: u16,
}

static NEXT_HANDLE: AtomicU64 = AtomicU64::new(1);
static ALLOCATIONS: OnceLock<Mutex<std::collections::HashMap<u64, usize>>> = OnceLock::new();
static LIBRARIES: OnceLock<Mutex<std::collections::HashMap<u64, usize>>> = OnceLock::new();

fn allocations() -> &'static Mutex<std::collections::HashMap<u64, usize>> {
    ALLOCATIONS.get_or_init(Default::default)
}
fn libraries() -> &'static Mutex<std::collections::HashMap<u64, usize>> {
    LIBRARIES.get_or_init(Default::default)
}
fn arity(label: &str, args: &[Value], count: usize) -> Result<(), String> {
    if args.len() == count {
        Ok(())
    } else {
        Err(format!(
            "{label} expects {count} argument(s), received {}.",
            args.len()
        ))
    }
}
fn positive_size(label: &str, value: &Value) -> Result<usize, String> {
    let Value::Int(n) = value else {
        return Err(format!(
            "{label} expects Int, received {}.",
            value.type_name()
        ));
    };
    usize::try_from(*n)
        .ok()
        .filter(|n| (1..=256 * 1024 * 1024).contains(n))
        .ok_or_else(|| format!("{label} size must be between 1 and 268435456 bytes."))
}
fn wide(text: &str) -> Vec<u16> {
    OsStr::new(text).encode_wide().chain(Some(0)).collect()
}
fn win_error(label: &str) -> String {
    format!("{label} failed with Windows error {}.", unsafe {
        GetLastError()
    })
}

struct Snapshot(*mut c_void);
impl Drop for Snapshot {
    fn drop(&mut self) {
        if !self.0.is_null() && self.0 as isize != INVALID_HANDLE_VALUE {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

fn native_architecture() -> Result<&'static str, String> {
    let mut info = std::mem::MaybeUninit::<SystemInfo>::uninit();
    unsafe {
        GetNativeSystemInfo(info.as_mut_ptr());
    }
    let info = unsafe { info.assume_init() };
    match info.processor_architecture {
        0 => Ok("x86"),
        5 => Ok("ARM"),
        9 => Ok("x86_64"),
        12 => Ok("ARM64"),
        value => Err(format!("Unknown Windows processor architecture {}.", value)),
    }
}

fn process_architecture(pid: u32) -> Result<String, String> {
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return Err(format!(
            "Process architecture query denied or unavailable (Windows error {}).",
            unsafe { GetLastError() }
        ));
    }
    type IsWow64Process2Fn = unsafe extern "system" fn(*mut c_void, *mut u16, *mut u16) -> i32;
    let module = unsafe { GetModuleHandleW(wide("kernel32.dll").as_ptr()) };
    let function = if module.is_null() {
        std::ptr::null_mut()
    } else {
        unsafe { GetProcAddress(module, b"IsWow64Process2\0".as_ptr().cast()) }
    };
    let result = if !function.is_null() {
        let is_wow64_process2: IsWow64Process2Fn = unsafe { std::mem::transmute(function) };
        let mut process_machine = 0u16;
        let mut native_machine = 0u16;
        if unsafe { is_wow64_process2(process, &mut process_machine, &mut native_machine) } == 0 {
            Err(format!(
                "IsWow64Process2 failed with Windows error {}.",
                unsafe { GetLastError() }
            ))
        } else {
            let machine = if process_machine == 0 {
                native_machine
            } else {
                process_machine
            };
            machine_architecture(machine)
        }
    } else {
        let mut wow64 = 0;
        if unsafe { IsWow64Process(process, &mut wow64) } == 0 {
            Err(format!(
                "IsWow64Process failed with Windows error {}.",
                unsafe { GetLastError() }
            ))
        } else if wow64 != 0 {
            Ok("x86".into())
        } else {
            native_architecture().map(str::to_string)
        }
    };
    unsafe {
        CloseHandle(process);
    }
    result
}

fn machine_architecture(machine: u16) -> Result<String, String> {
    match machine {
        0x014c => Ok("x86".into()),
        0x01c0 | 0x01c2 | 0x01c4 => Ok("ARM".into()),
        0x8664 => Ok("x86_64".into()),
        0xaa64 | 0xa641 => Ok("ARM64".into()),
        value => Err(format!(
            "Unknown Windows process machine architecture 0x{:04x}.",
            value
        )),
    }
}

fn process_entries() -> Result<Vec<(u32, String)>, String> {
    let snapshot = Snapshot(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) });
    if snapshot.0.is_null() || snapshot.0 as isize == INVALID_HANDLE_VALUE {
        return Err(win_error("Windows.Process.list"));
    }
    let mut entry = ProcessEntry32W {
        size: std::mem::size_of::<ProcessEntry32W>() as u32,
        usage: 0,
        process_id: 0,
        default_heap_id: 0,
        module_id: 0,
        threads: 0,
        parent_process_id: 0,
        base_priority: 0,
        flags: 0,
        executable: [0; 260],
    };
    if unsafe { Process32FirstW(snapshot.0, &mut entry) } == 0 {
        return Err(win_error("Windows.Process.list / Process32FirstW"));
    }
    let mut entries = Vec::new();
    loop {
        let end = entry
            .executable
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(entry.executable.len());
        entries.push((
            entry.process_id,
            String::from_utf16_lossy(&entry.executable[..end]),
        ));
        entry.size = std::mem::size_of::<ProcessEntry32W>() as u32;
        if unsafe { Process32NextW(snapshot.0, &mut entry) } == 0 {
            let code = unsafe { GetLastError() };
            if code != 18 {
                return Err(format!(
                    "Windows.Process.list / Process32NextW failed with Windows error {}.",
                    code
                ));
            }
            break;
        }
    }
    entries.sort_by_key(|(pid, _)| *pid);
    Ok(entries)
}

fn process_value(pid: u32, name: String) -> Value {
    match process_architecture(pid) {
        Ok(architecture) => Value::Dictionary(vec![
            ("pid".into(), Value::Int(pid as i64)),
            ("name".into(), Value::String(name)),
            ("architecture".into(), Value::String(architecture)),
        ]),
        Err(error) => Value::Dictionary(vec![
            ("pid".into(), Value::Int(pid as i64)),
            ("name".into(), Value::String(name)),
            ("architecture".into(), Value::None),
            ("architecture_error".into(), Value::String(error)),
        ]),
    }
}

pub fn call(module: &str, name: &str, args: &[Value]) -> Result<Value, String> {
    match (module, name) {
        ("Windows.Process", "current_id") => {
            arity("Windows.Process.current_id", args, 0)?;
            Ok(Value::Int(unsafe { GetCurrentProcessId() } as i64))
        }
        ("Windows.Process", "current_name") => {
            arity("Windows.Process.current_name", args, 0)?;
            let mut buffer = vec![0u16; 32768];
            let len = unsafe {
                GetModuleFileNameW(
                    std::ptr::null_mut(),
                    buffer.as_mut_ptr(),
                    buffer.len() as u32,
                )
            };
            if len == 0 {
                return Err(win_error("Windows.Process.current_name"));
            }
            if len as usize >= buffer.len() {
                return Err("Windows.Process.current_name returned a truncated path.".into());
            }
            let path = String::from_utf16_lossy(&buffer[..len as usize]);
            Ok(Value::String(
                std::path::Path::new(&path)
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
            ))
        }
        ("Windows.Process", "list") => {
            arity("Windows.Process.list", args, 0)?;
            Ok(Value::List(
                process_entries()?
                    .into_iter()
                    .map(|(pid, name)| process_value(pid, name))
                    .collect(),
            ))
        }
        ("Windows.Process", "find" | "find_all") => {
            arity(&format!("Windows.Process.{}", name), args, 1)?;
            let Value::String(wanted) = &args[0] else {
                return Err(format!(
                    "Windows.Process.{} expects an executable name as String.",
                    name
                ));
            };
            if wanted.trim().is_empty() {
                return Err(format!(
                    "Windows.Process.{} executable name cannot be empty.",
                    name
                ));
            }
            let matches = process_entries()?
                .into_iter()
                .filter(|(_, exe)| exe.eq_ignore_ascii_case(wanted.trim()))
                .map(|(pid, exe)| process_value(pid, exe))
                .collect::<Vec<_>>();
            if name == "find_all" {
                Ok(Value::List(matches))
            } else {
                Ok(matches.into_iter().next().unwrap_or(Value::None))
            }
        }
        ("Windows.Process", "info") => {
            arity("Windows.Process.info", args, 1)?;
            let Value::Int(pid) = args[0] else {
                return Err("Windows.Process.info expects a positive process ID as Int.".into());
            };
            let pid = u32::try_from(pid)
                .ok()
                .filter(|pid| *pid > 0)
                .ok_or("Windows.Process.info expects a positive process ID as Int.")?;
            Ok(process_entries()?
                .into_iter()
                .find(|(candidate, _)| *candidate == pid)
                .map(|(pid, name)| process_value(pid, name))
                .unwrap_or(Value::None))
        }
        ("Windows.Thread", "current_id") => {
            arity("Windows.Thread.current_id", args, 0)?;
            Ok(Value::Int(unsafe { GetCurrentThreadId() } as i64))
        }
        ("Windows.System", "architecture") => {
            arity("Windows.System.architecture", args, 0)?;
            Ok(Value::String(native_architecture()?.into()))
        }
        ("Windows.System", "processor_count") => {
            arity("Windows.System.processor_count", args, 0)?;
            let mut info = std::mem::MaybeUninit::<SystemInfo>::uninit();
            unsafe {
                GetNativeSystemInfo(info.as_mut_ptr());
            }
            Ok(Value::Int(
                unsafe { info.assume_init() }.number_of_processors as i64,
            ))
        }
        ("Windows.System", "version") => {
            arity("Windows.System.version", args, 0)?;
            let version = unsafe { GetVersion() };
            let major = version & 0xff;
            let minor = (version >> 8) & 0xff;
            let build = (version >> 16) & 0x7fff;
            Ok(Value::String(format!("{}.{}.{}", major, minor, build)))
        }
        ("Windows.Memory", "allocate") => {
            arity("Windows.Memory.allocate", args, 1)?;
            let size = positive_size("Windows.Memory.allocate", &args[0])?;
            let ptr = unsafe { VirtualAlloc(std::ptr::null_mut(), size, 0x3000, 0x04) };
            if ptr.is_null() {
                return Err(win_error("Windows.Memory.allocate"));
            }
            let id = NEXT_HANDLE.fetch_add(1, Ordering::Relaxed);
            allocations()
                .lock()
                .map_err(|_| "Windows allocation registry is unavailable.")?
                .insert(id, ptr as usize);
            Ok(Value::Dictionary(vec![
                ("handle".into(), Value::Int(id as i64)),
                ("size".into(), Value::Int(size as i64)),
            ]))
        }
        ("Windows.Memory", "free") => {
            arity("Windows.Memory.free", args, 1)?;
            let Value::Dictionary(fields) = &args[0] else {
                return Err("Windows.Memory.free expects an allocation handle dictionary.".into());
            };
            let Some(Value::Int(id)) = fields
                .iter()
                .find_map(|(key, value)| (key == &Value::from("handle")).then_some(value))
            else {
                return Err("Windows.Memory.free received an invalid allocation handle.".into());
            };
            let ptr = allocations()
                .lock()
                .map_err(|_| "Windows allocation registry is unavailable.")?
                .remove(&(*id as u64))
                .ok_or("Windows.Memory.free received an unknown handle.")?;
            if unsafe { VirtualFree(ptr as *mut c_void, 0, 0x8000) } == 0 {
                return Err(win_error("Windows.Memory.free"));
            }
            Ok(Value::None)
        }
        ("Windows.Memory", "info") => {
            arity("Windows.Memory.info", args, 0)?;
            let mut info = std::mem::MaybeUninit::<SystemInfo>::uninit();
            unsafe {
                GetNativeSystemInfo(info.as_mut_ptr());
            }
            let info = unsafe { info.assume_init() };
            Ok(Value::Dictionary(vec![
                ("page_size".into(), Value::Int(info.page_size as i64)),
                (
                    "allocation_granularity".into(),
                    Value::Int(info.allocation_granularity as i64),
                ),
                (
                    "active_processors".into(),
                    Value::Int(info.number_of_processors as i64),
                ),
            ]))
        }
        ("Windows.Library", "load") => {
            arity("Windows.Library.load", args, 1)?;
            let Value::String(path) = &args[0] else {
                return Err("Windows.Library.load expects a DLL path as String.".into());
            };
            if path.trim().is_empty() {
                return Err("Windows.Library.load path cannot be empty.".into());
            }
            let mut registry = libraries()
                .lock()
                .map_err(|_| "Windows library registry is unavailable.")?;
            let dll = unsafe { LoadLibraryW(wide(path).as_ptr()) };
            if dll.is_null() {
                return Err(win_error("Windows.Library.load"));
            }
            let id = NEXT_HANDLE.fetch_add(1, Ordering::Relaxed);
            registry.insert(id, dll as usize);
            Ok(Value::Int(id as i64))
        }
        ("Windows.Library", "has_export") => {
            arity("Windows.Library.has_export", args, 2)?;
            let Value::Int(id) = args[0] else {
                return Err(
                    "Windows.Library.has_export expects a library handle as its first argument."
                        .into(),
                );
            };
            let Value::String(symbol) = &args[1] else {
                return Err("Windows.Library.has_export expects an export name as String.".into());
            };
            if symbol.is_empty() || symbol.as_bytes().contains(&0) {
                return Err("Windows.Library.has_export export name must be non-empty and contain no NUL byte.".into());
            }
            let lock = libraries()
                .lock()
                .map_err(|_| "Windows library registry is unavailable.")?;
            let dll = *lock
                .get(&(id as u64))
                .ok_or("Windows.Library.has_export received an unknown library handle.")?
                as *mut c_void;
            let export = std::ffi::CString::new(symbol.as_str())
                .map_err(|_| "Windows.Library.has_export export name contains a NUL byte.")?;
            Ok(Value::Bool(
                !unsafe { GetProcAddress(dll, export.as_ptr()) }.is_null(),
            ))
        }
        ("Windows.Library", "export_info") => {
            arity("Windows.Library.export_info", args, 2)?;
            let Value::Int(id) = args[0] else {
                return Err(
                    "Windows.Library.export_info expects a library handle as its first argument."
                        .into(),
                );
            };
            let Value::String(symbol) = &args[1] else {
                return Err("Windows.Library.export_info expects an export name as String.".into());
            };
            if symbol.is_empty() || symbol.as_bytes().contains(&0) {
                return Err("Windows.Library.export_info export name must be non-empty and contain no NUL byte.".into());
            }
            let lock = libraries()
                .lock()
                .map_err(|_| "Windows library registry is unavailable.")?;
            let dll = *lock
                .get(&(id as u64))
                .ok_or("Windows.Library.export_info received an unknown library handle.")?
                as *mut c_void;
            let export = std::ffi::CString::new(symbol.as_str())
                .map_err(|_| "Windows.Library.export_info export name contains a NUL byte.")?;
            let address = unsafe { GetProcAddress(dll, export.as_ptr()) };
            if address.is_null() {
                return Ok(Value::None);
            }
            let address = i64::try_from(address as usize)
                .map_err(|_| "Windows export address is outside Nova's Int range.")?;
            Ok(Value::Dictionary(vec![
                ("name".into(), Value::String(symbol.clone())),
                ("address".into(), Value::Int(address)),
            ]))
        }
        ("Windows.Library", "unload") => {
            arity("Windows.Library.unload", args, 1)?;
            let Value::Int(id) = &args[0] else {
                return Err("Windows.Library.unload expects a library handle as Int.".into());
            };
            let dll = libraries()
                .lock()
                .map_err(|_| "Windows library registry is unavailable.")?
                .remove(&(*id as u64))
                .ok_or("Windows.Library.unload received an unknown library handle.")?;
            if unsafe { FreeLibrary(dll as *mut c_void) } == 0 {
                libraries()
                    .lock()
                    .map_err(|_| "Windows library registry is unavailable.")?
                    .insert(*id as u64, dll);
                return Err(win_error("Windows.Library.unload"));
            }
            Ok(Value::None)
        }
        _ => Err(format!(
            "Windows module has no function '{}.{}'.",
            module, name
        )),
    }
}
