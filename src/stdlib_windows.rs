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
            Err("Windows.Process.list requires the Toolhelp snapshot backend, which is not included in this initial release.".into())
        }
        ("Windows.Process", "info") => {
            arity("Windows.Process.info", args, 1)?;
            Err("Windows.Process.info is not yet implemented; access remains governed by Windows permissions.".into())
        }
        ("Windows.Thread", "current_id") => {
            arity("Windows.Thread.current_id", args, 0)?;
            Ok(Value::Int(unsafe { GetCurrentThreadId() } as i64))
        }
        ("Windows.System", "architecture") => {
            arity("Windows.System.architecture", args, 0)?;
            let mut info = std::mem::MaybeUninit::<SystemInfo>::uninit();
            unsafe {
                GetNativeSystemInfo(info.as_mut_ptr());
            }
            let info = unsafe { info.assume_init() };
            Ok(Value::String(
                match info.processor_architecture {
                    0 => "x86",
                    5 => "ARM",
                    9 => "x86_64",
                    12 => "ARM64",
                    x => return Err(format!("Unknown Windows processor architecture {}.", x)),
                }
                .into(),
            ))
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
            let dll = unsafe { LoadLibraryW(wide(path).as_ptr()) };
            if dll.is_null() {
                return Err(win_error("Windows.Library.load"));
            }
            let id = NEXT_HANDLE.fetch_add(1, Ordering::Relaxed);
            libraries()
                .lock()
                .map_err(|_| "Windows library registry is unavailable.")?
                .insert(id, dll as usize);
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
