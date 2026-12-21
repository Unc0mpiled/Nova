//! Opaque handle registry for native Windows objects owned by Nova scripts.
//!
//! Libraries and threads are exposed as integer handles and validated by kind
//! before use. Process handles are stored in the shared `ProcessHandle`
//! registry instead so they interoperate with the `Memory` module.

use super::ffi;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

pub enum Resource {
    Library(*mut c_void),
    Thread(*mut c_void),
}

// Raw handles are only dereferenced by Windows APIs while the registry lock is held.
unsafe impl Send for Resource {}

static HANDLES: OnceLock<Mutex<HashMap<u64, Resource>>> = OnceLock::new();
static NEXT: AtomicU64 = AtomicU64::new(1);

fn table() -> &'static Mutex<HashMap<u64, Resource>> {
    HANDLES.get_or_init(Default::default)
}

fn display_handle(id: i64) -> u64 {
    if id < 0 { u64::MAX } else { id as u64 }
}

pub fn insert(resource: Resource) -> Result<i64, String> {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    if id == 0 || id > i64::MAX as u64 {
        return Err("Windows handle ID space has been exhausted.".into());
    }
    table()
        .lock()
        .map_err(|_| "Windows handle registry is unavailable.")?
        .insert(id, resource);
    Ok(id as i64)
}

fn kind_of(resource: &Resource) -> &'static str {
    match resource {
        Resource::Library(_) => "Library",
        Resource::Thread(_) => "Thread",
    }
}

fn kind_error(label: &str, expected: &str, actual: &str, id: i64) -> String {
    format!("{label} expects a {expected} handle, but handle {id} is a {actual} handle.")
}

pub fn with_library<R>(
    id: i64,
    label: &str,
    callback: impl FnOnce(*mut c_void) -> Result<R, String>,
) -> Result<R, String> {
    let table = table()
        .lock()
        .map_err(|_| "Windows handle registry is unavailable.")?;
    match table.get(&display_handle(id)) {
        Some(Resource::Library(module)) => callback(*module),
        Some(other) => Err(kind_error(label, "Library", kind_of(other), id)),
        None => Err(format!(
            "{label} received an invalid or unloaded library handle."
        )),
    }
}

pub fn with_thread<R>(
    id: i64,
    label: &str,
    callback: impl FnOnce(*mut c_void) -> Result<R, String>,
) -> Result<R, String> {
    let table = table()
        .lock()
        .map_err(|_| "Windows handle registry is unavailable.")?;
    match table.get(&display_handle(id)) {
        Some(Resource::Thread(thread)) => callback(*thread),
        Some(other) => Err(kind_error(label, "Thread", kind_of(other), id)),
        None => Err(format!(
            "{label} received an invalid or closed thread handle."
        )),
    }
}

pub fn take_library(id: i64, label: &str) -> Result<*mut c_void, String> {
    let mut table = table()
        .lock()
        .map_err(|_| "Windows handle registry is unavailable.")?;
    match table.get(&display_handle(id)) {
        Some(Resource::Library(_)) => {}
        Some(other) => return Err(kind_error(label, "Library", kind_of(other), id)),
        None => {
            return Err(format!(
                "{label} received an invalid or unloaded library handle."
            ));
        }
    }
    match table.remove(&display_handle(id)) {
        Some(Resource::Library(module)) => Ok(module),
        _ => unreachable!("handle kind was checked above"),
    }
}

pub fn restore_library(id: i64, module: *mut c_void) {
    if let Ok(mut table) = table().lock() {
        table.insert(display_handle(id), Resource::Library(module));
    }
}

/// Removes and closes an owned handle of any kind. Returns the handle kind.
pub fn close(id: i64, label: &str) -> Result<&'static str, String> {
    let mut table = table()
        .lock()
        .map_err(|_| "Windows handle registry is unavailable.")?;
    let Some(resource) = table.remove(&display_handle(id)) else {
        return Err(format!(
            "{label} received an invalid or already-closed handle."
        ));
    };
    let kind = kind_of(&resource);
    match resource {
        Resource::Library(module) => {
            // SAFETY: the module handle was returned by LoadLibrary and is removed once here.
            if unsafe { ffi::FreeLibrary(module) } == 0 {
                let code = ffi::last_error();
                table.insert(display_handle(id), Resource::Library(module));
                return Err(ffi::error_with_code(label, code));
            }
        }
        Resource::Thread(handle) => {
            // SAFETY: the thread handle was returned by OpenThread/CreateThread/CreateRemoteThread.
            unsafe {
                ffi::CloseHandle(handle);
            }
        }
    }
    Ok(kind)
}
