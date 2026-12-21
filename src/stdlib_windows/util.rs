//! Shared value helpers for the Windows API module.

use crate::value::Value;
use std::ffi::c_void;

pub fn arity(label: &str, args: &[Value], count: usize) -> Result<(), String> {
    if args.len() == count {
        Ok(())
    } else {
        Err(format!(
            "{label} expects {count} argument(s), received {}.",
            args.len()
        ))
    }
}

pub fn arity_range(label: &str, args: &[Value], min: usize, max: usize) -> Result<(), String> {
    if (min..=max).contains(&args.len()) {
        Ok(())
    } else if min == max {
        Err(format!(
            "{label} expects {min} argument(s), received {}.",
            args.len()
        ))
    } else {
        Err(format!(
            "{label} expects between {min} and {max} arguments, received {}.",
            args.len()
        ))
    }
}

pub fn string_arg<'a>(label: &str, value: &'a Value) -> Result<&'a str, String> {
    match value {
        Value::String(text) => Ok(text),
        other => Err(format!(
            "{label} expects a String, received {}.",
            other.type_name()
        )),
    }
}

pub fn strict_int(label: &str, value: &Value) -> Result<i64, String> {
    match value {
        Value::Int(number) => Ok(*number),
        other => Err(format!(
            "{label} expects an Int, received {}.",
            other.type_name()
        )),
    }
}

pub fn bool_arg(label: &str, value: &Value) -> Result<bool, String> {
    match value {
        Value::Bool(flag) => Ok(*flag),
        other => Err(format!(
            "{label} expects a Bool, received {}.",
            other.type_name()
        )),
    }
}

pub fn u32_arg(label: &str, value: &Value) -> Result<u32, String> {
    let n = strict_int(label, value)?;
    u32::try_from(n).map_err(|_| format!("{label} expects a 32-bit unsigned integer."))
}

pub fn usize_arg(label: &str, value: &Value) -> Result<usize, String> {
    let n = strict_int(label, value)?;
    usize::try_from(n).map_err(|_| format!("{label} expects a nonnegative integer."))
}

/// Converts an integer address or handle into a pointer. Addresses must be
/// nonnegative; raw handle bit patterns such as pseudo-handles (-1) are passed
/// through unchanged by `raw_handle_arg`.
pub fn address_arg(label: &str, value: &Value) -> Result<*mut c_void, String> {
    let n = strict_int(label, value)?;
    let address =
        usize::try_from(n).map_err(|_| format!("{label} expects a nonnegative memory address."))?;
    Ok(address as *mut c_void)
}

pub fn bytes_to_list(bytes: &[u8]) -> Value {
    Value::List(bytes.iter().map(|byte| Value::Int(*byte as i64)).collect())
}

pub fn byte_list(label: &str, value: &Value) -> Result<Vec<u8>, String> {
    let Value::List(items) = value else {
        return Err(format!(
            "{label} expects a List of byte values (0-255), received {}.",
            value.type_name()
        ));
    };
    let mut bytes = Vec::with_capacity(items.len());
    for item in items {
        let Value::Int(number) = item else {
            return Err(format!(
                "{label} byte values must be Int values from 0 to 255."
            ));
        };
        if !(0..=255).contains(number) {
            return Err(format!("{label} byte values must be from 0 to 255."));
        }
        bytes.push(*number as u8);
    }
    Ok(bytes)
}

pub fn bytes_or_string(label: &str, value: &Value) -> Result<Vec<u8>, String> {
    match value {
        Value::String(text) => Ok(text.as_bytes().to_vec()),
        other => byte_list(label, other),
    }
}

/// Looks up a string key in a Nova dictionary's entry slice.
pub fn dict_get<'a>(entries: &'a [(Value, Value)], key: &str) -> Option<&'a Value> {
    entries.iter().find_map(|(candidate, value)| {
        if matches!(candidate, Value::String(name) if name == key) {
            Some(value)
        } else {
            None
        }
    })
}

pub fn options_entries<'a>(label: &str, value: &'a Value) -> Result<&'a [(Value, Value)], String> {
    match value {
        Value::Dictionary(entries) => Ok(entries),
        other => Err(format!(
            "{label} options must be a Dictionary, received {}.",
            other.type_name()
        )),
    }
}

pub fn dict_has_unknown(entries: &[(Value, Value)], allowed: &[&str]) -> Result<(), String> {
    for (key, _) in entries {
        let Value::String(name) = key else {
            return Err("Option names must be Strings.".into());
        };
        if !allowed.contains(&name.as_str()) {
            return Err(format!("Unknown option '{}'.", name));
        }
    }
    Ok(())
}
