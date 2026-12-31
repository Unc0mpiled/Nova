use std::fs;
use std::io::Read;

use sha2::{Digest, Sha256, Sha512};

use crate::value::{NativeFunction, Value};

pub fn call(module: &str, name: &str, args: &[Value]) -> Result<Value, String> {
    match module {
        "Random" => crate::portable_ext::random(name, args),
        "Crypto" => crate::portable_ext::crypto(name, args),
        "CSV" => crate::portable_ext::csv(name, args),
        "Logging" => crate::portable_ext::logging(name, args),
        "DateTime" => crate::portable_ext::datetime(name, args),
        "Process" | "Program" => process_api(module, name, args),
        "HTTP" => http(name, args),
        "Network" => crate::portable_ext::network(name, args),
        _ => Err(format!("Unknown standard library module '{}'.", module)),
    }
}

fn arity(label: &str, args: &[Value], n: usize) -> Result<(), String> {
    if args.len() == n {
        Ok(())
    } else {
        Err(format!(
            "{} expects {} argument(s), received {}.",
            label,
            n,
            args.len()
        ))
    }
}
fn string<'a>(label: &str, v: &'a Value) -> Result<&'a str, String> {
    if let Value::String(s) = v {
        Ok(s)
    } else {
        Err(format!(
            "{} expects String, received {}.",
            label,
            v.type_name()
        ))
    }
}
fn int(label: &str, v: &Value) -> Result<i64, String> {
    if let Value::Int(n) = v {
        Ok(*n)
    } else {
        Err(format!(
            "{} expects Int, received {}.",
            label,
            v.type_name()
        ))
    }
}

fn crypto(name: &str, a: &[Value]) -> Result<Value, String> {
    match name {
        "sha256" | "sha512" => {
            arity(&format!("Crypto.{}", name), a, 1)?;
            let s = string("Crypto", &a[0])?;
            let out = if name == "sha256" {
                Sha256::digest(s.as_bytes()).to_vec()
            } else {
                Sha512::digest(s.as_bytes()).to_vec()
            };
            Ok(Value::String(
                out.iter().map(|b| format!("{:02x}", b)).collect(),
            ))
        }
        "hmac_sha256" => {
            arity("Crypto.hmac_sha256", a, 2)?;
            let key = string("Crypto.hmac_sha256", &a[0])?.as_bytes();
            let data = string("Crypto.hmac_sha256", &a[1])?.as_bytes();
            let mut block = [0u8; 64];
            if key.len() > 64 {
                block[..32].copy_from_slice(&Sha256::digest(key));
            } else {
                block[..key.len()].copy_from_slice(key);
            }
            let mut inner = Vec::with_capacity(64 + data.len());
            inner.extend(block.iter().map(|b| b ^ 0x36));
            inner.extend_from_slice(data);
            let inner_hash = Sha256::digest(inner);
            let mut outer = Vec::with_capacity(96);
            outer.extend(block.iter().map(|b| b ^ 0x5c));
            outer.extend_from_slice(&inner_hash);
            let digest = Sha256::digest(outer);
            Ok(Value::String(
                digest.iter().map(|b| format!("{:02x}", b)).collect(),
            ))
        }
        "random_bytes" => {
            arity("Crypto.random_bytes", a, 1)?;
            let n = int("Crypto.random_bytes", &a[0])?;
            if !(0..=1_048_576).contains(&n) {
                return Err("Crypto.random_bytes size must be between 0 and 1048576.".into());
            }
            let mut bytes = vec![0u8; n as usize];
            secure_random(&mut bytes)?;
            Ok(Value::List(
                bytes.into_iter().map(|b| Value::Int(b as i64)).collect(),
            ))
        }
        _ => Err(format!("Crypto has no function '{}'.", name)),
    }
}
#[cfg(unix)]
fn secure_random(out: &mut [u8]) -> Result<(), String> {
    fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(out))
        .map_err(|e| format!("Operating system secure random source failed: {}", e))
}
#[cfg(windows)]
fn secure_random(out: &mut [u8]) -> Result<(), String> {
    #[link(name = "bcrypt")]
    unsafe extern "system" {
        fn BCryptGenRandom(
            algorithm: *mut core::ffi::c_void,
            buffer: *mut u8,
            length: u32,
            flags: u32,
        ) -> i32;
    }
    let len = u32::try_from(out.len()).map_err(|_| "Random request too large.")?;
    let status = unsafe { BCryptGenRandom(std::ptr::null_mut(), out.as_mut_ptr(), len, 2) };
    if status < 0 {
        Err(format!(
            "Operating system secure random source failed with status {}.",
            status
        ))
    } else {
        Ok(())
    }
}
#[cfg(not(any(unix, windows)))]
fn secure_random(_: &mut [u8]) -> Result<(), String> {
    Err("Secure random bytes are unsupported on this operating system.".into())
}

const HTTP_RESPONSE_LIMIT: u64 = 16 * 1024 * 1024;
fn http_client(
    url: &reqwest::Url,
    timeout: std::time::Duration,
    max_redirects: usize,
) -> Result<reqwest::blocking::Client, String> {
    let mut builder = reqwest::blocking::Client::builder()
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::limited(max_redirects));
    if url.host_str().is_some_and(|h| {
        h.eq_ignore_ascii_case("localhost")
            || h.parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback())
    }) {
        builder = builder.no_proxy()
    }
    builder
        .build()
        .map_err(|e| format!("Cannot create HTTP client: {}", e))
}
fn checked_url(raw: &str) -> Result<reqwest::Url, String> {
    let url = reqwest::Url::parse(raw).map_err(|e| format!("Invalid URL: {}", e))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("HTTP accepts only http:// and https:// URLs.".into());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("Credentials embedded in URLs are not supported; use request headers.".into());
    }
    Ok(url)
}
fn http(name: &str, a: &[Value]) -> Result<Value, String> {
    if name == "download" {
        arity("HTTP.download", a, 2)?;
        let raw = string("HTTP.download", &a[0])?;
        let url = checked_url(raw)?;
        let dest = std::path::Path::new(string("HTTP.download", &a[1])?);
        if dest.exists() {
            return Err(format!(
                "Download destination '{}' already exists.",
                dest.display()
            ));
        }
        let client = http_client(&url, std::time::Duration::from_secs(30), 5)?;
        let mut response = client
            .get(url.clone())
            .send()
            .map_err(|e| format!("HTTP download failed: {}", e))?;
        if !response.status().is_success() {
            return Err(format!(
                "HTTP download returned status {}.",
                response.status()
            ));
        }
        if response
            .content_length()
            .is_some_and(|n| n > 100 * 1024 * 1024)
        {
            return Err("HTTP download exceeds the 100 MiB size limit.".into());
        }
        let parent = dest
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(std::path::Path::new("."));
        let filename = dest
            .file_name()
            .ok_or("Download destination must name a file.")?;
        let temp = parent.join(format!(
            ".{}.nova-download-{}",
            filename.to_string_lossy(),
            std::process::id()
        ));
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .map_err(|e| format!("Cannot create temporary download file: {}", e))?;
        let result = (|| {
            let mut limited = (&mut response).take(100 * 1024 * 1024 + 1);
            let copied = std::io::copy(&mut limited, &mut file)
                .map_err(|e| format!("Download failed: {}", e))?;
            if copied > 100 * 1024 * 1024 {
                return Err("HTTP download exceeds the 100 MiB size limit.".into());
            }
            file.sync_all()
                .map_err(|e| format!("Cannot flush downloaded file: {}", e))?;
            fs::hard_link(&temp, dest)
                .or_else(|_| {
                    if dest.exists() {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::AlreadyExists,
                            "destination exists",
                        ));
                    }
                    fs::rename(&temp, dest)
                })
                .map_err(|e| format!("Cannot finalize download: {}", e))?;
            Ok(Value::Int(copied as i64))
        })();
        let _ = fs::remove_file(&temp);
        return result;
    }
    let (method, index, body) = match name {
        "get" => {
            arity("HTTP.get", a, 1)?;
            (reqwest::Method::GET, 0, None)
        }
        "post" => {
            arity("HTTP.post", a, 2)?;
            (reqwest::Method::POST, 0, Some(string("HTTP.post", &a[1])?))
        }
        _ => return Err(format!("HTTP has no function '{}'.", name)),
    };
    let url = checked_url(string(&format!("HTTP.{}", name), &a[index])?)?;
    let client = http_client(&url, std::time::Duration::from_secs(15), 5)?;
    let mut request = client.request(method, url.clone());
    if let Some(body) = body {
        request = request.body(body.to_owned());
    }
    let mut response = request
        .send()
        .map_err(|e| format!("HTTP request failed: {:#}", e))?;
    if response
        .content_length()
        .is_some_and(|n| n > HTTP_RESPONSE_LIMIT)
    {
        return Err("HTTP response exceeds the 16 MiB size limit.".into());
    }
    let status = response.status().as_u16();
    let final_url = response.url().to_string();
    let headers = response
        .headers()
        .iter()
        .map(|(k, v)| {
            (
                Value::String(k.to_string()),
                Value::String(v.to_str().unwrap_or("<non-text>").to_string()),
            )
        })
        .collect();
    let mut bytes = Vec::new();
    (&mut response)
        .take(HTTP_RESPONSE_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Cannot read HTTP response: {}", e))?;
    if bytes.len() as u64 > HTTP_RESPONSE_LIMIT {
        return Err("HTTP response exceeds the 16 MiB size limit.".into());
    }
    let text = String::from_utf8(bytes).map_err(
        |_| "HTTP response body is not valid UTF-8; binary response access is not implemented.",
    )?;
    Ok(Value::Dictionary(vec![
        (Value::from("status"), Value::Int(status as i64)),
        (Value::from("body"), Value::String(text)),
        (Value::from("headers"), Value::Dictionary(headers)),
        (Value::from("url"), Value::String(final_url)),
    ]))
}
// ---------------------------------------------------------------------------
// Process.open / close / memory_info / inject_dll (Windows).
//
// `Process.open` returns a dictionary describing a process and keeping the
// underlying handle registered so `Process.close` and `Process.memory_info`
// can act on the same process. Handles opened here are tracked by PID so the
// object can be used with the simple `spotify.memory_info()` / `spotify.close()`
// method syntax as well as the `Process.memory_info(spotify)` / `Process.close(spotify)`
// module form.
// ---------------------------------------------------------------------------

#[cfg(windows)]
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ProcessMemoryCounters {
    cb: u32,
    page_fault_count: u32,
    peak_working_set_size: usize,
    working_set_size: usize,
    quota_peak_paged_pool_usage: usize,
    quota_paged_pool_usage: usize,
    quota_peak_non_paged_pool_usage: usize,
    quota_non_paged_pool_usage: usize,
    pagefile_usage: usize,
    peak_pagefile_usage: usize,
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn OpenProcess(
        desired_access: u32,
        inherit_handle: i32,
        process_id: u32,
    ) -> *mut std::ffi::c_void;
    fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
    fn GetLastError() -> u32;
}

#[cfg(windows)]
#[link(name = "psapi")]
unsafe extern "system" {
    fn GetProcessMemoryInfo(
        process: *mut std::ffi::c_void,
        counters: *mut ProcessMemoryCounters,
        size: u32,
    ) -> i32;
}

#[cfg(windows)]
const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
#[cfg(windows)]
const PROCESS_QUERY_INFORMATION: u32 = 0x0400;
#[cfg(windows)]
const PROCESS_VM_READ: u32 = 0x0010;
#[cfg(windows)]
const PROCESS_VM_OPERATION: u32 = 0x0008;
#[cfg(windows)]
const PROCESS_VM_WRITE: u32 = 0x0020;
#[cfg(windows)]
const PROCESS_CREATE_THREAD: u32 = 0x0002;

/// Tracks handles opened by `Process.open` keyed by PID. The value is the
/// ProcessHandle id stored in the shared registry so `close`/`memory_info` can
/// reuse it without reopening.
#[cfg(windows)]
static OPENED_PROCESSES: std::sync::OnceLock<
    std::sync::Mutex<std::collections::HashMap<u32, u64>>,
> = std::sync::OnceLock::new();

#[cfg(windows)]
fn opened_track() -> &'static std::sync::Mutex<std::collections::HashMap<u32, u64>> {
    OPENED_PROCESSES.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// Extracts a PID from a process target: an Int PID, a process dictionary
/// returned by `Process.open` (via its `id`/`pid` field), or a String name
/// resolved to a single running process.
#[cfg(windows)]
fn resolve_target_pid(label: &str, target: &Value) -> Result<Option<u32>, String> {
    match target {
        Value::Int(pid) => Ok(u32::try_from(*pid).ok()),
        Value::Dictionary(entries) => {
            let key = entries
                .iter()
                .find(|(key, _)| key == &Value::from("id") || key == &Value::from("pid"))
                .map(|(_, value)| value);
            match key {
                Some(Value::Int(pid)) => Ok(u32::try_from(*pid).ok()),
                _ => Err(format!(
                    "{label} expects a process PID, a process name, or a process opened by Process.open."
                )),
            }
        }
        Value::String(name) => {
            let matches = list_processes()?
                .into_iter()
                .filter(|p| process_names_match(&p.name, name))
                .collect::<Vec<_>>();
            match matches.len() {
                0 => Ok(None),
                1 => Ok(matches[0].pid.try_into().ok()),
                _ => Err(format!(
                    "{label} matched multiple processes named '{}'; use Process.pids to pick a PID.",
                    name
                )),
            }
        }
        other => Err(format!(
            "{label} expects a PID, process name, or Process.open result, received {}.",
            other.type_name()
        )),
    }
}

#[cfg(windows)]
fn open_process_handle(
    pid: u32,
    access: u32,
    label: &str,
) -> Result<*mut std::ffi::c_void, String> {
    // SAFETY: OpenProcess takes scalar arguments and a PID; the returned handle
    // is owned by the caller and closed with CloseHandle.
    let handle = unsafe { OpenProcess(access, 0, pid) };
    if handle.is_null() {
        let code = unsafe { GetLastError() };
        return Err(format!(
            "{label} could not open process {pid} (Windows error {code})."
        ));
    }
    Ok(handle)
}

#[cfg(windows)]
fn close_raw_handle(handle: *mut std::ffi::c_void) {
    // SAFETY: handle was obtained from OpenProcess and is not null.
    unsafe {
        CloseHandle(handle);
    }
}

#[cfg(windows)]
fn memory_info_for_handle(handle: *mut std::ffi::c_void, pid: u32) -> Result<Value, String> {
    let mut counters = ProcessMemoryCounters {
        cb: std::mem::size_of::<ProcessMemoryCounters>() as u32,
        ..Default::default()
    };
    // SAFETY: handle is a valid process handle with query access and counters
    // is a properly sized writable buffer.
    let ok = unsafe {
        GetProcessMemoryInfo(
            handle,
            &mut counters,
            std::mem::size_of::<ProcessMemoryCounters>() as u32,
        )
    };
    if ok == 0 {
        return Err(format!(
            "Could not read memory info for process {pid} (Windows error {}).",
            unsafe { GetLastError() }
        ));
    }
    Ok(Value::Dictionary(vec![
        (
            Value::from("working_set"),
            Value::Int(counters.working_set_size as i64),
        ),
        (
            Value::from("peak_working_set"),
            Value::Int(counters.peak_working_set_size as i64),
        ),
        (
            Value::from("pagefile_usage"),
            Value::Int(counters.pagefile_usage as i64),
        ),
        (
            Value::from("peak_pagefile_usage"),
            Value::Int(counters.peak_pagefile_usage as i64),
        ),
        (
            Value::from("page_faults"),
            Value::Int(counters.page_fault_count as i64),
        ),
        (Value::from("pid"), Value::Int(pid as i64)),
    ]))
}

/// Returns the open handle for a PID, preferring a handle registered by
/// `Process.open` and otherwise opening a temporary query/read handle.
#[cfg(windows)]
fn acquire_handle(pid: u32, label: &str) -> Result<(*mut std::ffi::c_void, bool), String> {
    if let Some(id) = opened_track()
        .lock()
        .ok()
        .and_then(|map| map.get(&pid).copied())
    {
        let value = Value::ProcessHandle(id);
        if let Ok(raw) = crate::stdlib::process_memory_raw_handle(&value) {
            return Ok((raw.handle, false));
        }
    }
    let access = PROCESS_QUERY_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ;
    let handle = open_process_handle(pid, access, label)?;
    Ok((handle, true))
}

fn process_api(module: &str, name: &str, a: &[Value]) -> Result<Value, String> {
    let label = format!("{}.{}", module, name);
    match name {
        "list" => {
            arity(&label, a, 0)?;
            Ok(Value::List(
                list_processes()?.into_iter().map(process_value).collect(),
            ))
        }
        "find" | "info" | "exists" => {
            arity(&label, a, 1)?;
            let query = &a[0];
            if !matches!(query, Value::Int(_) | Value::String(_)) {
                return Err(format!("{} expects a process name or PID.", label));
            }
            let all = list_processes()?;
            if name == "find" {
                let Value::String(q) = query else {
                    return Ok(Value::List(
                        all.into_iter()
                            .filter(|p| matches!(query, Value::Int(pid) if p.pid == *pid))
                            .map(process_value)
                            .collect(),
                    ));
                };
                return Ok(Value::List(
                    all.into_iter()
                        .filter(|p| process_names_match(&p.name, q))
                        .map(process_value)
                        .collect(),
                ));
            }
            if name == "exists" {
                return Ok(Value::Bool(all.into_iter().any(|p| match query {
                    Value::Int(pid) => p.pid == *pid,
                    Value::String(q) => process_names_match(&p.name, q),
                    _ => false,
                })));
            }
            let mut matches = all.into_iter().filter(|p| match query {
                Value::Int(pid) => p.pid == *pid,
                Value::String(q) => process_names_match(&p.name, q),
                _ => false,
            });
            match (matches.next(), matches.next()) {
                (None, _) => Err(format!("{} found no matching process.", label)),
                (Some(process), None) => Ok(process_value(process)),
                (Some(_), Some(_)) => Err(format!(
                    "{} matched multiple processes; use find() and select a PID.",
                    label
                )),
            }
        }
        "is_running" => {
            arity(&label, a, 1)?;
            let pid = int(&label, &a[0])?;
            Ok(Value::Bool(list_processes()?.iter().any(|p| p.pid == pid)))
        }
        "start" => {
            if a.is_empty() || a.len() > 2 {
                return Err(
                    "Process.start expects a program path and optional List[String] arguments."
                        .into(),
                );
            }
            let program = string(&label, &a[0])?;
            let mut cmd = std::process::Command::new(program);
            if a.len() == 2 {
                let Value::List(args) = &a[1] else {
                    return Err("Process.start arguments must be a List[String].".into());
                };
                for arg in args {
                    cmd.arg(string(&label, arg)?);
                }
            }
            let child = cmd
                .spawn()
                .map_err(|e| format!("Cannot start process '{}': {}", program, e))?;
            Ok(Value::Int(child.id() as i64))
        }
        "kill" | "suspend" | "resume" => {
            #[cfg(windows)]
            {
                let function = match name {
                    "kill" => "terminate",
                    "suspend" => "suspend",
                    _ => "resume",
                };
                crate::stdlib::windows::call("Windows.Process", function, a)
            }
            #[cfg(not(windows))]
            {
                let _ = a;
                Err(format!("{label} is available only on Windows."))
            }
        }
        "inject_dll" => {
            #[cfg(windows)]
            {
                // Delegate to the full Windows injector so architecture checks,
                // options, and error reporting match Windows.Inject.dll exactly.
                crate::stdlib::windows::call("Windows.Process", "inject_dll", a)
            }
            #[cfg(not(windows))]
            {
                let _ = a;
                Err("Process.inject_dll is available only on Windows.".into())
            }
        }
        "pid" => {
            arity(&label, a, 1)?;
            match &a[0] {
                Value::Int(pid) => {
                    let pid = *pid;
                    let running = list_processes()?.iter().any(|p| p.pid == pid);
                    Ok(if running {
                        Value::Int(pid)
                    } else {
                        Value::None
                    })
                }
                Value::String(name) => {
                    let matches = list_processes()?
                        .into_iter()
                        .filter(|p| process_names_match(&p.name, name))
                        .collect::<Vec<_>>();
                    // Predictable: a PID only when exactly one process matches,
                    // otherwise none. Use pids() to inspect multiple matches.
                    Ok(match matches.len() {
                        1 => Value::Int(matches[0].pid),
                        _ => Value::None,
                    })
                }
                other => Err(format!(
                    "{label} expects a process name (String) or PID (Int), received {}.",
                    other.type_name()
                )),
            }
        }
        "pids" => {
            arity(&label, a, 1)?;
            match &a[0] {
                Value::Int(pid) => {
                    let pid = *pid;
                    let running = list_processes()?.iter().any(|p| p.pid == pid);
                    Ok(Value::List(if running {
                        vec![Value::Int(pid)]
                    } else {
                        Vec::new()
                    }))
                }
                Value::String(name) => {
                    let pids = list_processes()?
                        .into_iter()
                        .filter(|p| process_names_match(&p.name, name))
                        .map(|p| Value::Int(p.pid))
                        .collect();
                    Ok(Value::List(pids))
                }
                other => Err(format!(
                    "{label} expects a process name (String) or PID (Int), received {}.",
                    other.type_name()
                )),
            }
        }
        "open" | "close" | "memory_info" => {
            #[cfg(windows)]
            {
                match name {
                    "open" => {
                        if a.len() != 1 {
                            return Err(format!(
                                "{label} expects 1 argument (a PID, process name, or Process.open result), received {}.",
                                a.len()
                            ));
                        }
                        // Resolve the target to a single PID. A name must match
                        // exactly one process; otherwise we return none rather
                        // than picking one arbitrarily (use pids() to choose).
                        let pid: u32 = match &a[0] {
                            Value::Int(pid) => u32::try_from(*pid)
                                .map_err(|_| format!("{label} PID is out of range."))?,
                            Value::String(name) => {
                                let matches = list_processes()?
                                    .into_iter()
                                    .filter(|p| process_names_match(&p.name, name))
                                    .collect::<Vec<_>>();
                                if matches.len() != 1 {
                                    return Ok(Value::None);
                                }
                                matches[0]
                                    .pid
                                    .try_into()
                                    .map_err(|_| format!("{label} PID is out of range."))?
                            }
                            Value::Dictionary(entries) => {
                                let pid_value = entries
                                    .iter()
                                    .find(|(key, _)| {
                                        key == &Value::from("id") || key == &Value::from("pid")
                                    })
                                    .map(|(_, value)| value);
                                match pid_value {
                                    Some(Value::Int(pid)) => u32::try_from(*pid)
                                        .map_err(|_| format!("{label} PID is out of range."))?,
                                    _ => {
                                        return Err(format!(
                                            "{label} expects a PID, process name, or a process from Process.open."
                                        ));
                                    }
                                }
                            }
                            other => {
                                return Err(format!(
                                    "{label} expects a PID, process name, or a process from Process.open, received {}.",
                                    other.type_name()
                                ));
                            }
                        };
                        let access = PROCESS_CREATE_THREAD
                            | PROCESS_VM_OPERATION
                            | PROCESS_VM_WRITE
                            | PROCESS_VM_READ
                            | PROCESS_QUERY_INFORMATION
                            | PROCESS_QUERY_LIMITED_INFORMATION;
                        let handle = match open_process_handle(pid, access, &label) {
                            Ok(handle) => handle,
                            Err(_) => return Ok(Value::None),
                        };
                        let name_text = list_processes()?
                            .into_iter()
                            .find(|p| p.pid == pid as i64)
                            .map(|p| p.name)
                            .unwrap_or_default();
                        let registered = crate::stdlib::register_windows_process(
                            pid,
                            name_text.clone(),
                            handle,
                        )?;
                        let handle_id = match registered {
                            Value::ProcessHandle(id) => id,
                            _ => unreachable!(),
                        };
                        opened_track()
                            .lock()
                            .map_err(|_| "Process handle tracker unavailable.")?
                            .insert(pid, handle_id);
                        Ok(Value::Dictionary(vec![
                            (Value::from("name"), Value::String(name_text)),
                            (Value::from("id"), Value::Int(pid as i64)),
                            (Value::from("pid"), Value::Int(pid as i64)),
                            (Value::from("running"), Value::Bool(true)),
                            (
                                Value::from("memory_info"),
                                Value::NativeFunction(NativeFunction::new(
                                    "Process",
                                    "memory_info",
                                )),
                            ),
                            (
                                Value::from("close"),
                                Value::NativeFunction(NativeFunction::new("Process", "close")),
                            ),
                        ]))
                    }
                    "close" => {
                        if a.len() != 1 {
                            return Err(format!(
                                "{label} expects 1 argument (a process from Process.open or a PID), received {}.",
                                a.len()
                            ));
                        }
                        if let Some(pid) = resolve_target_pid(&label, &a[0])? {
                            if let Some(id) = opened_track()
                                .lock()
                                .map_err(|_| "Process handle tracker unavailable.")?
                                .remove(&pid)
                            {
                                let _ =
                                    crate::stdlib::close_process_handle(&Value::ProcessHandle(id));
                            }
                        }
                        Ok(Value::None)
                    }
                    "memory_info" => {
                        if a.len() != 1 {
                            return Err(format!(
                                "{label} expects 1 argument (a process from Process.open or a PID), received {}.",
                                a.len()
                            ));
                        }
                        let Some(pid) = resolve_target_pid(&label, &a[0])? else {
                            return Ok(Value::None);
                        };
                        let (handle, temporary) = acquire_handle(pid, &label)?;
                        let result = memory_info_for_handle(handle, pid);
                        if temporary {
                            close_raw_handle(handle);
                        }
                        result
                    }
                    _ => unreachable!(),
                }
            }
            #[cfg(not(windows))]
            {
                let _ = a;
                Err(format!(
                    "{label} is available only on Windows (process handles and memory info)."
                ))
            }
        }
        _ => Err(format!("{} has no function '{}'.", module, name)),
    }
}
fn process_names_match(actual: &str, query: &str) -> bool {
    fn normalize(name: &str) -> &str {
        let base = name.rsplit(['\\', '/']).next().unwrap_or(name);
        if base.len() >= 4 && base[base.len() - 4..].eq_ignore_ascii_case(".exe") {
            &base[..base.len() - 4]
        } else {
            base
        }
    }
    normalize(actual)
        .chars()
        .flat_map(char::to_lowercase)
        .eq(normalize(query).chars().flat_map(char::to_lowercase))
}
struct ProcessInfo {
    pid: i64,
    name: String,
}
fn process_value(p: ProcessInfo) -> Value {
    Value::Dictionary(vec![
        (Value::from("pid"), Value::Int(p.pid)),
        (Value::from("name"), Value::String(p.name)),
        (Value::from("running"), Value::Bool(true)),
    ])
}
#[cfg(windows)]
fn list_processes() -> Result<Vec<ProcessInfo>, String> {
    use std::ffi::c_void;
    use std::mem::{size_of, zeroed};

    const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
    const INVALID_HANDLE_VALUE: *mut c_void = -1_isize as *mut c_void;
    #[repr(C)]
    struct ProcessEntry32W {
        size: u32,
        usage: u32,
        process_id: u32,
        default_heap_id: usize,
        module_id: u32,
        threads: u32,
        parent_process_id: u32,
        base_priority: i32,
        flags: u32,
        exe_file: [u16; 260],
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateToolhelp32Snapshot(flags: u32, process_id: u32) -> *mut c_void;
        fn Process32FirstW(snapshot: *mut c_void, entry: *mut ProcessEntry32W) -> i32;
        fn Process32NextW(snapshot: *mut c_void, entry: *mut ProcessEntry32W) -> i32;
        fn CloseHandle(handle: *mut c_void) -> i32;
        fn GetLastError() -> u32;
    }
    struct Snapshot(*mut c_void);
    impl Drop for Snapshot {
        fn drop(&mut self) {
            // SAFETY: this is a valid snapshot handle created below.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    // SAFETY: Toolhelp snapshot creation takes only scalar flags and a PID.
    let raw = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if raw == INVALID_HANDLE_VALUE || raw.is_null() {
        // SAFETY: GetLastError is thread-local and takes no parameters.
        let code = unsafe { GetLastError() };
        return Err(format!(
            "Cannot create process snapshot (Windows error {}).",
            code
        ));
    }
    let snapshot = Snapshot(raw);
    // SAFETY: zeroed is a valid initial buffer; size is set to the ABI struct size.
    let mut entry: ProcessEntry32W = unsafe { zeroed() };
    entry.size = size_of::<ProcessEntry32W>() as u32;
    // SAFETY: snapshot is valid and entry points to writable storage of the required size.
    if unsafe { Process32FirstW(snapshot.0, &mut entry) } == 0 {
        // ERROR_NO_MORE_FILES is a valid empty snapshot; other failures are reported.
        let code = unsafe { GetLastError() };
        if code == 18 {
            return Ok(Vec::new());
        }
        return Err(format!(
            "Cannot enumerate process snapshot (Windows error {}).",
            code
        ));
    }
    let mut out = Vec::new();
    loop {
        let len = entry
            .exe_file
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(entry.exe_file.len());
        let mut name = String::from_utf16_lossy(&entry.exe_file[..len]);
        if name.len() >= 4 && name[name.len() - 4..].eq_ignore_ascii_case(".exe") {
            name.truncate(name.len() - 4);
        }
        out.push(ProcessInfo {
            pid: entry.process_id as i64,
            name,
        });
        entry.size = size_of::<ProcessEntry32W>() as u32;
        // SAFETY: snapshot remains valid and entry is writable for the full call.
        if unsafe { Process32NextW(snapshot.0, &mut entry) } == 0 {
            let code = unsafe { GetLastError() };
            if code != 18 {
                return Err(format!(
                    "Process enumeration failed (Windows error {}).",
                    code
                ));
            }
            break;
        }
    }
    drop(snapshot);
    Ok(out)
}
#[cfg(unix)]
fn list_processes() -> Result<Vec<ProcessInfo>, String> {
    let output = std::process::Command::new("ps")
        .args(["-e", "-o", "pid=,comm="])
        .output()
        .map_err(|e| format!("Cannot list processes: {}", e))?;
    if !output.status.success() {
        return Err("The ps command failed while listing processes.".into());
    }
    let text = String::from_utf8_lossy(&output.stdout);
    Ok(text
        .lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let pid = parts.next()?.parse().ok()?;
            Some(ProcessInfo {
                pid,
                name: parts.collect::<Vec<_>>().join(" "),
            })
        })
        .collect())
}
#[cfg(not(any(windows, unix)))]
fn list_processes() -> Result<Vec<ProcessInfo>, String> {
    Err("Process listing is unsupported on this operating system.".into())
}
