//! Generic typed invocation of native Windows functions.
//!
//! `Windows.Native.call(address, signature, arguments)` and
//! `Windows.Library.call(handle, export, signature, arguments)` allow Nova
//! programs to call arbitrary exports or function pointers using signatures
//! such as `"int(int, str, str, uint)"`.
//!
//! Register classification follows the Microsoft x64 calling convention:
//! integer/pointer arguments use RCX/RDX/R8/R9, floating-point arguments use
//! XMM0-XMM3, and arguments beyond the fourth are passed on the stack.

use super::ffi;
use super::util;
use crate::value::Value;
use std::ffi::c_void;

#[derive(Clone, Copy, PartialEq, Eq)]
enum FfiType {
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    I64,
    U64,
    Bool32,
    Ptr,
    Float,
    Double,
    WString,
    CString,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ReturnType {
    Void,
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    I64,
    U64,
    Ptr,
    Bool,
    Float,
    Double,
    WString,
    CString,
}

#[derive(Clone, Copy)]
enum Encoded {
    Int(usize),
    F32(f32),
    F64(f64),
}

fn normalize_type(name: &str) -> String {
    name.trim().to_ascii_lowercase().replace([' ', '-'], "_")
}

fn parse_arg_type(name: &str) -> Result<FfiType, String> {
    let normalized = normalize_type(name);
    Ok(match normalized.as_str() {
        "bool" => FfiType::Bool32,
        "int8" | "i8" | "char" | "signed_char" | "int8_t" => FfiType::I8,
        "uint8" | "u8" | "byte" | "uchar" | "unsigned_char" | "uint8_t" | "boolean" => FfiType::U8,
        "int16" | "i16" | "short" | "int16_t" => FfiType::I16,
        "uint16" | "u16" | "ushort" | "word" | "unsigned_short" | "uint16_t" => FfiType::U16,
        "int" | "int32" | "i32" | "long" | "long32" | "int32_t" | "ntstatus" | "hresult" => {
            FfiType::I32
        }
        "uint" | "uint32" | "u32" | "ulong" | "ulong32" | "dword" | "unsigned" | "unsigned_int"
        | "unsigned_long" | "uint32_t" | "colorref" | "atom" => FfiType::U32,
        "int64" | "i64" | "longlong" | "long_long" | "int64_t" | "intptr" | "ssize" | "ssize_t"
        | "isize" => FfiType::I64,
        "uint64" | "u64" | "ulonglong" | "unsigned_long_long" | "uint64_t" | "qword" => {
            FfiType::U64
        }
        "ptr" | "pointer" | "address" | "handle" | "hmodule" | "hmoudle" | "hwnd" | "hkey"
        | "hprocess" | "hthread" | "hfile" | "lparam" | "wparam" | "lresult" | "uintptr"
        | "uintptr_t" | "size" | "size_t" | "lpvoid" | "lpcvoid" | "void_ptr" => FfiType::Ptr,
        "float" | "f32" => FfiType::Float,
        "double" | "f64" => FfiType::Double,
        "str" | "string" | "wstr" | "wstring" | "lpcwstr" | "lpwstr" | "pcwstr" | "pwstr"
        | "wide" | "wide_string" => FfiType::WString,
        "cstr" | "cstring" | "astr" | "lpcstr" | "lpstr" | "pcstr" | "pstr" | "ansi"
        | "ansi_string" => FfiType::CString,
        other => {
            return Err(format!(
                "Unknown FFI argument type '{}'. Supported types: void, bool, int8, uint8, int16, uint16, int/int32, uint/uint32, int64, uint64, float, double, ptr/handle, str (wide string), cstr (ANSI string).",
                other
            ));
        }
    })
}

fn parse_return_type(name: &str) -> Result<ReturnType, String> {
    let normalized = normalize_type(name);
    if normalized == "void" {
        return Ok(ReturnType::Void);
    }
    Ok(match parse_arg_type(&normalized)? {
        FfiType::Bool32 => ReturnType::Bool,
        FfiType::I8 => ReturnType::I8,
        FfiType::U8 => ReturnType::U8,
        FfiType::I16 => ReturnType::I16,
        FfiType::U16 => ReturnType::U16,
        FfiType::I32 => ReturnType::I32,
        FfiType::U32 => ReturnType::U32,
        FfiType::I64 => ReturnType::I64,
        FfiType::U64 => ReturnType::U64,
        FfiType::Ptr => ReturnType::Ptr,
        FfiType::Float => ReturnType::Float,
        FfiType::Double => ReturnType::Double,
        FfiType::WString => ReturnType::WString,
        FfiType::CString => ReturnType::CString,
    })
}

/// Parses a signature of the form `"return(arg1, arg2, ...)"`.
fn parse_signature(signature: &str) -> Result<(ReturnType, Vec<FfiType>), String> {
    let signature = signature.trim();
    let open = signature
        .find('(')
        .ok_or_else(|| format!("Invalid FFI signature '{signature}': expected return(args...)."))?;
    if !signature.ends_with(')') {
        return Err(format!(
            "Invalid FFI signature '{signature}': missing closing ')'."
        ));
    }
    let return_text = signature[..open].trim();
    if return_text.is_empty() {
        return Err(format!(
            "Invalid FFI signature '{signature}': missing return type."
        ));
    }
    let return_type = parse_return_type(return_text)?;
    let inner = signature[open + 1..signature.len() - 1].trim();
    let mut args = Vec::new();
    if !inner.is_empty() {
        for part in inner.split(',') {
            let part = part.trim();
            if part.is_empty() {
                return Err(format!(
                    "Invalid FFI signature '{signature}': empty argument type."
                ));
            }
            if normalize_type(part) == "void" {
                return Err("void is only valid as a return type.".into());
            }
            args.push(parse_arg_type(part)?);
        }
    }
    if args.len() > 16 {
        return Err("Native calls support at most 16 arguments.".into());
    }
    Ok((return_type, args))
}

fn encode_arg(
    ty: FfiType,
    value: &Value,
    index: usize,
    wide_buffers: &mut Vec<Vec<u16>>,
    c_buffers: &mut Vec<Vec<u8>>,
) -> Result<Encoded, String> {
    let label = format!("argument {}", index + 1);
    let int_value = |value: &Value| -> Result<i64, String> {
        match value {
            Value::Int(n) => Ok(*n),
            Value::Bool(flag) => Ok(if *flag { 1 } else { 0 }),
            other => Err(format!(
                "{label} expects an integer, received {}.",
                other.type_name()
            )),
        }
    };
    let float_value = |value: &Value| -> Result<f64, String> {
        match value {
            Value::Float(f) => Ok(*f),
            Value::Int(n) => Ok(*n as f64),
            other => Err(format!(
                "{label} expects a number, received {}.",
                other.type_name()
            )),
        }
    };
    Ok(match ty {
        FfiType::I8 => {
            let n = int_value(value)?;
            if !(-128..=127).contains(&n) {
                return Err(format!("{label} is outside the int8 range."));
            }
            Encoded::Int(n as i8 as isize as usize)
        }
        FfiType::U8 => {
            let n = int_value(value)?;
            if !(0..=255).contains(&n) {
                return Err(format!("{label} is outside the uint8 range."));
            }
            Encoded::Int(n as u8 as usize)
        }
        FfiType::I16 => {
            let n = int_value(value)?;
            if !(-32768..=32767).contains(&n) {
                return Err(format!("{label} is outside the int16 range."));
            }
            Encoded::Int(n as i16 as isize as usize)
        }
        FfiType::U16 => {
            let n = int_value(value)?;
            if !(0..=65535).contains(&n) {
                return Err(format!("{label} is outside the uint16 range."));
            }
            Encoded::Int(n as u16 as usize)
        }
        FfiType::I32 => {
            let n = int_value(value)?;
            let n = i32::try_from(n).map_err(|_| format!("{label} is outside the int32 range."))?;
            Encoded::Int(n as isize as usize)
        }
        FfiType::U32 => {
            let n = int_value(value)?;
            let n =
                u32::try_from(n).map_err(|_| format!("{label} is outside the uint32 range."))?;
            Encoded::Int(n as usize)
        }
        FfiType::I64 | FfiType::Ptr => Encoded::Int(int_value(value)? as usize),
        FfiType::U64 => {
            let n = int_value(value)?;
            if n < 0 {
                return Err(format!("{label} is outside the uint64 range."));
            }
            Encoded::Int(n as usize)
        }
        FfiType::Bool32 => match value {
            Value::Bool(flag) => Encoded::Int(usize::from(*flag)),
            Value::Int(n) => Encoded::Int(usize::from(*n != 0)),
            other => {
                return Err(format!(
                    "{label} expects a Bool or Int, received {}.",
                    other.type_name()
                ));
            }
        },
        FfiType::Float => {
            let f = float_value(value)?;
            let f = f as f32;
            if !f.is_finite() {
                return Err(format!("{label} is not a finite float value."));
            }
            Encoded::F32(f)
        }
        FfiType::Double => {
            let f = float_value(value)?;
            if !f.is_finite() {
                return Err(format!("{label} is not a finite double value."));
            }
            Encoded::F64(f)
        }
        FfiType::WString => {
            let Value::String(text) = value else {
                return Err(format!(
                    "{label} expects a String for a wide-string parameter, received {}.",
                    value.type_name()
                ));
            };
            let mut buffer = ffi::wide(text);
            if buffer.is_empty() {
                buffer.push(0);
            }
            wide_buffers.push(buffer);
            let pointer = wide_buffers
                .last()
                .expect("buffer was just pushed")
                .as_ptr() as usize;
            Encoded::Int(pointer)
        }
        FfiType::CString => {
            let Value::String(text) = value else {
                return Err(format!(
                    "{label} expects a String for a C-string parameter, received {}.",
                    value.type_name()
                ));
            };
            if text.as_bytes().contains(&0) {
                return Err(format!("{label} contains an embedded NUL byte."));
            }
            let mut buffer = text.as_bytes().to_vec();
            buffer.push(0);
            c_buffers.push(buffer);
            let pointer = c_buffers.last().expect("buffer was just pushed").as_ptr() as usize;
            Encoded::Int(pointer)
        }
    })
}

fn check_finite(label: &str, value: f64) -> Result<f64, String> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(format!(
            "{label} returned a non-finite floating-point value, which Nova cannot represent."
        ))
    }
}

#[cfg(target_arch = "x86_64")]
include!("call_table.rs");

/// Calls a native function pointer with the supplied signature and arguments.
pub fn call_native(
    address: *mut c_void,
    signature: &str,
    args: &[Value],
    label: &str,
) -> Result<Value, String> {
    if address.is_null() {
        return Err(format!("{label} received a null function address."));
    }
    let (return_type, arg_types) = parse_signature(signature)?;
    if args.len() != arg_types.len() {
        return Err(format!(
            "{label} signature expects {} argument(s), received {}.",
            arg_types.len(),
            args.len()
        ));
    }

    let mut wide_buffers: Vec<Vec<u16>> = Vec::new();
    let mut c_buffers: Vec<Vec<u8>> = Vec::new();
    let mut regs_int = [0usize; 4];
    let mut regs_f32 = [0f32; 4];
    let mut regs_f64 = [0f64; 4];
    let mut stack = [0usize; 12];
    let mut classes = ['I'; 4];

    for (index, (ty, value)) in arg_types.iter().zip(args.iter()).enumerate() {
        let encoded = encode_arg(*ty, value, index, &mut wide_buffers, &mut c_buffers)?;
        if index < 4 {
            match encoded {
                Encoded::Int(bits) => {
                    regs_int[index] = bits;
                    classes[index] = 'I';
                }
                Encoded::F32(bits) => {
                    regs_f32[index] = bits;
                    classes[index] = 'F';
                }
                Encoded::F64(bits) => {
                    regs_f64[index] = bits;
                    classes[index] = 'D';
                }
            }
        } else {
            stack[index - 4] = match encoded {
                Encoded::Int(bits) => bits,
                Encoded::F32(bits) => bits.to_bits() as usize,
                Encoded::F64(bits) => bits.to_bits() as usize,
            };
        }
    }
    let code: String = classes.iter().collect();

    #[cfg(target_arch = "x86_64")]
    {
        let result = match return_type {
            ReturnType::Float => {
                // SAFETY: the signature was parsed and arguments were encoded for the x64 ABI.
                let value = unsafe {
                    dispatch_f32(&code, &regs_int, &regs_f32, &regs_f64, &stack, address)
                };
                return check_finite(label, f64::from(value)).map(Value::Float);
            }
            ReturnType::Double => {
                // SAFETY: the signature was parsed and arguments were encoded for the x64 ABI.
                let value = unsafe {
                    dispatch_f64(&code, &regs_int, &regs_f32, &regs_f64, &stack, address)
                };
                return check_finite(label, value).map(Value::Float);
            }
            _ => {
                // SAFETY: the signature was parsed and arguments were encoded for the x64 ABI.
                unsafe { dispatch_int(&code, &regs_int, &regs_f32, &regs_f64, &stack, address) }
            }
        };

        Ok(match return_type {
            ReturnType::Void => Value::None,
            ReturnType::Bool => Value::Bool((result as u32) != 0),
            ReturnType::I8 => Value::Int(result as u8 as i8 as i64),
            ReturnType::U8 => Value::Int(result as u8 as i64),
            ReturnType::I16 => Value::Int(result as u16 as i16 as i64),
            ReturnType::U16 => Value::Int(result as u16 as i64),
            ReturnType::I32 => Value::Int(result as u32 as i32 as i64),
            ReturnType::U32 => Value::Int(result as u32 as i64),
            ReturnType::I64 | ReturnType::Ptr => Value::Int(result as i64),
            ReturnType::U64 => Value::Int(i64::try_from(result as u64).map_err(|_| {
                format!("{label} returned a uint64 value outside Nova's Int range.")
            })?),
            ReturnType::WString => {
                if result == 0 {
                    Value::None
                } else {
                    // SAFETY: the function returns a NUL-terminated wide string pointer.
                    let text =
                        unsafe { ffi::read_wide_string_pointer(result as *const u16, 1 << 20) };
                    Value::String(text)
                }
            }
            ReturnType::CString => {
                if result == 0 {
                    Value::None
                } else {
                    // SAFETY: the function returns a NUL-terminated C string pointer.
                    let text = unsafe { ffi::read_c_string_pointer(result as *const u8, 1 << 20) };
                    Value::String(text)
                }
            }
            ReturnType::Float | ReturnType::Double => unreachable!("handled above"),
        })
    }

    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (code, regs_int, regs_f32, regs_f64, stack, return_type);
        Err("Windows.Native.call currently supports x86_64 Windows only.".into())
    }
}

pub fn call(module: &str, name: &str, args: &[Value]) -> Result<Value, String> {
    match (module, name) {
        ("Windows.Native", "call") => {
            util::arity("Windows.Native.call", args, 3)?;
            let address = util::address_arg("Windows.Native.call", &args[0])?;
            let signature = util::string_arg("Windows.Native.call", &args[1])?;
            let Value::List(values) = &args[2] else {
                return Err(
                    "Windows.Native.call expects a List of arguments as its third argument.".into(),
                );
            };
            call_native(address, signature, values, "Windows.Native.call")
        }
        ("Windows.Native", "last_error") => {
            util::arity("Windows.Native.last_error", args, 0)?;
            Ok(Value::Int(ffi::last_error() as i64))
        }
        ("Windows.Native", "set_last_error") => {
            util::arity("Windows.Native.set_last_error", args, 1)?;
            let code = util::u32_arg("Windows.Native.set_last_error", &args[0])?;
            // SAFETY: SetLastError accepts any DWORD.
            unsafe {
                ffi::SetLastError(code);
            }
            Ok(Value::None)
        }
        ("Windows.Native", "error_text") => {
            util::arity_range("Windows.Native.error_text", args, 0, 1)?;
            let code = if args.is_empty() {
                ffi::last_error()
            } else {
                util::u32_arg("Windows.Native.error_text", &args[0])?
            };
            Ok(Value::String(ffi::error_text(code)))
        }
        _ => Err(format!("Windows module has no function '{module}.{name}'.")),
    }
}
