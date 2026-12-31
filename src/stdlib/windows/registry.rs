//! `Windows.Registry`: read, write, enumerate, and delete registry keys and
//! values using paths such as `"HKCU\\Software\\Example"`.
//!
//! Writes go through the normal registry APIs, so Windows applies the current
//! user's access rights and elevation boundaries.

use super::ffi;
use super::util;
use crate::value::Value;
use std::ffi::c_void;

const MAX_VALUE_BYTES: usize = 64 * 1024 * 1024;
const MAX_ENUM_ITEMS: u32 = 1_000_000;

const HKEY_CLASSES_ROOT_ID: u32 = 0x8000_0000;
const HKEY_CURRENT_USER_ID: u32 = 0x8000_0001;
const HKEY_LOCAL_MACHINE_ID: u32 = 0x8000_0002;
const HKEY_USERS_ID: u32 = 0x8000_0003;
const HKEY_CURRENT_CONFIG_ID: u32 = 0x8000_0005;

const ERROR_PATH_NOT_FOUND: i32 = 3;

const REG_DWORD_BIG_ENDIAN: u32 = 5;

#[derive(Clone)]
struct RegistryPath {
    root: *mut c_void,
    root_name: &'static str,
    subkey: String,
    display: String,
}

fn root_handle(id: u32) -> *mut c_void {
    // Predefined registry roots are sign-extended pseudo handles on 64-bit Windows.
    (id as i32 as isize) as *mut c_void
}

fn parse_root(name: &str) -> Option<(u32, &'static str)> {
    match name {
        "HKCR" | "HKEY_CLASSES_ROOT" => Some((HKEY_CLASSES_ROOT_ID, "HKEY_CLASSES_ROOT")),
        "HKCU" | "HKEY_CURRENT_USER" => Some((HKEY_CURRENT_USER_ID, "HKEY_CURRENT_USER")),
        "HKLM" | "HKEY_LOCAL_MACHINE" => Some((HKEY_LOCAL_MACHINE_ID, "HKEY_LOCAL_MACHINE")),
        "HKU" | "HKEY_USERS" => Some((HKEY_USERS_ID, "HKEY_USERS")),
        "HKCC" | "HKEY_CURRENT_CONFIG" => Some((HKEY_CURRENT_CONFIG_ID, "HKEY_CURRENT_CONFIG")),
        _ => None,
    }
}

fn parse_path(label: &str, value: &Value) -> Result<RegistryPath, String> {
    let text = util::string_arg(label, value)?.trim();
    if text.is_empty() {
        return Err(format!("{label} registry path cannot be empty."));
    }
    if text.contains('\0') {
        return Err(format!(
            "{label} registry path cannot contain a NUL character."
        ));
    }
    let normalized = text.replace('/', "\\");
    let (root_part, rest) = match normalized.split_once('\\') {
        Some((root, rest)) => (root, rest),
        None => (normalized.as_str(), ""),
    };
    let root_text = root_part
        .trim()
        .trim_end_matches(':')
        .trim()
        .to_ascii_uppercase();
    let Some((root_id, canonical)) = parse_root(&root_text) else {
        return Err(format!(
            "{label} does not recognize registry root '{root_part}'. Use HKLM/HKEY_LOCAL_MACHINE, HKCU/HKEY_CURRENT_USER, HKCR/HKEY_CLASSES_ROOT, HKU/HKEY_USERS, or HKCC/HKEY_CURRENT_CONFIG."
        ));
    };
    let subkey = rest
        .split('\\')
        .filter(|component| !component.is_empty())
        .collect::<Vec<_>>()
        .join("\\");
    let display = if subkey.is_empty() {
        canonical.to_string()
    } else {
        format!("{canonical}\\{subkey}")
    };
    Ok(RegistryPath {
        root: root_handle(root_id),
        root_name: canonical,
        subkey,
        display,
    })
}

struct RegKey(*mut c_void);

impl Drop for RegKey {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the handle was returned by RegOpenKeyExW/RegCreateKeyExW and is closed once.
            unsafe {
                ffi::RegCloseKey(self.0);
            }
        }
    }
}

fn registry_error(label: &str, action: &str, display: &str, code: i32) -> String {
    format!(
        "{label} could not {action} '{display}': Windows error {code}: {}.",
        ffi::error_text(code as u32)
    )
}

fn open_handle(path: &RegistryPath, access: u32, label: &str) -> Result<Option<RegKey>, String> {
    let subkey = ffi::wide(&path.subkey);
    let mut key: *mut c_void = std::ptr::null_mut();
    // SAFETY: path.root is a predefined key and subkey is NUL-terminated UTF-16.
    let status = unsafe { ffi::RegOpenKeyExW(path.root, subkey.as_ptr(), 0, access, &mut key) };
    if status == 0 {
        return Ok(Some(RegKey(key)));
    }
    let code = status as u32;
    if code == ffi::ERROR_FILE_NOT_FOUND || status == ERROR_PATH_NOT_FOUND {
        Ok(None)
    } else {
        Err(registry_error(label, "open", &path.display, status))
    }
}

fn open_existing(path: &RegistryPath, access: u32, label: &str) -> Result<RegKey, String> {
    open_handle(path, access, label)?.ok_or_else(|| {
        format!(
            "{label} could not open registry key '{}': the key does not exist.",
            path.display
        )
    })
}

fn create_for_write(path: &RegistryPath, label: &str) -> Result<RegKey, String> {
    let subkey = ffi::wide(&path.subkey);
    let mut key: *mut c_void = std::ptr::null_mut();
    let mut disposition = 0u32;
    // SAFETY: path.root is a predefined key and subkey is NUL-terminated UTF-16.
    let status = unsafe {
        ffi::RegCreateKeyExW(
            path.root,
            subkey.as_ptr(),
            0,
            std::ptr::null(),
            0,
            ffi::KEY_WRITE | ffi::KEY_QUERY_VALUE,
            std::ptr::null_mut(),
            &mut key,
            &mut disposition,
        )
    };
    if status != 0 {
        return Err(registry_error(
            label,
            "create or open",
            &path.display,
            status,
        ));
    }
    Ok(RegKey(key))
}

// ---------------------------------------------------------------------------
// Values
// ---------------------------------------------------------------------------

fn decode_utf16_units(bytes: &[u8], stop_at_nul: bool) -> Vec<u16> {
    let mut units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    if stop_at_nul {
        if let Some(position) = units.iter().position(|unit| *unit == 0) {
            units.truncate(position);
        }
    }
    units
}

fn decode_registry_value(kind: u32, bytes: &[u8], label: &str) -> Result<Value, String> {
    match kind {
        ffi::REG_SZ | ffi::REG_EXPAND_SZ => {
            let units = decode_utf16_units(bytes, true);
            Ok(Value::String(String::from_utf16_lossy(&units)))
        }
        ffi::REG_MULTI_SZ => {
            let mut strings = Vec::new();
            let mut current: Vec<u16> = Vec::new();
            for pair in bytes.chunks_exact(2) {
                let unit = u16::from_le_bytes([pair[0], pair[1]]);
                if unit == 0 {
                    if current.is_empty() {
                        break;
                    }
                    strings.push(Value::String(String::from_utf16_lossy(&current)));
                    current.clear();
                } else {
                    current.push(unit);
                }
            }
            if !current.is_empty() {
                strings.push(Value::String(String::from_utf16_lossy(&current)));
            }
            Ok(Value::List(strings))
        }
        ffi::REG_DWORD => {
            let Some(chunk) = bytes.get(..4) else {
                return Err(format!(
                    "{label} found a malformed REG_DWORD value ({} bytes).",
                    bytes.len()
                ));
            };
            let value = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
            Ok(Value::Int(value as i64))
        }
        REG_DWORD_BIG_ENDIAN => {
            let Some(chunk) = bytes.get(..4) else {
                return Err(format!(
                    "{label} found a malformed REG_DWORD_BIG_ENDIAN value ({} bytes).",
                    bytes.len()
                ));
            };
            let value = u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
            Ok(Value::Int(value as i64))
        }
        ffi::REG_QWORD => {
            let Some(chunk) = bytes.get(..8) else {
                return Err(format!(
                    "{label} found a malformed REG_QWORD value ({} bytes).",
                    bytes.len()
                ));
            };
            let mut raw = [0u8; 8];
            raw.copy_from_slice(chunk);
            let value = u64::from_le_bytes(raw);
            let value = i64::try_from(value).map_err(|_| {
                format!("{label} registry QWORD value exceeds Nova's signed Int range.")
            })?;
            Ok(Value::Int(value))
        }
        _ => Ok(util::bytes_to_list(bytes)),
    }
}

fn query_value_raw(key: *mut c_void, name: &str) -> Result<Option<(u32, Vec<u8>)>, String> {
    let wide_name = ffi::wide(name);
    let mut kind = 0u32;
    let mut length = 0u32;
    // SAFETY: key is valid; a null data pointer requests the value length and type.
    let first = unsafe {
        ffi::RegQueryValueExW(
            key,
            wide_name.as_ptr(),
            std::ptr::null_mut(),
            &mut kind,
            std::ptr::null_mut(),
            &mut length,
        )
    };
    if first == ffi::ERROR_FILE_NOT_FOUND as i32 {
        return Ok(None);
    }
    if first != 0 && first != ffi::ERROR_MORE_DATA as i32 {
        return Err(format!(
            "Windows error {first}: {}",
            ffi::error_text(first as u32)
        ));
    }
    if length as usize > MAX_VALUE_BYTES {
        return Err(format!(
            "Registry value is too large to read ({} bytes; limit is {MAX_VALUE_BYTES} bytes).",
            length
        ));
    }
    let mut data = vec![0u8; length as usize];
    let mut actual = length;
    // SAFETY: data is writable for `actual` bytes.
    let second = unsafe {
        ffi::RegQueryValueExW(
            key,
            wide_name.as_ptr(),
            std::ptr::null_mut(),
            &mut kind,
            if data.is_empty() {
                std::ptr::null_mut()
            } else {
                data.as_mut_ptr()
            },
            &mut actual,
        )
    };
    if second != 0 {
        return Err(format!(
            "Windows error {second}: {}",
            ffi::error_text(second as u32)
        ));
    }
    data.truncate(actual as usize);
    Ok(Some((kind, data)))
}

fn query_value(key: *mut c_void, name: &str, label: &str) -> Result<Option<Value>, String> {
    match query_value_raw(key, name) {
        Ok(Some((kind, data))) => {
            let value = decode_registry_value(kind, &data, label)
                .map_err(|error| format!("{label}: {error}"))?;
            Ok(Some(value))
        }
        Ok(None) => Ok(None),
        Err(error) => Err(format!("{label} could not query value '{name}': {error}.")),
    }
}

fn type_name(kind: u32) -> &'static str {
    match kind {
        ffi::REG_NONE => "none",
        ffi::REG_SZ => "string",
        ffi::REG_EXPAND_SZ => "expand_string",
        ffi::REG_BINARY => "binary",
        ffi::REG_DWORD => "dword",
        REG_DWORD_BIG_ENDIAN => "dword_big_endian",
        ffi::REG_MULTI_SZ => "multi_string",
        ffi::REG_QWORD => "qword",
        _ => "unknown",
    }
}

fn parse_type_hint(label: &str, value: &Value) -> Result<u32, String> {
    let kind = match value {
        Value::Int(number) => u32::try_from(*number)
            .map_err(|_| format!("{label} registry type must be a valid REG_* integer."))?,
        Value::String(text) => {
            let normalized = text.trim().to_ascii_lowercase().replace([' ', '-'], "_");
            match normalized.as_str() {
                "none" | "reg_none" => ffi::REG_NONE,
                "string" | "str" | "sz" | "reg_sz" => ffi::REG_SZ,
                "expand_string" | "expand_sz" | "reg_expand_sz" | "expand" => ffi::REG_EXPAND_SZ,
                "binary" | "bytes" | "reg_binary" => ffi::REG_BINARY,
                "dword" | "int32" | "uint32" | "reg_dword" => ffi::REG_DWORD,
                "multi_string" | "multi_sz" | "reg_multi_sz" | "multi" => ffi::REG_MULTI_SZ,
                "qword" | "int64" | "uint64" | "reg_qword" => ffi::REG_QWORD,
                other => {
                    return Err(format!(
                        "{label} does not recognize registry type '{other}'. Use string, expand_string, dword, qword, binary, multi_string, or none."
                    ));
                }
            }
        }
        other => {
            return Err(format!(
                "{label} registry type must be a String or Int, received {}.",
                other.type_name()
            ));
        }
    };
    if !matches!(
        kind,
        ffi::REG_NONE
            | ffi::REG_SZ
            | ffi::REG_EXPAND_SZ
            | ffi::REG_BINARY
            | ffi::REG_DWORD
            | ffi::REG_MULTI_SZ
            | ffi::REG_QWORD
    ) {
        return Err(format!(
            "{label} registry type {kind} is not supported. Supported types: 0 (none), 1 (string), 2 (expand string), 3 (binary), 4 (dword), 7 (multi-string), 11 (qword)."
        ));
    }
    Ok(kind)
}

fn infer_type(label: &str, value: &Value) -> Result<u32, String> {
    match value {
        Value::String(_) => Ok(ffi::REG_SZ),
        Value::Bool(_) => Ok(ffi::REG_DWORD),
        Value::Int(number) => {
            if (0..=u32::MAX as i64).contains(number) {
                Ok(ffi::REG_DWORD)
            } else {
                Ok(ffi::REG_QWORD)
            }
        }
        Value::List(items) => {
            if items.is_empty() {
                return Ok(ffi::REG_BINARY);
            }
            if items.iter().all(|item| matches!(item, Value::String(_))) {
                return Ok(ffi::REG_MULTI_SZ);
            }
            if items
                .iter()
                .all(|item| matches!(item, Value::Int(number) if (0..=255).contains(number)))
            {
                return Ok(ffi::REG_BINARY);
            }
            Err(format!(
                "{label} cannot infer a registry type for a mixed List. Provide an explicit type or use a List of Strings or byte Ints."
            ))
        }
        other => Err(format!(
            "{label} cannot write a {} value to the registry.",
            other.type_name()
        )),
    }
}

fn encode_string_wide(label: &str, text: &str) -> Result<Vec<u8>, String> {
    if text.contains('\0') {
        return Err(format!(
            "{label} registry string values cannot contain a NUL character."
        ));
    }
    let wide = ffi::wide(text);
    Ok(wide.iter().flat_map(|unit| unit.to_le_bytes()).collect())
}

fn encode_multi_string(label: &str, value: &Value) -> Result<Vec<u8>, String> {
    let Value::List(items) = value else {
        return Err(format!(
            "{label} REG_MULTI_SZ values require a List of Strings, received {}.",
            value.type_name()
        ));
    };
    let mut bytes = Vec::new();
    for item in items {
        let Value::String(text) = item else {
            return Err(format!("{label} REG_MULTI_SZ items must be Strings."));
        };
        if text.contains('\0') {
            return Err(format!(
                "{label} REG_MULTI_SZ items cannot contain a NUL character."
            ));
        }
        let wide = ffi::wide(text);
        for unit in wide {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
    }
    // Terminating empty string (double NUL at the end of the block).
    bytes.extend_from_slice(&[0u8, 0u8]);
    Ok(bytes)
}

fn encode_registry_value(
    label: &str,
    value: &Value,
    hint: Option<&Value>,
) -> Result<(u32, Vec<u8>), String> {
    let kind = match hint {
        Some(hint) => parse_type_hint(label, hint)?,
        None => infer_type(label, value)?,
    };
    let bytes = match kind {
        ffi::REG_SZ | ffi::REG_EXPAND_SZ => {
            let Value::String(text) = value else {
                return Err(format!(
                    "{label} registry type '{}' requires a String value, received {}.",
                    type_name(kind),
                    value.type_name()
                ));
            };
            encode_string_wide(label, text)?
        }
        ffi::REG_MULTI_SZ => encode_multi_string(label, value)?,
        ffi::REG_DWORD => {
            let number = match value {
                Value::Int(number) => *number,
                Value::Bool(flag) => i64::from(*flag),
                other => {
                    return Err(format!(
                        "{label} registry type 'dword' requires an Int value, received {}.",
                        other.type_name()
                    ));
                }
            };
            let number = u32::try_from(number).map_err(|_| {
                format!("{label} dword registry value must be between 0 and 4294967295.")
            })?;
            number.to_le_bytes().to_vec()
        }
        ffi::REG_QWORD => {
            let number = match value {
                Value::Int(number) => *number,
                Value::Bool(flag) => i64::from(*flag),
                other => {
                    return Err(format!(
                        "{label} registry type 'qword' requires an Int value, received {}.",
                        other.type_name()
                    ));
                }
            };
            (number as u64).to_le_bytes().to_vec()
        }
        ffi::REG_BINARY | ffi::REG_NONE => util::bytes_or_string(label, value)?,
        other => {
            return Err(format!("{label} cannot encode registry type {other}."));
        }
    };
    if bytes.len() > u32::MAX as usize {
        return Err(format!("{label} registry value is too large."));
    }
    Ok((kind, bytes))
}

// ---------------------------------------------------------------------------
// Enumeration
// ---------------------------------------------------------------------------

fn enumerate_keys(key: *mut c_void, label: &str) -> Result<Vec<String>, String> {
    let mut keys = Vec::new();
    let mut index = 0u32;
    loop {
        let mut buffer = vec![0u16; 1024];
        let mut length = buffer.len() as u32;
        // SAFETY: key is valid and buffer is writable for `length` UTF-16 units.
        let status = unsafe {
            ffi::RegEnumKeyExW(
                key,
                index,
                buffer.as_mut_ptr(),
                &mut length,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if status == 0 {
            keys.push(String::from_utf16_lossy(
                &buffer[..(length as usize).min(buffer.len())],
            ));
        } else if status == ffi::ERROR_NO_MORE_ITEMS as i32 {
            break;
        } else if status == ffi::ERROR_MORE_DATA as i32 {
            let mut larger = vec![0u16; (length as usize).max(2048)];
            let mut larger_length = larger.len() as u32;
            // SAFETY: key is valid and larger is writable for larger_length units.
            let retry = unsafe {
                ffi::RegEnumKeyExW(
                    key,
                    index,
                    larger.as_mut_ptr(),
                    &mut larger_length,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            };
            if retry != 0 {
                return Err(registry_error(label, "enumerate keys in", "", retry));
            }
            keys.push(String::from_utf16_lossy(
                &larger[..(larger_length as usize).min(larger.len())],
            ));
        } else {
            return Err(format!(
                "{label} could not enumerate registry keys: Windows error {status}: {}.",
                ffi::error_text(status as u32)
            ));
        }
        index += 1;
        if index >= MAX_ENUM_ITEMS {
            return Err(format!("{label} registry enumeration limit exceeded."));
        }
    }
    Ok(keys)
}

fn enumerate_value_headers(key: *mut c_void, label: &str) -> Result<Vec<(String, u32)>, String> {
    let mut values = Vec::new();
    let mut index = 0u32;
    loop {
        let mut buffer = vec![0u16; 16384];
        let mut length = buffer.len() as u32;
        let mut kind = 0u32;
        let mut data_length = 0u32;
        // SAFETY: key is valid and buffer is writable for `length` UTF-16 units.
        let status = unsafe {
            ffi::RegEnumValueW(
                key,
                index,
                buffer.as_mut_ptr(),
                &mut length,
                std::ptr::null_mut(),
                &mut kind,
                std::ptr::null_mut(),
                &mut data_length,
            )
        };
        if status == 0 || status == ffi::ERROR_MORE_DATA as i32 {
            values.push((
                String::from_utf16_lossy(&buffer[..(length as usize).min(buffer.len())]),
                kind,
            ));
        } else if status == ffi::ERROR_NO_MORE_ITEMS as i32 {
            break;
        } else {
            return Err(format!(
                "{label} could not enumerate registry values: Windows error {status}: {}.",
                ffi::error_text(status as u32)
            ));
        }
        index += 1;
        if index >= MAX_ENUM_ITEMS {
            return Err(format!("{label} registry enumeration limit exceeded."));
        }
    }
    Ok(values)
}

// ---------------------------------------------------------------------------
// Operations
// ---------------------------------------------------------------------------

fn value_name<'a>(label: &str, value: Option<&'a Value>) -> Result<&'a str, String> {
    match value {
        None | Some(Value::None) => Ok(""),
        Some(value) => {
            let name = util::string_arg(label, value)?;
            if name.contains('\0') {
                return Err(format!(
                    "{label} value name cannot contain a NUL character."
                ));
            }
            Ok(name)
        }
    }
}

fn read_impl(label: &str, args: &[Value]) -> Result<Value, String> {
    util::arity_range(label, args, 1, 2)?;
    let path = parse_path(label, &args[0])?;
    let name = value_name(label, args.get(1))?;
    let Some(key) = open_handle(&path, ffi::KEY_QUERY_VALUE, label)? else {
        return Ok(Value::None);
    };
    match query_value(key.0, name, label)? {
        Some(value) => Ok(value),
        None => Ok(Value::None),
    }
}

fn read_all_impl(label: &str, args: &[Value]) -> Result<Value, String> {
    util::arity(label, args, 1)?;
    let path = parse_path(label, &args[0])?;
    let Some(key) = open_handle(&path, ffi::KEY_READ, label)? else {
        return Ok(Value::None);
    };
    let headers = enumerate_value_headers(key.0, label)?;
    let mut entries = Vec::with_capacity(headers.len());
    for (name, _) in headers {
        if let Some(value) = query_value(key.0, &name, label)? {
            entries.push((Value::String(name), value));
        }
    }
    Ok(Value::Dictionary(entries))
}

fn write_impl(label: &str, args: &[Value]) -> Result<Value, String> {
    util::arity_range(label, args, 3, 4)?;
    let path = parse_path(label, &args[0])?;
    let name = value_name(label, Some(&args[1]))?;
    let (kind, data) = encode_registry_value(label, &args[2], args.get(3))?;
    let key = create_for_write(&path, label)?;
    let wide_name = ffi::wide(name);
    // SAFETY: key is valid, wide_name is NUL-terminated, and data is readable for its length.
    let status = unsafe {
        ffi::RegSetValueExW(
            key.0,
            wide_name.as_ptr(),
            0,
            kind,
            data.as_ptr(),
            data.len() as u32,
        )
    };
    if status != 0 {
        return Err(registry_error(
            label,
            "write a value to",
            &path.display,
            status,
        ));
    }
    Ok(Value::None)
}

fn create_key_impl(label: &str, args: &[Value]) -> Result<Value, String> {
    util::arity(label, args, 1)?;
    let path = parse_path(label, &args[0])?;
    let key = create_for_write(&path, label)?;
    drop(key);
    Ok(Value::None)
}

fn delete_value_impl(label: &str, args: &[Value]) -> Result<Value, String> {
    util::arity_range(label, args, 2, 2)?;
    let path = parse_path(label, &args[0])?;
    let name = value_name(label, Some(&args[1]))?;
    let key = open_existing(&path, ffi::KEY_SET_VALUE, label)?;
    let wide_name = ffi::wide(name);
    // SAFETY: key is valid and wide_name is NUL-terminated UTF-16.
    let status = unsafe { ffi::RegDeleteValueW(key.0, wide_name.as_ptr()) };
    if status != 0 {
        return Err(registry_error(
            label,
            "delete value from",
            &path.display,
            status,
        ));
    }
    Ok(Value::None)
}

fn delete_key_impl(label: &str, path_value: &Value, recursive: bool) -> Result<Value, String> {
    let path = parse_path(label, path_value)?;
    if path.subkey.is_empty() {
        return Err(format!(
            "{label} refuses to delete the root key '{}'.",
            path.root_name
        ));
    }
    let (parent_subkey, leaf) = match path.subkey.rsplit_once('\\') {
        Some((parent, leaf)) => (parent.to_string(), leaf.to_string()),
        None => (String::new(), path.subkey.clone()),
    };
    let parent_wide = ffi::wide(&parent_subkey);
    let mut parent: *mut c_void = std::ptr::null_mut();
    // SAFETY: path.root is a predefined key and parent_wide is NUL-terminated UTF-16.
    let open_status = unsafe {
        ffi::RegOpenKeyExW(
            path.root,
            parent_wide.as_ptr(),
            0,
            ffi::KEY_ALL_ACCESS,
            &mut parent,
        )
    };
    if open_status != 0 {
        if open_status as u32 == ffi::ERROR_FILE_NOT_FOUND || open_status == ERROR_PATH_NOT_FOUND {
            return Err(format!(
                "{label} could not find registry key '{}'.",
                path.display
            ));
        }
        return Err(registry_error(
            label,
            "open the parent of",
            &path.display,
            open_status,
        ));
    }
    let parent = RegKey(parent);
    let leaf_wide = ffi::wide(&leaf);
    if recursive {
        // SAFETY: parent is open and leaf_wide is a NUL-terminated subkey name.
        // RegDeleteTreeW removes all descendants, values, and (on current
        // Windows versions) the key itself. If a version keeps the empty key,
        // remove it afterwards and treat "not found" as success.
        let status = unsafe { ffi::RegDeleteTreeW(parent.0, leaf_wide.as_ptr()) };
        if status != 0 {
            return Err(registry_error(label, "delete", &path.display, status));
        }
        // SAFETY: parent is open and leaf_wide is a NUL-terminated subkey name.
        let remaining = unsafe { ffi::RegDeleteKeyExW(parent.0, leaf_wide.as_ptr(), 0, 0) };
        if remaining != 0 && remaining as u32 != ffi::ERROR_FILE_NOT_FOUND {
            return Err(registry_error(label, "delete", &path.display, remaining));
        }
        return Ok(Value::None);
    }
    // SAFETY: parent is open and leaf_wide is a NUL-terminated subkey name.
    let status = unsafe { ffi::RegDeleteKeyExW(parent.0, leaf_wide.as_ptr(), 0, 0) };
    if status != 0 {
        if status as u32 == 5 || status as u32 == 145 {
            return Err(format!(
                "{label} could not delete '{0}': the key is not empty or access was denied (Windows error {status}: {1}). Use Windows.Registry.delete_key for recursive deletion.",
                path.display,
                ffi::error_text(status as u32)
            ));
        }
        return Err(registry_error(label, "delete", &path.display, status));
    }
    Ok(Value::None)
}

fn parse_recursive_options(label: &str, value: Option<&Value>) -> Result<bool, String> {
    match value {
        None => Ok(true),
        Some(Value::Bool(flag)) => Ok(*flag),
        Some(value @ Value::Dictionary(_)) => {
            let entries = util::options_entries(label, value)?;
            util::dict_has_unknown(entries, &["recursive"])?;
            match util::dict_get(entries, "recursive") {
                Some(value) => util::bool_arg(label, value),
                None => Ok(true),
            }
        }
        Some(other) => Err(format!(
            "{label} options must be a Bool or Dictionary, received {}.",
            other.type_name()
        )),
    }
}

fn exists_impl(label: &str, args: &[Value]) -> Result<Value, String> {
    util::arity(label, args, 1)?;
    let path = parse_path(label, &args[0])?;
    Ok(Value::Bool(
        open_handle(&path, ffi::KEY_QUERY_VALUE, label)?.is_some(),
    ))
}

fn value_exists_impl(label: &str, args: &[Value]) -> Result<Value, String> {
    util::arity_range(label, args, 1, 2)?;
    let path = parse_path(label, &args[0])?;
    let name = value_name(label, args.get(1))?;
    let Some(key) = open_handle(&path, ffi::KEY_QUERY_VALUE, label)? else {
        return Ok(Value::Bool(false));
    };
    let wide_name = ffi::wide(name);
    let mut length = 0u32;
    // SAFETY: key is valid and a null data pointer requests only existence/length.
    let status = unsafe {
        ffi::RegQueryValueExW(
            key.0,
            wide_name.as_ptr(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut length,
        )
    };
    if status == 0 || status == ffi::ERROR_MORE_DATA as i32 {
        Ok(Value::Bool(true))
    } else if status == ffi::ERROR_FILE_NOT_FOUND as i32 {
        Ok(Value::Bool(false))
    } else {
        Err(format!(
            "{label} could not inspect '{0}': Windows error {status}: {1}.",
            path.display,
            ffi::error_text(status as u32)
        ))
    }
}

fn list_keys_impl(label: &str, args: &[Value]) -> Result<Value, String> {
    util::arity(label, args, 1)?;
    let path = parse_path(label, &args[0])?;
    let Some(key) = open_handle(&path, ffi::KEY_ENUMERATE_SUB_KEYS, label)? else {
        return Ok(Value::None);
    };
    let keys = enumerate_keys(key.0, label)?;
    Ok(Value::List(keys.into_iter().map(Value::String).collect()))
}

fn list_values_impl(label: &str, args: &[Value]) -> Result<Value, String> {
    util::arity(label, args, 1)?;
    let path = parse_path(label, &args[0])?;
    let Some(key) = open_handle(
        &path,
        ffi::KEY_QUERY_VALUE | ffi::KEY_ENUMERATE_SUB_KEYS,
        label,
    )?
    else {
        return Ok(Value::None);
    };
    let headers = enumerate_value_headers(key.0, label)?;
    Ok(Value::List(
        headers
            .into_iter()
            .map(|(name, kind)| {
                Value::Dictionary(vec![
                    ("name".into(), Value::String(name)),
                    ("type".into(), Value::Int(kind as i64)),
                    ("type_name".into(), Value::String(type_name(kind).into())),
                ])
            })
            .collect(),
    ))
}

pub fn call(module: &str, name: &str, args: &[Value]) -> Result<Value, String> {
    if module != "Windows.Registry" {
        return Err(format!("Windows module has no function '{module}.{name}'."));
    }
    let label = format!("Windows.Registry.{name}");
    match name {
        "read" => read_impl(&label, args),
        "read_all" => read_all_impl(&label, args),
        "write" => write_impl(&label, args),
        "create_key" => create_key_impl(&label, args),
        "delete_value" => delete_value_impl(&label, args),
        "delete_key" => {
            util::arity_range(&label, args, 1, 2)?;
            let recursive = parse_recursive_options(&label, args.get(1))?;
            delete_key_impl(&label, &args[0], recursive)
        }
        "delete_key_empty" => {
            util::arity(&label, args, 1)?;
            delete_key_impl(&label, &args[0], false)
        }
        "exists" => exists_impl(&label, args),
        "value_exists" => value_exists_impl(&label, args),
        "list_keys" => list_keys_impl(&label, args),
        "list_values" => list_values_impl(&label, args),
        _ => Err(format!("Windows module has no function '{module}.{name}'.")),
    }
}
