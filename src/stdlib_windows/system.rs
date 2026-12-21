//! `Windows.System`, `Windows.Token`, and `Windows.Clipboard`.

use super::ffi;
use super::process;
use super::util;
use crate::value::Value;
use std::ffi::c_void;

// ---------------------------------------------------------------------------
// Windows.System
// ---------------------------------------------------------------------------

fn version_info_raw(label: &str) -> Result<ffi::OsVersionInfoW, String> {
    let mut info = ffi::OsVersionInfoW {
        size: std::mem::size_of::<ffi::OsVersionInfoW>() as u32,
        ..Default::default()
    };
    // SAFETY: info is correctly sized and writable; RtlGetVersion fills the structure.
    let status = unsafe { ffi::RtlGetVersion(&mut info) };
    if status != 0 {
        return Err(format!(
            "{label} failed with NTSTATUS 0x{:08X}.",
            status as u32
        ));
    }
    Ok(info)
}

fn memory_status_impl(label: &str) -> Result<Value, String> {
    let mut status = ffi::MemoryStatusEx {
        length: std::mem::size_of::<ffi::MemoryStatusEx>() as u32,
        ..Default::default()
    };
    // SAFETY: status is correctly sized and its length field is initialized.
    if unsafe { ffi::GlobalMemoryStatusEx(&mut status) } == 0 {
        return Err(ffi::win_error(label));
    }
    let as_int = |value: u64| -> Result<Value, String> {
        i64::try_from(value)
            .map(Value::Int)
            .map_err(|_| format!("{label} value exceeds Nova's Int range."))
    };
    Ok(Value::Dictionary(vec![
        ("memory_load".into(), Value::Int(status.memory_load as i64)),
        ("total_physical".into(), as_int(status.total_phys)?),
        ("available_physical".into(), as_int(status.avail_phys)?),
        ("total_page_file".into(), as_int(status.total_page_file)?),
        (
            "available_page_file".into(),
            as_int(status.avail_page_file)?,
        ),
        ("total_virtual".into(), as_int(status.total_virtual)?),
        ("available_virtual".into(), as_int(status.avail_virtual)?),
        (
            "available_extended_virtual".into(),
            as_int(status.avail_extended_virtual)?,
        ),
    ]))
}

fn computer_name_impl(label: &str) -> Result<Value, String> {
    let mut buffer = vec![0u16; 256];
    let mut size = buffer.len() as u32;
    // SAFETY: buffer is writable for `size` UTF-16 units.
    if unsafe { ffi::GetComputerNameW(buffer.as_mut_ptr(), &mut size) } == 0 {
        return Err(ffi::win_error(label));
    }
    Ok(Value::String(String::from_utf16_lossy(
        &buffer[..size as usize],
    )))
}

fn username_impl(label: &str) -> Result<Value, String> {
    let mut buffer = vec![0u16; 256];
    let mut size = buffer.len() as u32;
    // SAFETY: buffer is writable for `size` UTF-16 units.
    if unsafe { ffi::GetUserNameW(buffer.as_mut_ptr(), &mut size) } == 0 {
        return Err(ffi::win_error(label));
    }
    // GetUserNameW returns the size including the terminating NUL.
    let length = (size as usize).saturating_sub(1).min(buffer.len());
    Ok(Value::String(String::from_utf16_lossy(&buffer[..length])))
}

fn environment_variable(label: &str, name: &str) -> Result<Value, String> {
    if name.is_empty() {
        return Err(format!(
            "{label} environment variable name cannot be empty."
        ));
    }
    if name.contains('=') || name.contains('\0') {
        return Err(format!(
            "{label} environment variable name cannot contain '=' or a NUL character."
        ));
    }
    let wide_name = ffi::wide(name);
    // SAFETY: a null buffer with size 0 asks for the required length.
    let needed =
        unsafe { ffi::GetEnvironmentVariableW(wide_name.as_ptr(), std::ptr::null_mut(), 0) };
    if needed == 0 {
        let code = ffi::last_error();
        if code == ffi::ERROR_FILE_NOT_FOUND || code == 203 {
            return Ok(Value::None);
        }
        return Err(ffi::error_with_code(label, code));
    }
    let mut buffer = vec![0u16; needed as usize];
    // SAFETY: buffer is writable for `needed` UTF-16 units.
    let written =
        unsafe { ffi::GetEnvironmentVariableW(wide_name.as_ptr(), buffer.as_mut_ptr(), needed) };
    if written == 0 {
        let code = ffi::last_error();
        if code == ffi::ERROR_FILE_NOT_FOUND || code == 203 {
            return Ok(Value::None);
        }
        return Err(ffi::error_with_code(label, code));
    }
    Ok(Value::String(String::from_utf16_lossy(
        &buffer[..(written as usize).min(buffer.len())],
    )))
}

fn all_environment_variables(label: &str) -> Result<Value, String> {
    // SAFETY: GetEnvironmentStringsW returns a double-NUL-terminated block owned by the caller.
    let block = unsafe { ffi::GetEnvironmentStringsW() };
    if block.is_null() {
        return Err(ffi::win_error(label));
    }
    let mut entries: Vec<(Value, Value)> = Vec::new();
    let mut cursor = block;
    let mut total_units = 0usize;
    loop {
        let mut length = 0usize;
        // SAFETY: the block is NUL-terminated; stop at the final empty string.
        let unit = unsafe { *cursor.add(length) };
        if unit == 0 {
            break;
        }
        while unsafe { *cursor.add(length) } != 0 {
            length += 1;
        }
        total_units += length + 1;
        if total_units > 4 * 1024 * 1024 {
            // SAFETY: block is still the original pointer returned by Windows.
            unsafe {
                ffi::FreeEnvironmentStringsW(block);
            }
            return Err(format!("{label} environment block is unreasonably large."));
        }
        // SAFETY: length units were verified non-NUL above.
        let text = unsafe { std::slice::from_raw_parts(cursor, length) };
        let text = String::from_utf16_lossy(text);
        if let Some((name, value)) = text.split_once('=') {
            // Windows exposes per-drive variables such as "=C:=C:\"; keep them.
            entries.push((
                Value::String(name.to_string()),
                Value::String(value.to_string()),
            ));
        }
        // SAFETY: cursor is inside the block and the NUL terminator was reached.
        cursor = unsafe { cursor.add(length + 1) };
    }
    // SAFETY: frees the block exactly once.
    unsafe {
        ffi::FreeEnvironmentStringsW(block);
    }
    Ok(Value::Dictionary(entries))
}

fn environment_impl(label: &str, args: &[Value]) -> Result<Value, String> {
    util::arity_range(label, args, 0, 1)?;
    match args.first() {
        None => all_environment_variables(label),
        Some(Value::None) => all_environment_variables(label),
        Some(value) => {
            let name = util::string_arg(label, value)?;
            environment_variable(label, name)
        }
    }
}

fn set_environment_impl(label: &str, args: &[Value]) -> Result<Value, String> {
    util::arity_range(label, args, 1, 2)?;
    let name = util::string_arg(label, &args[0])?;
    if name.is_empty() || name.contains('=') || name.contains('\0') {
        return Err(format!(
            "{label} variable name must be non-empty and contain no '=' or NUL character."
        ));
    }
    let wide_name = ffi::wide(name);
    let value = match args.get(1) {
        None | Some(Value::None) => None,
        Some(value) => {
            let text = util::string_arg(label, value)?;
            if text.contains('\0') {
                return Err(format!("{label} value cannot contain a NUL character."));
            }
            Some(ffi::wide(text))
        }
    };
    // SAFETY: both strings are NUL-terminated UTF-16; a null value deletes the variable.
    let success = unsafe {
        ffi::SetEnvironmentVariableW(
            wide_name.as_ptr(),
            value
                .as_ref()
                .map_or(std::ptr::null(), |wide| wide.as_ptr()),
        )
    };
    if success == 0 {
        return Err(ffi::win_error(label));
    }
    Ok(Value::None)
}

fn system_call(name: &str, args: &[Value]) -> Result<Value, String> {
    let label = format!("Windows.System.{name}");
    match name {
        "version" => {
            util::arity(&label, args, 0)?;
            let info = version_info_raw(&label)?;
            Ok(Value::String(format!(
                "{}.{}.{}",
                info.major, info.minor, info.build
            )))
        }
        "version_info" => {
            util::arity(&label, args, 0)?;
            let info = version_info_raw(&label)?;
            let service_pack = ffi::from_wide_until_nul(&info.csd);
            Ok(Value::Dictionary(vec![
                ("major".into(), Value::Int(info.major as i64)),
                ("minor".into(), Value::Int(info.minor as i64)),
                ("build".into(), Value::Int(info.build as i64)),
                ("platform".into(), Value::Int(info.platform as i64)),
                ("service_pack".into(), Value::String(service_pack)),
                (
                    "version".into(),
                    Value::String(format!("{}.{}.{}", info.major, info.minor, info.build)),
                ),
            ]))
        }
        "architecture" => {
            util::arity(&label, args, 0)?;
            Ok(Value::String(process::native_architecture()?.into()))
        }
        "processor_count" => {
            util::arity(&label, args, 0)?;
            // SAFETY: GetNativeSystemInfo fills a valid SystemInfo structure.
            let mut info = std::mem::MaybeUninit::<ffi::SystemInfo>::uninit();
            unsafe {
                ffi::GetNativeSystemInfo(info.as_mut_ptr());
            }
            let info = unsafe { info.assume_init() };
            Ok(Value::Int(info.number_of_processors as i64))
        }
        "memory_status" => {
            util::arity(&label, args, 0)?;
            memory_status_impl(&label)
        }
        "computer_name" => {
            util::arity(&label, args, 0)?;
            computer_name_impl(&label)
        }
        "username" => {
            util::arity(&label, args, 0)?;
            username_impl(&label)
        }
        "tick_count" => {
            util::arity(&label, args, 0)?;
            // SAFETY: GetTickCount64 has no preconditions.
            let ticks = unsafe { ffi::GetTickCount64() };
            let ticks = i64::try_from(ticks)
                .map_err(|_| format!("{label} result exceeds Nova's Int range."))?;
            Ok(Value::Int(ticks))
        }
        "environment" => environment_impl(&label, args),
        "set_environment" => set_environment_impl(&label, args),
        "is_debugger_present" => {
            util::arity(&label, args, 0)?;
            // SAFETY: IsDebuggerPresent has no preconditions.
            Ok(Value::Bool(unsafe { ffi::IsDebuggerPresent() } != 0))
        }
        "beep" => {
            util::arity(&label, args, 2)?;
            let frequency = util::u32_arg(&label, &args[0])?;
            let duration = util::u32_arg(&label, &args[1])?;
            // SAFETY: Beep accepts any two DWORD values and reports failure.
            if unsafe { ffi::Beep(frequency, duration) } == 0 {
                return Err(ffi::win_error(&label));
            }
            Ok(Value::None)
        }
        _ => Err(format!(
            "Windows module has no function 'Windows.System.{name}'."
        )),
    }
}

// ---------------------------------------------------------------------------
// Windows.Token
// ---------------------------------------------------------------------------

struct OwnedToken(*mut c_void);

impl OwnedToken {
    fn open(access: u32, label: &str) -> Result<Self, String> {
        let mut token: *mut c_void = std::ptr::null_mut();
        // SAFETY: GetCurrentProcess returns a pseudo handle and token is a writable out-pointer.
        if unsafe { ffi::OpenProcessToken(ffi::GetCurrentProcess(), access, &mut token) } == 0 {
            return Err(ffi::win_error(label));
        }
        Ok(Self(token))
    }
}

impl Drop for OwnedToken {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: token was returned by OpenProcessToken and is closed once.
            unsafe {
                ffi::CloseHandle(self.0);
            }
        }
    }
}

fn token_information(token: *mut c_void, class: u32, label: &str) -> Result<Vec<u8>, String> {
    let mut needed = 0u32;
    // SAFETY: a null buffer with zero length asks for the required size.
    let first =
        unsafe { ffi::GetTokenInformation(token, class, std::ptr::null_mut(), 0, &mut needed) };
    if first == 0 && needed == 0 {
        let code = ffi::last_error();
        // Some token classes legitimately return an empty buffer only on failure.
        return Err(ffi::error_with_code(label, code));
    }
    if needed == 0 {
        return Ok(Vec::new());
    }
    let mut buffer = vec![0u8; needed as usize];
    // SAFETY: buffer is writable for `needed` bytes.
    if unsafe {
        ffi::GetTokenInformation(
            token,
            class,
            buffer.as_mut_ptr().cast(),
            needed,
            &mut needed,
        )
    } == 0
    {
        return Err(ffi::win_error(label));
    }
    buffer.truncate(needed as usize);
    Ok(buffer)
}

fn read_buffer_u32(buffer: &[u8], offset: usize) -> Option<u32> {
    let bytes = buffer.get(offset..offset + 4)?;
    Some(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn read_buffer_pointer(buffer: &[u8], offset: usize) -> Option<*mut c_void> {
    let bytes = buffer.get(offset..offset + std::mem::size_of::<usize>())?;
    let mut raw = [0u8; std::mem::size_of::<usize>()];
    raw.copy_from_slice(bytes);
    Some(usize::from_le_bytes(raw) as *mut c_void)
}

fn sid_to_string(sid: *mut c_void, label: &str) -> Result<String, String> {
    let mut text: *mut u16 = std::ptr::null_mut();
    // SAFETY: sid is a valid SID pointer and text is a writable out-pointer.
    if unsafe { ffi::ConvertSidToStringSidW(sid, &mut text) } == 0 {
        return Err(ffi::win_error(label));
    }
    // SAFETY: ConvertSidToStringSidW returns a NUL-terminated UTF-16 string.
    let result = unsafe { ffi::read_wide_string_pointer(text, 512) };
    // SAFETY: text was allocated by ConvertSidToStringSidW's LocalAlloc and is freed once.
    unsafe {
        ffi::LocalFree(text.cast());
    }
    Ok(result)
}

fn token_is_elevated(label: &str) -> Result<Value, String> {
    let token = OwnedToken::open(ffi::TOKEN_QUERY, label)?;
    let buffer = token_information(token.0, ffi::TOKEN_ELEVATION_CLASS, label)?;
    let elevated = read_buffer_u32(&buffer, 0)
        .ok_or_else(|| format!("{label} received a truncated token elevation buffer."))?;
    Ok(Value::Bool(elevated != 0))
}

fn token_is_admin(label: &str) -> Result<Value, String> {
    let administrators = ffi::wide("S-1-5-32-544");
    let mut sid: *mut c_void = std::ptr::null_mut();
    // SAFETY: administrators is a NUL-terminated string SID and sid is writable.
    if unsafe { ffi::ConvertStringSidToSidW(administrators.as_ptr(), &mut sid) } == 0 {
        return Err(ffi::win_error(label));
    }
    let mut member = 0i32;
    // SAFETY: a null token checks the effective token of the calling thread.
    let success = unsafe { ffi::CheckTokenMembership(std::ptr::null_mut(), sid, &mut member) };
    let code = ffi::last_error();
    // SAFETY: sid was allocated by ConvertStringSidToSidW and is freed once.
    unsafe {
        ffi::LocalFree(sid);
    }
    if success == 0 {
        return Err(ffi::error_with_code(label, code));
    }
    Ok(Value::Bool(member != 0))
}

fn enable_privilege_impl(label: &str, args: &[Value]) -> Result<Value, String> {
    util::arity(label, args, 1)?;
    let name = util::string_arg(label, &args[0])?.trim();
    if name.is_empty() {
        return Err(format!("{label} privilege name cannot be empty."));
    }
    let token = OwnedToken::open(ffi::TOKEN_ADJUST_PRIVILEGES | ffi::TOKEN_QUERY, label)?;
    let wide_name = ffi::wide(name);
    let mut luid = ffi::Luid::default();
    // SAFETY: wide_name is NUL-terminated UTF-16 and luid is writable.
    if unsafe { ffi::LookupPrivilegeValueW(std::ptr::null(), wide_name.as_ptr(), &mut luid) } == 0 {
        return Err(ffi::win_error(label));
    }
    let privileges = ffi::TokenPrivileges {
        count: 1,
        luid,
        attributes: ffi::SE_PRIVILEGE_ENABLED,
    };
    // SAFETY: AdjustTokenPrivileges documents that ERROR_NOT_ALL_ASSIGNED is reported
    // via GetLastError; clear it first so stale values are not mistaken for failure.
    unsafe {
        ffi::SetLastError(0);
    }
    // SAFETY: token is valid and privileges describes one LUID to enable.
    let success = unsafe {
        ffi::AdjustTokenPrivileges(
            token.0,
            0,
            &privileges,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if success == 0 {
        return Err(ffi::win_error(label));
    }
    let code = ffi::last_error();
    if code == ffi::ERROR_NOT_ALL_ASSIGNED {
        return Err(format!(
            "{label} could not enable privilege '{name}': the current token does not hold this privilege (Windows error {code}: {}).",
            ffi::error_text(code)
        ));
    }
    Ok(Value::None)
}

fn privileges_impl(label: &str) -> Result<Value, String> {
    let token = OwnedToken::open(ffi::TOKEN_QUERY, label)?;
    let buffer = token_information(token.0, ffi::TOKEN_PRIVILEGES_CLASS, label)?;
    let count = read_buffer_u32(&buffer, 0).unwrap_or(0) as usize;
    if count > 1024 {
        return Err(format!("{label} received an unreasonable privilege count."));
    }
    let mut output = Vec::with_capacity(count);
    for index in 0..count {
        let offset = 4 + index * 12;
        let Some(low) = read_buffer_u32(&buffer, offset) else {
            break;
        };
        let Some(high) = read_buffer_u32(&buffer, offset + 4) else {
            break;
        };
        let Some(attributes) = read_buffer_u32(&buffer, offset + 8) else {
            break;
        };
        let luid = ffi::Luid {
            low,
            high: high as i32,
        };
        let mut name_buffer = vec![0u16; 256];
        let mut name_length = name_buffer.len() as u32;
        // SAFETY: luid is valid and name_buffer is writable for name_length UTF-16 units.
        let ok = unsafe {
            ffi::LookupPrivilegeNameW(
                std::ptr::null(),
                &luid,
                name_buffer.as_mut_ptr(),
                &mut name_length,
            )
        };
        let name = if ok != 0 {
            String::from_utf16_lossy(&name_buffer[..(name_length as usize).min(name_buffer.len())])
        } else {
            format!("LUID-{:08X}-{:08X}", high, low)
        };
        output.push(Value::Dictionary(vec![
            ("name".into(), Value::String(name)),
            ("attributes".into(), Value::Int(attributes as i64)),
            (
                "enabled".into(),
                Value::Bool(attributes & ffi::SE_PRIVILEGE_ENABLED != 0),
            ),
            (
                "enabled_by_default".into(),
                Value::Bool(attributes & 0x0000_0001 != 0),
            ),
            (
                "used_for_access".into(),
                Value::Bool(attributes & 0x8000_0000 != 0),
            ),
        ]));
    }
    Ok(Value::List(output))
}

fn integrity_level_label(rid: u32) -> &'static str {
    match rid {
        0x0000 => "untrusted",
        0x1000 => "low",
        0x2000 => "medium",
        0x2100 => "medium_plus",
        0x3000 => "high",
        0x4000 => "system",
        0x5000 => "protected_process",
        _ => "unknown",
    }
}

fn integrity_level_impl(label: &str) -> Result<Value, String> {
    let token = OwnedToken::open(ffi::TOKEN_QUERY, label)?;
    let buffer = token_information(token.0, ffi::TOKEN_INTEGRITY_LEVEL_CLASS, label)?;
    let sid = read_buffer_pointer(&buffer, 0)
        .filter(|sid| !sid.is_null())
        .ok_or_else(|| format!("{label} received a truncated integrity level buffer."))?;
    // SAFETY: sid is a valid SID stored inside the token information buffer.
    let count = unsafe {
        let count_pointer = ffi::GetSidSubAuthorityCount(sid);
        if count_pointer.is_null() {
            return Err(format!("{label} could not read the integrity SID."));
        }
        *count_pointer as u32
    };
    if count == 0 {
        return Err(format!(
            "{label} received an integrity SID with no sub-authorities."
        ));
    }
    // SAFETY: the sub-authority index is below the SID's own count.
    let rid = unsafe {
        let authority = ffi::GetSidSubAuthority(sid, count - 1);
        if authority.is_null() {
            return Err(format!(
                "{label} could not read the integrity SID authority."
            ));
        }
        *authority
    };
    let sid_text = sid_to_string(sid, label)?;
    Ok(Value::Dictionary(vec![
        ("rid".into(), Value::Int(rid as i64)),
        (
            "level".into(),
            Value::String(integrity_level_label(rid).into()),
        ),
        ("sid".into(), Value::String(sid_text)),
    ]))
}

fn sid_type_label(kind: u32) -> &'static str {
    match kind {
        1 => "user",
        2 => "group",
        3 => "domain",
        4 => "alias",
        5 => "well_known_group",
        6 => "deleted",
        7 => "invalid",
        8 => "unknown",
        9 => "computer",
        10 => "label",
        _ => "unknown",
    }
}

fn token_user_impl(label: &str) -> Result<Value, String> {
    let token = OwnedToken::open(ffi::TOKEN_QUERY, label)?;
    let buffer = token_information(token.0, ffi::TOKEN_USER_CLASS, label)?;
    let sid = read_buffer_pointer(&buffer, 0)
        .filter(|sid| !sid.is_null())
        .ok_or_else(|| format!("{label} received a truncated token user buffer."))?;
    let sid_text = sid_to_string(sid, label)?;
    let mut name_length = 0u32;
    let mut domain_length = 0u32;
    let mut sid_type = 0u32;
    // SAFETY: a null buffer with zero lengths asks for the required name/domain sizes.
    let first = unsafe {
        ffi::LookupAccountSidW(
            std::ptr::null(),
            sid,
            std::ptr::null_mut(),
            &mut name_length,
            std::ptr::null_mut(),
            &mut domain_length,
            &mut sid_type,
        )
    };
    if first == 0 {
        let code = ffi::last_error();
        if code != ffi::ERROR_INSUFFICIENT_BUFFER {
            return Err(ffi::error_with_code(label, code));
        }
    }
    let mut name_buffer = vec![0u16; name_length.max(1) as usize];
    let mut domain_buffer = vec![0u16; domain_length.max(1) as usize];
    // SAFETY: both buffers are writable for the lengths returned by the first call.
    if unsafe {
        ffi::LookupAccountSidW(
            std::ptr::null(),
            sid,
            name_buffer.as_mut_ptr(),
            &mut name_length,
            domain_buffer.as_mut_ptr(),
            &mut domain_length,
            &mut sid_type,
        )
    } == 0
    {
        return Err(ffi::win_error(label));
    }
    let name =
        String::from_utf16_lossy(&name_buffer[..(name_length as usize).min(name_buffer.len())]);
    let domain = String::from_utf16_lossy(
        &domain_buffer[..(domain_length as usize).min(domain_buffer.len())],
    );
    Ok(Value::Dictionary(vec![
        ("name".into(), Value::String(name)),
        ("domain".into(), Value::String(domain)),
        ("sid".into(), Value::String(sid_text)),
        (
            "type".into(),
            Value::String(sid_type_label(sid_type).into()),
        ),
    ]))
}

fn token_call(name: &str, args: &[Value]) -> Result<Value, String> {
    let label = format!("Windows.Token.{name}");
    match name {
        "is_admin" => {
            util::arity(&label, args, 0)?;
            token_is_admin(&label)
        }
        "is_elevated" => {
            util::arity(&label, args, 0)?;
            token_is_elevated(&label)
        }
        "enable_privilege" => enable_privilege_impl(&label, args),
        "privileges" => {
            util::arity(&label, args, 0)?;
            privileges_impl(&label)
        }
        "integrity_level" => {
            util::arity(&label, args, 0)?;
            integrity_level_impl(&label)
        }
        "user" => {
            util::arity(&label, args, 0)?;
            token_user_impl(&label)
        }
        _ => Err(format!(
            "Windows module has no function 'Windows.Token.{name}'."
        )),
    }
}

// ---------------------------------------------------------------------------
// Windows.Clipboard
// ---------------------------------------------------------------------------

struct ClipboardGuard;

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        // SAFETY: closes the clipboard opened by open_clipboard.
        unsafe {
            ffi::CloseClipboard();
        }
    }
}

fn open_clipboard(label: &str) -> Result<ClipboardGuard, String> {
    let mut last_code = 0u32;
    for attempt in 0..20 {
        // SAFETY: OpenClipboard associates the clipboard with the calling thread.
        if unsafe { ffi::OpenClipboard(std::ptr::null_mut()) } != 0 {
            return Ok(ClipboardGuard);
        }
        last_code = ffi::last_error();
        if attempt + 1 < 20 {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
    Err(format!(
        "{label} could not open the clipboard (Windows error {last_code}: {}). Another application may be holding it open.",
        ffi::error_text(last_code)
    ))
}

fn clipboard_get_text(label: &str) -> Result<Value, String> {
    // SAFETY: IsClipboardFormatAvailable has no preconditions.
    if unsafe { ffi::IsClipboardFormatAvailable(ffi::CF_UNICODETEXT) } == 0 {
        return Ok(Value::None);
    }
    let guard = open_clipboard(label)?;
    // SAFETY: the clipboard is open on this thread.
    let handle = unsafe { ffi::GetClipboardData(ffi::CF_UNICODETEXT) };
    if handle.is_null() {
        drop(guard);
        return Ok(Value::None);
    }
    // SAFETY: handle is a global memory handle owned by the clipboard.
    let pointer = unsafe { ffi::GlobalLock(handle) };
    if pointer.is_null() {
        let error = ffi::win_error(label);
        drop(guard);
        return Err(error);
    }
    // SAFETY: the locked memory contains a NUL-terminated UTF-16 string.
    let units = unsafe { ffi::read_wide_string_pointer(pointer.cast::<u16>(), 16 * 1024 * 1024) };
    // SAFETY: balances GlobalLock; the clipboard still owns the handle.
    unsafe {
        ffi::GlobalUnlock(handle);
    }
    drop(guard);
    Ok(Value::String(units))
}

fn clipboard_set_text(label: &str, args: &[Value]) -> Result<Value, String> {
    util::arity(label, args, 1)?;
    let text = util::string_arg(label, &args[0])?;
    if text.contains('\0') {
        return Err(format!("{label} text cannot contain a NUL character."));
    }
    let wide = ffi::wide(text);
    let byte_length = wide.len() * 2;
    let guard = open_clipboard(label)?;
    // SAFETY: the clipboard is open on this thread.
    if unsafe { ffi::EmptyClipboard() } == 0 {
        return Err(ffi::win_error(label));
    }
    // SAFETY: allocates movable global memory for the clipboard.
    let memory = unsafe { ffi::GlobalAlloc(ffi::GMEM_MOVEABLE, byte_length) };
    if memory.is_null() {
        return Err(ffi::win_error(label));
    }
    // SAFETY: memory is a valid global memory handle.
    let pointer = unsafe { ffi::GlobalLock(memory) };
    if pointer.is_null() {
        let code = ffi::last_error();
        // SAFETY: frees the allocation that was never handed to the clipboard.
        unsafe {
            ffi::GlobalFree(memory);
        }
        drop(guard);
        return Err(ffi::error_with_code(label, code));
    }
    // SAFETY: pointer is writable for byte_length bytes and wide is readable for that length.
    unsafe {
        std::ptr::copy_nonoverlapping(
            wide.as_ptr().cast::<u8>(),
            pointer.cast::<u8>(),
            byte_length,
        );
        ffi::GlobalUnlock(memory);
    }
    // SAFETY: transfers ownership of memory to the clipboard on success.
    let stored = unsafe { ffi::SetClipboardData(ffi::CF_UNICODETEXT, memory) };
    if stored.is_null() {
        let code = ffi::last_error();
        // SAFETY: SetClipboardData failed, so the allocation is still ours to free.
        unsafe {
            ffi::GlobalFree(memory);
        }
        drop(guard);
        return Err(ffi::error_with_code(label, code));
    }
    drop(guard);
    Ok(Value::None)
}

fn clipboard_call(name: &str, args: &[Value]) -> Result<Value, String> {
    let label = format!("Windows.Clipboard.{name}");
    match name {
        "get_text" => {
            util::arity(&label, args, 0)?;
            clipboard_get_text(&label)
        }
        "set_text" => clipboard_set_text(&label, args),
        _ => Err(format!(
            "Windows module has no function 'Windows.Clipboard.{name}'."
        )),
    }
}

pub fn call(module: &str, name: &str, args: &[Value]) -> Result<Value, String> {
    match module {
        "Windows.System" => system_call(name, args),
        "Windows.Token" => token_call(name, args),
        "Windows.Clipboard" => clipboard_call(name, args),
        _ => Err(format!("Windows module has no function '{module}.{name}'.")),
    }
}
