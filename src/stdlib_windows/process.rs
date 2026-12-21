//! `Windows.Process` and `Windows.Inject`: process control, module/export
//! discovery, and remote code/DLL injection helpers.

use super::ffi;
use super::handles::{self, Resource};
use super::memory;
use super::util;
use crate::value::Value;
use std::ffi::c_void;

pub(super) struct ModuleRecord {
    pub name: String,
    pub path: String,
    pub base: usize,
    pub size: usize,
    pub entry: usize,
}

pub(super) struct OwnedProcess {
    pub handle: *mut c_void,
}

impl Drop for OwnedProcess {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            // SAFETY: this handle was opened by OpenProcess and is closed once here.
            unsafe {
                ffi::CloseHandle(self.handle);
            }
            self.handle = std::ptr::null_mut();
        }
    }
}

fn normalize_process_name(value: &str) -> String {
    let leaf = value.rsplit(['/', '\\']).next().unwrap_or(value).trim();
    let normalized = leaf.to_lowercase();
    normalized
        .strip_suffix(".exe")
        .unwrap_or(&normalized)
        .to_string()
}

pub(super) fn process_entries() -> Result<Vec<(u32, String)>, String> {
    // SAFETY: creates a snapshot handle that is closed by the OwnedHandle guard.
    let snapshot =
        unsafe { ffi::OwnedHandle::new(ffi::CreateToolhelp32Snapshot(ffi::TH32CS_SNAPPROCESS, 0)) };
    if snapshot.is_invalid() {
        return Err(ffi::win_error("Windows.Process.list"));
    }
    let mut entry = ffi::ProcessEntry32W {
        size: std::mem::size_of::<ffi::ProcessEntry32W>() as u32,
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
    // SAFETY: entry is correctly sized and writable.
    if unsafe { ffi::Process32FirstW(snapshot.raw(), &mut entry) } == 0 {
        return Err(ffi::win_error("Windows.Process.list / Process32FirstW"));
    }
    let mut entries = Vec::new();
    loop {
        entries.push((
            entry.process_id,
            ffi::from_wide_until_nul(&entry.executable),
        ));
        entry.size = std::mem::size_of::<ffi::ProcessEntry32W>() as u32;
        // SAFETY: entry remains valid for the lifetime of the snapshot loop.
        if unsafe { ffi::Process32NextW(snapshot.raw(), &mut entry) } == 0 {
            let code = ffi::last_error();
            if code != ffi::ERROR_NO_MORE_ITEMS && code != ffi::ERROR_NO_MORE_FILES {
                return Err(ffi::error_with_code(
                    "Windows.Process.list / Process32NextW",
                    code,
                ));
            }
            break;
        }
    }
    entries.sort_by_key(|(pid, _)| *pid);
    Ok(entries)
}

pub(super) fn native_architecture() -> Result<&'static str, String> {
    // SAFETY: GetNativeSystemInfo fills a valid SystemInfo structure.
    let mut info = std::mem::MaybeUninit::<ffi::SystemInfo>::uninit();
    unsafe {
        ffi::GetNativeSystemInfo(info.as_mut_ptr());
    }
    let info = unsafe { info.assume_init() };
    match info.processor_architecture {
        0 => Ok("x86"),
        5 => Ok("ARM"),
        9 => Ok("x86_64"),
        12 => Ok("ARM64"),
        value => Err(format!("Unknown Windows processor architecture {value}.")),
    }
}

pub(super) fn process_architecture(pid: u32) -> Result<String, String> {
    // SAFETY: OpenProcess with query-limited-information access.
    let process = unsafe { ffi::OpenProcess(ffi::PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return Err(format!(
            "Process architecture query denied or unavailable (Windows error {}).",
            ffi::last_error()
        ));
    }
    type IsWow64Process2Fn = unsafe extern "system" fn(*mut c_void, *mut u16, *mut u16) -> i32;
    let kernel32 = ffi::wide("kernel32.dll");
    // SAFETY: kernel32 is always loaded and the name is NUL-terminated.
    let module = unsafe { ffi::GetModuleHandleW(kernel32.as_ptr()) };
    let function = if module.is_null() {
        std::ptr::null_mut()
    } else {
        // SAFETY: "IsWow64Process2" is a static NUL-terminated export name.
        unsafe { ffi::GetProcAddress(module, c"IsWow64Process2".as_ptr().cast()) }
    };
    let result = if !function.is_null() {
        // SAFETY: the function pointer was obtained from GetProcAddress for IsWow64Process2.
        let is_wow64_process2: IsWow64Process2Fn = unsafe { std::mem::transmute(function) };
        let mut process_machine = 0u16;
        let mut native_machine = 0u16;
        if unsafe { is_wow64_process2(process, &mut process_machine, &mut native_machine) } == 0 {
            Err(format!(
                "IsWow64Process2 failed with Windows error {}.",
                ffi::last_error()
            ))
        } else {
            let machine = if process_machine == 0 {
                native_machine
            } else {
                process_machine
            };
            ffi::architecture_name(machine)
        }
    } else {
        let mut wow64 = 0;
        // SAFETY: process is a valid handle and wow64 is writable.
        if unsafe { ffi::IsWow64Process(process, &mut wow64) } == 0 {
            Err(format!(
                "IsWow64Process failed with Windows error {}.",
                ffi::last_error()
            ))
        } else if wow64 != 0 {
            Ok("x86".into())
        } else {
            native_architecture().map(str::to_string)
        }
    };
    // SAFETY: process was opened above and is closed exactly once.
    unsafe {
        ffi::CloseHandle(process);
    }
    result
}

pub(super) fn process_value(pid: u32, name: String) -> Value {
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

fn lookup_process_name(pid: u32) -> String {
    process_entries()
        .ok()
        .and_then(|entries| entries.into_iter().find(|(candidate, _)| *candidate == pid))
        .map(|(_, name)| name)
        .unwrap_or_else(|| format!("PID {pid}"))
}

/// Resolves a PID, executable name, process dictionary, or ProcessHandle to a
/// `(pid, executable name)` pair.
pub(super) fn resolve_process_target(target: &Value, label: &str) -> Result<(u32, String), String> {
    match target {
        Value::ProcessHandle(_) => {
            let raw = crate::stdlib::process_memory_raw_handle(target)
                .map_err(|error| format!("{label} could not use the process handle: {error}"))?;
            Ok((raw.pid, raw.name))
        }
        Value::Int(pid) => {
            let pid = u32::try_from(*pid)
                .ok()
                .filter(|pid| *pid != 0)
                .ok_or_else(|| format!("{label} expects a positive process ID."))?;
            Ok((pid, lookup_process_name(pid)))
        }
        Value::Dictionary(entries) => {
            let Some(pid_value) = util::dict_get(entries, "pid") else {
                return Err(format!(
                    "{label} process Dictionary must contain a 'pid' Int field."
                ));
            };
            let pid = util::strict_int(label, pid_value)?;
            let pid = u32::try_from(pid)
                .ok()
                .filter(|pid| *pid != 0)
                .ok_or_else(|| format!("{label} expects a positive process ID."))?;
            let name = util::dict_get(entries, "name")
                .and_then(|value| match value {
                    Value::String(name) => Some(name.clone()),
                    _ => None,
                })
                .unwrap_or_else(|| lookup_process_name(pid));
            Ok((pid, name))
        }
        Value::String(query) if !query.trim().is_empty() => {
            let wanted = normalize_process_name(query);
            let entries = process_entries()?;
            let matches: Vec<(u32, String)> = entries
                .into_iter()
                .filter(|(_, name)| normalize_process_name(name) == wanted)
                .collect();
            match matches.len() {
                0 => Err(format!(
                    "{label} could not find a running process named '{}'.",
                    query
                )),
                1 => Ok(matches.into_iter().next().unwrap()),
                _ => Err(format!(
                    "{label} matched multiple '{}' processes (PIDs: {}). Pass a PID instead.",
                    query,
                    matches
                        .iter()
                        .map(|(pid, _)| pid.to_string())
                        .collect::<Vec<_>>()
                        .join(", ")
                )),
            }
        }
        Value::String(_) => Err(format!("{label} process name cannot be empty.")),
        other => Err(format!(
            "{label} expects a process name, PID, process Dictionary, or ProcessHandle, received {}.",
            other.type_name()
        )),
    }
}

pub(super) fn open_owned(target: &Value, access: u32, label: &str) -> Result<OwnedProcess, String> {
    let (pid, name) = resolve_process_target(target, label)?;
    // SAFETY: OpenProcess validates access rights and process existence.
    let handle = unsafe { ffi::OpenProcess(access, 0, pid) };
    if handle.is_null() {
        let code = ffi::last_error();
        return Err(format!(
            "{label} could not open process '{name}' (PID {pid}, access 0x{access:X}): Windows error {code}: {}. The process may have exited or access may be denied (try enabling SeDebugPrivilege or running elevated).",
            ffi::error_text(code)
        ));
    }
    Ok(OwnedProcess { handle })
}

fn basename(path: &str) -> String {
    path.rsplit(['/', '\\']).next().unwrap_or(path).to_string()
}

fn open_process_impl(label: &str, args: &[Value]) -> Result<Value, String> {
    util::arity_range(label, args, 1, 2)?;
    let mut access = ffi::PROCESS_ALL_ACCESS;
    if let Some(options) = args.get(1) {
        let entries = util::options_entries(label, options)?;
        util::dict_has_unknown(entries, &["access"])?;
        if let Some(value) = util::dict_get(entries, "access") {
            access = ffi::parse_process_access(value)?;
        }
    }
    if matches!(args[0], Value::ProcessHandle(_)) {
        return Ok(args[0].clone());
    }
    let (pid, name) = resolve_process_target(&args[0], label)?;
    // SAFETY: OpenProcess validates access rights and process existence.
    let handle = unsafe { ffi::OpenProcess(access, 0, pid) };
    if handle.is_null() {
        let code = ffi::last_error();
        return Err(format!(
            "{label} could not open process '{name}' (PID {pid}, access 0x{access:X}): Windows error {code}: {}. The process may have exited or access may be denied (try enabling SeDebugPrivilege or running elevated).",
            ffi::error_text(code)
        ));
    }
    crate::stdlib::register_windows_process(pid, name, handle)
}

fn info_impl(label: &str, args: &[Value]) -> Result<Value, String> {
    util::arity(label, args, 1)?;
    match &args[0] {
        Value::ProcessHandle(id) => {
            let raw = crate::stdlib::process_memory_raw_handle(&args[0])?;
            let mut base = match process_value(raw.pid, raw.name.clone()) {
                Value::Dictionary(fields) => fields,
                _ => unreachable!(),
            };
            base.push(("attached".into(), Value::Bool(true)));
            base.push(("handle_id".into(), Value::Int(*id as i64)));
            Ok(Value::Dictionary(base))
        }
        Value::String(_) | Value::Dictionary(_) => {
            let (pid, name) = resolve_process_target(&args[0], label)?;
            Ok(process_value(pid, name))
        }
        Value::Int(pid) => {
            let pid = u32::try_from(*pid)
                .ok()
                .filter(|pid| *pid > 0)
                .ok_or_else(|| format!("{label} expects a positive process ID as Int."))?;
            Ok(process_entries()?
                .into_iter()
                .find(|(candidate, _)| *candidate == pid)
                .map(|(pid, name)| process_value(pid, name))
                .unwrap_or(Value::None))
        }
        other => Err(format!(
            "{label} expects a process ID, name, Dictionary, or ProcessHandle, received {}.",
            other.type_name()
        )),
    }
}

fn quote_argument(argument: &str) -> String {
    if argument.is_empty() {
        return "\"\"".into();
    }
    if !argument.chars().any(|ch| ch.is_whitespace() || ch == '"') {
        return argument.to_string();
    }
    let mut output = String::from("\"");
    let mut backslashes = 0usize;
    for ch in argument.chars() {
        match ch {
            '\\' => backslashes += 1,
            '"' => {
                output.push_str(&"\\".repeat(backslashes * 2 + 1));
                output.push('"');
                backslashes = 0;
            }
            other => {
                if backslashes > 0 {
                    output.push_str(&"\\".repeat(backslashes));
                    backslashes = 0;
                }
                output.push(other);
            }
        }
    }
    if backslashes > 0 {
        output.push_str(&"\\".repeat(backslashes * 2));
    }
    output.push('"');
    output
}

fn parse_show_window(label: &str, value: &Value) -> Result<i32, String> {
    match value {
        Value::Int(command) => i32::try_from(*command)
            .map_err(|_| format!("{label} show_window command is out of range.")),
        Value::String(name) => match name.trim().to_ascii_lowercase().as_str() {
            "hide" | "hidden" => Ok(ffi::SW_HIDE),
            "normal" | "show" => Ok(ffi::SW_SHOWNORMAL),
            "minimize" | "minimized" => Ok(ffi::SW_SHOWMINIMIZED),
            "maximize" | "maximized" => Ok(ffi::SW_SHOWMAXIMIZED),
            "restore" => Ok(ffi::SW_RESTORE),
            other => Err(format!("{label} unknown show_window value '{}'.", other)),
        },
        other => Err(format!(
            "{label} show_window must be an Int or String, received {}.",
            other.type_name()
        )),
    }
}

fn start_impl(label: &str, args: &[Value]) -> Result<Value, String> {
    util::arity_range(label, args, 1, 3)?;
    let program = util::string_arg(label, &args[0])?.trim().to_string();
    if program.is_empty() {
        return Err(format!("{label} program path cannot be empty."));
    }
    let (args_value, options_value) = match (args.get(1), args.get(2)) {
        (None, _) => (None, None),
        (Some(Value::Dictionary(_)), None) => (None, Some(&args[1])),
        (Some(value), options) => (Some(value), options),
    };

    let mut command_line = quote_argument(&program);
    if let Some(value) = args_value {
        match value {
            Value::None => {}
            Value::List(items) => {
                for item in items {
                    let Value::String(text) = item else {
                        return Err(format!("{label} argument list items must be Strings."));
                    };
                    command_line.push(' ');
                    command_line.push_str(&quote_argument(text));
                }
            }
            Value::String(text) => {
                if !text.is_empty() {
                    command_line.push(' ');
                    command_line.push_str(text);
                }
            }
            other => {
                return Err(format!(
                    "{label} arguments must be a List of Strings, a raw String, or None; received {}.",
                    other.type_name()
                ));
            }
        }
    }

    let mut directory: Option<String> = None;
    let mut created_flags = 0u32;
    let mut show_window: Option<i32> = None;
    let mut inherit_handles = false;
    let mut wait = false;
    if let Some(options) = options_value {
        let entries = util::options_entries(label, options)?;
        util::dict_has_unknown(
            entries,
            &[
                "directory",
                "cwd",
                "suspended",
                "hidden",
                "new_console",
                "detached",
                "no_window",
                "inherit_handles",
                "show_window",
                "wait",
            ],
        )?;
        if let Some(value) =
            util::dict_get(entries, "directory").or_else(|| util::dict_get(entries, "cwd"))
        {
            directory = Some(util::string_arg(label, value)?.to_string());
        }
        for (key, flag) in [
            ("suspended", ffi::CREATE_SUSPENDED),
            ("detached", ffi::DETACHED_PROCESS),
            ("new_console", ffi::CREATE_NEW_CONSOLE),
            ("no_window", ffi::CREATE_NO_WINDOW),
        ] {
            if let Some(value) = util::dict_get(entries, key) {
                if util::bool_arg(label, value)? {
                    created_flags |= flag;
                }
            }
        }
        if let Some(value) = util::dict_get(entries, "hidden") {
            if util::bool_arg(label, value)? {
                show_window = Some(ffi::SW_HIDE);
            }
        }
        if let Some(value) = util::dict_get(entries, "show_window") {
            show_window = Some(parse_show_window(label, value)?);
        }
        if let Some(value) = util::dict_get(entries, "inherit_handles") {
            inherit_handles = util::bool_arg(label, value)?;
        }
        if let Some(value) = util::dict_get(entries, "wait") {
            wait = util::bool_arg(label, value)?;
        }
    }

    let application = ffi::wide(&program);
    let mut command = ffi::wide(&command_line);
    let directory_wide = directory.as_deref().map(ffi::wide);
    let mut startup = ffi::StartupInfoW::default();
    if let Some(command) = show_window {
        startup.flags |= ffi::STARTF_USESHOWWINDOW;
        startup.show_window = command as u16;
    }
    let mut info = ffi::ProcessInformation::default();
    // SAFETY: all pointers are valid for the duration of the call; buffers are mutable where required.
    let success = unsafe {
        ffi::CreateProcessW(
            application.as_ptr(),
            command.as_mut_ptr(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            i32::from(inherit_handles),
            created_flags,
            std::ptr::null_mut(),
            directory_wide
                .as_ref()
                .map_or(std::ptr::null(), |wide| wide.as_ptr()),
            &mut startup,
            &mut info,
        )
    };
    if success == 0 {
        return Err(ffi::win_error(label));
    }
    // SAFETY: CreateProcessW returned a valid thread handle that Nova does not expose.
    unsafe {
        ffi::CloseHandle(info.thread);
    }
    if wait {
        // SAFETY: info.process is a valid process handle.
        unsafe {
            ffi::WaitForSingleObject(info.process, ffi::INFINITE);
        }
    }
    let name = basename(&program);
    crate::stdlib::register_windows_process(info.process_id, name, info.process)
}

fn path_impl(label: &str, args: &[Value]) -> Result<Value, String> {
    util::arity_range(label, args, 0, 1)?;
    if args.is_empty() {
        let mut buffer = vec![0u16; 32768];
        // SAFETY: buffer is valid for its length.
        let length = unsafe {
            ffi::GetModuleFileNameW(
                std::ptr::null_mut(),
                buffer.as_mut_ptr(),
                buffer.len() as u32,
            )
        };
        if length == 0 {
            return Err(ffi::win_error(label));
        }
        if length as usize >= buffer.len() {
            return Err(format!("{label} returned a truncated path."));
        }
        return Ok(Value::String(String::from_utf16_lossy(
            &buffer[..length as usize],
        )));
    }
    let process = open_owned(&args[0], ffi::PROCESS_QUERY_LIMITED_INFORMATION, label)?;
    let mut buffer = vec![0u16; 32768];
    let mut size = buffer.len() as u32;
    // SAFETY: buffer is writable for `size` UTF-16 units.
    if unsafe { ffi::QueryFullProcessImageNameW(process.handle, 0, buffer.as_mut_ptr(), &mut size) }
        == 0
    {
        return Err(ffi::win_error(label));
    }
    Ok(Value::String(String::from_utf16_lossy(
        &buffer[..size as usize],
    )))
}

fn wait_impl(label: &str, args: &[Value]) -> Result<Value, String> {
    util::arity_range(label, args, 1, 2)?;
    let timeout = if args.len() == 2 {
        let value = util::strict_int(label, &args[1])?;
        match value {
            -1 => ffi::INFINITE,
            0..=0xFFFF_FFFE => value as u32,
            _ => {
                return Err(format!(
                    "{label} timeout must be -1 (infinite) or a nonnegative millisecond count."
                ));
            }
        }
    } else {
        ffi::INFINITE
    };
    let process = open_owned(
        &args[0],
        ffi::SYNCHRONIZE | ffi::PROCESS_QUERY_LIMITED_INFORMATION,
        label,
    )?;
    // SAFETY: process.handle is a valid handle with SYNCHRONIZE access.
    let result = unsafe { ffi::WaitForSingleObject(process.handle, timeout) };
    match result {
        ffi::WAIT_OBJECT_0 => Ok(Value::Bool(true)),
        ffi::WAIT_TIMEOUT => Ok(Value::Bool(false)),
        _ => Err(ffi::win_error(label)),
    }
}

fn exit_code_impl(label: &str, args: &[Value]) -> Result<Value, String> {
    util::arity(label, args, 1)?;
    let process = open_owned(&args[0], ffi::PROCESS_QUERY_LIMITED_INFORMATION, label)?;
    let mut code = 0u32;
    // SAFETY: code is a valid out-pointer.
    if unsafe { ffi::GetExitCodeProcess(process.handle, &mut code) } == 0 {
        return Err(ffi::win_error(label));
    }
    Ok(Value::Int(code as i64))
}

fn terminate_impl(label: &str, args: &[Value]) -> Result<Value, String> {
    util::arity_range(label, args, 1, 2)?;
    let code = if args.len() == 2 {
        util::u32_arg(label, &args[1])?
    } else {
        0
    };
    let process = open_owned(&args[0], ffi::PROCESS_TERMINATE, label)?;
    // SAFETY: process.handle has PROCESS_TERMINATE access.
    if unsafe { ffi::TerminateProcess(process.handle, code) } == 0 {
        return Err(ffi::win_error(label));
    }
    Ok(Value::None)
}

fn suspend_resume_impl(label: &str, args: &[Value], suspend: bool) -> Result<Value, String> {
    util::arity(label, args, 1)?;
    let process = open_owned(&args[0], ffi::PROCESS_SUSPEND_RESUME, label)?;
    // SAFETY: process.handle was opened with PROCESS_SUSPEND_RESUME.
    let status = unsafe {
        if suspend {
            ffi::NtSuspendProcess(process.handle)
        } else {
            ffi::NtResumeProcess(process.handle)
        }
    };
    if status != 0 {
        return Err(format!(
            "{label} failed with NTSTATUS 0x{:08X}.",
            status as u32
        ));
    }
    Ok(Value::None)
}

pub(super) fn enum_modules(process: *mut c_void, label: &str) -> Result<Vec<ModuleRecord>, String> {
    let pointer_size = std::mem::size_of::<*mut c_void>();
    let mut capacity = 1024usize;
    loop {
        let mut modules: Vec<*mut c_void> = vec![std::ptr::null_mut(); capacity];
        let mut needed = 0u32;
        // SAFETY: modules buffer is valid for `capacity` pointers.
        let success = unsafe {
            ffi::EnumProcessModulesEx(
                process,
                modules.as_mut_ptr(),
                (capacity * pointer_size) as u32,
                &mut needed,
                0x03, // LIST_MODULES_ALL
            )
        };
        if success == 0 {
            return Err(ffi::win_error(label));
        }
        let required = needed as usize / pointer_size;
        if required > capacity {
            capacity = required + 16;
            continue;
        }
        modules.truncate(required);
        let mut records = Vec::with_capacity(required);
        for module in modules {
            let mut name_buffer = vec![0u16; 32768];
            // SAFETY: buffer is valid for its length.
            let length = unsafe {
                ffi::GetModuleFileNameExW(
                    process,
                    module,
                    name_buffer.as_mut_ptr(),
                    name_buffer.len() as u32,
                )
            };
            let path = if length == 0 {
                String::new()
            } else {
                String::from_utf16_lossy(&name_buffer[..length as usize])
            };
            let mut info = ffi::ModuleInfo::default();
            // SAFETY: info is correctly sized and writable.
            let got_info = unsafe {
                ffi::GetModuleInformation(
                    process,
                    module,
                    &mut info,
                    std::mem::size_of::<ffi::ModuleInfo>() as u32,
                )
            };
            let base = if got_info != 0 {
                info.base as usize
            } else {
                module as usize
            };
            let size = if got_info != 0 { info.size as usize } else { 0 };
            let entry = if got_info != 0 {
                info.entry as usize
            } else {
                0
            };
            records.push(ModuleRecord {
                name: basename(&path),
                path,
                base,
                size,
                entry,
            });
        }
        return Ok(records);
    }
}

fn find_module<'a>(modules: &'a [ModuleRecord], query: &str) -> Option<&'a ModuleRecord> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lowered = trimmed.to_ascii_lowercase();
    let lowered_leaf = lowered.rsplit(['/', '\\']).next().unwrap_or(&lowered);
    let strip_ext = |name: &str| -> String {
        let lower = name.to_ascii_lowercase();
        lower
            .strip_suffix(".dll")
            .or_else(|| lower.strip_suffix(".exe"))
            .or_else(|| lower.strip_suffix(".sys"))
            .map(str::to_string)
            .unwrap_or(lower)
    };
    let wanted_stem = strip_ext(lowered_leaf);
    modules.iter().find(|module| {
        let name_lower = module.name.to_ascii_lowercase();
        let path_lower = module.path.to_ascii_lowercase();
        name_lower == lowered_leaf
            || path_lower == lowered
            || (!lowered_leaf.contains('.')
                && strip_ext(&module.name) == wanted_stem
                && !wanted_stem.is_empty())
    })
}

fn modules_impl(label: &str, args: &[Value]) -> Result<Value, String> {
    util::arity(label, args, 1)?;
    let process = open_owned(
        &args[0],
        ffi::PROCESS_QUERY_INFORMATION | ffi::PROCESS_VM_READ,
        label,
    )?;
    let modules = enum_modules(process.handle, label)?;
    Ok(Value::List(
        modules
            .into_iter()
            .map(|module| {
                Value::Dictionary(vec![
                    ("name".into(), Value::String(module.name)),
                    ("path".into(), Value::String(module.path)),
                    ("base".into(), Value::Int(module.base as i64)),
                    ("size".into(), Value::Int(module.size as i64)),
                    ("entry".into(), Value::Int(module.entry as i64)),
                ])
            })
            .collect(),
    ))
}

fn module_base_impl(label: &str, args: &[Value]) -> Result<Value, String> {
    util::arity(label, args, 2)?;
    let module_name = util::string_arg(label, &args[1])?;
    let process = open_owned(
        &args[0],
        ffi::PROCESS_QUERY_INFORMATION | ffi::PROCESS_VM_READ,
        label,
    )?;
    let modules = enum_modules(process.handle, label)?;
    Ok(find_module(&modules, module_name)
        .map(|module| Value::Int(module.base as i64))
        .unwrap_or(Value::None))
}

/// Returns the base address and size of a module in another process. Used by
/// `Windows.Memory.scan` for module-scoped scans.
pub fn module_range(target: &Value, module_name: &str) -> Result<Option<(usize, usize)>, String> {
    let process = open_owned(
        target,
        ffi::PROCESS_QUERY_INFORMATION | ffi::PROCESS_VM_READ,
        "Windows.Memory.scan",
    )?;
    let modules = enum_modules(process.handle, "Windows.Memory.scan")?;
    Ok(find_module(&modules, module_name).map(|module| (module.base, module.size)))
}

fn threads_impl(label: &str, args: &[Value]) -> Result<Value, String> {
    util::arity(label, args, 1)?;
    let (pid, _) = resolve_process_target(&args[0], label)?;
    // SAFETY: snapshot handle is closed by OwnedHandle.
    let snapshot =
        unsafe { ffi::OwnedHandle::new(ffi::CreateToolhelp32Snapshot(ffi::TH32CS_SNAPTHREAD, 0)) };
    if snapshot.is_invalid() {
        return Err(ffi::win_error(label));
    }
    let mut entry = ffi::ThreadEntry32 {
        size: std::mem::size_of::<ffi::ThreadEntry32>() as u32,
        ..Default::default()
    };
    // SAFETY: entry is correctly sized and writable.
    if unsafe { ffi::Thread32First(snapshot.raw(), &mut entry) } == 0 {
        return Err(ffi::win_error(label));
    }
    let mut threads = Vec::new();
    loop {
        if entry.owner_process_id == pid {
            threads.push(Value::Dictionary(vec![
                ("tid".into(), Value::Int(entry.thread_id as i64)),
                (
                    "owner_pid".into(),
                    Value::Int(entry.owner_process_id as i64),
                ),
                (
                    "base_priority".into(),
                    Value::Int(entry.base_priority as i64),
                ),
                (
                    "delta_priority".into(),
                    Value::Int(entry.delta_priority as i64),
                ),
                ("flags".into(), Value::Int(entry.flags as i64)),
            ]));
        }
        entry.size = std::mem::size_of::<ffi::ThreadEntry32>() as u32;
        // SAFETY: entry remains valid for the snapshot loop.
        if unsafe { ffi::Thread32Next(snapshot.raw(), &mut entry) } == 0 {
            let code = ffi::last_error();
            if code != ffi::ERROR_NO_MORE_ITEMS && code != ffi::ERROR_NO_MORE_FILES {
                return Err(ffi::error_with_code(label, code));
            }
            break;
        }
    }
    Ok(Value::List(threads))
}

// ---------------------------------------------------------------------------
// Remote PE export resolution
// ---------------------------------------------------------------------------

enum ExportSelector {
    Name(String),
    Ordinal(u16),
}

fn selector_from_value(label: &str, value: &Value) -> Result<ExportSelector, String> {
    match value {
        Value::String(name) => {
            if name.is_empty() || name.as_bytes().contains(&0) {
                Err(format!(
                    "{label} export name must be non-empty and contain no NUL byte."
                ))
            } else {
                Ok(ExportSelector::Name(name.clone()))
            }
        }
        Value::Int(ordinal) => {
            let ordinal = u16::try_from(*ordinal)
                .map_err(|_| format!("{label} export ordinal must be between 0 and 65535."))?;
            Ok(ExportSelector::Ordinal(ordinal))
        }
        other => Err(format!(
            "{label} expects an export name String or ordinal Int, received {}.",
            other.type_name()
        )),
    }
}

fn remote_u16(process: *mut c_void, address: usize, label: &str) -> Result<u16, String> {
    let bytes = memory::read_raw(process, address, 2, label)?;
    Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn remote_u32(process: *mut c_void, address: usize, label: &str) -> Result<u32, String> {
    let bytes = memory::read_raw(process, address, 4, label)?;
    Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn remote_cstring(
    process: *mut c_void,
    address: usize,
    max: usize,
    label: &str,
) -> Result<String, String> {
    let mut bytes = Vec::new();
    let mut offset = 0usize;
    while offset < max {
        let chunk_len = (max - offset).min(64);
        match memory::read_raw(process, address + offset, chunk_len, label) {
            Ok(chunk) => {
                if let Some(position) = chunk.iter().position(|byte| *byte == 0) {
                    bytes.extend_from_slice(&chunk[..position]);
                    return Ok(String::from_utf8_lossy(&bytes).into_owned());
                }
                bytes.extend_from_slice(&chunk);
                offset += chunk_len;
            }
            Err(_) => {
                // Near an unreadable page boundary, continue byte by byte.
                while offset < max {
                    match memory::read_raw(process, address + offset, 1, label) {
                        Ok(byte) => {
                            if byte[0] == 0 {
                                return Ok(String::from_utf8_lossy(&bytes).into_owned());
                            }
                            bytes.push(byte[0]);
                            offset += 1;
                        }
                        Err(_) => return Ok(String::from_utf8_lossy(&bytes).into_owned()),
                    }
                }
                return Ok(String::from_utf8_lossy(&bytes).into_owned());
            }
        }
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

struct RemoteExportDirectory {
    export_rva: usize,
    export_size: usize,
    ordinal_base: u32,
    function_count: usize,
    name_count: usize,
    functions_rva: usize,
    names_rva: usize,
    ordinals_rva: usize,
}

fn remote_export_directory(
    process: *mut c_void,
    base: usize,
    label: &str,
) -> Result<Option<RemoteExportDirectory>, String> {
    let header = memory::read_raw(process, base, 64, label)?;
    if header[0] != b'M' || header[1] != b'Z' {
        return Ok(None);
    }
    let pe_offset =
        u32::from_le_bytes([header[0x3C], header[0x3D], header[0x3E], header[0x3F]]) as usize;
    let signature = remote_u32(process, base + pe_offset, label)?;
    if signature != 0x0000_4550 {
        return Ok(None);
    }
    let optional = base + pe_offset + 24;
    let magic = remote_u16(process, optional, label)?;
    let data_directory = match magic {
        0x10B => optional + 96,
        0x20B => optional + 112,
        _ => return Ok(None),
    };
    let export_rva = remote_u32(process, data_directory, label)? as usize;
    let export_size = remote_u32(process, data_directory + 4, label)? as usize;
    if export_rva == 0 || export_size == 0 {
        return Ok(None);
    }
    let directory = base + export_rva;
    let fields = memory::read_raw(process, directory, 40, label)?;
    let read = |offset: usize| -> u32 {
        u32::from_le_bytes([
            fields[offset],
            fields[offset + 1],
            fields[offset + 2],
            fields[offset + 3],
        ])
    };
    let ordinal_base = read(16);
    let function_count = read(20) as usize;
    let name_count = read(24) as usize;
    let functions_rva = read(28) as usize;
    let names_rva = read(32) as usize;
    let ordinals_rva = read(36) as usize;
    if function_count > 1_000_000 || name_count > 1_000_000 {
        return Err(format!("{label} found an unreasonably large export table."));
    }
    Ok(Some(RemoteExportDirectory {
        export_rva,
        export_size,
        ordinal_base,
        function_count,
        name_count,
        functions_rva,
        names_rva,
        ordinals_rva,
    }))
}

fn resolve_remote_export(
    process: *mut c_void,
    modules: &[ModuleRecord],
    module_base: usize,
    selector: &ExportSelector,
    depth: usize,
    label: &str,
) -> Result<Option<usize>, String> {
    if depth > 8 {
        return Err(format!(
            "{label} exceeded the forwarded-export resolution depth."
        ));
    }
    let Some(directory) = remote_export_directory(process, module_base, label)? else {
        return Ok(None);
    };
    let function_index = match selector {
        ExportSelector::Ordinal(ordinal) => {
            if *ordinal < directory.ordinal_base as u16 {
                return Ok(None);
            }
            let index = *ordinal as u32 - directory.ordinal_base;
            index as usize
        }
        ExportSelector::Name(name) => {
            let names_table = module_base
                .checked_add(directory.names_rva)
                .ok_or_else(|| format!("{label} export table address overflowed."))?;
            let ordinals_table = module_base
                .checked_add(directory.ordinals_rva)
                .ok_or_else(|| format!("{label} export table address overflowed."))?;
            let mut found = None;
            for index in 0..directory.name_count {
                let name_rva = remote_u32(process, names_table + index * 4, label)? as usize;
                if name_rva == 0 {
                    continue;
                }
                let candidate = remote_cstring(process, module_base + name_rva, 512, label)?;
                if candidate == *name {
                    let ordinal_index =
                        remote_u16(process, ordinals_table + index * 2, label)? as usize;
                    found = Some(ordinal_index);
                    break;
                }
            }
            match found {
                Some(index) => index,
                None => return Ok(None),
            }
        }
    };
    if function_index >= directory.function_count {
        return Ok(None);
    }
    let functions_table = module_base
        .checked_add(directory.functions_rva)
        .ok_or_else(|| format!("{label} export table address overflowed."))?;
    let function_rva = remote_u32(process, functions_table + function_index * 4, label)? as usize;
    if function_rva == 0 {
        return Ok(None);
    }
    if function_rva >= directory.export_rva
        && function_rva < directory.export_rva + directory.export_size
    {
        let forwarder = remote_cstring(process, module_base + function_rva, 512, label)?;
        let Some((forward_module, forward_symbol)) = forwarder.rsplit_once('.') else {
            return Err(format!(
                "{label} encountered an invalid forwarder string '{}'.",
                forwarder
            ));
        };
        let Some(forward_record) = find_module(modules, forward_module) else {
            return Err(format!(
                "{label} forwarded export '{}' references module '{}' which was not found in the target process.",
                forwarder, forward_module
            ));
        };
        let forward_selector = if let Some(ordinal_text) = forward_symbol.strip_prefix('#') {
            let ordinal = ordinal_text
                .parse::<u16>()
                .map_err(|_| format!("{label} invalid ordinal forwarder '{}'.", forwarder))?;
            ExportSelector::Ordinal(ordinal)
        } else {
            ExportSelector::Name(forward_symbol.to_string())
        };
        return resolve_remote_export(
            process,
            modules,
            forward_record.base,
            &forward_selector,
            depth + 1,
            label,
        );
    }
    Ok(Some(module_base + function_rva))
}

fn export_impl(label: &str, args: &[Value]) -> Result<Value, String> {
    util::arity(label, args, 3)?;
    let module_name = util::string_arg(label, &args[1])?;
    let selector = selector_from_value(label, &args[2])?;
    let process = open_owned(
        &args[0],
        ffi::PROCESS_QUERY_INFORMATION | ffi::PROCESS_VM_READ,
        label,
    )?;
    let modules = enum_modules(process.handle, label)?;
    let Some(module) = find_module(&modules, module_name) else {
        return Err(format!(
            "{label} could not find module '{}' in the target process.",
            module_name
        ));
    };
    match resolve_remote_export(process.handle, &modules, module.base, &selector, 0, label)? {
        Some(address) => Ok(Value::Int(address as i64)),
        None => Ok(Value::None),
    }
}

// ---------------------------------------------------------------------------
// Injection helpers
// ---------------------------------------------------------------------------

fn injection_options<'a>(
    label: &str,
    value: Option<&'a Value>,
    allowed: &[&str],
) -> Result<Option<&'a [(Value, Value)]>, String> {
    match value {
        None => Ok(None),
        Some(value) => {
            let entries = util::options_entries(label, value)?;
            util::dict_has_unknown(entries, allowed)?;
            Ok(Some(entries))
        }
    }
}

fn ensure_same_architecture(pid: u32, label: &str) -> Result<(), String> {
    let target = process_architecture(pid)?;
    let native = native_architecture()?;
    if target != native {
        return Err(format!(
            "{label} requires matching architectures: the target process is {target}, but Nova is running as {native}. Cross-architecture injection is not supported."
        ));
    }
    Ok(())
}

pub(super) fn inject_dll(label: &str, args: &[Value]) -> Result<Value, String> {
    util::arity_range(label, args, 2, 3)?;
    let dll_text = util::string_arg(label, &args[1])?.trim().to_string();
    if dll_text.is_empty() {
        return Err(format!("{label} DLL path cannot be empty."));
    }
    let options = injection_options(label, args.get(2), &["timeout_ms"])?;
    let timeout = match options.and_then(|entries| util::dict_get(entries, "timeout_ms")) {
        Some(value) => {
            let ms = util::strict_int(label, value)?;
            if !(1..=600_000).contains(&ms) {
                return Err(format!("{label} timeout_ms must be between 1 and 600000."));
            }
            ms as u32
        }
        None => 10_000,
    };
    let (pid, _) = resolve_process_target(&args[0], label)?;
    ensure_same_architecture(pid, label)?;
    let dll_path = std::path::Path::new(&dll_text);
    if !dll_path.is_file() {
        return Err(format!(
            "{label} DLL file '{}' does not exist or is not a file.",
            dll_text
        ));
    }
    let absolute = std::path::absolute(dll_path)
        .map_err(|error| format!("{label} could not resolve '{}': {error}", dll_text))?;
    let absolute_text = absolute.to_string_lossy().into_owned();

    let process = open_owned(
        &args[0],
        ffi::PROCESS_CREATE_THREAD
            | ffi::PROCESS_VM_OPERATION
            | ffi::PROCESS_VM_WRITE
            | ffi::PROCESS_VM_READ
            | ffi::PROCESS_QUERY_INFORMATION,
        label,
    )?;

    let kernel32_name = ffi::wide("kernel32.dll");
    // SAFETY: kernel32 is always loaded in the current process.
    let kernel32 = unsafe { ffi::GetModuleHandleW(kernel32_name.as_ptr()) };
    // SAFETY: "LoadLibraryW" is a static NUL-terminated export name.
    let load_library = if kernel32.is_null() {
        std::ptr::null_mut()
    } else {
        unsafe { ffi::GetProcAddress(kernel32, c"LoadLibraryW".as_ptr().cast()) }
    };
    if load_library.is_null() {
        return Err(format!(
            "{label} could not resolve LoadLibraryW in kernel32.dll."
        ));
    }

    let wide_path = ffi::wide(&absolute_text);
    let path_bytes = wide_path.len() * 2;
    // SAFETY: allocates memory in the target process.
    let remote = unsafe {
        ffi::VirtualAllocEx(
            process.handle,
            std::ptr::null_mut(),
            path_bytes,
            ffi::MEM_COMMIT | ffi::MEM_RESERVE,
            ffi::PAGE_READWRITE,
        )
    };
    if remote.is_null() {
        return Err(ffi::win_error(label));
    }
    let mut written = 0usize;
    // SAFETY: copies the NUL-terminated UTF-16 path into the remote allocation.
    let write_ok = unsafe {
        ffi::WriteProcessMemory(
            process.handle,
            remote,
            wide_path.as_ptr().cast(),
            path_bytes,
            &mut written,
        )
    };
    if write_ok == 0 || written != path_bytes {
        let code = ffi::last_error();
        // SAFETY: releases the remote allocation created above.
        unsafe {
            ffi::VirtualFreeEx(process.handle, remote, 0, ffi::MEM_RELEASE);
        }
        return Err(ffi::error_with_code(label, code));
    }
    let mut thread_id = 0u32;
    // SAFETY: creates a remote thread starting at LoadLibraryW(remote_path).
    let thread = unsafe {
        ffi::CreateRemoteThread(
            process.handle,
            std::ptr::null_mut(),
            0,
            load_library,
            remote,
            0,
            &mut thread_id,
        )
    };
    if thread.is_null() {
        let code = ffi::last_error();
        // SAFETY: releases the remote allocation created above.
        unsafe {
            ffi::VirtualFreeEx(process.handle, remote, 0, ffi::MEM_RELEASE);
        }
        return Err(ffi::error_with_code(label, code));
    }
    // SAFETY: `thread` is a valid thread handle owned by this function.
    let wait_result = unsafe { ffi::WaitForSingleObject(thread, timeout) };
    match wait_result {
        ffi::WAIT_OBJECT_0 => {
            let mut exit_code = 0u32;
            // SAFETY: thread handle is valid and exit_code is writable.
            let got_code = unsafe { ffi::GetExitCodeThread(thread, &mut exit_code) } != 0;
            // SAFETY: the thread finished, so the path buffer is no longer in use.
            unsafe {
                ffi::CloseHandle(thread);
                ffi::VirtualFreeEx(process.handle, remote, 0, ffi::MEM_RELEASE);
            }
            let module_name = basename(&absolute_text);
            let module_base = module_range(&args[0], &module_name)
                .ok()
                .flatten()
                .map(|(base, _)| Value::Int(base as i64))
                .unwrap_or(Value::None);
            Ok(Value::Dictionary(vec![
                ("success".into(), Value::Bool(got_code && exit_code != 0)),
                ("exit_code".into(), Value::Int(exit_code as i64)),
                ("thread_id".into(), Value::Int(thread_id as i64)),
                ("timed_out".into(), Value::Bool(false)),
                ("module_base".into(), module_base),
            ]))
        }
        ffi::WAIT_TIMEOUT => {
            // The remote thread still owns the path buffer; leave it allocated.
            // SAFETY: closing the local thread handle does not terminate the remote thread.
            unsafe {
                ffi::CloseHandle(thread);
            }
            Ok(Value::Dictionary(vec![
                ("success".into(), Value::Bool(false)),
                ("exit_code".into(), Value::None),
                ("thread_id".into(), Value::Int(thread_id as i64)),
                ("timed_out".into(), Value::Bool(true)),
                ("module_base".into(), Value::None),
            ]))
        }
        _ => {
            let code = ffi::last_error();
            // SAFETY: release local/remote resources on failure.
            unsafe {
                ffi::CloseHandle(thread);
                ffi::VirtualFreeEx(process.handle, remote, 0, ffi::MEM_RELEASE);
            }
            Err(ffi::error_with_code(label, code))
        }
    }
}

pub(super) fn inject_code(label: &str, args: &[Value]) -> Result<Value, String> {
    util::arity_range(label, args, 2, 3)?;
    let code = util::bytes_or_string(label, &args[1])?;
    if code.is_empty() {
        return Err(format!("{label} shellcode cannot be empty."));
    }
    let options = injection_options(
        label,
        args.get(2),
        &[
            "wait",
            "timeout_ms",
            "suspended",
            "free",
            "protection",
            "argument",
        ],
    )?;
    let mut wait = false;
    let mut timeout = 5_000u32;
    let mut suspended = false;
    let mut free_after = false;
    let mut protection = ffi::PAGE_EXECUTE_READWRITE;
    let mut argument = 0usize;
    if let Some(entries) = options {
        if let Some(value) = util::dict_get(entries, "wait") {
            wait = util::bool_arg(label, value)?;
        }
        if let Some(value) = util::dict_get(entries, "timeout_ms") {
            let ms = util::strict_int(label, value)?;
            if !(0..=0xFFFF_FFFE).contains(&ms) {
                return Err(format!(
                    "{label} timeout_ms must be a nonnegative 32-bit millisecond count."
                ));
            }
            timeout = ms as u32;
        }
        if let Some(value) = util::dict_get(entries, "suspended") {
            suspended = util::bool_arg(label, value)?;
        }
        if let Some(value) = util::dict_get(entries, "free") {
            free_after = util::bool_arg(label, value)?;
        }
        if let Some(value) = util::dict_get(entries, "protection") {
            protection = ffi::parse_protection(value)?;
        }
        if let Some(value) = util::dict_get(entries, "argument") {
            argument = util::strict_int(label, value)? as usize;
        }
    }
    let (pid, _) = resolve_process_target(&args[0], label)?;
    ensure_same_architecture(pid, label)?;
    let process = open_owned(
        &args[0],
        ffi::PROCESS_CREATE_THREAD
            | ffi::PROCESS_VM_OPERATION
            | ffi::PROCESS_VM_WRITE
            | ffi::PROCESS_VM_READ
            | ffi::PROCESS_QUERY_INFORMATION,
        label,
    )?;
    // SAFETY: allocates executable memory in the target process.
    let remote = unsafe {
        ffi::VirtualAllocEx(
            process.handle,
            std::ptr::null_mut(),
            code.len(),
            ffi::MEM_COMMIT | ffi::MEM_RESERVE,
            protection,
        )
    };
    if remote.is_null() {
        return Err(ffi::win_error(label));
    }
    let mut written = 0usize;
    // SAFETY: copies shellcode bytes into the remote allocation.
    let write_ok = unsafe {
        ffi::WriteProcessMemory(
            process.handle,
            remote,
            code.as_ptr().cast(),
            code.len(),
            &mut written,
        )
    };
    if write_ok == 0 || written != code.len() {
        let code = ffi::last_error();
        // SAFETY: release the remote allocation on failure.
        unsafe {
            ffi::VirtualFreeEx(process.handle, remote, 0, ffi::MEM_RELEASE);
        }
        return Err(ffi::error_with_code(label, code));
    }
    let mut thread_id = 0u32;
    // SAFETY: starts a remote thread at the shellcode address.
    let thread = unsafe {
        ffi::CreateRemoteThread(
            process.handle,
            std::ptr::null_mut(),
            0,
            remote,
            argument as *mut c_void,
            if suspended { ffi::CREATE_SUSPENDED } else { 0 },
            &mut thread_id,
        )
    };
    if thread.is_null() {
        let code = ffi::last_error();
        // SAFETY: release the remote allocation on failure.
        unsafe {
            ffi::VirtualFreeEx(process.handle, remote, 0, ffi::MEM_RELEASE);
        }
        return Err(ffi::error_with_code(label, code));
    }
    let remote_address = Value::Int(remote as usize as i64);
    if !wait {
        let handle_id = match handles::insert(Resource::Thread(thread)) {
            Ok(id) => id,
            Err(error) => {
                // The registry did not take ownership of the thread handle.
                // SAFETY: a suspended thread has not run yet, so its remote
                // allocation can be released; a running thread must be left alone.
                unsafe {
                    ffi::CloseHandle(thread);
                    if suspended {
                        ffi::VirtualFreeEx(process.handle, remote, 0, ffi::MEM_RELEASE);
                    }
                }
                return Err(error);
            }
        };
        return Ok(Value::Dictionary(vec![
            ("address".into(), remote_address),
            ("thread_id".into(), Value::Int(thread_id as i64)),
            ("thread".into(), Value::Int(handle_id)),
            ("exit_code".into(), Value::None),
            ("timed_out".into(), Value::Bool(false)),
            ("completed".into(), Value::Bool(false)),
            ("freed".into(), Value::Bool(false)),
        ]));
    }
    // SAFETY: `thread` is a valid thread handle owned by this function.
    let wait_result = unsafe { ffi::WaitForSingleObject(thread, timeout) };
    match wait_result {
        ffi::WAIT_OBJECT_0 => {
            let mut exit_code = 0u32;
            let got_code = unsafe { ffi::GetExitCodeThread(thread, &mut exit_code) } != 0;
            unsafe {
                ffi::CloseHandle(thread);
            }
            let mut freed = false;
            if free_after {
                let ok = unsafe { ffi::VirtualFreeEx(process.handle, remote, 0, ffi::MEM_RELEASE) };
                freed = ok != 0;
            }
            Ok(Value::Dictionary(vec![
                ("address".into(), remote_address),
                ("thread_id".into(), Value::Int(thread_id as i64)),
                ("thread".into(), Value::None),
                (
                    "exit_code".into(),
                    if got_code {
                        Value::Int(exit_code as i64)
                    } else {
                        Value::None
                    },
                ),
                ("timed_out".into(), Value::Bool(false)),
                ("completed".into(), Value::Bool(got_code)),
                ("freed".into(), Value::Bool(freed)),
            ]))
        }
        ffi::WAIT_TIMEOUT => {
            let handle_id = match handles::insert(Resource::Thread(thread)) {
                Ok(id) => id,
                Err(error) => {
                    // SAFETY: the registry did not take ownership; close the thread handle.
                    unsafe {
                        ffi::CloseHandle(thread);
                    }
                    return Err(error);
                }
            };
            Ok(Value::Dictionary(vec![
                ("address".into(), remote_address),
                ("thread_id".into(), Value::Int(thread_id as i64)),
                ("thread".into(), Value::Int(handle_id)),
                ("exit_code".into(), Value::None),
                ("timed_out".into(), Value::Bool(true)),
                ("completed".into(), Value::Bool(false)),
                ("freed".into(), Value::Bool(false)),
            ]))
        }
        _ => {
            let code = ffi::last_error();
            unsafe {
                ffi::CloseHandle(thread);
            }
            Err(ffi::error_with_code(label, code))
        }
    }
}

// ---------------------------------------------------------------------------
// Dispatch
// ---------------------------------------------------------------------------

pub fn call(module: &str, name: &str, args: &[Value]) -> Result<Value, String> {
    if module == "Windows.Inject" {
        return match name {
            "dll" => inject_dll("Windows.Inject.dll", args),
            "shellcode" | "code" => inject_code(&format!("Windows.Inject.{name}"), args),
            _ => Err(format!("Windows module has no function '{module}.{name}'.")),
        };
    }
    if module != "Windows.Process" {
        return Err(format!("Windows module has no function '{module}.{name}'."));
    }
    let label = format!("Windows.Process.{name}");
    match name {
        "current_id" => {
            util::arity(&label, args, 0)?;
            // SAFETY: GetCurrentProcessId has no preconditions.
            Ok(Value::Int(unsafe { ffi::GetCurrentProcessId() } as i64))
        }
        "current_name" => {
            util::arity(&label, args, 0)?;
            let mut buffer = vec![0u16; 32768];
            // SAFETY: buffer is valid for its length.
            let length = unsafe {
                ffi::GetModuleFileNameW(
                    std::ptr::null_mut(),
                    buffer.as_mut_ptr(),
                    buffer.len() as u32,
                )
            };
            if length == 0 {
                return Err(ffi::win_error(&label));
            }
            if length as usize >= buffer.len() {
                return Err(format!("{label} returned a truncated path."));
            }
            let path = String::from_utf16_lossy(&buffer[..length as usize]);
            Ok(Value::String(basename(&path)))
        }
        "path" => path_impl(&label, args),
        "list" => {
            util::arity(&label, args, 0)?;
            Ok(Value::List(
                process_entries()?
                    .into_iter()
                    .map(|(pid, name)| process_value(pid, name))
                    .collect(),
            ))
        }
        "find" | "find_all" => {
            util::arity(&label, args, 1)?;
            let Value::String(wanted) = &args[0] else {
                return Err(format!("{label} expects an executable name as String."));
            };
            if wanted.trim().is_empty() {
                return Err(format!("{label} executable name cannot be empty."));
            }
            let wanted = wanted.trim();
            let matches = process_entries()?
                .into_iter()
                .filter(|(_, exe)| exe.eq_ignore_ascii_case(wanted))
                .map(|(pid, exe)| process_value(pid, exe))
                .collect::<Vec<_>>();
            if name == "find_all" {
                Ok(Value::List(matches))
            } else {
                Ok(matches.into_iter().next().unwrap_or(Value::None))
            }
        }
        "info" => info_impl(&label, args),
        "open" => open_process_impl(&label, args),
        "start" => start_impl(&label, args),
        "close" => {
            util::arity(&label, args, 1)?;
            crate::stdlib::close_process_handle(&args[0])
        }
        "wait" => wait_impl(&label, args),
        "exit_code" => exit_code_impl(&label, args),
        "terminate" => terminate_impl(&label, args),
        "suspend" => suspend_resume_impl(&label, args, true),
        "resume" => suspend_resume_impl(&label, args, false),
        "modules" => modules_impl(&label, args),
        "module_base" => module_base_impl(&label, args),
        "export" => export_impl(&label, args),
        "threads" => threads_impl(&label, args),
        "inject_dll" => inject_dll(&label, args),
        "inject_code" | "inject_shellcode" => inject_code(&label, args),
        _ => Err(format!("Windows module has no function '{module}.{name}'.")),
    }
}
