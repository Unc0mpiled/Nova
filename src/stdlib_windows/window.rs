//! `Windows.Window`: top-level window discovery, inspection, and control.
//!
//! Window handles (HWNDs) are exposed as raw Nova Int values. They are not
//! owned by Nova and remain valid only while the window exists.

use super::ffi;
use super::util;
use crate::value::Value;
use std::ffi::c_void;

const WM_SETTEXT: u32 = 0x000C;
const WM_GETTEXT: u32 = 0x000D;
const WM_CLOSE: u32 = 0x0010;

const SMTO_ABORTIFHUNG: u32 = 0x0002;
const SWP_NOSIZE: u32 = 0x0001;
const SWP_NOZORDER: u32 = 0x0004;
const SWP_NOACTIVATE: u32 = 0x0010;

const MB_OK: u32 = 0x0;
const MB_OKCANCEL: u32 = 0x1;
const MB_ABORTRETRYIGNORE: u32 = 0x2;
const MB_YESNOCANCEL: u32 = 0x3;
const MB_YESNO: u32 = 0x4;
const MB_RETRYCANCEL: u32 = 0x5;
const MB_ICONERROR: u32 = 0x10;
const MB_ICONQUESTION: u32 = 0x20;
const MB_ICONWARNING: u32 = 0x30;
const MB_ICONINFORMATION: u32 = 0x40;
const MB_DEFBUTTON2: u32 = 0x100;
const MB_DEFBUTTON3: u32 = 0x200;
const MB_DEFBUTTON4: u32 = 0x300;
const MB_SYSTEMMODAL: u32 = 0x1000;
const MB_TOPMOST: u32 = 0x40000;

fn window_handle(label: &str, value: &Value) -> Result<*mut c_void, String> {
    let number = util::strict_int(label, value)?;
    if number == 0 {
        return Err(format!("{label} received a null window handle."));
    }
    Ok(number as usize as *mut c_void)
}

fn require_window(label: &str, value: &Value) -> Result<*mut c_void, String> {
    let handle = window_handle(label, value)?;
    // SAFETY: IsWindow accepts any handle value and reports whether it is a window.
    if unsafe { ffi::IsWindow(handle) } == 0 {
        return Err(format!(
            "{label} received an invalid or closed window handle ({number}).",
            number = handle as usize as isize
        ));
    }
    Ok(handle)
}

unsafe extern "system" fn collect_top_level(hwnd: *mut c_void, lparam: isize) -> i32 {
    // SAFETY: lparam points to the Vec<*mut c_void> owned by the caller of EnumWindows.
    let windows = unsafe { &mut *(lparam as *mut Vec<*mut c_void>) };
    windows.push(hwnd);
    1
}

unsafe extern "system" fn collect_child(hwnd: *mut c_void, lparam: isize) -> i32 {
    // SAFETY: lparam points to the Vec<*mut c_void> owned by the caller of EnumChildWindows.
    let windows = unsafe { &mut *(lparam as *mut Vec<*mut c_void>) };
    windows.push(hwnd);
    1
}

fn enumerate_top_level(label: &str) -> Result<Vec<*mut c_void>, String> {
    let mut windows: Vec<*mut c_void> = Vec::new();
    // SAFETY: the callback only appends to `windows`, which outlives the call.
    let ok = unsafe {
        ffi::EnumWindows(
            collect_top_level,
            (&mut windows as *mut Vec<*mut c_void>) as isize,
        )
    };
    if ok == 0 {
        return Err(ffi::win_error(label));
    }
    Ok(windows)
}

fn enumerate_children(label: &str, parent: *mut c_void) -> Result<Vec<*mut c_void>, String> {
    let mut windows: Vec<*mut c_void> = Vec::new();
    // `EnumChildWindows` returns zero both on failure and when the parent has
    // no child windows; in the latter case `GetLastError` stays ERROR_SUCCESS.
    // Clear any error left behind by an earlier call first so a zero return is
    // only reported as a failure when this call actually set an error code.
    // SAFETY: SetLastError accepts any value; the callback only appends to
    // `windows`, which outlives the call.
    unsafe {
        ffi::SetLastError(0);
    }
    let ok = unsafe {
        ffi::EnumChildWindows(
            parent,
            collect_child,
            (&mut windows as *mut Vec<*mut c_void>) as isize,
        )
    };
    if ok == 0 {
        let code = ffi::last_error();
        if code != 0 {
            return Err(ffi::error_with_code(label, code));
        }
    }
    Ok(windows)
}

fn title_raw(hwnd: *mut c_void) -> String {
    // SAFETY: GetWindowTextLengthW accepts any window handle and returns 0 on failure.
    let length = unsafe { ffi::GetWindowTextLengthW(hwnd) };
    let length = if length < 0 { 0 } else { length as usize };
    let mut buffer = vec![0u16; length + 1];
    // SAFETY: buffer is writable for its length; Windows copies at most length characters.
    let written = unsafe { ffi::GetWindowTextW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32) };
    if written <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buffer[..(written as usize).min(buffer.len())])
}

fn class_name_raw(hwnd: *mut c_void) -> String {
    let mut buffer = vec![0u16; 256];
    // SAFETY: buffer is writable for its length.
    let written = unsafe { ffi::GetClassNameW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32) };
    if written <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buffer[..(written as usize).min(buffer.len())])
}

fn rect_dictionary(rect: &ffi::Rect) -> Value {
    Value::Dictionary(vec![
        ("left".into(), Value::Int(rect.left as i64)),
        ("top".into(), Value::Int(rect.top as i64)),
        ("right".into(), Value::Int(rect.right as i64)),
        ("bottom".into(), Value::Int(rect.bottom as i64)),
        ("width".into(), Value::Int((rect.right - rect.left) as i64)),
        ("height".into(), Value::Int((rect.bottom - rect.top) as i64)),
    ])
}

fn window_rect_raw(label: &str, hwnd: *mut c_void) -> Result<ffi::Rect, String> {
    let mut rect = ffi::Rect::default();
    // SAFETY: rect is writable.
    if unsafe { ffi::GetWindowRect(hwnd, &mut rect) } == 0 {
        return Err(ffi::win_error(label));
    }
    Ok(rect)
}

fn info_value(label: &str, hwnd: *mut c_void) -> Result<Value, String> {
    let mut process_id = 0u32;
    // SAFETY: process_id is writable; the return value is the owning thread ID.
    let thread_id = unsafe { ffi::GetWindowThreadProcessId(hwnd, &mut process_id) };
    let rect = window_rect_raw(label, hwnd)?;
    let mut client = ffi::Rect::default();
    // SAFETY: client is writable.
    if unsafe { ffi::GetClientRect(hwnd, &mut client) } == 0 {
        return Err(ffi::win_error(label));
    }
    Ok(Value::Dictionary(vec![
        ("hwnd".into(), Value::Int(hwnd as usize as i64)),
        ("title".into(), Value::String(title_raw(hwnd))),
        ("class".into(), Value::String(class_name_raw(hwnd))),
        ("pid".into(), Value::Int(process_id as i64)),
        ("thread_id".into(), Value::Int(thread_id as i64)),
        (
            "visible".into(),
            // SAFETY: IsWindowVisible accepts any window handle.
            Value::Bool(unsafe { ffi::IsWindowVisible(hwnd) } != 0),
        ),
        (
            "enabled".into(),
            // SAFETY: IsWindowEnabled accepts any window handle.
            Value::Bool(unsafe { ffi::IsWindowEnabled(hwnd) } != 0),
        ),
        (
            "minimized".into(),
            // SAFETY: IsIconic accepts any window handle.
            Value::Bool(unsafe { ffi::IsIconic(hwnd) } != 0),
        ),
        (
            "maximized".into(),
            // SAFETY: IsZoomed accepts any window handle.
            Value::Bool(unsafe { ffi::IsZoomed(hwnd) } != 0),
        ),
        ("rect".into(), rect_dictionary(&rect)),
        ("client_rect".into(), rect_dictionary(&client)),
    ]))
}

fn build_info(label: &str, windows: &[*mut c_void]) -> Result<Value, String> {
    let mut output = Vec::with_capacity(windows.len());
    for hwnd in windows {
        output.push(info_value(label, *hwnd)?);
    }
    Ok(Value::List(output))
}

fn parse_window_list_options(
    label: &str,
    options: Option<&Value>,
) -> Result<(bool, Option<bool>, Option<u32>), String> {
    // (all, visible, pid)
    let mut all = false;
    let mut visible = None;
    let mut pid = None;
    if let Some(options) = options {
        let entries = util::options_entries(label, options)?;
        util::dict_has_unknown(entries, &["all", "visible", "pid", "titled"])?;
        if let Some(value) = util::dict_get(entries, "all") {
            all = util::bool_arg(label, value)?;
        }
        if let Some(value) = util::dict_get(entries, "titled") {
            // `titled` is the inverse convenience of `all`; `all` wins if both are set.
            all = !util::bool_arg(label, value)?;
        }
        if let Some(value) = util::dict_get(entries, "visible") {
            visible = Some(util::bool_arg(label, value)?);
        }
        if let Some(value) = util::dict_get(entries, "pid") {
            let number = util::strict_int(label, value)?;
            let pid_value = u32::try_from(number)
                .ok()
                .filter(|pid| *pid != 0)
                .ok_or_else(|| format!("{label} pid filter must be a positive process ID."))?;
            pid = Some(pid_value);
        }
    }
    Ok((all, visible, pid))
}

fn matches_filters(
    hwnd: *mut c_void,
    all: bool,
    visible_filter: Option<bool>,
    pid_filter: Option<u32>,
) -> bool {
    if !all && title_raw(hwnd).is_empty() {
        return false;
    }
    if let Some(wanted) = visible_filter {
        // SAFETY: IsWindowVisible accepts any window handle.
        let is_visible = unsafe { ffi::IsWindowVisible(hwnd) } != 0;
        if is_visible != wanted {
            return false;
        }
    }
    if let Some(wanted_pid) = pid_filter {
        let mut process_id = 0u32;
        // SAFETY: process_id is a valid out-pointer.
        unsafe {
            ffi::GetWindowThreadProcessId(hwnd, &mut process_id);
        }
        if process_id != wanted_pid {
            return false;
        }
    }
    true
}

fn list_impl(label: &str, args: &[Value]) -> Result<Value, String> {
    util::arity_range(label, args, 0, 1)?;
    let (all, visible, pid) = parse_window_list_options(label, args.first())?;
    let windows = enumerate_top_level(label)?;
    let filtered: Vec<*mut c_void> = windows
        .into_iter()
        .filter(|hwnd| matches_filters(*hwnd, all, visible, pid))
        .collect();
    build_info(label, &filtered)
}

fn parse_find_options(
    label: &str,
    options: Option<&Value>,
) -> Result<(bool, bool, Option<bool>, Option<u32>), String> {
    // (exact, case_sensitive, visible, pid)
    let mut exact = false;
    let mut case_sensitive = false;
    let mut visible = None;
    let mut pid = None;
    if let Some(options) = options {
        let entries = util::options_entries(label, options)?;
        util::dict_has_unknown(entries, &["exact", "case_sensitive", "visible", "pid"])?;
        if let Some(value) = util::dict_get(entries, "exact") {
            exact = util::bool_arg(label, value)?;
        }
        if let Some(value) = util::dict_get(entries, "case_sensitive") {
            case_sensitive = util::bool_arg(label, value)?;
        }
        if let Some(value) = util::dict_get(entries, "visible") {
            visible = Some(util::bool_arg(label, value)?);
        }
        if let Some(value) = util::dict_get(entries, "pid") {
            let number = util::strict_int(label, value)?;
            let pid_value = u32::try_from(number)
                .ok()
                .filter(|pid| *pid != 0)
                .ok_or_else(|| format!("{label} pid filter must be a positive process ID."))?;
            pid = Some(pid_value);
        }
    }
    Ok((exact, case_sensitive, visible, pid))
}

fn find_matches(title: &str, wanted: &str, exact: bool, case_sensitive: bool) -> bool {
    let (title, wanted) = if case_sensitive {
        (title.to_string(), wanted.to_string())
    } else {
        (title.to_lowercase(), wanted.to_lowercase())
    };
    if exact {
        title == wanted
    } else {
        !wanted.is_empty() && title.contains(&wanted)
    }
}

fn find_impl(label: &str, args: &[Value], first_only: bool) -> Result<Value, String> {
    util::arity_range(label, args, 1, 2)?;
    let wanted = util::string_arg(label, &args[0])?;
    let (exact, case_sensitive, visible, pid) = parse_find_options(label, args.get(1))?;
    let windows = enumerate_top_level(label)?;
    let mut matches = Vec::new();
    for hwnd in windows {
        if !matches_filters(hwnd, false, visible, pid) {
            continue;
        }
        let title = title_raw(hwnd);
        if find_matches(&title, wanted, exact, case_sensitive) {
            matches.push(hwnd);
            if first_only {
                break;
            }
        }
    }
    if first_only {
        match matches.first() {
            Some(hwnd) => info_value(label, *hwnd),
            None => Ok(Value::None),
        }
    } else {
        build_info(label, &matches)
    }
}

fn info_impl(label: &str, args: &[Value]) -> Result<Value, String> {
    util::arity(label, args, 1)?;
    let hwnd = require_window(label, &args[0])?;
    info_value(label, hwnd)
}

fn text_impl(label: &str, args: &[Value]) -> Result<Value, String> {
    util::arity(label, args, 1)?;
    let hwnd = require_window(label, &args[0])?;
    let mut buffer = vec![0u16; 32768];
    let mut result = 0usize;
    // SAFETY: buffer is writable; WM_GETTEXT is marshalled by Windows for other processes.
    let ok = unsafe {
        ffi::SendMessageTimeoutW(
            hwnd,
            WM_GETTEXT,
            buffer.len(),
            buffer.as_mut_ptr() as isize,
            SMTO_ABORTIFHUNG,
            5000,
            &mut result,
        )
    };
    if ok == 0 {
        return Err(ffi::win_error(label));
    }
    let length = result.min(buffer.len());
    Ok(Value::String(String::from_utf16_lossy(&buffer[..length])))
}

fn set_text_impl(label: &str, args: &[Value]) -> Result<Value, String> {
    util::arity(label, args, 2)?;
    let hwnd = require_window(label, &args[0])?;
    let text = util::string_arg(label, &args[1])?;
    let wide = ffi::wide(text);
    let mut result = 0usize;
    // SAFETY: wide is NUL-terminated UTF-16; Windows marshals WM_SETTEXT across processes.
    let ok = unsafe {
        ffi::SendMessageTimeoutW(
            hwnd,
            WM_SETTEXT,
            0,
            wide.as_ptr() as isize,
            SMTO_ABORTIFHUNG,
            5000,
            &mut result,
        )
    };
    if ok == 0 {
        return Err(ffi::win_error(label));
    }
    if result == 0 {
        return Err(format!("{label} failed: the window rejected the new text."));
    }
    Ok(Value::None)
}

fn show_impl(label: &str, args: &[Value], default_command: i32) -> Result<Value, String> {
    util::arity_range(label, args, 1, 2)?;
    let hwnd = require_window(label, &args[0])?;
    let command = match args.get(1) {
        None => default_command,
        Some(Value::Int(number)) => i32::try_from(*number)
            .map_err(|_| format!("{label} show command is outside the 32-bit range."))?,
        Some(Value::String(name)) => match name.trim().to_ascii_lowercase().as_str() {
            "hide" | "hidden" => ffi::SW_HIDE,
            "normal" | "show" => ffi::SW_SHOWNORMAL,
            "minimize" | "minimized" => ffi::SW_SHOWMINIMIZED,
            "maximize" | "maximized" => ffi::SW_SHOWMAXIMIZED,
            "minnoactive" => ffi::SW_SHOWMINNOACTIVE,
            "noactivate" => ffi::SW_SHOWNOACTIVATE,
            "restore" => ffi::SW_RESTORE,
            other => {
                return Err(format!(
                    "{label} does not recognize show command '{other}'. Use hide, normal, minimize, maximize, restore, or an Int SW_* command."
                ));
            }
        },
        Some(other) => {
            return Err(format!(
                "{label} show command must be an Int or String, received {}.",
                other.type_name()
            ));
        }
    };
    // SAFETY: hwnd was validated with IsWindow.
    unsafe {
        ffi::ShowWindow(hwnd, command);
    }
    Ok(Value::None)
}

fn move_impl(label: &str, args: &[Value]) -> Result<Value, String> {
    if args.len() != 3 && args.len() != 5 {
        return Err(format!(
            "{label} expects 3 arguments (window, x, y) or 5 arguments (window, x, y, width, height), received {}.",
            args.len()
        ));
    }
    let hwnd = require_window(label, &args[0])?;
    let x = i32::try_from(util::strict_int(label, &args[1])?)
        .map_err(|_| format!("{label} x coordinate is outside the 32-bit range."))?;
    let y = i32::try_from(util::strict_int(label, &args[2])?)
        .map_err(|_| format!("{label} y coordinate is outside the 32-bit range."))?;
    let (width, height, flags) = if args.len() == 5 {
        let width = i32::try_from(util::strict_int(label, &args[3])?)
            .map_err(|_| format!("{label} width is outside the 32-bit range."))?;
        let height = i32::try_from(util::strict_int(label, &args[4])?)
            .map_err(|_| format!("{label} height is outside the 32-bit range."))?;
        (width, height, SWP_NOZORDER | SWP_NOACTIVATE)
    } else {
        let rect = window_rect_raw(label, hwnd)?;
        (
            rect.right - rect.left,
            rect.bottom - rect.top,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
    };
    // SAFETY: hwnd was validated with IsWindow.
    if unsafe { ffi::SetWindowPos(hwnd, std::ptr::null_mut(), x, y, width, height, flags) } == 0 {
        return Err(ffi::win_error(label));
    }
    Ok(Value::None)
}

fn send_impl(label: &str, args: &[Value], post: bool) -> Result<Value, String> {
    util::arity_range(label, args, 2, 4)?;
    let hwnd = require_window(label, &args[0])?;
    let message = util::u32_arg(label, &args[1])?;
    let wparam = match args.get(2) {
        None | Some(Value::None) => 0usize,
        Some(value) => util::strict_int(label, value)? as usize,
    };
    let lparam = match args.get(3) {
        None | Some(Value::None) => 0isize,
        Some(value) => util::strict_int(label, value)? as isize,
    };
    if post {
        // SAFETY: hwnd was validated with IsWindow.
        let ok = unsafe { ffi::PostMessageW(hwnd, message, wparam, lparam) };
        if ok == 0 {
            return Err(ffi::win_error(label));
        }
        return Ok(Value::Bool(true));
    }
    let mut result = 0usize;
    // SAFETY: hwnd was validated with IsWindow.
    let ok = unsafe {
        ffi::SendMessageTimeoutW(
            hwnd,
            message,
            wparam,
            lparam,
            SMTO_ABORTIFHUNG,
            5000,
            &mut result,
        )
    };
    if ok == 0 {
        return Err(ffi::win_error(label));
    }
    Ok(Value::Int(result as isize as i64))
}

fn parse_message_box_options(label: &str, value: &Value) -> Result<u32, String> {
    match value {
        Value::Int(number) => {
            u32::try_from(*number).map_err(|_| format!("{label} flags must fit in 32 bits."))
        }
        Value::Dictionary(entries) => {
            util::dict_has_unknown(
                entries,
                &[
                    "buttons",
                    "icon",
                    "topmost",
                    "system_modal",
                    "default_button",
                    "flags",
                ],
            )?;
            let mut flags = 0u32;
            if let Some(value) = util::dict_get(entries, "buttons") {
                let name = util::string_arg(label, value)?
                    .trim()
                    .to_ascii_lowercase()
                    .replace(['-', ' '], "_");
                flags |= match name.as_str() {
                    "ok" => MB_OK,
                    "okcancel" | "ok_cancel" => MB_OKCANCEL,
                    "abortretryignore" | "abort_retry_ignore" => MB_ABORTRETRYIGNORE,
                    "yesnocancel" | "yes_no_cancel" => MB_YESNOCANCEL,
                    "yesno" | "yes_no" => MB_YESNO,
                    "retrycancel" | "retry_cancel" => MB_RETRYCANCEL,
                    other => {
                        return Err(format!(
                            "{label} does not recognize buttons '{other}'. Use ok, okcancel, yesno, yesnocancel, retrycancel, or abortretryignore."
                        ));
                    }
                };
            }
            if let Some(value) = util::dict_get(entries, "icon") {
                let name = util::string_arg(label, value)?.trim().to_ascii_lowercase();
                flags |= match name.as_str() {
                    "none" | "default" => 0,
                    "error" | "hand" | "stop" => MB_ICONERROR,
                    "question" => MB_ICONQUESTION,
                    "warning" | "exclamation" => MB_ICONWARNING,
                    "info" | "information" | "asterisk" => MB_ICONINFORMATION,
                    other => {
                        return Err(format!(
                            "{label} does not recognize icon '{other}'. Use info, warning, error, question, or none."
                        ));
                    }
                };
            }
            if let Some(value) = util::dict_get(entries, "topmost") {
                if util::bool_arg(label, value)? {
                    flags |= MB_TOPMOST;
                }
            }
            if let Some(value) = util::dict_get(entries, "system_modal") {
                if util::bool_arg(label, value)? {
                    flags |= MB_SYSTEMMODAL;
                }
            }
            if let Some(value) = util::dict_get(entries, "default_button") {
                let button = util::strict_int(label, value)?;
                flags |= match button {
                    1 => 0,
                    2 => MB_DEFBUTTON2,
                    3 => MB_DEFBUTTON3,
                    4 => MB_DEFBUTTON4,
                    _ => return Err(format!("{label} default_button must be 1, 2, 3, or 4.")),
                };
            }
            if let Some(value) = util::dict_get(entries, "flags") {
                flags |= util::u32_arg(label, value)?;
            }
            Ok(flags)
        }
        other => Err(format!(
            "{label} options must be a Dictionary or Int flags, received {}.",
            other.type_name()
        )),
    }
}

fn message_box_impl(label: &str, args: &[Value]) -> Result<Value, String> {
    util::arity_range(label, args, 1, 3)?;
    let text = util::string_arg(label, &args[0])?;
    let (caption, options) = match (args.get(1), args.get(2)) {
        (Some(Value::Dictionary(_)), None) => ("Nova", Some(&args[1])),
        (Some(Value::None), options) | (None, options) => ("Nova", options),
        (Some(caption), options) => (util::string_arg(label, caption)?, options),
    };
    let flags = match options {
        Some(value) => parse_message_box_options(label, value)?,
        None => MB_OK,
    };
    let wide_text = ffi::wide(text);
    let wide_caption = ffi::wide(caption);
    // SAFETY: both strings are NUL-terminated UTF-16; flags come from documented MB_* values.
    let result = unsafe {
        ffi::MessageBoxW(
            std::ptr::null_mut(),
            wide_text.as_ptr(),
            wide_caption.as_ptr(),
            flags,
        )
    };
    let name = match result {
        1 => "ok",
        2 => "cancel",
        3 => "abort",
        4 => "retry",
        5 => "ignore",
        6 => "yes",
        7 => "no",
        10 => "try_again",
        11 => "continue",
        0 => return Err(ffi::win_error(label)),
        other => return Ok(Value::String(format!("result_{other}"))),
    };
    Ok(Value::String(name.into()))
}

fn screen_size_impl(label: &str) -> Result<Value, String> {
    // SAFETY: GetSystemMetrics has no preconditions.
    let width = unsafe { ffi::GetSystemMetrics(ffi::SM_CXSCREEN) };
    let height = unsafe { ffi::GetSystemMetrics(ffi::SM_CYSCREEN) };
    let virtual_x = unsafe { ffi::GetSystemMetrics(ffi::SM_XVIRTUALSCREEN) };
    let virtual_y = unsafe { ffi::GetSystemMetrics(ffi::SM_YVIRTUALSCREEN) };
    let virtual_width = unsafe { ffi::GetSystemMetrics(ffi::SM_CXVIRTUALSCREEN) };
    let virtual_height = unsafe { ffi::GetSystemMetrics(ffi::SM_CYVIRTUALSCREEN) };
    if width == 0 && height == 0 {
        return Err(ffi::win_error(label));
    }
    Ok(Value::Dictionary(vec![
        ("width".into(), Value::Int(width as i64)),
        ("height".into(), Value::Int(height as i64)),
        ("virtual_x".into(), Value::Int(virtual_x as i64)),
        ("virtual_y".into(), Value::Int(virtual_y as i64)),
        ("virtual_width".into(), Value::Int(virtual_width as i64)),
        ("virtual_height".into(), Value::Int(virtual_height as i64)),
    ]))
}

fn set_cursor_position_impl(label: &str, args: &[Value]) -> Result<Value, String> {
    util::arity(label, args, 2)?;
    let x = i32::try_from(util::strict_int(label, &args[0])?)
        .map_err(|_| format!("{label} x coordinate is outside the 32-bit range."))?;
    let y = i32::try_from(util::strict_int(label, &args[1])?)
        .map_err(|_| format!("{label} y coordinate is outside the 32-bit range."))?;
    // SAFETY: SetCursorPos accepts any screen coordinates and reports failure.
    if unsafe { ffi::SetCursorPos(x, y) } == 0 {
        return Err(ffi::win_error(label));
    }
    Ok(Value::None)
}

pub fn call(module: &str, name: &str, args: &[Value]) -> Result<Value, String> {
    if module != "Windows.Window" {
        return Err(format!("Windows module has no function '{module}.{name}'."));
    }
    let label = format!("Windows.Window.{name}");
    match name {
        "list" => list_impl(&label, args),
        "find" => find_impl(&label, args, true),
        "find_all" => find_impl(&label, args, false),
        "info" => info_impl(&label, args),
        "title" => {
            util::arity(&label, args, 1)?;
            let hwnd = require_window(&label, &args[0])?;
            Ok(Value::String(title_raw(hwnd)))
        }
        "class_name" => {
            util::arity(&label, args, 1)?;
            let hwnd = require_window(&label, &args[0])?;
            Ok(Value::String(class_name_raw(hwnd)))
        }
        "pid" => {
            util::arity(&label, args, 1)?;
            let hwnd = require_window(&label, &args[0])?;
            let mut process_id = 0u32;
            // SAFETY: process_id is a writable out-pointer.
            unsafe {
                ffi::GetWindowThreadProcessId(hwnd, &mut process_id);
            }
            Ok(Value::Int(process_id as i64))
        }
        "thread_id" => {
            util::arity(&label, args, 1)?;
            let hwnd = require_window(&label, &args[0])?;
            // SAFETY: passing a null process_id out-pointer is allowed.
            let thread_id = unsafe { ffi::GetWindowThreadProcessId(hwnd, std::ptr::null_mut()) };
            if thread_id == 0 {
                return Err(format!("{label} could not determine the window thread."));
            }
            Ok(Value::Int(thread_id as i64))
        }
        "rect" => {
            util::arity(&label, args, 1)?;
            let hwnd = require_window(&label, &args[0])?;
            Ok(rect_dictionary(&window_rect_raw(&label, hwnd)?))
        }
        "client_rect" => {
            util::arity(&label, args, 1)?;
            let hwnd = require_window(&label, &args[0])?;
            let mut rect = ffi::Rect::default();
            // SAFETY: rect is writable.
            if unsafe { ffi::GetClientRect(hwnd, &mut rect) } == 0 {
                return Err(ffi::win_error(&label));
            }
            Ok(rect_dictionary(&rect))
        }
        "visible" => {
            util::arity(&label, args, 1)?;
            let hwnd = require_window(&label, &args[0])?;
            // SAFETY: hwnd was validated.
            Ok(Value::Bool(unsafe { ffi::IsWindowVisible(hwnd) } != 0))
        }
        "enabled" => {
            util::arity(&label, args, 1)?;
            let hwnd = require_window(&label, &args[0])?;
            // SAFETY: hwnd was validated.
            Ok(Value::Bool(unsafe { ffi::IsWindowEnabled(hwnd) } != 0))
        }
        "minimized" => {
            util::arity(&label, args, 1)?;
            let hwnd = require_window(&label, &args[0])?;
            // SAFETY: hwnd was validated.
            Ok(Value::Bool(unsafe { ffi::IsIconic(hwnd) } != 0))
        }
        "maximized" => {
            util::arity(&label, args, 1)?;
            let hwnd = require_window(&label, &args[0])?;
            // SAFETY: hwnd was validated.
            Ok(Value::Bool(unsafe { ffi::IsZoomed(hwnd) } != 0))
        }
        "valid" => {
            util::arity(&label, args, 1)?;
            let number = util::strict_int(&label, &args[0])?;
            let handle = number as usize as *mut c_void;
            // SAFETY: IsWindow accepts any handle value.
            Ok(Value::Bool(
                !handle.is_null() && unsafe { ffi::IsWindow(handle) } != 0,
            ))
        }
        "show" => show_impl(&label, args, ffi::SW_SHOWNORMAL),
        "hide" => show_impl(&label, args, ffi::SW_HIDE),
        "minimize" => show_impl(&label, args, ffi::SW_MINIMIZE),
        "maximize" => show_impl(&label, args, ffi::SW_SHOWMAXIMIZED),
        "restore" => show_impl(&label, args, ffi::SW_RESTORE),
        "close" => {
            util::arity(&label, args, 1)?;
            let hwnd = require_window(&label, &args[0])?;
            // SAFETY: hwnd was validated.
            if unsafe { ffi::PostMessageW(hwnd, WM_CLOSE, 0, 0) } == 0 {
                return Err(ffi::win_error(&label));
            }
            Ok(Value::None)
        }
        "focus" | "activate" => {
            util::arity(&label, args, 1)?;
            let hwnd = require_window(&label, &args[0])?;
            // SAFETY: hwnd was validated.
            let ok = unsafe {
                let brought = ffi::BringWindowToTop(hwnd) != 0;
                let foreground = ffi::SetForegroundWindow(hwnd) != 0;
                brought || foreground
            };
            Ok(Value::Bool(ok))
        }
        "move" => move_impl(&label, args),
        "set_title" => {
            util::arity(&label, args, 2)?;
            let hwnd = require_window(&label, &args[0])?;
            let text = util::string_arg(&label, &args[1])?;
            let wide = ffi::wide(text);
            // SAFETY: wide is NUL-terminated UTF-16 and hwnd was validated.
            if unsafe { ffi::SetWindowTextW(hwnd, wide.as_ptr()) } == 0 {
                return Err(ffi::win_error(&label));
            }
            Ok(Value::None)
        }
        "text" => text_impl(&label, args),
        "set_text" => set_text_impl(&label, args),
        "send" => send_impl(&label, args, false),
        "post" => send_impl(&label, args, true),
        "children" => {
            util::arity(&label, args, 1)?;
            let hwnd = require_window(&label, &args[0])?;
            let children = enumerate_children(&label, hwnd)?;
            build_info(&label, &children)
        }
        "foreground" => {
            util::arity(&label, args, 0)?;
            // SAFETY: GetForegroundWindow has no preconditions.
            let hwnd = unsafe { ffi::GetForegroundWindow() };
            if hwnd.is_null() {
                Ok(Value::None)
            } else {
                Ok(Value::Int(hwnd as usize as i64))
            }
        }
        "message_box" => message_box_impl(&label, args),
        "screen_size" => {
            util::arity(&label, args, 0)?;
            screen_size_impl(&label)
        }
        "cursor_position" => {
            util::arity(&label, args, 0)?;
            let mut point = ffi::Point::default();
            // SAFETY: point is writable.
            if unsafe { ffi::GetCursorPos(&mut point) } == 0 {
                return Err(ffi::win_error(&label));
            }
            Ok(Value::Dictionary(vec![
                ("x".into(), Value::Int(point.x as i64)),
                ("y".into(), Value::Int(point.y as i64)),
            ]))
        }
        "set_cursor_position" => set_cursor_position_impl(&label, args),
        _ => Err(format!("Windows module has no function '{module}.{name}'.")),
    }
}
