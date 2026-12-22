use std::collections::HashMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::value::{NativeFunction, Value, normalize_dictionary};

#[path = "stdlib_automation.rs"]
mod stdlib_automation;
#[path = "stdlib_draw.rs"]
mod stdlib_draw;
#[path = "stdlib_memory.rs"]
mod stdlib_memory;

#[path = "stdlib_process_memory.rs"]
mod stdlib_process_memory;

#[path = "stdlib_ext.rs"]
mod stdlib_ext;
#[path = "stdlib_extra.rs"]
mod stdlib_extra;
#[path = "stdlib_media.rs"]
mod stdlib_media;

/// Returns true if `path` names a builtin module, including nested ones such
/// as `"Windows.Process"`. Used to decide whether a dotted call is a module
/// call (receiver not passed to the function) or an object method call
/// (receiver passed as the first argument).
pub fn is_builtin_module_path(path: &str) -> bool {
    static PATHS: std::sync::OnceLock<std::collections::HashSet<String>> =
        std::sync::OnceLock::new();
    PATHS
        .get_or_init(|| collect_module_paths(&builtin_modules()))
        .contains(path)
}

fn collect_module_paths(
    modules: &HashMap<String, HashMap<String, Value>>,
) -> std::collections::HashSet<String> {
    let mut paths = std::collections::HashSet::new();
    for (name, exports) in modules {
        paths.insert(name.clone());
        collect_nested_module_paths(name, exports, &mut paths);
    }
    paths
}

fn collect_nested_module_paths(
    prefix: &str,
    exports: &HashMap<String, Value>,
    paths: &mut std::collections::HashSet<String>,
) {
    for (key, value) in exports {
        let Value::Dictionary(entries) = value else {
            continue;
        };
        let is_module = entries.iter().all(|(_, item)| {
            matches!(
                item,
                Value::NativeFunction(_) | Value::SourceFunction { .. } | Value::Dictionary(_)
            )
        });
        if !is_module {
            continue;
        }
        let path = format!("{prefix}.{key}");
        paths.insert(path.clone());
        let nested: HashMap<String, Value> = entries
            .iter()
            .filter_map(|(key, value)| match key {
                Value::String(name) => Some((name.clone(), value.clone())),
                _ => None,
            })
            .collect();
        collect_nested_module_paths(&path, &nested, paths);
    }
}

pub fn builtin_modules() -> HashMap<String, HashMap<String, Value>> {
    let mut modules = HashMap::new();

    let mut math = module_functions(
        "Math",
        &[
            "abs", "sqrt", "sin", "cos", "tan", "floor", "ceil", "round", "min", "max", "pow",
        ],
    );
    math.insert("pi".into(), Value::Float(std::f64::consts::PI));
    math.insert("e".into(), Value::Float(std::f64::consts::E));
    math.insert("tau".into(), Value::Float(std::f64::consts::TAU));
    modules.insert("Math".into(), math);

    modules.insert(
        "Time".into(),
        module_functions("Time", &["now", "unix", "sleep", "sleep_ms"]),
    );
    modules.insert(
        "Automation".into(),
        module_functions(
            "Automation",
            &[
                "click",
                "move",
                "position",
                "key_press",
                "type_text",
                "scroll",
            ],
        ),
    );
    modules.insert(
        "Draw".into(),
        module_functions(
            "Draw",
            &["rectangle", "circle", "line", "clear", "commands"],
        ),
    );
    modules.insert(
        "Memory".into(),
        module_functions(
            "Memory",
            &[
                "allocate",
                "attach",
                "detach",
                "is_attached",
                "process_info",
                "get_regions",
                "read",
                "write",
                "address",
                "read_at",
                "write_at",
                "free",
                "is_valid",
                "get_info",
                "get_stats",
                "read_bytes",
                "write_bytes",
                "copy",
                "compare",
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
                "read_u8",
                "read_u32",
                "read_u64",
                "read_f32",
                "read_f64",
                "write_u8",
                "write_u32",
                "write_u64",
                "write_f32",
                "write_f64",
            ],
        ),
    );

    modules.insert(
        "String".into(),
        module_functions(
            "String",
            &[
                "upper",
                "lower",
                "trim",
                "contains",
                "starts_with",
                "ends_with",
                "find",
                "count",
                "replace",
                "split",
                "join",
                "lines",
            ],
        ),
    );

    modules.insert(
        "Collections".into(),
        module_functions(
            "Collections",
            &[
                "len",
                "contains",
                "keys",
                "values",
                "get",
                "first",
                "last",
                "index_of",
                "append",
                "insert",
                "remove_at",
                "reverse",
            ],
        ),
    );

    for (module, names) in [
        (
            "Files",
            &[
                "read",
                "read_bytes",
                "read_lines",
                "write",
                "append",
                "write_bytes",
                "exists",
                "size",
                "extension",
                "name",
                "parent",
                "is_file",
                "info",
                "copy",
                "move",
                "rename",
                "delete",
                "create",
            ][..],
        ),
        (
            "Directories",
            &[
                "create",
                "create_all",
                "delete",
                "delete_all",
                "exists",
                "list",
                "current",
                "change",
                "info",
            ][..],
        ),
        (
            "Paths",
            &[
                "join",
                "normalize",
                "absolute",
                "relative",
                "extension",
                "filename",
                "parent",
                "exists",
            ][..],
        ),
        (
            "System",
            &[
                "os",
                "architecture",
                "username",
                "hostname",
                "current_directory",
                "executable_path",
                "home_directory",
                "temporary_directory",
                "environment",
                "set_environment",
                "available_parallelism",
                "args",
            ][..],
        ),
        ("JSON", &["parse", "stringify", "read", "write"][..]),
        (
            "Random",
            &["integer", "float", "boolean", "choice", "shuffle", "seed"][..],
        ),
        (
            "Crypto",
            &["sha256", "sha512", "hmac_sha256", "random_bytes"][..],
        ),
        ("CSV", &["parse", "stringify", "read", "write"][..]),
        ("Logging", &["info", "warning", "error"][..]),
        ("DateTime", &["now", "today", "parse", "format"][..]),
        (
            "Process",
            &[
                "list",
                "find",
                "info",
                "exists",
                "start",
                "is_running",
                "pid",
                "pids",
                "open",
                "close",
                "memory_info",
                "inject_dll",
                "kill",
                "suspend",
                "resume",
            ][..],
        ),
        ("Program", &["list", "find", "info", "exists"][..]),
        ("HTTP", &["get", "post", "download"][..]),
        ("Network", &["resolve"][..]),
        ("Archive", &["list", "extract", "create"][..]),
        (
            "Image",
            &[
                "load",
                "width",
                "height",
                "dimensions",
                "resize",
                "crop",
                "rotate",
                "flip",
                "convert",
                "pixel",
            ][..],
        ),
    ] {
        modules.insert(module.into(), module_functions(module, names));
    }

    modules.insert(
        "UI".into(),
        module_functions(
            "UI",
            &[
                "window",
                "open_url",
                "text",
                "button",
                "input",
                "dropdown",
                "checkbox",
                "slider",
                "image",
                "column",
                "row",
                "container",
                "show",
                "close",
                "value",
                "set_text",
                "set_label",
                "set_value",
                "set_visible",
                "set_enabled",
                "set_style",
                "set_options",
                "remove",
                "theme",
                "canvas",
            ],
        ),
    );

    modules.insert("Windows".into(), windows_module());

    modules
}

fn windows_module() -> HashMap<String, Value> {
    let typed_reads = [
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
    let typed_writes = [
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
    let mut memory_functions = vec![
        "allocate",
        "alloc",
        "free",
        "info",
        "protect",
        "query",
        "read",
        "write",
        "flush",
        "read_string",
        "write_string",
        "read_cstring",
        "write_cstring",
        "read_ascii",
        "write_ascii",
        "regions",
        "scan",
        "scan_one",
    ];
    memory_functions.extend(typed_reads);
    memory_functions.extend(typed_writes);

    let mut module = HashMap::new();
    for (namespace, functions) in [
        (
            "Process",
            &[
                "current_id",
                "current_name",
                "list",
                "find",
                "find_all",
                "info",
                "open",
                "start",
                "close",
                "path",
                "wait",
                "exit_code",
                "terminate",
                "suspend",
                "resume",
                "modules",
                "module_base",
                "export",
                "threads",
                "inject_dll",
                "inject_code",
                "inject_shellcode",
            ][..],
        ),
        ("Inject", &["dll", "shellcode", "code"][..]),
        (
            "Thread",
            &[
                "current_id",
                "open",
                "close",
                "suspend",
                "resume",
                "wait",
                "exit_code",
                "priority",
                "set_priority",
                "context",
                "set_context",
                "create",
                "create_remote",
            ][..],
        ),
        (
            "System",
            &[
                "version",
                "version_info",
                "architecture",
                "processor_count",
                "memory_status",
                "computer_name",
                "username",
                "tick_count",
                "environment",
                "set_environment",
                "is_debugger_present",
                "beep",
            ][..],
        ),
        (
            "Token",
            &[
                "is_admin",
                "is_elevated",
                "enable_privilege",
                "privileges",
                "integrity_level",
                "user",
            ][..],
        ),
        ("Memory", memory_functions.as_slice()),
        (
            "Library",
            &[
                "load",
                "load_ex",
                "has_export",
                "export_info",
                "address",
                "exports",
                "call",
                "unload",
            ][..],
        ),
        (
            "Native",
            &["call", "last_error", "set_last_error", "error_text"][..],
        ),
        (
            "Registry",
            &[
                "read",
                "read_all",
                "write",
                "create_key",
                "delete_value",
                "delete_key",
                "delete_key_empty",
                "exists",
                "value_exists",
                "list_keys",
                "list_values",
            ][..],
        ),
        (
            "Window",
            &[
                "list",
                "find",
                "find_all",
                "info",
                "title",
                "class_name",
                "pid",
                "thread_id",
                "rect",
                "client_rect",
                "visible",
                "enabled",
                "minimized",
                "maximized",
                "valid",
                "show",
                "hide",
                "minimize",
                "maximize",
                "restore",
                "close",
                "focus",
                "activate",
                "move",
                "set_title",
                "text",
                "set_text",
                "send",
                "post",
                "children",
                "foreground",
                "message_box",
                "screen_size",
                "cursor_position",
                "set_cursor_position",
            ][..],
        ),
        ("Clipboard", &["get_text", "set_text"][..]),
    ] {
        let exports = functions
            .iter()
            .map(|name| {
                (
                    Value::from(*name),
                    Value::NativeFunction(NativeFunction::new(
                        format!("Windows.{namespace}"),
                        *name,
                    )),
                )
            })
            .collect();
        module.insert(namespace.into(), Value::Dictionary(exports));
    }
    module
}

fn module_functions(module: &str, names: &[&str]) -> HashMap<String, Value> {
    names
        .iter()
        .map(|name| {
            (
                (*name).to_string(),
                Value::NativeFunction(NativeFunction::new(module, *name)),
            )
        })
        .collect()
}

pub fn call(function: &NativeFunction, arguments: &[Value]) -> Result<Value, String> {
    match function.module.as_str() {
        "Math" => call_math(&function.name, arguments),
        "Time" => call_time(&function.name, arguments),
        "Memory" => stdlib_memory::call(&function.name, arguments),
        "Automation" => stdlib_automation::call(&function.name, arguments),
        "Draw" => stdlib_draw::call(&function.name, arguments),
        module if module.starts_with("Windows.") => {
            #[cfg(windows)]
            {
                crate::stdlib_windows::call(&function.module, &function.name, arguments)
            }
            #[cfg(not(windows))]
            {
                let _ = arguments;
                Err("The Windows API module is available only on Windows.".into())
            }
        }
        "String" => call_string(&function.name, arguments),
        "Collections" => call_collections(&function.name, arguments),

        "Files" | "Directories" | "Paths" | "System" | "JSON" => {
            stdlib_ext::call(&function.module, &function.name, arguments)
        }

        "Random" | "Crypto" | "CSV" | "Logging" | "DateTime" | "Process" | "Program" | "HTTP"
        | "Network" => stdlib_extra::call(&function.module, &function.name, arguments),

        "Archive" | "Image" => stdlib_media::call(&function.module, &function.name, arguments),

        _ => Err(format!(
            "Native module '{}' has no callable implementation.",
            function.module
        )),
    }
}

pub(crate) fn shape_markup(name: &str, args: &[Value]) -> Result<String, String> {
    stdlib_draw::shape_markup(name, args)
}

/// Returns the raw handle and metadata for an attached ProcessHandle. Used by
/// the Windows API module so `Windows.*` and `Memory.*` share process handles.
#[cfg(windows)]
pub(crate) fn process_memory_raw_handle(
    value: &Value,
) -> Result<stdlib_process_memory::RawProcessHandle, String> {
    stdlib_process_memory::raw_process(value)
}

/// Registers an opened Windows process handle in the shared process registry.
#[cfg(windows)]
pub(crate) fn register_windows_process(
    pid: u32,
    name: String,
    handle: *mut std::ffi::c_void,
) -> Result<Value, String> {
    stdlib_process_memory::register_windows_process(pid, name, handle)
}

/// Detaches/closes a ProcessHandle owned by the shared process registry.
pub(crate) fn close_process_handle(value: &Value) -> Result<Value, String> {
    stdlib_process_memory::detach(value)
}

fn call_math(name: &str, arguments: &[Value]) -> Result<Value, String> {
    match name {
        "abs" => {
            expect_arity("Math.abs", arguments, 1)?;
            match &arguments[0] {
                Value::Int(value) => value
                    .checked_abs()
                    .map(Value::Int)
                    .ok_or_else(|| "Math.abs integer result is out of range.".into()),

                Value::Float(value) if value.is_finite() => Ok(Value::Float(value.abs())),

                value => Err(type_error("Math.abs", value)),
            }
        }

        "sqrt" => {
            expect_arity("Math.sqrt", arguments, 1)?;
            let value = finite_number("Math.sqrt", &arguments[0])?;

            if value < 0.0 {
                return Err("Math.sqrt requires a nonnegative value.".into());
            }

            Ok(Value::Float(value.sqrt()))
        }

        "sin" | "cos" | "tan" => {
            expect_arity(&format!("Math.{}", name), arguments, 1)?;
            let value = finite_number(&format!("Math.{}", name), &arguments[0])?;

            let result = match name {
                "sin" => value.sin(),
                "cos" => value.cos(),
                "tan" => value.tan(),
                _ => unreachable!(),
            };

            checked_float(&format!("Math.{}", name), result)
        }

        "floor" | "ceil" | "round" => {
            expect_arity(&format!("Math.{}", name), arguments, 1)?;
            let value = finite_number(&format!("Math.{}", name), &arguments[0])?;

            let result = match name {
                "floor" => value.floor(),
                "ceil" => value.ceil(),
                "round" => value.round(),
                _ => unreachable!(),
            };

            float_to_int(&format!("Math.{}", name), result).map(Value::Int)
        }

        "min" | "max" => {
            expect_arity(&format!("Math.{}", name), arguments, 2)?;

            let left = finite_number(&format!("Math.{}", name), &arguments[0])?;
            let right = finite_number(&format!("Math.{}", name), &arguments[1])?;

            if let (Value::Int(a), Value::Int(b)) = (&arguments[0], &arguments[1]) {
                return Ok(Value::Int(if name == "min" {
                    (*a).min(*b)
                } else {
                    (*a).max(*b)
                }));
            }

            Ok(Value::Float(if name == "min" {
                left.min(right)
            } else {
                left.max(right)
            }))
        }

        "pow" => {
            expect_arity("Math.pow", arguments, 2)?;

            let base = finite_number("Math.pow", &arguments[0])?;
            let exponent = finite_number("Math.pow", &arguments[1])?;

            checked_float("Math.pow", base.powf(exponent))
        }

        _ => Err(format!("Math has no function '{}'.", name)),
    }
}

fn call_time(name: &str, arguments: &[Value]) -> Result<Value, String> {
    match name {
        "now" | "unix" => {
            expect_arity(&format!("Time.{}", name), arguments, 0)?;

            let elapsed = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|_| "System clock is earlier than the Unix epoch.")?;

            if name == "now" {
                Ok(Value::Float(elapsed.as_secs_f64()))
            } else {
                let seconds = i64::try_from(elapsed.as_secs())
                    .map_err(|_| "Unix timestamp is outside the Int range.")?;

                Ok(Value::Int(seconds))
            }
        }

        "sleep" | "sleep_ms" => {
            expect_arity(&format!("Time.{}", name), arguments, 1)?;

            let value = finite_number(&format!("Time.{}", name), &arguments[0])?;

            if value < 0.0 {
                return Err(format!("Time.{} requires a nonnegative duration.", name));
            }

            let seconds = if name == "sleep_ms" {
                value / 1_000.0
            } else {
                value
            };

            let duration = Duration::try_from_secs_f64(seconds)
                .map_err(|_| format!("Time.{} duration is too large.", name))?;

            std::thread::sleep(duration);

            Ok(Value::None)
        }

        _ => Err(format!("Time has no function '{}'.", name)),
    }
}

fn call_string(name: &str, arguments: &[Value]) -> Result<Value, String> {
    match name {
        "upper" | "lower" | "trim" => {
            expect_arity(&format!("String.{}", name), arguments, 1)?;

            let text = expect_string(&format!("String.{}", name), &arguments[0])?;

            let result = match name {
                "upper" => text.to_uppercase(),
                "lower" => text.to_lowercase(),
                "trim" => text.trim().to_string(),
                _ => unreachable!(),
            };

            Ok(Value::String(result))
        }

        "contains" | "starts_with" | "ends_with" => {
            expect_arity(&format!("String.{}", name), arguments, 2)?;

            let text = expect_string(&format!("String.{}", name), &arguments[0])?;
            let search = expect_string(&format!("String.{}", name), &arguments[1])?;

            let result = match name {
                "contains" => text.contains(search),
                "starts_with" => text.starts_with(search),
                "ends_with" => text.ends_with(search),
                _ => unreachable!(),
            };

            Ok(Value::Bool(result))
        }

        "find" => {
            expect_arity("String.find", arguments, 2)?;

            let text = expect_string("String.find", &arguments[0])?;
            let search = expect_string("String.find", &arguments[1])?;

            match text.find(search) {
                Some(byte_index) => {
                    let character_index = text[..byte_index].chars().count();

                    let index = i64::try_from(character_index)
                        .map_err(|_| "String.find result is outside the Int range.")?;

                    Ok(Value::Int(index))
                }

                None => Ok(Value::None),
            }
        }

        "count" => {
            expect_arity("String.count", arguments, 2)?;

            let text = expect_string("String.count", &arguments[0])?;
            let search = expect_string("String.count", &arguments[1])?;

            if search.is_empty() {
                return Err("String.count search text cannot be empty.".into());
            }

            let count = i64::try_from(text.matches(search).count())
                .map_err(|_| "String.count result is outside the Int range.")?;

            Ok(Value::Int(count))
        }

        "lines" => {
            expect_arity("String.lines", arguments, 1)?;

            let text = expect_string("String.lines", &arguments[0])?;

            Ok(Value::List(
                text.lines()
                    .map(|line| Value::String(line.to_string()))
                    .collect(),
            ))
        }

        "replace" => {
            expect_arity("String.replace", arguments, 3)?;

            let text = expect_string("String.replace", &arguments[0])?;
            let from = expect_string("String.replace", &arguments[1])?;
            let to = expect_string("String.replace", &arguments[2])?;

            Ok(Value::String(text.replace(from, to)))
        }

        "split" => {
            expect_arity("String.split", arguments, 2)?;

            let text = expect_string("String.split", &arguments[0])?;
            let separator = expect_string("String.split", &arguments[1])?;

            if separator.is_empty() {
                return Err("String.split separator cannot be empty.".into());
            }

            Ok(Value::List(
                text.split(separator)
                    .map(|part| Value::String(part.to_string()))
                    .collect(),
            ))
        }

        "join" => {
            expect_arity("String.join", arguments, 2)?;

            let separator = expect_string("String.join", &arguments[0])?;

            let Value::List(parts) = &arguments[1] else {
                return Err(format!(
                    "String.join expects a List as its second argument, received {}.",
                    arguments[1].type_name()
                ));
            };

            Ok(Value::String(
                parts
                    .iter()
                    .map(Value::to_string_value)
                    .collect::<Vec<_>>()
                    .join(separator),
            ))
        }

        _ => Err(format!("String has no function '{}'.", name)),
    }
}

// ---------------------------------------------------------
// Collections
// ---------------------------------------------------------

fn call_collections(name: &str, arguments: &[Value]) -> Result<Value, String> {
    match name {
        "len" => {
            expect_arity("Collections.len", arguments, 1)?;

            let length = match &arguments[0] {
                Value::String(value) => value.chars().count(),
                Value::List(values) => values.len(),
                Value::Dictionary(entries) => normalize_dictionary(entries).len(),

                value => {
                    return Err(format!(
                        "Collections.len does not support {} values.",
                        value.type_name()
                    ));
                }
            };

            let length = i64::try_from(length)
                .map_err(|_| "Collections.len result is outside the Int range.")?;

            Ok(Value::Int(length))
        }

        "contains" => {
            expect_arity("Collections.contains", arguments, 2)?;

            let found = match &arguments[0] {
                Value::List(values) => values.iter().any(|value| value == &arguments[1]),

                Value::Dictionary(entries) => entries.iter().any(|(key, _)| key == &arguments[1]),

                value => {
                    return Err(format!(
                        "Collections.contains does not support {} values.",
                        value.type_name()
                    ));
                }
            };

            Ok(Value::Bool(found))
        }

        "keys" | "values" => {
            expect_arity(&format!("Collections.{}", name), arguments, 1)?;

            let Value::Dictionary(entries) = &arguments[0] else {
                return Err(format!(
                    "Collections.{} expects a Dictionary, received {}.",
                    name,
                    arguments[0].type_name()
                ));
            };

            let values = normalize_dictionary(entries)
                .iter()
                .map(|(key, value)| {
                    if name == "keys" {
                        key.clone()
                    } else {
                        value.clone()
                    }
                })
                .collect();

            Ok(Value::List(values))
        }

        "get" => {
            if !(2..=3).contains(&arguments.len()) {
                return Err(format!(
                    "Collections.get expects 2 or 3 arguments but received {}.",
                    arguments.len()
                ));
            }

            let Value::Dictionary(entries) = &arguments[0] else {
                return Err(format!(
                    "Collections.get expects a Dictionary, received {}.",
                    arguments[0].type_name()
                ));
            };

            Ok(entries
                .iter()
                .rev()
                .find(|(key, _)| key == &arguments[1])
                .map(|(_, value)| value.clone())
                .or_else(|| arguments.get(2).cloned())
                .unwrap_or(Value::None))
        }

        "first" | "last" => {
            expect_arity(&format!("Collections.{}", name), arguments, 1)?;

            let values = expect_list(&format!("Collections.{}", name), &arguments[0])?;

            let value = if name == "first" {
                values.first()
            } else {
                values.last()
            };

            Ok(value.cloned().unwrap_or(Value::None))
        }

        "index_of" => {
            expect_arity("Collections.index_of", arguments, 2)?;

            let values = expect_list("Collections.index_of", &arguments[0])?;

            match values.iter().position(|value| value == &arguments[1]) {
                Some(index) => {
                    let index = i64::try_from(index)
                        .map_err(|_| "Collections.index_of result is outside the Int range.")?;

                    Ok(Value::Int(index))
                }

                None => Ok(Value::None),
            }
        }

        "append" => {
            expect_arity("Collections.append", arguments, 2)?;

            let values = expect_list("Collections.append", &arguments[0])?;

            let capacity = values
                .len()
                .checked_add(1)
                .ok_or("Collections.append list is too large.")?;

            let mut result = Vec::with_capacity(capacity);

            result.extend(values.iter().cloned());
            result.push(arguments[1].clone());

            Ok(Value::List(result))
        }

        "insert" => {
            expect_arity("Collections.insert", arguments, 3)?;

            let values = expect_list("Collections.insert", &arguments[0])?;

            let index = expect_list_index("Collections.insert", &arguments[1], values.len(), true)?;

            let capacity = values
                .len()
                .checked_add(1)
                .ok_or("Collections.insert list is too large.")?;

            let mut result = Vec::with_capacity(capacity);

            result.extend(values[..index].iter().cloned());
            result.push(arguments[2].clone());
            result.extend(values[index..].iter().cloned());

            Ok(Value::List(result))
        }

        "remove_at" => {
            expect_arity("Collections.remove_at", arguments, 2)?;

            let values = expect_list("Collections.remove_at", &arguments[0])?;

            let index =
                expect_list_index("Collections.remove_at", &arguments[1], values.len(), false)?;

            let mut result = Vec::with_capacity(values.len() - 1);

            result.extend(values[..index].iter().cloned());
            result.extend(values[index + 1..].iter().cloned());

            Ok(Value::List(result))
        }

        "reverse" => {
            expect_arity("Collections.reverse", arguments, 1)?;

            let values = expect_list("Collections.reverse", &arguments[0])?;

            Ok(Value::List(values.iter().rev().cloned().collect()))
        }

        _ => Err(format!("Collections has no function '{}'.", name)),
    }
}

fn expect_list<'a>(name: &str, value: &'a Value) -> Result<&'a [Value], String> {
    match value {
        Value::List(values) => Ok(values),

        _ => Err(format!(
            "{} expects a List, received {}.",
            name,
            value.type_name()
        )),
    }
}

fn expect_list_index(
    name: &str,
    value: &Value,
    length: usize,
    allow_end: bool,
) -> Result<usize, String> {
    let Value::Int(index) = value else {
        return Err(format!(
            "{} index must be Int, received {}.",
            name,
            value.type_name()
        ));
    };

    let index =
        usize::try_from(*index).map_err(|_| format!("{} index cannot be negative.", name))?;

    if index > length || (!allow_end && index == length) {
        return Err(format!(
            "{} index {} is out of range for a list of length {}.",
            name, index, length
        ));
    }

    Ok(index)
}

// ---------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------

fn expect_arity(name: &str, arguments: &[Value], expected: usize) -> Result<(), String> {
    if arguments.len() == expected {
        Ok(())
    } else {
        Err(format!(
            "{} expects {} argument{} but received {}.",
            name,
            expected,
            if expected == 1 { "" } else { "s" },
            arguments.len()
        ))
    }
}

fn expect_string<'a>(name: &str, value: &'a Value) -> Result<&'a str, String> {
    match value {
        Value::String(value) => Ok(value),

        _ => Err(format!(
            "{} expects String values, received {}.",
            name,
            value.type_name()
        )),
    }
}

fn finite_number(name: &str, value: &Value) -> Result<f64, String> {
    let number = match value {
        Value::Int(value) => *value as f64,
        Value::Float(value) => *value,

        _ => return Err(type_error(name, value)),
    };

    if number.is_finite() {
        Ok(number)
    } else {
        Err(format!("{} requires a finite number.", name))
    }
}

fn float_to_int(name: &str, value: f64) -> Result<i64, String> {
    if value.is_finite() && value >= i64::MIN as f64 && value < 9_223_372_036_854_775_808.0 {
        Ok(value as i64)
    } else {
        Err(format!("{} result is outside the Int range.", name))
    }
}

fn checked_float(name: &str, value: f64) -> Result<Value, String> {
    if value.is_finite() {
        Ok(Value::Float(value))
    } else {
        Err(format!("{} produced a non-finite result.", name))
    }
}

fn type_error(name: &str, value: &Value) -> String {
    format!(
        "{} expects a numeric value, received {}.",
        name,
        value.type_name()
    )
}

// ---------------------------------------------------------
// Tests
// ---------------------------------------------------------

#[cfg(test)]
mod string_tests {
    use super::call_string;
    use crate::value::Value;

    fn string(value: &str) -> Value {
        Value::String(value.to_string())
    }

    #[test]
    fn prefix_and_suffix_checks() {
        assert_eq!(
            call_string("starts_with", &[string("nova language"), string("nova")]).unwrap(),
            Value::Bool(true)
        );

        assert_eq!(
            call_string("ends_with", &[string("nova.nova"), string(".nova")]).unwrap(),
            Value::Bool(true)
        );

        assert_eq!(
            call_string("starts_with", &[string("Nova"), string("nova")]).unwrap(),
            Value::Bool(false)
        );
    }

    #[test]
    fn find_returns_character_index_and_none_when_missing() {
        assert_eq!(
            call_string("find", &[string("café & tea"), string("tea")]).unwrap(),
            Value::Int(7)
        );

        assert_eq!(
            call_string("find", &[string("nova"), string("python")]).unwrap(),
            Value::None
        );
    }

    #[test]
    fn count_uses_non_overlapping_matches() {
        assert_eq!(
            call_string("count", &[string("aaaa"), string("aa")]).unwrap(),
            Value::Int(2)
        );

        assert!(call_string("count", &[string("nova"), string("")]).is_err());
    }

    #[test]
    fn lines_splits_line_endings_and_ignores_final_terminator() {
        assert_eq!(
            call_string("lines", &[string("first\r\nsecond\n")]).unwrap(),
            Value::List(vec![string("first"), string("second")])
        );

        assert_eq!(
            call_string("lines", &[string("")]).unwrap(),
            Value::List(Vec::new())
        );
    }
}

#[cfg(test)]
mod collections_tests {
    use super::{builtin_modules, call_collections};
    use crate::value::Value;

    fn list(values: Vec<Value>) -> Value {
        Value::List(values)
    }

    fn int(value: i64) -> Value {
        Value::Int(value)
    }

    #[test]
    fn collection_functions_are_registered() {
        let modules = builtin_modules();
        let collections = &modules["Collections"];

        for name in [
            "get",
            "first",
            "last",
            "index_of",
            "append",
            "insert",
            "remove_at",
            "reverse",
        ] {
            assert!(collections.contains_key(name), "missing Collections.{name}");
        }
    }

    #[test]
    fn append_returns_a_new_list() {
        let original = list(vec![int(1), int(2)]);

        let result = call_collections("append", &[original.clone(), int(3)]).unwrap();

        assert_eq!(original, list(vec![int(1), int(2)]));
        assert_eq!(result, list(vec![int(1), int(2), int(3)]));
    }

    #[test]
    fn insert_accepts_the_end_position() {
        let source = list(vec![int(1), int(3)]);

        assert_eq!(
            call_collections("insert", &[source, int(1), int(2)]).unwrap(),
            list(vec![int(1), int(2), int(3)])
        );

        assert_eq!(
            call_collections("insert", &[list(vec![int(1)]), int(1), int(2)]).unwrap(),
            list(vec![int(1), int(2)])
        );
    }

    #[test]
    fn remove_at_rejects_invalid_indices() {
        let source = list(vec![int(1), int(2), int(3)]);

        assert_eq!(
            call_collections("remove_at", &[source.clone(), int(1)]).unwrap(),
            list(vec![int(1), int(3)])
        );

        assert!(call_collections("remove_at", &[source.clone(), int(-1)]).is_err());
        assert!(call_collections("remove_at", &[source, int(3)]).is_err());
    }

    #[test]
    fn first_last_and_index_of_handle_empty_or_missing_values() {
        let source = list(vec![int(4), int(8), int(4)]);

        assert_eq!(
            call_collections("first", std::slice::from_ref(&source)).unwrap(),
            int(4)
        );

        assert_eq!(
            call_collections("last", std::slice::from_ref(&source)).unwrap(),
            int(4)
        );

        assert_eq!(
            call_collections("index_of", &[source.clone(), int(8)]).unwrap(),
            int(1)
        );

        assert_eq!(
            call_collections("index_of", &[source, int(99)]).unwrap(),
            Value::None
        );

        assert_eq!(
            call_collections("first", &[list(Vec::new())]).unwrap(),
            Value::None
        );
    }

    #[test]
    fn reverse_returns_a_new_reversed_list() {
        let original = list(vec![int(1), int(2), int(3)]);

        assert_eq!(
            call_collections("reverse", std::slice::from_ref(&original)).unwrap(),
            list(vec![int(3), int(2), int(1)])
        );

        assert_eq!(original, list(vec![int(1), int(2), int(3)]));
    }

    #[test]
    fn dictionary_get_supports_a_default_value() {
        let dictionary = Value::Dictionary(vec![(
            Value::String("name".into()),
            Value::String("Nova".into()),
        )]);

        assert_eq!(
            call_collections("get", &[dictionary.clone(), Value::String("name".into())]).unwrap(),
            Value::String("Nova".into())
        );

        assert_eq!(
            call_collections(
                "get",
                &[
                    dictionary.clone(),
                    Value::String("missing".into()),
                    Value::String("default".into()),
                ],
            )
            .unwrap(),
            Value::String("default".into())
        );

        assert_eq!(
            call_collections("get", &[dictionary, Value::String("missing".into())]).unwrap(),
            Value::None
        );
    }
}
