//! `Windows.Memory`: raw virtual-memory access in the current process and in
//! attached/opened processes.
//!
//! Functions that operate on a process take an optional leading ProcessHandle:
//! `read_int32(address)` reads from Nova's own address space while
//! `read_int32(process, address)` reads from another process.

use super::ffi;
use super::util;
use crate::value::Value;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

const MAX_TRANSFER: usize = 64 * 1024 * 1024;
const MAX_ALLOCATION: usize = 1024 * 1024 * 1024;
const MAX_REGIONS: usize = 65_536;
const SCAN_CHUNK: usize = 1024 * 1024;

static LEGACY_NEXT: AtomicU64 = AtomicU64::new(1);
static LEGACY_ALLOCATIONS: OnceLock<Mutex<HashMap<u64, usize>>> = OnceLock::new();

fn legacy_allocations() -> &'static Mutex<HashMap<u64, usize>> {
    LEGACY_ALLOCATIONS.get_or_init(Default::default)
}

fn current_process_handle() -> *mut c_void {
    // SAFETY: GetCurrentProcess has no preconditions and returns a pseudo handle.
    unsafe { ffi::GetCurrentProcess() }
}

fn raw_process_handle(value: &Value, label: &str) -> Result<*mut c_void, String> {
    match value {
        Value::ProcessHandle(_) => crate::stdlib::process_memory_raw_handle(value)
            .map(|process| process.handle)
            .map_err(|error| format!("{label} could not use the process handle: {error}")),
        other => Err(format!(
            "{label} expects a ProcessHandle, received {}.",
            other.type_name()
        )),
    }
}

fn effective_process(process: Option<&Value>, label: &str) -> Result<*mut c_void, String> {
    match process {
        Some(value) => raw_process_handle(value, label),
        None => Ok(current_process_handle()),
    }
}

fn positive_size(label: &str, value: &Value, max: usize) -> Result<usize, String> {
    let size = util::usize_arg(label, value)?;
    if size == 0 || size > max {
        return Err(format!("{label} size must be between 1 and {max} bytes."));
    }
    Ok(size)
}

pub(super) fn read_raw(
    process: *mut c_void,
    address: usize,
    size: usize,
    label: &str,
) -> Result<Vec<u8>, String> {
    if size > MAX_TRANSFER {
        return Err(format!(
            "{label} is limited to {MAX_TRANSFER} bytes per operation."
        ));
    }
    if size == 0 {
        return Ok(Vec::new());
    }
    let mut bytes = vec![0u8; size];
    let mut transferred = 0usize;
    // SAFETY: the output buffer is valid for `size` bytes; Windows validates the
    // target process and address range and reports failures instead of trapping.
    let success = unsafe {
        ffi::ReadProcessMemory(
            process,
            address as *const c_void,
            bytes.as_mut_ptr().cast(),
            size,
            &mut transferred,
        )
    };
    if success == 0 || transferred != size {
        let code = ffi::last_error();
        return Err(format!(
            "{label} failed at 0x{address:X}: read {transferred} of {size} bytes (Windows error {code}: {}).",
            ffi::error_text(code)
        ));
    }
    Ok(bytes)
}

pub(super) fn write_raw(
    process: *mut c_void,
    address: usize,
    bytes: &[u8],
    label: &str,
) -> Result<(), String> {
    if bytes.len() > MAX_TRANSFER {
        return Err(format!(
            "{label} is limited to {MAX_TRANSFER} bytes per operation."
        ));
    }
    if bytes.is_empty() {
        return Ok(());
    }
    let mut transferred = 0usize;
    // SAFETY: `bytes` is readable for its length; Windows validates the target range.
    let success = unsafe {
        ffi::WriteProcessMemory(
            process,
            address as *mut c_void,
            bytes.as_ptr().cast(),
            bytes.len(),
            &mut transferred,
        )
    };
    if success == 0 || transferred != bytes.len() {
        let code = ffi::last_error();
        return Err(format!(
            "{label} failed at 0x{address:X}: wrote {transferred} of {} bytes (Windows error {code}: {}).",
            bytes.len(),
            ffi::error_text(code)
        ));
    }
    Ok(())
}

fn region_value(info: &ffi::MemoryBasicInformation) -> Value {
    let (readable, writable, executable) = ffi::protection_strings(info.protect);
    Value::Dictionary(vec![
        ("base".into(), Value::Int(info.base_address as usize as i64)),
        (
            "allocation_base".into(),
            Value::Int(info.allocation_base as usize as i64),
        ),
        (
            "end".into(),
            Value::Int((info.base_address as usize + info.region_size) as i64),
        ),
        ("size".into(), Value::Int(info.region_size as i64)),
        (
            "state".into(),
            Value::String(ffi::state_name(info.state).into()),
        ),
        ("protect".into(), Value::Int(info.protect as i64)),
        (
            "protection".into(),
            Value::String(ffi::protection_name(info.protect)),
        ),
        (
            "kind".into(),
            Value::String(ffi::region_type_name(info.kind).into()),
        ),
        ("readable".into(), Value::Bool(readable)),
        ("writable".into(), Value::Bool(writable)),
        ("executable".into(), Value::Bool(executable)),
    ])
}

fn query_region(
    process: *mut c_void,
    address: usize,
    label: &str,
) -> Result<ffi::MemoryBasicInformation, String> {
    let mut info = ffi::MemoryBasicInformation::default();
    // SAFETY: `info` is correctly sized and writable.
    let returned = unsafe {
        ffi::VirtualQueryEx(
            process,
            address as *const c_void,
            &mut info,
            std::mem::size_of::<ffi::MemoryBasicInformation>(),
        )
    };
    if returned == 0 {
        return Err(ffi::win_error(label));
    }
    Ok(info)
}

fn parse_mem_read_args<'a>(
    label: &str,
    args: &'a [Value],
) -> Result<(Option<&'a Value>, i64, usize), String> {
    if matches!(args.first(), Some(Value::ProcessHandle(_))) {
        util::arity(label, args, 3)?;
        let length = util::usize_arg(label, &args[2])?;
        let address = util::strict_int(label, &args[1])?;
        Ok((Some(&args[0]), address, length))
    } else {
        util::arity(label, args, 2)?;
        let length = util::usize_arg(label, &args[1])?;
        let address = util::strict_int(label, &args[0])?;
        Ok((None, address, length))
    }
}

fn parse_mem_write_args<'a>(
    label: &str,
    args: &'a [Value],
) -> Result<(Option<&'a Value>, i64, &'a Value), String> {
    if matches!(args.first(), Some(Value::ProcessHandle(_))) {
        util::arity(label, args, 3)?;
        let address = util::strict_int(label, &args[1])?;
        Ok((Some(&args[0]), address, &args[2]))
    } else {
        util::arity(label, args, 2)?;
        let address = util::strict_int(label, &args[0])?;
        Ok((None, address, &args[1]))
    }
}

fn nonnegative_address(label: &str, address: i64) -> Result<usize, String> {
    usize::try_from(address).map_err(|_| format!("{label} address must be nonnegative."))
}

fn read_string_raw(
    process: *mut c_void,
    address: usize,
    max_units: usize,
    wide: bool,
    label: &str,
) -> Result<String, String> {
    if wide {
        let mut units = Vec::new();
        for index in 0..max_units {
            let byte_address = address
                .checked_add(index * 2)
                .ok_or_else(|| format!("{label} address range overflowed."))?;
            let bytes = read_raw(process, byte_address, 2, label)?;
            let unit = u16::from_le_bytes([bytes[0], bytes[1]]);
            if unit == 0 {
                break;
            }
            units.push(unit);
        }
        Ok(String::from_utf16_lossy(&units))
    } else {
        let mut bytes = Vec::new();
        for index in 0..max_units {
            let byte_address = address
                .checked_add(index)
                .ok_or_else(|| format!("{label} address range overflowed."))?;
            let byte = read_raw(process, byte_address, 1, label)?[0];
            if byte == 0 {
                break;
            }
            bytes.push(byte);
        }
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }
}

// ---------------------------------------------------------------------------
// Legacy Nova-owned VirtualAlloc allocation handles
// ---------------------------------------------------------------------------

fn legacy_allocate(size: usize) -> Result<Value, String> {
    // SAFETY: requesting a fresh committed private allocation from Windows.
    let pointer = unsafe {
        ffi::VirtualAlloc(
            std::ptr::null_mut(),
            size,
            ffi::MEM_COMMIT | ffi::MEM_RESERVE,
            ffi::PAGE_READWRITE,
        )
    };
    if pointer.is_null() {
        return Err(ffi::win_error("Windows.Memory.allocate"));
    }
    let id = LEGACY_NEXT.fetch_add(1, Ordering::Relaxed);
    legacy_allocations()
        .lock()
        .map_err(|_| "Windows allocation registry is unavailable.")?
        .insert(id, pointer as usize);
    Ok(Value::Dictionary(vec![
        ("handle".into(), Value::Int(id as i64)),
        ("size".into(), Value::Int(size as i64)),
        ("address".into(), Value::Int(pointer as usize as i64)),
    ]))
}

fn legacy_free(dictionary: &Value) -> Result<Value, String> {
    let Value::Dictionary(fields) = dictionary else {
        return Err("Windows.Memory.free expects an allocation dictionary or address.".into());
    };
    let Some(Value::Int(id)) = util::dict_get(fields, "handle") else {
        return Err("Windows.Memory.free received an invalid allocation handle.".into());
    };
    if *id < 0 {
        return Err("Windows.Memory.free received an invalid allocation handle.".into());
    }
    let pointer = legacy_allocations()
        .lock()
        .map_err(|_| "Windows allocation registry is unavailable.")?
        .remove(&(*id as u64))
        .ok_or("Windows.Memory.free received an unknown or already-freed handle.")?;
    // SAFETY: pointer was returned by VirtualAlloc and is released exactly once.
    if unsafe { ffi::VirtualFree(pointer as *mut c_void, 0, ffi::MEM_RELEASE) } == 0 {
        return Err(ffi::win_error("Windows.Memory.free"));
    }
    Ok(Value::None)
}

// ---------------------------------------------------------------------------
// Allocation / protection / query / transfer
// ---------------------------------------------------------------------------

fn parse_alloc_args<'a>(
    label: &str,
    args: &'a [Value],
) -> Result<(Option<&'a Value>, usize, u32), String> {
    if matches!(args.first(), Some(Value::ProcessHandle(_))) {
        util::arity_range(label, args, 2, 3)?;
        let size = positive_size(label, &args[1], MAX_ALLOCATION)?;
        let protect = if args.len() == 3 {
            ffi::parse_protection(&args[2])?
        } else {
            ffi::PAGE_READWRITE
        };
        Ok((Some(&args[0]), size, protect))
    } else {
        util::arity_range(label, args, 1, 2)?;
        let size = positive_size(label, &args[0], MAX_ALLOCATION)?;
        let protect = if args.len() == 2 {
            ffi::parse_protection(&args[1])?
        } else {
            ffi::PAGE_READWRITE
        };
        Ok((None, size, protect))
    }
}

fn alloc_impl(label: &str, args: &[Value]) -> Result<Value, String> {
    let (process, size, protect) = parse_alloc_args(label, args)?;
    let raw = effective_process(process, label)?;
    // SAFETY: virtual allocation request with a validated size and protection.
    let pointer = unsafe {
        ffi::VirtualAllocEx(
            raw,
            std::ptr::null_mut(),
            size,
            ffi::MEM_COMMIT | ffi::MEM_RESERVE,
            protect,
        )
    };
    if pointer.is_null() {
        return Err(ffi::win_error(label));
    }
    Ok(Value::Int(i64::try_from(pointer as usize).map_err(
        |_| "Allocated address is outside Nova's Int range.",
    )?))
}

fn free_impl(label: &str, args: &[Value]) -> Result<Value, String> {
    if matches!(args.first(), Some(Value::Dictionary(_))) {
        util::arity(label, args, 1)?;
        return legacy_free(&args[0]);
    }
    let (process, address, size) = if matches!(args.first(), Some(Value::ProcessHandle(_))) {
        util::arity_range(label, args, 2, 3)?;
        let address = util::strict_int(label, &args[1])?;
        let size = if args.len() == 3 {
            util::usize_arg(label, &args[2])?
        } else {
            0
        };
        (Some(&args[0]), address, size)
    } else {
        util::arity_range(label, args, 1, 2)?;
        let address = util::strict_int(label, &args[0])?;
        let size = if args.len() == 2 {
            util::usize_arg(label, &args[1])?
        } else {
            0
        };
        (None, address, size)
    };
    let raw = effective_process(process, label)?;
    let address = nonnegative_address(label, address)?;
    let (free_type, size) = if size == 0 {
        (ffi::MEM_RELEASE, 0)
    } else {
        (ffi::MEM_DECOMMIT, size)
    };
    // SAFETY: VirtualFree(Ex) validates the address against the target's allocations.
    let success = unsafe { ffi::VirtualFreeEx(raw, address as *mut c_void, size, free_type) };
    if success == 0 {
        return Err(ffi::win_error(label));
    }
    Ok(Value::None)
}

fn protect_impl(label: &str, args: &[Value]) -> Result<Value, String> {
    let (process, address, size, protection) =
        if matches!(args.first(), Some(Value::ProcessHandle(_))) {
            util::arity(label, args, 4)?;
            (
                Some(&args[0]),
                util::strict_int(label, &args[1])?,
                util::usize_arg(label, &args[2])?,
                ffi::parse_protection(&args[3])?,
            )
        } else {
            util::arity(label, args, 3)?;
            (
                None,
                util::strict_int(label, &args[0])?,
                util::usize_arg(label, &args[1])?,
                ffi::parse_protection(&args[2])?,
            )
        };
    let raw = effective_process(process, label)?;
    let address = nonnegative_address(label, address)?;
    let mut old = 0u32;
    // SAFETY: old is a valid out-pointer for the previous protection.
    let success =
        unsafe { ffi::VirtualProtectEx(raw, address as *mut c_void, size, protection, &mut old) };
    if success == 0 {
        return Err(ffi::win_error(label));
    }
    Ok(Value::Int(old as i64))
}

fn query_impl(label: &str, args: &[Value]) -> Result<Value, String> {
    let (process, address) = if matches!(args.first(), Some(Value::ProcessHandle(_))) {
        util::arity(label, args, 2)?;
        (Some(&args[0]), util::strict_int(label, &args[1])?)
    } else {
        util::arity(label, args, 1)?;
        (None, util::strict_int(label, &args[0])?)
    };
    let raw = effective_process(process, label)?;
    let address = nonnegative_address(label, address)?;
    let info = query_region(raw, address, label)?;
    Ok(region_value(&info))
}

fn read_impl(label: &str, args: &[Value]) -> Result<Value, String> {
    let (process, address, length) = parse_mem_read_args(label, args)?;
    let raw = effective_process(process, label)?;
    let address = nonnegative_address(label, address)?;
    let bytes = read_raw(raw, address, length, label)?;
    Ok(util::bytes_to_list(&bytes))
}

fn write_impl(label: &str, args: &[Value]) -> Result<Value, String> {
    let (process, address, data) = parse_mem_write_args(label, args)?;
    let raw = effective_process(process, label)?;
    let address = nonnegative_address(label, address)?;
    let bytes = util::byte_list(label, data)?;
    write_raw(raw, address, &bytes, label)?;
    Ok(Value::None)
}

fn flush_impl(label: &str, args: &[Value]) -> Result<Value, String> {
    let (process, address, size) = if matches!(args.first(), Some(Value::ProcessHandle(_))) {
        util::arity(label, args, 3)?;
        (
            Some(&args[0]),
            util::strict_int(label, &args[1])?,
            util::usize_arg(label, &args[2])?,
        )
    } else {
        util::arity(label, args, 2)?;
        (
            None,
            util::strict_int(label, &args[0])?,
            util::usize_arg(label, &args[1])?,
        )
    };
    let raw = effective_process(process, label)?;
    let address = nonnegative_address(label, address)?;
    // SAFETY: FlushInstructionCache only reads the given range.
    if unsafe { ffi::FlushInstructionCache(raw, address as *const c_void, size) } == 0 {
        return Err(ffi::win_error(label));
    }
    Ok(Value::None)
}

// ---------------------------------------------------------------------------
// Typed reads/writes
// ---------------------------------------------------------------------------

fn type_width(kind: &str) -> Result<usize, String> {
    match kind {
        "int8" | "uint8" => Ok(1),
        "int16" | "uint16" => Ok(2),
        "int32" | "uint32" | "float32" => Ok(4),
        "int64" | "uint64" | "float64" => Ok(8),
        _ => Err("Unsupported memory type.".into()),
    }
}

fn normalize_numeric_alias(kind: &str) -> &str {
    match kind {
        "u8" => "uint8",
        "u32" => "uint32",
        "u64" => "uint64",
        "f32" => "float32",
        "f64" => "float64",
        other => other,
    }
}

fn decode_typed(kind: &str, bytes: &[u8]) -> Result<Value, String> {
    let mut raw = [0u8; 8];
    raw[..bytes.len()].copy_from_slice(bytes);
    Ok(match kind {
        "int8" => Value::Int(bytes[0] as i8 as i64),
        "uint8" => Value::Int(bytes[0] as i64),
        "int16" => Value::Int(i16::from_le_bytes([raw[0], raw[1]]) as i64),
        "uint16" => Value::Int(u16::from_le_bytes([raw[0], raw[1]]) as i64),
        "int32" => Value::Int(i32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]) as i64),
        "uint32" => Value::Int(u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]) as i64),
        "int64" => Value::Int(i64::from_le_bytes(raw)),
        "uint64" => {
            let value = u64::from_le_bytes(raw);
            Value::Int(
                i64::try_from(value)
                    .map_err(|_| "uint64 value exceeds Nova's signed Int range.".to_string())?,
            )
        }
        "float32" => Value::Float(f32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]) as f64),
        "float64" => Value::Float(f64::from_le_bytes(raw)),
        _ => return Err("Unsupported memory type.".into()),
    })
}

fn encode_typed(label: &str, kind: &str, value: &Value) -> Result<Vec<u8>, String> {
    Ok(match kind {
        "float32" => match value {
            Value::Float(f) => {
                if !f.is_finite() {
                    return Err(format!("{label} requires a finite Float."));
                }
                (*f as f32).to_le_bytes().to_vec()
            }
            other => {
                return Err(format!(
                    "{label} expects a Float, received {}.",
                    other.type_name()
                ));
            }
        },
        "float64" => match value {
            Value::Float(f) => {
                if !f.is_finite() {
                    return Err(format!("{label} requires a finite Float."));
                }
                f.to_le_bytes().to_vec()
            }
            other => {
                return Err(format!(
                    "{label} expects a Float, received {}.",
                    other.type_name()
                ));
            }
        },
        _ => {
            let number = util::strict_int(label, value)?;
            let width = type_width(kind)?;
            let bits = width * 8;
            let signed = kind.starts_with("int");
            let (low, high): (i128, i128) = if signed {
                (-(1i128 << (bits - 1)), (1i128 << (bits - 1)) - 1)
            } else {
                (0, (1i128 << bits) - 1)
            };
            if (number as i128) < low || (number as i128) > high {
                return Err(format!("{label} value is outside the range of {kind}."));
            }
            number.to_le_bytes()[..width].to_vec()
        }
    })
}

fn typed_read(label: &str, kind: &str, args: &[Value]) -> Result<Value, String> {
    let (process, address) = if matches!(args.first(), Some(Value::ProcessHandle(_))) {
        util::arity(label, args, 2)?;
        (Some(&args[0]), util::strict_int(label, &args[1])?)
    } else {
        util::arity(label, args, 1)?;
        (None, util::strict_int(label, &args[0])?)
    };
    let width = type_width(kind)?;
    let raw = effective_process(process, label)?;
    let address = nonnegative_address(label, address)?;
    let bytes = read_raw(raw, address, width, label)?;
    decode_typed(kind, &bytes)
}

fn typed_write(label: &str, kind: &str, args: &[Value]) -> Result<Value, String> {
    let (process, address, value) = if matches!(args.first(), Some(Value::ProcessHandle(_))) {
        util::arity(label, args, 3)?;
        (Some(&args[0]), util::strict_int(label, &args[1])?, &args[2])
    } else {
        util::arity(label, args, 2)?;
        (None, util::strict_int(label, &args[0])?, &args[1])
    };
    let bytes = encode_typed(label, kind, value)?;
    let raw = effective_process(process, label)?;
    let address = nonnegative_address(label, address)?;
    write_raw(raw, address, &bytes, label)?;
    Ok(Value::None)
}

// ---------------------------------------------------------------------------
// String helpers
// ---------------------------------------------------------------------------

fn parse_string_read_args<'a>(
    label: &str,
    args: &'a [Value],
    default_max: usize,
) -> Result<(Option<&'a Value>, i64, usize), String> {
    if matches!(args.first(), Some(Value::ProcessHandle(_))) {
        util::arity_range(label, args, 2, 3)?;
        let address = util::strict_int(label, &args[1])?;
        let max = if args.len() == 3 {
            let max = util::usize_arg(label, &args[2])?;
            if max == 0 || max > 1_048_576 {
                return Err(format!(
                    "{label} maximum length must be between 1 and 1048576."
                ));
            }
            max
        } else {
            default_max
        };
        Ok((Some(&args[0]), address, max))
    } else {
        util::arity_range(label, args, 1, 2)?;
        let address = util::strict_int(label, &args[0])?;
        let max = if args.len() == 2 {
            let max = util::usize_arg(label, &args[1])?;
            if max == 0 || max > 1_048_576 {
                return Err(format!(
                    "{label} maximum length must be between 1 and 1048576."
                ));
            }
            max
        } else {
            default_max
        };
        Ok((None, address, max))
    }
}

fn parse_string_write_args<'a>(
    label: &str,
    args: &'a [Value],
) -> Result<(Option<&'a Value>, i64, &'a str), String> {
    if matches!(args.first(), Some(Value::ProcessHandle(_))) {
        util::arity(label, args, 3)?;
        Ok((
            Some(&args[0]),
            util::strict_int(label, &args[1])?,
            util::string_arg(label, &args[2])?,
        ))
    } else {
        util::arity(label, args, 2)?;
        Ok((
            None,
            util::strict_int(label, &args[0])?,
            util::string_arg(label, &args[1])?,
        ))
    }
}

fn read_string_impl(label: &str, args: &[Value], wide: bool) -> Result<Value, String> {
    let (process, address, max) = parse_string_read_args(label, args, 4096)?;
    let raw = effective_process(process, label)?;
    let address = nonnegative_address(label, address)?;
    Ok(Value::String(read_string_raw(
        raw, address, max, wide, label,
    )?))
}

fn write_string_impl(label: &str, args: &[Value], wide: bool) -> Result<Value, String> {
    let (process, address, text) = parse_string_write_args(label, args)?;
    let raw = effective_process(process, label)?;
    let address = nonnegative_address(label, address)?;
    let bytes = if wide {
        let mut buffer = ffi::wide(text);
        if buffer.is_empty() {
            buffer.push(0);
        }
        let mut bytes = Vec::with_capacity(buffer.len() * 2);
        for unit in buffer {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        bytes
    } else {
        if text.as_bytes().contains(&0) {
            return Err(format!("{label} text cannot contain a NUL character."));
        }
        let mut bytes = text.as_bytes().to_vec();
        bytes.push(0);
        bytes
    };
    write_raw(raw, address, &bytes, label)?;
    Ok(Value::Int(bytes.len() as i64))
}

// ---------------------------------------------------------------------------
// Region enumeration and pattern scanning
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Default)]
struct RegionFilter {
    readable: Option<bool>,
    writable: Option<bool>,
    executable: Option<bool>,
    anonymous: Option<bool>,
    file_backed: Option<bool>,
    image: Option<bool>,
}

impl RegionFilter {
    fn parse(value: Option<&Value>, label: &str) -> Result<Self, String> {
        let Some(value) = value else {
            return Ok(Self::default());
        };
        let entries = util::options_entries(label, value)?;
        util::dict_has_unknown(
            entries,
            &[
                "readable",
                "writable",
                "executable",
                "anonymous",
                "file_backed",
                "image",
            ],
        )?;
        let mut filter = Self::default();
        for (key, item) in entries {
            let Value::String(key) = key else {
                return Err(format!("{label} filter names must be Strings."));
            };
            let flag = util::bool_arg(label, item)?;
            match key.as_str() {
                "readable" => filter.readable = Some(flag),
                "writable" => filter.writable = Some(flag),
                "executable" => filter.executable = Some(flag),
                "anonymous" => filter.anonymous = Some(flag),
                "file_backed" => filter.file_backed = Some(flag),
                "image" => filter.image = Some(flag),
                _ => unreachable!(),
            }
        }
        Ok(filter)
    }

    fn matches(&self, readable: bool, writable: bool, executable: bool, kind: u32) -> bool {
        let anonymous = kind == ffi::MEM_PRIVATE;
        let image = kind == ffi::MEM_IMAGE;
        self.readable.is_none_or(|wanted| wanted == readable)
            && self.writable.is_none_or(|wanted| wanted == writable)
            && self.executable.is_none_or(|wanted| wanted == executable)
            && self.anonymous.is_none_or(|wanted| wanted == anonymous)
            && self.file_backed.is_none_or(|wanted| wanted == !anonymous)
            && self.image.is_none_or(|wanted| wanted == image)
    }
}

fn collect_regions(
    process: *mut c_void,
    filter: RegionFilter,
    label: &str,
) -> Result<Vec<(usize, usize, u32)>, String> {
    let mut regions = Vec::new();
    let mut address = 0usize;
    for _ in 0..MAX_REGIONS {
        let Ok(info) = query_region(process, address, label) else {
            break;
        };
        if info.region_size == 0 {
            break;
        }
        let base = info.base_address as usize;
        let size = info.region_size;
        let Some(end) = base.checked_add(size) else {
            break;
        };
        if info.state == ffi::MEM_COMMIT {
            let (readable, writable, executable) = ffi::protection_strings(info.protect);
            if filter.matches(readable, writable, executable, info.kind) {
                regions.push((base, size, info.protect));
            }
        }
        if end <= address {
            break;
        }
        address = end;
    }
    Ok(regions)
}

fn regions_impl(label: &str, args: &[Value]) -> Result<Value, String> {
    util::arity_range(label, args, 0, 2)?;
    let (process, filter_value): (Option<&Value>, Option<&Value>) =
        if matches!(args.first(), Some(Value::ProcessHandle(_))) {
            (Some(&args[0]), args.get(1))
        } else {
            match args.first() {
                Some(value @ Value::Dictionary(_)) => (None, Some(value)),
                Some(_) => {
                    return Err(format!(
                        "{label} expects an optional ProcessHandle and filter Dictionary."
                    ));
                }
                None => (None, None),
            }
        };
    let filter = RegionFilter::parse(filter_value, label)?;
    let raw = effective_process(process, label)?;
    let mut output = Vec::new();
    let mut address = 0usize;
    for _ in 0..MAX_REGIONS {
        let Ok(info) = query_region(raw, address, label) else {
            break;
        };
        if info.region_size == 0 {
            break;
        }
        let base = info.base_address as usize;
        let size = info.region_size;
        let Some(end) = base.checked_add(size) else {
            break;
        };
        if info.state == ffi::MEM_COMMIT {
            let (readable, writable, executable) = ffi::protection_strings(info.protect);
            if filter.matches(readable, writable, executable, info.kind) {
                output.push(region_value(&info));
            }
        }
        if end <= address {
            break;
        }
        address = end;
    }
    Ok(Value::List(output))
}

fn parse_pattern(label: &str, value: &Value) -> Result<Vec<Option<u8>>, String> {
    let tokens: Vec<String> = match value {
        Value::String(text) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                return Err(format!("{label} pattern cannot be empty."));
            }
            let raw: Vec<&str> = trimmed.split_whitespace().collect();
            if raw.len() == 1 && raw[0].len() > 2 {
                let compact = raw[0];
                if compact.len() % 2 != 0 {
                    return Err(format!(
                        "{label} pattern '{compact}' must contain an even number of hex characters."
                    ));
                }
                compact
                    .as_bytes()
                    .chunks(2)
                    .map(|pair| String::from_utf8_lossy(pair).into_owned())
                    .collect()
            } else {
                raw.into_iter().map(str::to_string).collect()
            }
        }
        Value::List(items) => {
            if items.is_empty() {
                return Err(format!("{label} pattern cannot be empty."));
            }
            let mut pattern = Vec::with_capacity(items.len());
            for item in items {
                match item {
                    Value::Int(byte) if (0..=255).contains(byte) => pattern.push(Some(*byte as u8)),
                    Value::String(text) if text == "?" || text == "??" => pattern.push(None),
                    _ => {
                        return Err(format!(
                            "{label} List patterns must contain byte Ints (0-255) or wildcard strings '?'/'??'."
                        ));
                    }
                }
            }
            return Ok(pattern);
        }
        other => {
            return Err(format!(
                "{label} pattern must be a String or List, received {}.",
                other.type_name()
            ));
        }
    };
    if tokens.is_empty() {
        return Err(format!("{label} pattern cannot be empty."));
    }
    let mut pattern = Vec::with_capacity(tokens.len());
    for token in tokens {
        match token.as_str() {
            "?" | "??" | "**" | "*" => pattern.push(None),
            _ if token.len() == 2 => {
                if token.as_bytes()[0] == b'?' || token.as_bytes()[1] == b'?' {
                    // Mixed wildcard nibbles are not supported; require both bytes.
                    return Err(format!(
                        "{label} invalid pattern token '{token}': use two hex digits or ?? for wildcards."
                    ));
                }
                let byte = u8::from_str_radix(&token, 16)
                    .map_err(|_| format!("{label} invalid pattern token '{token}'."))?;
                pattern.push(Some(byte));
            }
            _ => {
                return Err(format!(
                    "{label} invalid pattern token '{token}': use two hex digits or ?? for wildcards."
                ));
            }
        }
    }
    if pattern.iter().all(Option::is_none) {
        return Err(format!(
            "{label} pattern must contain at least one fixed byte."
        ));
    }
    if pattern.len() > 4096 {
        return Err(format!("{label} pattern is limited to 4096 bytes."));
    }
    Ok(pattern)
}

fn find_pattern_in(
    data: &[u8],
    pattern: &[Option<u8>],
    limit: usize,
    base_address: usize,
    output: &mut Vec<usize>,
) {
    if output.len() >= limit || data.len() < pattern.len() {
        return;
    }
    let last_start = data.len() - pattern.len();
    'positions: for offset in 0..=last_start {
        for (index, expected) in pattern.iter().enumerate() {
            if let Some(byte) = expected {
                if data[offset + index] != *byte {
                    continue 'positions;
                }
            }
        }
        output.push(base_address + offset);
        if output.len() >= limit {
            return;
        }
    }
}

fn scan_region(
    process: *mut c_void,
    base: usize,
    size: usize,
    pattern: &[Option<u8>],
    output: &mut Vec<usize>,
    limit: usize,
    label: &str,
) {
    let overlap = pattern.len().saturating_sub(1);
    let mut offset = 0usize;
    while offset + pattern.len() <= size && output.len() < limit {
        let remaining = size - offset;
        let request = (SCAN_CHUNK + overlap).min(remaining);
        match read_raw(process, base + offset, request, label) {
            Ok(data) => {
                let scan_end = if offset + request >= size || request <= SCAN_CHUNK {
                    data.len()
                } else {
                    SCAN_CHUNK.min(data.len())
                };
                let scan_slice = &data[..scan_end];
                find_pattern_in(scan_slice, pattern, limit, base + offset, output);
                if offset + request >= size {
                    break;
                }
            }
            Err(_) => {
                // Unreadable pages inside a region are skipped in chunk-sized steps.
            }
        }
        offset += SCAN_CHUNK;
    }
}

fn scan_impl(label: &str, args: &[Value], first_only: bool) -> Result<Value, String> {
    util::arity_range(label, args, 2, 3)?;
    let process_value = &args[0];
    let raw = raw_process_handle(process_value, label)?;
    let pattern = parse_pattern(label, &args[1])?;
    let mut start: Option<usize> = None;
    let mut size: Option<usize> = None;
    let mut limit = 64usize;
    let mut module_name: Option<&str> = None;
    let mut filter_map = Vec::new();
    if let Some(options) = args.get(2) {
        let entries = util::options_entries(label, options)?;
        util::dict_has_unknown(
            entries,
            &[
                "start",
                "size",
                "limit",
                "module",
                "readable",
                "writable",
                "executable",
                "anonymous",
                "file_backed",
                "image",
            ],
        )?;
        if let Some(value) = util::dict_get(entries, "start") {
            start = Some(util::usize_arg(label, value)?);
        }
        if let Some(value) = util::dict_get(entries, "size") {
            let value = util::usize_arg(label, value)?;
            if value == 0 {
                return Err(format!("{label} size option must be greater than zero."));
            }
            size = Some(value);
        }
        if let Some(value) = util::dict_get(entries, "limit") {
            let value = util::strict_int(label, value)?;
            if !(1..=1_000_000).contains(&value) {
                return Err(format!(
                    "{label} limit option must be between 1 and 1000000."
                ));
            }
            limit = value as usize;
        }
        if let Some(value) = util::dict_get(entries, "module") {
            module_name = Some(util::string_arg(label, value)?);
        }
        for key in [
            "readable",
            "writable",
            "executable",
            "anonymous",
            "file_backed",
            "image",
        ] {
            if let Some(value) = util::dict_get(entries, key) {
                filter_map.push((Value::from(key), value.clone()));
            }
        }
    }
    let filter_value = (!filter_map.is_empty()).then_some(Value::Dictionary(filter_map));
    let mut filter = RegionFilter::parse(filter_value.as_ref(), label)?;
    // Scanning needs readable memory regardless of any other filters requested.
    if filter.readable.is_none() {
        filter.readable = Some(true);
    }
    scan_with_filter(
        raw,
        process_value,
        &pattern,
        start,
        size,
        limit,
        filter,
        module_name,
        first_only,
        label,
    )
}

#[allow(clippy::too_many_arguments)]
fn scan_with_filter(
    raw: *mut c_void,
    process_value: &Value,
    pattern: &[Option<u8>],
    start: Option<usize>,
    size: Option<usize>,
    limit: usize,
    filter: RegionFilter,
    module_name: Option<&str>,
    first_only: bool,
    label: &str,
) -> Result<Value, String> {
    let limit = if first_only { 1 } else { limit };
    let ranges: Vec<(usize, usize)> = if let Some(module) = module_name {
        let (base, module_size) =
            super::process::module_range(process_value, module)?.ok_or_else(|| {
                format!(
                    "{label} could not find module '{}' in the target process.",
                    module
                )
            })?;
        let start_offset = start.unwrap_or(0).min(module_size);
        let range_size = size
            .unwrap_or(module_size - start_offset)
            .min(module_size - start_offset);
        vec![(base + start_offset, range_size)]
    } else if start.is_some() || size.is_some() {
        let start = start.unwrap_or(0);
        let region_info = query_region(raw, start, label)?;
        let available =
            (region_info.base_address as usize + region_info.region_size).saturating_sub(start);
        let range_size = size.unwrap_or(available);
        if range_size == 0 {
            return Err(format!("{label} scan range is empty."));
        }
        vec![(start, range_size)]
    } else {
        let mut regions = collect_regions(raw, filter, label)?;
        regions.sort_by_key(|(base, _, _)| *base);
        regions
            .into_iter()
            .map(|(base, size, _)| (base, size))
            .collect()
    };

    let mut output = Vec::new();
    for (base, range_size) in ranges {
        scan_region(raw, base, range_size, pattern, &mut output, limit, label);
        if output.len() >= limit {
            break;
        }
    }
    if first_only {
        Ok(output
            .first()
            .map(|address| Value::Int(*address as i64))
            .unwrap_or(Value::None))
    } else {
        Ok(Value::List(
            output
                .iter()
                .map(|address| Value::Int(*address as i64))
                .collect(),
        ))
    }
}

// ---------------------------------------------------------------------------
// Dispatch
// ---------------------------------------------------------------------------

const TYPED_READS: &[&str] = &[
    "read_int8",
    "read_uint8",
    "read_int16",
    "read_uint16",
    "read_int32",
    "read_uint32",
    "read_int64",
    "read_uint64",
    "read_float32",
    "read_float64",
    "read_u8",
    "read_u32",
    "read_u64",
    "read_f32",
    "read_f64",
];

const TYPED_WRITES: &[&str] = &[
    "write_int8",
    "write_uint8",
    "write_int16",
    "write_uint16",
    "write_int32",
    "write_uint32",
    "write_int64",
    "write_uint64",
    "write_float32",
    "write_float64",
    "write_u8",
    "write_u32",
    "write_u64",
    "write_f32",
    "write_f64",
];

pub fn call(module: &str, name: &str, args: &[Value]) -> Result<Value, String> {
    if module != "Windows.Memory" {
        return Err(format!("Windows module has no function '{module}.{name}'."));
    }
    let label = format!("Windows.Memory.{name}");
    match name {
        "allocate" => {
            util::arity(&label, args, 1)?;
            let size = positive_size(&label, &args[0], 256 * 1024 * 1024)?;
            legacy_allocate(size)
        }
        "alloc" => alloc_impl(&label, args),
        "free" => free_impl(&label, args),
        "info" => {
            util::arity(&label, args, 0)?;
            // SAFETY: GetNativeSystemInfo fills a valid SystemInfo structure.
            let mut info = std::mem::MaybeUninit::<ffi::SystemInfo>::uninit();
            unsafe {
                ffi::GetNativeSystemInfo(info.as_mut_ptr());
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
        "protect" => protect_impl(&label, args),
        "query" => query_impl(&label, args),
        "read" => read_impl(&label, args),
        "write" => write_impl(&label, args),
        "flush" => flush_impl(&label, args),
        "read_string" => read_string_impl(&label, args, true),
        "read_cstring" | "read_ascii" => read_string_impl(&label, args, false),
        "write_string" => write_string_impl(&label, args, true),
        "write_cstring" | "write_ascii" => write_string_impl(&label, args, false),
        "regions" => regions_impl(&label, args),
        "scan" => scan_impl(&label, args, false),
        "scan_one" => scan_impl(&label, args, true),
        _ if TYPED_READS.contains(&name) => {
            let kind = normalize_numeric_alias(name.strip_prefix("read_").unwrap());
            typed_read(&label, kind, args)
        }
        _ if TYPED_WRITES.contains(&name) => {
            let kind = normalize_numeric_alias(name.strip_prefix("write_").unwrap());
            typed_write(&label, kind, args)
        }
        _ => Err(format!("Windows module has no function '{module}.{name}'.")),
    }
}
