//! `Windows.Thread`: thread handles, priorities, CONTEXT inspection, and
//! thread creation (locally and in another process).

use super::ffi;
use super::handles::{self, Resource};
use super::process;
use super::util;
use crate::value::Value;
use std::ffi::c_void;

const CONTEXT_AMD64: u32 = 0x0010_0000;
const CONTEXT_CONTROL: u32 = 0x0000_0001;
const CONTEXT_INTEGER: u32 = 0x0000_0002;
const CONTEXT_SEGMENTS: u32 = 0x0000_0004;
const CONTEXT_FLOATING_POINT: u32 = 0x0000_0008;
const CONTEXT_DEBUG_REGISTERS: u32 = 0x0000_0010;
const CONTEXT_ALL: u32 = CONTEXT_AMD64
    | CONTEXT_CONTROL
    | CONTEXT_INTEGER
    | CONTEXT_SEGMENTS
    | CONTEXT_FLOATING_POINT
    | CONTEXT_DEBUG_REGISTERS;

const CONTEXT_SIZE: usize = 1232;
const CONTEXT_FLAGS_OFFSET: usize = 48;
const CONTEXT_MXCSR_OFFSET: usize = 52;
const CONTEXT_SEG_CS_OFFSET: usize = 56;
const CONTEXT_SEG_DS_OFFSET: usize = 58;
const CONTEXT_SEG_ES_OFFSET: usize = 60;
const CONTEXT_SEG_FS_OFFSET: usize = 62;
const CONTEXT_SEG_GS_OFFSET: usize = 64;
const CONTEXT_SEG_SS_OFFSET: usize = 66;
const CONTEXT_EFLAGS_OFFSET: usize = 68;
const CONTEXT_DR0_OFFSET: usize = 72;
const CONTEXT_DR1_OFFSET: usize = 80;
const CONTEXT_DR2_OFFSET: usize = 88;
const CONTEXT_DR3_OFFSET: usize = 96;
const CONTEXT_DR6_OFFSET: usize = 104;
const CONTEXT_DR7_OFFSET: usize = 112;
const CONTEXT_RAX_OFFSET: usize = 120;
const CONTEXT_RCX_OFFSET: usize = 128;
const CONTEXT_RDX_OFFSET: usize = 136;
const CONTEXT_RBX_OFFSET: usize = 144;
const CONTEXT_RSP_OFFSET: usize = 152;
const CONTEXT_RBP_OFFSET: usize = 160;
const CONTEXT_RSI_OFFSET: usize = 168;
const CONTEXT_RDI_OFFSET: usize = 176;
const CONTEXT_R8_OFFSET: usize = 184;
const CONTEXT_R9_OFFSET: usize = 192;
const CONTEXT_R10_OFFSET: usize = 200;
const CONTEXT_R11_OFFSET: usize = 208;
const CONTEXT_R12_OFFSET: usize = 216;
const CONTEXT_R13_OFFSET: usize = 224;
const CONTEXT_R14_OFFSET: usize = 232;
const CONTEXT_R15_OFFSET: usize = 240;
const CONTEXT_RIP_OFFSET: usize = 248;
const CONTEXT_XMM_OFFSET: usize = 256;

const THREAD_PRIORITY_ERROR_RETURN: i32 = 0x7FFF_FFFF;

const PRIORITIES: &[(&str, i32)] = &[
    ("idle", -15),
    ("lowest", -2),
    ("below_normal", -1),
    ("normal", 0),
    ("above_normal", 1),
    ("highest", 2),
    ("time_critical", 15),
];

#[repr(C, align(16))]
struct ContextBuffer([u8; CONTEXT_SIZE]);

impl ContextBuffer {
    fn zeroed() -> Self {
        Self([0u8; CONTEXT_SIZE])
    }
}

fn read_u16(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn read_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

fn read_u64(bytes: &[u8], offset: usize) -> u64 {
    let mut raw = [0u8; 8];
    raw.copy_from_slice(&bytes[offset..offset + 8]);
    u64::from_le_bytes(raw)
}

fn write_u16(bytes: &mut [u8], offset: usize, value: u16) {
    bytes[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
}

fn write_u32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn write_u64(bytes: &mut [u8], offset: usize, value: u64) {
    bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}

fn register_i64(value: u64) -> Value {
    Value::Int(value as i64)
}

fn priority_value_name(value: i32) -> String {
    PRIORITIES
        .iter()
        .find(|(_, number)| *number == value)
        .map(|(name, _)| (*name).to_string())
        .unwrap_or_else(|| format!("unknown({value})"))
}

fn parse_priority(label: &str, value: &Value) -> Result<i32, String> {
    match value {
        Value::Int(number) => i32::try_from(*number)
            .map_err(|_| format!("{label} priority value is outside the 32-bit range.")),
        Value::String(text) => {
            let normalized = text.trim().to_ascii_lowercase().replace(['-', ' '], "_");
            match normalized.as_str() {
                "idle" => Ok(-15),
                "lowest" => Ok(-2),
                "below_normal" | "belownormal" => Ok(-1),
                "normal" => Ok(0),
                "above_normal" | "abovenormal" => Ok(1),
                "highest" => Ok(2),
                "time_critical" | "timecritical" | "critical" => Ok(15),
                other => Err(format!(
                    "{label} does not recognize priority '{other}'. Use idle, lowest, below_normal, normal, above_normal, highest, time_critical, or a numeric priority."
                )),
            }
        }
        other => Err(format!(
            "{label} expects a priority name String or Int, received {}.",
            other.type_name()
        )),
    }
}

fn parse_timeout(label: &str, value: &Value) -> Result<u32, String> {
    let timeout = util::strict_int(label, value)?;
    match timeout {
        -1 => Ok(ffi::INFINITE),
        0..=0xFFFF_FFFE => Ok(timeout as u32),
        _ => Err(format!(
            "{label} timeout must be -1 (infinite) or a nonnegative millisecond count."
        )),
    }
}

fn parse_thread_creation_options(
    label: &str,
    options: Option<&Value>,
) -> Result<(usize, bool), String> {
    let mut stack_size = 0usize;
    let mut suspended = false;
    if let Some(options) = options {
        let entries = util::options_entries(label, options)?;
        util::dict_has_unknown(entries, &["stack_size", "suspended"])?;
        if let Some(value) = util::dict_get(entries, "stack_size") {
            stack_size = util::usize_arg(label, value)?;
        }
        if let Some(value) = util::dict_get(entries, "suspended") {
            suspended = util::bool_arg(label, value)?;
        }
    }
    Ok((stack_size, suspended))
}

fn open_impl(label: &str, args: &[Value]) -> Result<Value, String> {
    util::arity_range(label, args, 1, 2)?;
    let tid = util::strict_int(label, &args[0])?;
    let tid = u32::try_from(tid)
        .ok()
        .filter(|tid| *tid != 0)
        .ok_or_else(|| format!("{label} expects a positive thread ID."))?;
    let mut access = ffi::THREAD_ALL_ACCESS;
    if let Some(options) = args.get(1) {
        let entries = util::options_entries(label, options)?;
        util::dict_has_unknown(entries, &["access"])?;
        if let Some(value) = util::dict_get(entries, "access") {
            access = ffi::parse_thread_access(value)?;
        }
    }
    // SAFETY: OpenThread validates rights and thread existence.
    let handle = unsafe { ffi::OpenThread(access, 0, tid) };
    if handle.is_null() {
        let code = ffi::last_error();
        return Err(format!(
            "{label} could not open thread {tid} (access 0x{access:X}): Windows error {code}: {}. The thread may have exited or access may be denied.",
            ffi::error_text(code)
        ));
    }
    match handles::insert(Resource::Thread(handle)) {
        Ok(id) => Ok(Value::Int(id)),
        Err(error) => {
            // SAFETY: the registry did not take ownership of this handle.
            unsafe {
                ffi::CloseHandle(handle);
            }
            Err(error)
        }
    }
}

fn with_thread_handle<R>(
    label: &str,
    value: &Value,
    callback: impl FnOnce(*mut c_void) -> Result<R, String>,
) -> Result<R, String> {
    let id = util::strict_int(label, value)?;
    handles::with_thread(id, label, callback)
}

fn suspend_impl(label: &str, value: &Value, suspend: bool) -> Result<Value, String> {
    with_thread_handle(label, value, |handle| {
        // SAFETY: handle is a valid thread handle owned by the registry.
        let result = unsafe {
            if suspend {
                ffi::SuspendThread(handle)
            } else {
                ffi::ResumeThread(handle)
            }
        };
        if result == u32::MAX {
            return Err(ffi::win_error(label));
        }
        Ok(Value::Int(result as i64))
    })
}

fn wait_impl(label: &str, args: &[Value]) -> Result<Value, String> {
    util::arity_range(label, args, 1, 2)?;
    let timeout = match args.get(1) {
        Some(value) => parse_timeout(label, value)?,
        None => ffi::INFINITE,
    };
    with_thread_handle(label, &args[0], |handle| {
        // SAFETY: handle is a valid thread handle with SYNCHRONIZE access.
        let result = unsafe { ffi::WaitForSingleObject(handle, timeout) };
        match result {
            ffi::WAIT_OBJECT_0 => Ok(Value::Bool(true)),
            ffi::WAIT_TIMEOUT => Ok(Value::Bool(false)),
            _ => Err(ffi::win_error(label)),
        }
    })
}

fn exit_code_impl(label: &str, value: &Value) -> Result<Value, String> {
    with_thread_handle(label, value, |handle| {
        let mut code = 0u32;
        // SAFETY: handle is valid and code is a writable out-pointer.
        if unsafe { ffi::GetExitCodeThread(handle, &mut code) } == 0 {
            return Err(ffi::win_error(label));
        }
        Ok(Value::Int(code as i64))
    })
}

fn priority_impl(label: &str, value: &Value) -> Result<Value, String> {
    with_thread_handle(label, value, |handle| {
        // SAFETY: handle is a valid thread handle.
        let result = unsafe { ffi::GetThreadPriority(handle) };
        if result == THREAD_PRIORITY_ERROR_RETURN {
            return Err(ffi::win_error(label));
        }
        Ok(Value::Dictionary(vec![
            ("value".into(), Value::Int(result as i64)),
            ("name".into(), Value::String(priority_value_name(result))),
        ]))
    })
}

fn set_priority_impl(label: &str, value: &Value, priority: &Value) -> Result<Value, String> {
    let priority = parse_priority(label, priority)?;
    with_thread_handle(label, value, |handle| {
        // SAFETY: handle is valid and priority is a documented thread priority value.
        if unsafe { ffi::SetThreadPriority(handle, priority) } == 0 {
            return Err(ffi::win_error(label));
        }
        Ok(Value::None)
    })
}

fn suspend_raw(label: &str, handle: *mut c_void) -> Result<u32, String> {
    // SAFETY: handle is a valid thread handle with THREAD_SUSPEND_RESUME access.
    let previous = unsafe { ffi::SuspendThread(handle) };
    if previous == u32::MAX {
        return Err(ffi::win_error(label));
    }
    Ok(previous)
}

fn resume_raw(label: &str, handle: *mut c_void) -> Result<u32, String> {
    // SAFETY: handle is a valid thread handle with THREAD_SUSPEND_RESUME access.
    let previous = unsafe { ffi::ResumeThread(handle) };
    if previous == u32::MAX {
        return Err(ffi::win_error(label));
    }
    Ok(previous)
}

fn context_dictionary(bytes: &[u8]) -> Value {
    let mut fields = vec![
        (
            "rip".to_string(),
            register_i64(read_u64(bytes, CONTEXT_RIP_OFFSET)),
        ),
        (
            "rsp".to_string(),
            register_i64(read_u64(bytes, CONTEXT_RSP_OFFSET)),
        ),
        (
            "rbp".to_string(),
            register_i64(read_u64(bytes, CONTEXT_RBP_OFFSET)),
        ),
        (
            "rax".to_string(),
            register_i64(read_u64(bytes, CONTEXT_RAX_OFFSET)),
        ),
        (
            "rbx".to_string(),
            register_i64(read_u64(bytes, CONTEXT_RBX_OFFSET)),
        ),
        (
            "rcx".to_string(),
            register_i64(read_u64(bytes, CONTEXT_RCX_OFFSET)),
        ),
        (
            "rdx".to_string(),
            register_i64(read_u64(bytes, CONTEXT_RDX_OFFSET)),
        ),
        (
            "rsi".to_string(),
            register_i64(read_u64(bytes, CONTEXT_RSI_OFFSET)),
        ),
        (
            "rdi".to_string(),
            register_i64(read_u64(bytes, CONTEXT_RDI_OFFSET)),
        ),
        (
            "r8".to_string(),
            register_i64(read_u64(bytes, CONTEXT_R8_OFFSET)),
        ),
        (
            "r9".to_string(),
            register_i64(read_u64(bytes, CONTEXT_R9_OFFSET)),
        ),
        (
            "r10".to_string(),
            register_i64(read_u64(bytes, CONTEXT_R10_OFFSET)),
        ),
        (
            "r11".to_string(),
            register_i64(read_u64(bytes, CONTEXT_R11_OFFSET)),
        ),
        (
            "r12".to_string(),
            register_i64(read_u64(bytes, CONTEXT_R12_OFFSET)),
        ),
        (
            "r13".to_string(),
            register_i64(read_u64(bytes, CONTEXT_R13_OFFSET)),
        ),
        (
            "r14".to_string(),
            register_i64(read_u64(bytes, CONTEXT_R14_OFFSET)),
        ),
        (
            "r15".to_string(),
            register_i64(read_u64(bytes, CONTEXT_R15_OFFSET)),
        ),
        (
            "eflags".to_string(),
            Value::Int(read_u32(bytes, CONTEXT_EFLAGS_OFFSET) as i64),
        ),
        (
            "cs".to_string(),
            Value::Int(read_u16(bytes, CONTEXT_SEG_CS_OFFSET) as i64),
        ),
        (
            "ds".to_string(),
            Value::Int(read_u16(bytes, CONTEXT_SEG_DS_OFFSET) as i64),
        ),
        (
            "es".to_string(),
            Value::Int(read_u16(bytes, CONTEXT_SEG_ES_OFFSET) as i64),
        ),
        (
            "fs".to_string(),
            Value::Int(read_u16(bytes, CONTEXT_SEG_FS_OFFSET) as i64),
        ),
        (
            "gs".to_string(),
            Value::Int(read_u16(bytes, CONTEXT_SEG_GS_OFFSET) as i64),
        ),
        (
            "ss".to_string(),
            Value::Int(read_u16(bytes, CONTEXT_SEG_SS_OFFSET) as i64),
        ),
        (
            "dr0".to_string(),
            register_i64(read_u64(bytes, CONTEXT_DR0_OFFSET)),
        ),
        (
            "dr1".to_string(),
            register_i64(read_u64(bytes, CONTEXT_DR1_OFFSET)),
        ),
        (
            "dr2".to_string(),
            register_i64(read_u64(bytes, CONTEXT_DR2_OFFSET)),
        ),
        (
            "dr3".to_string(),
            register_i64(read_u64(bytes, CONTEXT_DR3_OFFSET)),
        ),
        (
            "dr6".to_string(),
            register_i64(read_u64(bytes, CONTEXT_DR6_OFFSET)),
        ),
        (
            "dr7".to_string(),
            register_i64(read_u64(bytes, CONTEXT_DR7_OFFSET)),
        ),
        (
            "mxcsr".to_string(),
            Value::Int(read_u32(bytes, CONTEXT_MXCSR_OFFSET) as i64),
        ),
        (
            "context_flags".to_string(),
            Value::Int(read_u32(bytes, CONTEXT_FLAGS_OFFSET) as i64),
        ),
    ];
    for index in 0..16usize {
        let offset = CONTEXT_XMM_OFFSET + index * 16;
        let register: Vec<Value> = bytes[offset..offset + 16]
            .iter()
            .map(|byte| Value::Int(*byte as i64))
            .collect();
        fields.push((format!("xmm{index}"), Value::List(register)));
    }
    Value::Dictionary(
        fields
            .into_iter()
            .map(|(key, value)| (Value::String(key), value))
            .collect(),
    )
}

/// True when `handle` refers to the thread currently executing Nova code.
/// Suspending the calling thread would deadlock, so context access must skip
/// the suspend/resume pair in that case.
fn is_current_thread(handle: *mut c_void) -> bool {
    // SAFETY: GetThreadId and GetCurrentThreadId have no preconditions.
    unsafe {
        let id = ffi::GetThreadId(handle);
        id != 0 && id == ffi::GetCurrentThreadId()
    }
}

fn context_impl(label: &str, value: &Value) -> Result<Value, String> {
    with_thread_handle(label, value, |handle| {
        let suspended = if is_current_thread(handle) {
            false
        } else {
            suspend_raw(label, handle)?;
            true
        };
        let mut buffer = ContextBuffer::zeroed();
        write_u32(&mut buffer.0, CONTEXT_FLAGS_OFFSET, CONTEXT_ALL);
        // SAFETY: buffer is 16-byte aligned and sized for CONTEXT; the target
        // thread is suspended unless it is the calling thread.
        let success = unsafe { ffi::GetThreadContext(handle, buffer.0.as_mut_ptr().cast()) };
        let context_result = if success == 0 {
            Err(ffi::win_error(label))
        } else {
            Ok(context_dictionary(&buffer.0))
        };
        let resume_result = if suspended {
            resume_raw(label, handle)
        } else {
            Ok(0)
        };
        let result = context_result?;
        resume_result?;
        Ok(result)
    })
}

fn segment_u16(label: &str, key: &str, value: &Value) -> Result<u16, String> {
    let number = util::strict_int(label, value)?;
    u16::try_from(number).map_err(|_| format!("{label} context field '{key}' must fit in 16 bits."))
}

fn xmm_bytes(label: &str, key: &str, value: &Value) -> Result<[u8; 16], String> {
    let Value::List(items) = value else {
        return Err(format!(
            "{label} context field '{key}' must be a List of 16 byte Ints or 2 integer Ints."
        ));
    };
    let mut output = [0u8; 16];
    if items.len() == 16 {
        for (index, item) in items.iter().enumerate() {
            let byte = util::strict_int(label, item)?;
            if !(0..=255).contains(&byte) {
                return Err(format!(
                    "{label} context field '{key}' byte values must be between 0 and 255."
                ));
            }
            output[index] = byte as u8;
        }
        return Ok(output);
    }
    if items.len() == 2 {
        let low = util::strict_int(label, &items[0])? as u64;
        let high = util::strict_int(label, &items[1])? as u64;
        output[..8].copy_from_slice(&low.to_le_bytes());
        output[8..].copy_from_slice(&high.to_le_bytes());
        return Ok(output);
    }
    Err(format!(
        "{label} context field '{key}' must contain exactly 16 byte Ints or 2 integer Ints."
    ))
}

#[derive(Clone, Copy)]
enum FieldKind {
    U64,
    U32,
    U16,
}

enum ContextEdit {
    U64(usize, u64),
    U32(usize, u32),
    U16(usize, u16),
    Xmm(usize, [u8; 16]),
}

fn parse_context_edits(label: &str, value: &Value) -> Result<Vec<ContextEdit>, String> {
    let Value::Dictionary(entries) = value else {
        return Err(format!(
            "{label} expects a Dictionary of register names to values, received {}.",
            value.type_name()
        ));
    };
    if entries.is_empty() {
        return Err(format!("{label} context Dictionary cannot be empty."));
    }
    let mut edits = Vec::new();
    for (key, item) in entries {
        let Value::String(key) = key else {
            return Err(format!("{label} context register names must be Strings."));
        };
        let normalized = key.trim().to_ascii_lowercase();
        let (offset, kind) = match normalized.as_str() {
            "rax" => (CONTEXT_RAX_OFFSET, FieldKind::U64),
            "rbx" => (CONTEXT_RBX_OFFSET, FieldKind::U64),
            "rcx" => (CONTEXT_RCX_OFFSET, FieldKind::U64),
            "rdx" => (CONTEXT_RDX_OFFSET, FieldKind::U64),
            "rsi" => (CONTEXT_RSI_OFFSET, FieldKind::U64),
            "rdi" => (CONTEXT_RDI_OFFSET, FieldKind::U64),
            "rbp" => (CONTEXT_RBP_OFFSET, FieldKind::U64),
            "rsp" => (CONTEXT_RSP_OFFSET, FieldKind::U64),
            "r8" => (CONTEXT_R8_OFFSET, FieldKind::U64),
            "r9" => (CONTEXT_R9_OFFSET, FieldKind::U64),
            "r10" => (CONTEXT_R10_OFFSET, FieldKind::U64),
            "r11" => (CONTEXT_R11_OFFSET, FieldKind::U64),
            "r12" => (CONTEXT_R12_OFFSET, FieldKind::U64),
            "r13" => (CONTEXT_R13_OFFSET, FieldKind::U64),
            "r14" => (CONTEXT_R14_OFFSET, FieldKind::U64),
            "r15" => (CONTEXT_R15_OFFSET, FieldKind::U64),
            "rip" => (CONTEXT_RIP_OFFSET, FieldKind::U64),
            "dr0" => (CONTEXT_DR0_OFFSET, FieldKind::U64),
            "dr1" => (CONTEXT_DR1_OFFSET, FieldKind::U64),
            "dr2" => (CONTEXT_DR2_OFFSET, FieldKind::U64),
            "dr3" => (CONTEXT_DR3_OFFSET, FieldKind::U64),
            "dr6" => (CONTEXT_DR6_OFFSET, FieldKind::U64),
            "dr7" => (CONTEXT_DR7_OFFSET, FieldKind::U64),
            "eflags" => (CONTEXT_EFLAGS_OFFSET, FieldKind::U32),
            "cs" => (CONTEXT_SEG_CS_OFFSET, FieldKind::U16),
            "ds" => (CONTEXT_SEG_DS_OFFSET, FieldKind::U16),
            "es" => (CONTEXT_SEG_ES_OFFSET, FieldKind::U16),
            "fs" => (CONTEXT_SEG_FS_OFFSET, FieldKind::U16),
            "gs" => (CONTEXT_SEG_GS_OFFSET, FieldKind::U16),
            "ss" => (CONTEXT_SEG_SS_OFFSET, FieldKind::U16),
            "mxcsr" => (CONTEXT_MXCSR_OFFSET, FieldKind::U32),
            other if other.starts_with("xmm") => {
                let index = other[3..]
                    .parse::<usize>()
                    .map_err(|_| format!("{label} does not recognize context register '{key}'."))?;
                if index >= 16 {
                    return Err(format!(
                        "{label} context register '{key}' is out of range (xmm0-xmm15)."
                    ));
                }
                edits.push(ContextEdit::Xmm(
                    CONTEXT_XMM_OFFSET + index * 16,
                    xmm_bytes(label, key, item)?,
                ));
                continue;
            }
            _ => {
                return Err(format!(
                    "{label} does not recognize context register '{key}'. Supported registers: rax-r15, rip, rsp, rbp, eflags, cs/ds/es/fs/gs/ss, dr0-dr7, mxcsr, xmm0-xmm15."
                ));
            }
        };
        match kind {
            FieldKind::U64 => {
                let number = util::strict_int(label, item)?;
                edits.push(ContextEdit::U64(offset, number as u64));
            }
            FieldKind::U32 => {
                let number = util::strict_int(label, item)?;
                let value = u32::try_from(number)
                    .map_err(|_| format!("{label} context field '{key}' must fit in 32 bits."))?;
                edits.push(ContextEdit::U32(offset, value));
            }
            FieldKind::U16 => {
                edits.push(ContextEdit::U16(offset, segment_u16(label, key, item)?));
            }
        }
    }
    Ok(edits)
}

fn set_context_impl(
    label: &str,
    handle_value: &Value,
    context_value: &Value,
) -> Result<Value, String> {
    let edits = parse_context_edits(label, context_value)?;
    with_thread_handle(label, handle_value, |handle| {
        let suspended = if is_current_thread(handle) {
            false
        } else {
            suspend_raw(label, handle)?;
            true
        };
        let mut buffer = ContextBuffer::zeroed();
        write_u32(&mut buffer.0, CONTEXT_FLAGS_OFFSET, CONTEXT_ALL);
        // SAFETY: buffer is 16-byte aligned and sized for CONTEXT; the target
        // thread is suspended unless it is the calling thread.
        let got = unsafe { ffi::GetThreadContext(handle, buffer.0.as_mut_ptr().cast()) };
        if got == 0 {
            let error = ffi::win_error(label);
            if suspended {
                let _ = resume_raw(label, handle);
            }
            return Err(error);
        }
        for edit in &edits {
            match edit {
                ContextEdit::U64(offset, value) => write_u64(&mut buffer.0, *offset, *value),
                ContextEdit::U32(offset, value) => write_u32(&mut buffer.0, *offset, *value),
                ContextEdit::U16(offset, value) => write_u16(&mut buffer.0, *offset, *value),
                ContextEdit::Xmm(offset, bytes) => {
                    buffer.0[*offset..*offset + 16].copy_from_slice(bytes)
                }
            }
        }
        write_u32(&mut buffer.0, CONTEXT_FLAGS_OFFSET, CONTEXT_ALL);
        // SAFETY: buffer holds a complete CONTEXT obtained from GetThreadContext plus edits.
        let set = unsafe { ffi::SetThreadContext(handle, buffer.0.as_ptr().cast()) };
        let set_result = if set == 0 {
            Err(ffi::win_error(label))
        } else {
            Ok(Value::None)
        };
        let resume_result = if suspended {
            resume_raw(label, handle)
        } else {
            Ok(0)
        };
        let result = set_result?;
        resume_result?;
        Ok(result)
    })
}

fn parameter_value(label: &str, value: Option<&Value>) -> Result<usize, String> {
    match value {
        None | Some(Value::None) => Ok(0),
        Some(value) => Ok(util::strict_int(label, value)? as usize),
    }
}

fn create_impl(label: &str, args: &[Value]) -> Result<Value, String> {
    util::arity_range(label, args, 1, 3)?;
    let start = util::address_arg(label, &args[0])?;
    if start.is_null() {
        return Err(format!("{label} start address cannot be null."));
    }
    let (parameter_value_arg, options_arg) = match args.get(1) {
        Some(value @ Value::Dictionary(_)) if args.len() == 2 => (None, Some(value)),
        Some(value) => (Some(value), args.get(2)),
        None => (None, None),
    };
    let parameter = parameter_value(label, parameter_value_arg)?;
    let (stack_size, suspended) = parse_thread_creation_options(label, options_arg)?;
    let mut thread_id = 0u32;
    let flags = if suspended { ffi::CREATE_SUSPENDED } else { 0 };
    // SAFETY: start is a caller-supplied function pointer; Windows starts the thread at that address.
    let thread = unsafe {
        ffi::CreateThread(
            std::ptr::null_mut(),
            stack_size,
            start,
            parameter as *mut c_void,
            flags,
            &mut thread_id,
        )
    };
    if thread.is_null() {
        return Err(ffi::win_error(label));
    }
    let id = match handles::insert(Resource::Thread(thread)) {
        Ok(id) => id,
        Err(error) => {
            // SAFETY: the registry did not take ownership; close the fresh handle.
            unsafe {
                ffi::CloseHandle(thread);
            }
            return Err(error);
        }
    };
    Ok(Value::Dictionary(vec![
        ("handle".into(), Value::Int(id)),
        ("thread_id".into(), Value::Int(thread_id as i64)),
        ("suspended".into(), Value::Bool(suspended)),
    ]))
}

fn create_remote_impl(label: &str, args: &[Value]) -> Result<Value, String> {
    util::arity_range(label, args, 2, 4)?;
    let start = util::address_arg(label, &args[1])?;
    if start.is_null() {
        return Err(format!("{label} start address cannot be null."));
    }
    let (parameter_value_arg, options_arg) = match args.get(2) {
        Some(value @ Value::Dictionary(_)) if args.len() == 3 => (None, Some(value)),
        Some(value) => (Some(value), args.get(3)),
        None => (None, None),
    };
    let parameter = parameter_value(label, parameter_value_arg)?;
    let (stack_size, suspended) = parse_thread_creation_options(label, options_arg)?;
    let target = process::open_owned(
        &args[0],
        ffi::PROCESS_CREATE_THREAD
            | ffi::PROCESS_VM_OPERATION
            | ffi::PROCESS_VM_WRITE
            | ffi::PROCESS_VM_READ
            | ffi::PROCESS_QUERY_INFORMATION,
        label,
    )?;
    let mut thread_id = 0u32;
    let flags = if suspended { ffi::CREATE_SUSPENDED } else { 0 };
    // SAFETY: target.handle is a valid process handle and start is a caller-supplied remote address.
    let thread = unsafe {
        ffi::CreateRemoteThread(
            target.handle,
            std::ptr::null_mut(),
            stack_size,
            start,
            parameter as *mut c_void,
            flags,
            &mut thread_id,
        )
    };
    if thread.is_null() {
        return Err(ffi::win_error(label));
    }
    let id = match handles::insert(Resource::Thread(thread)) {
        Ok(id) => id,
        Err(error) => {
            // SAFETY: the registry did not take ownership; close the fresh handle.
            unsafe {
                ffi::CloseHandle(thread);
            }
            return Err(error);
        }
    };
    Ok(Value::Dictionary(vec![
        ("handle".into(), Value::Int(id)),
        ("thread_id".into(), Value::Int(thread_id as i64)),
        ("suspended".into(), Value::Bool(suspended)),
    ]))
}

pub fn call(module: &str, name: &str, args: &[Value]) -> Result<Value, String> {
    if module != "Windows.Thread" {
        return Err(format!("Windows module has no function '{module}.{name}'."));
    }
    let label = format!("Windows.Thread.{name}");
    match name {
        "current_id" => {
            util::arity(&label, args, 0)?;
            // SAFETY: GetCurrentThreadId has no preconditions.
            Ok(Value::Int(unsafe { ffi::GetCurrentThreadId() } as i64))
        }
        "open" => open_impl(&label, args),
        "close" => {
            util::arity(&label, args, 1)?;
            let id = util::strict_int(&label, &args[0])?;
            handles::close(id, &label)?;
            Ok(Value::None)
        }
        "suspend" => {
            util::arity(&label, args, 1)?;
            suspend_impl(&label, &args[0], true)
        }
        "resume" => {
            util::arity(&label, args, 1)?;
            suspend_impl(&label, &args[0], false)
        }
        "wait" => wait_impl(&label, args),
        "exit_code" => {
            util::arity(&label, args, 1)?;
            exit_code_impl(&label, &args[0])
        }
        "priority" => {
            util::arity(&label, args, 1)?;
            priority_impl(&label, &args[0])
        }
        "set_priority" => {
            util::arity(&label, args, 2)?;
            set_priority_impl(&label, &args[0], &args[1])
        }
        "context" => {
            util::arity(&label, args, 1)?;
            context_impl(&label, &args[0])
        }
        "set_context" => {
            util::arity(&label, args, 2)?;
            set_context_impl(&label, &args[0], &args[1])
        }
        "create" => create_impl(&label, args),
        "create_remote" => create_remote_impl(&label, args),
        _ => Err(format!("Windows module has no function '{module}.{name}'.")),
    }
}
