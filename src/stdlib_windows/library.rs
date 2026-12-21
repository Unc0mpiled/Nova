//! `Windows.Library`: loading DLLs, inspecting exports, and calling exports.

use super::ffi;
use super::handles::{self, Resource};
use super::native;
use super::util;
use crate::value::Value;
use std::ffi::{CString, c_void};

#[derive(Clone)]
pub struct ExportEntry {
    pub name: Option<String>,
    pub ordinal: u32,
    pub address: usize,
    pub forwarder: Option<String>,
}

unsafe fn read_u16(base: *const u8, offset: usize) -> u16 {
    // SAFETY: caller guarantees the PE image covers the offset.
    unsafe { std::ptr::read_unaligned(base.add(offset) as *const u16) }
}

unsafe fn read_u32(base: *const u8, offset: usize) -> u32 {
    // SAFETY: caller guarantees the PE image covers the offset.
    unsafe { std::ptr::read_unaligned(base.add(offset) as *const u32) }
}

unsafe fn local_c_string(pointer: *const u8, max: usize) -> String {
    if pointer.is_null() {
        return String::new();
    }
    let mut bytes = Vec::new();
    for index in 0..max {
        // SAFETY: caller guarantees the pointer is readable up to a NUL terminator.
        let byte = unsafe { *pointer.add(index) };
        if byte == 0 {
            break;
        }
        bytes.push(byte);
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Parses the export directory of a PE image already mapped into Nova's
/// address space. `base` must point at a valid loaded module.
pub unsafe fn parse_local_exports(base: *const u8) -> Result<Vec<ExportEntry>, String> {
    if base.is_null() {
        return Err("Module base address is null.".into());
    }
    // SAFETY: PE headers of a loaded module are readable.
    unsafe {
        if read_u16(base, 0) != 0x5A4D {
            return Err("Module does not start with an MZ signature.".into());
        }
        let pe_offset = read_u32(base, 0x3C) as usize;
        if read_u32(base, pe_offset) != 0x0000_4550 {
            return Err("Module does not contain a valid PE signature.".into());
        }
        let optional = pe_offset + 24;
        let magic = read_u16(base, optional);
        let data_directory = match magic {
            0x10B => optional + 96,
            0x20B => optional + 112,
            other => return Err(format!("Unsupported PE optional header magic 0x{other:x}.")),
        };
        let export_rva = read_u32(base, data_directory) as usize;
        let export_size = read_u32(base, data_directory + 4) as usize;
        if export_rva == 0 || export_size == 0 {
            return Ok(Vec::new());
        }
        let directory = base.add(export_rva);
        let ordinal_base = read_u32(directory, 16);
        let function_count = read_u32(directory, 20) as usize;
        let name_count = read_u32(directory, 24) as usize;
        let functions_rva = read_u32(directory, 28) as usize;
        let names_rva = read_u32(directory, 32) as usize;
        let ordinals_rva = read_u32(directory, 36) as usize;
        if function_count > 1_000_000 || name_count > 1_000_000 {
            return Err("Module export directory is unreasonably large.".into());
        }
        let functions = base.add(functions_rva);
        let mut names_by_index: Vec<Option<String>> = vec![None; function_count];
        let names_table = base.add(names_rva);
        let ordinals_table = base.add(ordinals_rva);
        for index in 0..name_count {
            let name_rva = read_u32(names_table, index * 4) as usize;
            let ordinal_index = read_u16(ordinals_table, index * 2) as usize;
            if name_rva == 0 || ordinal_index >= function_count {
                continue;
            }
            let name = local_c_string(base.add(name_rva), 4096);
            if !name.is_empty() {
                names_by_index[ordinal_index] = Some(name);
            }
        }
        let mut exports = Vec::new();
        for (index, name) in names_by_index.into_iter().enumerate() {
            let function_rva = read_u32(functions, index * 4) as usize;
            if function_rva == 0 {
                continue;
            }
            let forwarder = if function_rva >= export_rva && function_rva < export_rva + export_size
            {
                let text = local_c_string(base.add(function_rva), 4096);
                (!text.is_empty()).then_some(text)
            } else {
                None
            };
            exports.push(ExportEntry {
                name,
                ordinal: ordinal_base.wrapping_add(index as u32),
                address: base as usize + function_rva,
                forwarder,
            });
        }
        exports.sort_by(|left, right| {
            left.name
                .as_deref()
                .unwrap_or("")
                .cmp(right.name.as_deref().unwrap_or(""))
                .then(left.ordinal.cmp(&right.ordinal))
        });
        Ok(exports)
    }
}

fn export_value(entry: &ExportEntry) -> Value {
    Value::Dictionary(vec![
        (
            "name".into(),
            entry
                .name
                .clone()
                .map(Value::String)
                .unwrap_or_else(|| Value::String(format!("#{}", entry.ordinal))),
        ),
        ("ordinal".into(), Value::Int(entry.ordinal as i64)),
        (
            "address".into(),
            Value::Int(i64::try_from(entry.address).unwrap_or(i64::MAX)),
        ),
        (
            "forwarder".into(),
            entry
                .forwarder
                .clone()
                .map(Value::String)
                .unwrap_or(Value::None),
        ),
    ])
}

fn export_symbol(value: &Value, label: &str) -> Result<Value, String> {
    match value {
        Value::String(name) => {
            if name.is_empty() || name.as_bytes().contains(&0) {
                Err(format!(
                    "{label} export name must be non-empty and contain no NUL byte."
                ))
            } else {
                Ok(Value::String(name.clone()))
            }
        }
        Value::Int(ordinal) => {
            if (0..=65535).contains(ordinal) {
                Ok(Value::Int(*ordinal))
            } else {
                Err(format!(
                    "{label} export ordinal must be between 0 and 65535."
                ))
            }
        }
        other => Err(format!(
            "{label} expects an export name String or ordinal Int, received {}.",
            other.type_name()
        )),
    }
}

/// Resolves an export from a module already loaded in Nova's process.
pub fn local_export(
    module: *mut c_void,
    symbol: &Value,
    label: &str,
) -> Result<*mut c_void, String> {
    let address = match symbol {
        Value::String(name) => {
            let c_name = CString::new(name.as_str())
                .map_err(|_| format!("{label} export name contains a NUL byte."))?;
            // SAFETY: module is a valid HMODULE and c_name is NUL-terminated.
            unsafe { ffi::GetProcAddress(module, c_name.as_ptr().cast()) }
        }
        Value::Int(ordinal) => {
            let ordinal = u16::try_from(*ordinal)
                .map_err(|_| format!("{label} export ordinal must be between 0 and 65535."))?;
            // SAFETY: ordinal values are passed as MAKEINTRESOURCEA-style pointers.
            unsafe { ffi::GetProcAddress(module, ordinal as usize as *const u8) }
        }
        other => {
            return Err(format!(
                "{label} expects an export name String or ordinal Int, received {}.",
                other.type_name()
            ));
        }
    };
    if address.is_null() {
        return Err(format!(
            "{label} could not find export {}.",
            symbol.to_string_value()
        ));
    }
    Ok(address)
}

fn parse_load_ex_flags(label: &str, value: &Value) -> Result<u32, String> {
    match value {
        Value::Int(number) => {
            u32::try_from(*number).map_err(|_| format!("{label} flags must fit in 32 bits."))
        }
        Value::String(text) => {
            let mut flags = 0u32;
            for part in text.to_ascii_lowercase().split(['|', '+', ',', ' ']) {
                let part = part.trim();
                if part.is_empty() {
                    continue;
                }
                flags |= match part {
                    "datafile" | "as_datafile" => ffi::LOAD_LIBRARY_AS_DATAFILE,
                    "altered" | "altered_search_path" => ffi::LOAD_WITH_ALTERED_SEARCH_PATH,
                    "dont_resolve" | "dont_resolve_references" => ffi::DONT_RESOLVE_DLL_REFERENCES,
                    "dll_load_dir" | "search_dll_load_dir" => ffi::LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
                    "default_dirs" | "search_default_dirs" => ffi::LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
                    other => return Err(format!("{label} does not recognize flag '{}'.", other)),
                };
            }
            Ok(flags)
        }
        Value::Dictionary(entries) => {
            util::dict_has_unknown(
                entries,
                &[
                    "datafile",
                    "altered",
                    "dont_resolve",
                    "dll_load_dir",
                    "default_dirs",
                ],
            )?;
            let mut flags = 0u32;
            for (key, value) in entries {
                let Value::String(key) = key else {
                    return Err(format!("{label} option names must be Strings."));
                };
                if util::bool_arg(label, value)? {
                    flags |= match key.as_str() {
                        "datafile" => ffi::LOAD_LIBRARY_AS_DATAFILE,
                        "altered" => ffi::LOAD_WITH_ALTERED_SEARCH_PATH,
                        "dont_resolve" => ffi::DONT_RESOLVE_DLL_REFERENCES,
                        "dll_load_dir" => ffi::LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
                        "default_dirs" => ffi::LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
                        _ => unreachable!(),
                    };
                }
            }
            Ok(flags)
        }
        other => Err(format!(
            "{label} flags must be a String, Int, or Dictionary, received {}.",
            other.type_name()
        )),
    }
}

fn load_library(label: &str, path: &str, flags: Option<u32>) -> Result<Value, String> {
    if path.trim().is_empty() {
        return Err(format!("{label} path cannot be empty."));
    }
    let wide = ffi::wide(path);
    // SAFETY: wide is a NUL-terminated UTF-16 string.
    let module = unsafe {
        match flags {
            Some(flags) => ffi::LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), flags),
            None => ffi::LoadLibraryW(wide.as_ptr()),
        }
    };
    if module.is_null() {
        return Err(ffi::win_error(label));
    }
    match handles::insert(Resource::Library(module)) {
        Ok(id) => Ok(Value::Int(id)),
        Err(error) => {
            // SAFETY: undo the loader reference when the handle registry cannot store it.
            unsafe {
                ffi::FreeLibrary(module);
            }
            Err(error)
        }
    }
}

pub fn call(module: &str, name: &str, args: &[Value]) -> Result<Value, String> {
    match (module, name) {
        ("Windows.Library", "load") => {
            util::arity("Windows.Library.load", args, 1)?;
            let path = util::string_arg("Windows.Library.load", &args[0])?;
            load_library("Windows.Library.load", path, None)
        }
        ("Windows.Library", "load_ex") => {
            util::arity_range("Windows.Library.load_ex", args, 1, 2)?;
            let path = util::string_arg("Windows.Library.load_ex", &args[0])?;
            let flags = if args.len() == 2 {
                Some(parse_load_ex_flags("Windows.Library.load_ex", &args[1])?)
            } else {
                Some(0)
            };
            load_library("Windows.Library.load_ex", path, flags)
        }
        ("Windows.Library", "has_export") => {
            util::arity("Windows.Library.has_export", args, 2)?;
            let id = util::strict_int("Windows.Library.has_export", &args[0])?;
            let symbol = export_symbol(&args[1], "Windows.Library.has_export")?;
            handles::with_library(id, "Windows.Library.has_export", |module| {
                Ok(Value::Bool(
                    local_export(module, &symbol, "Windows.Library.has_export").is_ok(),
                ))
            })
        }
        ("Windows.Library", "export_info") => {
            util::arity("Windows.Library.export_info", args, 2)?;
            let id = util::strict_int("Windows.Library.export_info", &args[0])?;
            let symbol = export_symbol(&args[1], "Windows.Library.export_info")?;
            handles::with_library(id, "Windows.Library.export_info", |module| {
                let Ok(address) = local_export(module, &symbol, "Windows.Library.export_info")
                else {
                    return Ok(Value::None);
                };
                let name = match &args[1] {
                    Value::String(name) => name.clone(),
                    Value::Int(ordinal) => format!("#{ordinal}"),
                    _ => unreachable!(),
                };
                let address = i64::try_from(address as usize)
                    .map_err(|_| "Windows export address is outside Nova's Int range.")?;
                Ok(Value::Dictionary(vec![
                    ("name".into(), Value::String(name)),
                    ("address".into(), Value::Int(address)),
                ]))
            })
        }
        ("Windows.Library", "address") => {
            util::arity("Windows.Library.address", args, 2)?;
            let id = util::strict_int("Windows.Library.address", &args[0])?;
            let symbol = export_symbol(&args[1], "Windows.Library.address")?;
            handles::with_library(id, "Windows.Library.address", |module| {
                match local_export(module, &symbol, "Windows.Library.address") {
                    Ok(address) => Ok(Value::Int(
                        i64::try_from(address as usize)
                            .map_err(|_| "Windows export address is outside Nova's Int range.")?,
                    )),
                    Err(_) => Ok(Value::None),
                }
            })
        }
        ("Windows.Library", "unload") => {
            util::arity("Windows.Library.unload", args, 1)?;
            let id = util::strict_int("Windows.Library.unload", &args[0])?;
            let module = handles::take_library(id, "Windows.Library.unload")?;
            // SAFETY: the handle registry owned this loader reference.
            if unsafe { ffi::FreeLibrary(module) } == 0 {
                let error = ffi::win_error("Windows.Library.unload");
                handles::restore_library(id, module);
                return Err(error);
            }
            Ok(Value::None)
        }
        ("Windows.Library", "exports") => {
            util::arity("Windows.Library.exports", args, 1)?;
            let id = util::strict_int("Windows.Library.exports", &args[0])?;
            handles::with_library(id, "Windows.Library.exports", |module| {
                // SAFETY: the handle registry holds a loaded module handle.
                let entries = unsafe { parse_local_exports(module as *const u8) }?;
                Ok(Value::List(entries.iter().map(export_value).collect()))
            })
        }
        ("Windows.Library", "call") => {
            util::arity("Windows.Library.call", args, 4)?;
            let id = util::strict_int("Windows.Library.call", &args[0])?;
            let symbol = export_symbol(&args[1], "Windows.Library.call")?;
            let signature = util::string_arg("Windows.Library.call", &args[2])?;
            let Value::List(values) = &args[3] else {
                return Err(
                    "Windows.Library.call expects a List of arguments as its fourth argument."
                        .into(),
                );
            };
            handles::with_library(id, "Windows.Library.call", |module| {
                let address = local_export(module, &symbol, "Windows.Library.call")?;
                native::call_native(address, signature, values, "Windows.Library.call")
            })
        }
        _ => Err(format!("Windows module has no function '{module}.{name}'.")),
    }
}
