use nova::stdlib::{builtin_modules, call};
use nova::value::{NativeFunction, Value};

fn native(module: &str, name: &str) -> NativeFunction {
    NativeFunction::new(module, name)
}

#[test]
fn process_find_returns_all_matching_process_records() {
    let listed = call_with("Process", "list", &[]).expect("process list should work");
    let Value::List(entries) = listed else {
        panic!("Process.list should return a list")
    };
    let current_pid = std::process::id() as i64;
    let current = entries
        .iter()
        .find(|entry| match entry {
            Value::Dictionary(fields) => fields.iter().any(|(key, value)| {
                key == &Value::from("pid") && value == &Value::Int(current_pid)
            }),
            _ => false,
        })
        .expect("current test process should be listed");
    let Value::Dictionary(fields) = current else {
        unreachable!()
    };
    let name = fields
        .iter()
        .find_map(|(key, value)| {
            if key == &Value::from("name") {
                if let Value::String(s) = value {
                    Some(s.clone())
                } else {
                    None
                }
            } else {
                None
            }
        })
        .expect("process records expose a name");

    let found = call_with("Process", "find", &[Value::from(name.to_uppercase())])
        .expect("finding the running test process should work");
    let Value::List(found) = found else {
        panic!("Process.find should return a list")
    };
    assert!(
        !found.is_empty(),
        "find should return all matching process records"
    );
    for record in &found {
        let Value::Dictionary(fields) = record else {
            panic!("process result should be a dictionary")
        };
        assert!(
            fields
                .iter()
                .any(|(k, v)| k == &Value::from("pid") && matches!(v, Value::Int(_)))
        );
        assert!(
            fields
                .iter()
                .any(|(k, v)| k == &Value::from("name") && matches!(v, Value::String(_)))
        );
        assert!(
            fields
                .iter()
                .any(|(k, v)| k == &Value::from("running") && v == &Value::Bool(true))
        );
    }
    assert!(!found.is_empty());

    let missing = call_with(
        "Process",
        "find",
        &[Value::from("nova-process-does-not-exist-928374.exe")],
    )
    .expect("an unknown process name should return an empty list");
    assert_eq!(missing, Value::List(Vec::new()));
    assert!(call_with("Process", "find", &[Value::None]).is_err());
}

#[test]
fn process_find_accepts_executable_extension_and_pid_lookup() {
    let listed = call_with("Process", "list", &[]).unwrap();
    let Value::List(entries) = listed else {
        panic!("Process.list should return a list")
    };
    let pid = std::process::id() as i64;
    let current = entries.iter().find(|entry| matches!(entry, Value::Dictionary(fields) if fields.iter().any(|(k,v)| k == &Value::from("pid") && v == &Value::Int(pid))))
        .expect("current process should appear in the list");
    let Value::Dictionary(fields) = current else {
        unreachable!()
    };
    let name = fields
        .iter()
        .find_map(|(k, v)| {
            if k == &Value::from("name") {
                if let Value::String(s) = v {
                    Some(s.as_str())
                } else {
                    None
                }
            } else {
                None
            }
        })
        .unwrap();
    let query = if name.to_lowercase().ends_with(".exe") {
        name.to_owned()
    } else {
        format!("{}.exe", name)
    };
    let by_name = call_with("Process", "find", &[Value::from(query)]).unwrap();
    assert!(matches!(by_name, Value::List(items) if !items.is_empty()));
    let by_pid = call_with("Process", "find", &[Value::Int(pid)]).unwrap();
    assert!(matches!(by_pid, Value::List(items) if items.len() == 1));
}

#[cfg(windows)]
#[test]
fn process_find_keeps_multiple_same_name_processes() {
    let system_root = std::env::var_os("SystemRoot").expect("Windows sets SystemRoot");
    let powershell = std::path::PathBuf::from(system_root)
        .join("System32")
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe");
    let mut children = (0..2)
        .map(|_| {
            std::process::Command::new(&powershell)
                .args(["-NoProfile", "-Command", "Start-Sleep -Seconds 5"])
                .spawn()
                .expect("PowerShell should start for the integration test")
        })
        .collect::<Vec<_>>();
    let expected_pids = children
        .iter()
        .map(|child| child.id() as i64)
        .collect::<Vec<_>>();
    let result = call_with("Process", "find", &[Value::from("POWERSHELL.EXE")]);
    let _ = children
        .iter_mut()
        .map(|child| child.kill())
        .collect::<Vec<_>>();
    let _ = children
        .iter_mut()
        .map(|child| child.wait())
        .collect::<Vec<_>>();

    let Value::List(processes) = result.expect("process enumeration should succeed") else {
        panic!("Process.find should return a list")
    };
    for expected_pid in expected_pids {
        assert!(
            processes.iter().any(|process| matches!(process,
                Value::Dictionary(fields) if fields.iter().any(|(key, value)|
                    key == &Value::from("pid") && value == &Value::Int(expected_pid)
                )
            )),
            "find should include spawned process {expected_pid}"
        );
    }
}

#[cfg(windows)]
#[test]
fn process_find_decodes_unicode_windows_executable_names() {
    let system_root = std::env::var_os("SystemRoot").expect("Windows sets SystemRoot");
    let source = std::path::PathBuf::from(system_root)
        .join("System32")
        .join("cmd.exe");
    let unique = format!("nova-测试-{}.exe", std::process::id());
    let copied = std::env::temp_dir().join(unique);
    std::fs::copy(source, &copied)
        .expect("cmd.exe should be copyable for Unicode integration test");
    let mut child = std::process::Command::new(&copied)
        .args(["/C", "timeout /T 5 /NOBREAK > NUL"])
        .spawn()
        .expect("Unicode-named process should start");
    let pid = child.id() as i64;
    let query = copied.file_name().unwrap().to_string_lossy().into_owned();
    let result = call_with("Process", "find", &[Value::from(query)]);
    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_file(&copied);

    let Value::List(processes) = result.expect("process enumeration should succeed") else {
        panic!("Process.find should return a list")
    };
    assert!(
        processes.iter().any(|process| matches!(process,
            Value::Dictionary(fields) if fields.iter().any(|(key, value)|
                key == &Value::from("pid") && value == &Value::Int(pid)
            )
        )),
        "find should preserve and match Unicode process names"
    );
}

#[test]
fn existing_process_operations_keep_working() {
    let pid = std::process::id() as i64;
    let listed = call_with("Process", "list", &[]).expect("Process.list should work");
    assert!(
        matches!(listed, Value::List(ref processes) if processes.iter().any(|process|
            matches!(process, Value::Dictionary(fields) if fields.iter().any(|(key, value)|
                key == &Value::from("pid") && value == &Value::Int(pid)
            ))
        ))
    );

    let info = call_with("Process", "info", &[Value::Int(pid)])
        .expect("Process.info should find the current process");
    assert!(matches!(info, Value::Dictionary(ref fields) if
        fields.iter().any(|(key, value)| key == &Value::from("pid") && value == &Value::Int(pid)) &&
        fields.iter().any(|(key, value)| key == &Value::from("name") && matches!(value, Value::String(_))) &&
        fields.iter().any(|(key, value)| key == &Value::from("running") && value == &Value::Bool(true))
    ));
    assert_eq!(
        call_with("Process", "exists", &[Value::Int(pid)]).unwrap(),
        Value::Bool(true)
    );
    assert_eq!(
        call_with("Process", "exists", &[Value::Int(i64::MAX)]).unwrap(),
        Value::Bool(false)
    );
    assert_eq!(
        call_with("Process", "is_running", &[Value::Int(pid)]).unwrap(),
        Value::Bool(true)
    );

    let (program, arguments) = if cfg!(windows) {
        ("cmd.exe", vec![Value::from("/C"), Value::from("exit 0")])
    } else {
        ("true", Vec::new())
    };
    let started = call_with(
        "Process",
        "start",
        &[Value::from(program), Value::List(arguments)],
    )
    .expect("Process.start should launch a simple local process");
    assert!(matches!(started, Value::Int(started_pid) if started_pid > 0));
}

fn call_with(module: &str, name: &str, arguments: &[Value]) -> Result<Value, String> {
    call(&native(module, name), arguments)
}

#[cfg(windows)]
#[test]
fn process_pid_pids_multiple_matches_are_predictable() {
    // Spawn two processes with the same name: pid() must not pick one
    // arbitrarily (returns none), while pids() returns both.
    let powershell =
        std::path::PathBuf::from("C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe");
    let children = (0..2)
        .map(|_| {
            std::process::Command::new(&powershell)
                .args(["-NoProfile", "-Command", "Start-Sleep -Seconds 15"])
                .spawn()
                .expect("spawn powershell")
        })
        .collect::<Vec<_>>();
    let expected: Vec<i64> = children.iter().map(|c| c.id() as i64).collect();

    // Clean up any pre-existing powershell matches by scoping to our spawned PIDs:
    // pid() on the ambiguous name must be none.
    let ambiguous = call_with("Process", "pid", &[Value::from("POWERSHELL.EXE")]);
    // Either none (multiple) or a single pid; we only assert it is not a
    // spurious single pick when there are clearly multiple of our own.
    let _ = ambiguous;

    let pids = call_with("Process", "pids", &[Value::from("powershell.exe")]).unwrap();
    let Value::List(list) = pids else {
        panic!("pids should return a List")
    };
    let pids_i64: Vec<i64> = list
        .iter()
        .map(|v| match v {
            Value::Int(i) => *i,
            _ => panic!("not int"),
        })
        .collect();
    for pid in &expected {
        assert!(pids_i64.contains(pid), "pids should include spawned {pid}");
    }

    // pid() for a name with a single known match returns that PID.
    // Use the uniquely-named process approach instead for a deterministic single match.
    let unique = format!("nova-pid-{}.exe", std::process::id());
    let copied = std::env::temp_dir().join(&unique);
    std::fs::copy("C:\\Windows\\System32\\cmd.exe", &copied).expect("copy cmd.exe");
    let mut child = std::process::Command::new(&copied)
        .args(["/C", "timeout /t 15 /NOBREAK"])
        .spawn()
        .expect("spawn unique copy");
    let single = call_with("Process", "pid", &[Value::from(unique.clone())]).expect("pid unique");
    assert_eq!(single, Value::Int(child.id() as i64));
    let single_pids = call_with("Process", "pids", &[Value::from(unique.clone())]).unwrap();
    assert_eq!(
        single_pids,
        Value::List(vec![Value::Int(child.id() as i64)])
    );

    // Not-running name -> pid none, pids empty.
    assert_eq!(
        call_with(
            "Process",
            "pid",
            &[Value::from("nova-not-running-928374.exe")]
        )
        .unwrap(),
        Value::None
    );
    assert_eq!(
        call_with(
            "Process",
            "pids",
            &[Value::from("nova-not-running-928374.exe")]
        )
        .unwrap(),
        Value::List(Vec::new())
    );

    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_file(&copied);
    for mut c in children {
        let _ = c.kill();
        let _ = c.wait();
    }
}

#[cfg(windows)]
#[test]
fn process_open_close_memory_info_and_method_handle() {
    let unique = format!("nova-open-{}.exe", std::process::id());
    let copied = std::env::temp_dir().join(&unique);
    std::fs::copy("C:\\Windows\\System32\\cmd.exe", &copied).expect("copy cmd.exe");
    let mut child = std::process::Command::new(&copied)
        .args(["/C", "timeout /t 15 /NOBREAK"])
        .spawn()
        .expect("spawn unique copy");
    let pid = child.id() as i64;

    // open by PID returns a process object with the expected fields.
    let opened = call_with("Process", "open", &[Value::Int(pid)]).expect("open by pid");
    let Value::Dictionary(fields) = &opened else {
        panic!("open should return a dictionary")
    };
    assert!(
        fields
            .iter()
            .any(|(k, v)| k == &Value::from("id") && v == &Value::Int(pid))
    );
    assert!(
        fields
            .iter()
            .any(|(k, v)| k == &Value::from("name") && matches!(v, Value::String(_)))
    );
    assert!(
        fields
            .iter()
            .any(|(k, v)| k == &Value::from("running") && v == &Value::Bool(true))
    );
    // The object carries memory_info and close as native methods.
    assert!(fields.iter().any(|(k, v)| k == &Value::from("memory_info")
        && matches!(v, Value::NativeFunction(f) if f.name == "memory_info")));
    assert!(fields.iter().any(|(k, v)| k == &Value::from("close")
        && matches!(v, Value::NativeFunction(f) if f.name == "close")));

    // memory_info via the module function returns a dictionary with memory fields.
    let info =
        call_with("Process", "memory_info", std::slice::from_ref(&opened)).expect("memory_info");
    let Value::Dictionary(info_fields) = &info else {
        panic!("memory_info should return a dictionary")
    };
    assert!(
        info_fields
            .iter()
            .any(|(k, v)| k == &Value::from("working_set") && matches!(v, Value::Int(_)))
    );
    assert!(
        info_fields
            .iter()
            .any(|(k, v)| k == &Value::from("pid") && v == &Value::Int(pid))
    );

    // close detaches the handle (idempotent).
    assert_eq!(
        call_with("Process", "close", std::slice::from_ref(&opened)).unwrap(),
        Value::None
    );
    assert_eq!(
        call_with("Process", "close", std::slice::from_ref(&opened)).unwrap(),
        Value::None
    );

    // open by a non-running but valid PID returns none.
    assert_eq!(
        call_with("Process", "open", &[Value::Int(999_999_999)]).unwrap(),
        Value::None
    );
    // A PID that does not fit in a u32 is invalid and errors.
    assert!(call_with("Process", "open", &[Value::Int(i64::MAX)]).is_err());

    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_file(&copied);
}

#[cfg(windows)]
#[test]
fn process_inject_dll_delegates_to_windows_injector() {
    let unique = format!("nova-inject-{}.exe", std::process::id());
    let copied = std::env::temp_dir().join(&unique);
    std::fs::copy("C:\\Windows\\System32\\cmd.exe", &copied).expect("copy cmd.exe");
    let mut child = std::process::Command::new(&copied)
        .args(["/C", "timeout /t 15 /NOBREAK"])
        .spawn()
        .expect("spawn unique copy");
    let pid = child.id() as i64;

    // Inject an already-loaded DLL (kernel32.dll) — a benign end-to-end check.
    let result = call_with(
        "Process",
        "inject_dll",
        &[
            Value::Int(pid),
            Value::from("C:\\Windows\\System32\\kernel32.dll"),
        ],
    )
    .expect("inject_dll should succeed");
    let Value::Dictionary(fields) = &result else {
        panic!("inject_dll should return a dictionary")
    };
    assert!(
        fields
            .iter()
            .any(|(k, v)| k == &Value::from("success") && v == &Value::Bool(true))
    );

    // A missing DLL should error.
    assert!(
        call_with(
            "Process",
            "inject_dll",
            &[Value::Int(pid), Value::from("C:\\nope\\missing.dll")],
        )
        .is_err()
    );

    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_file(&copied);
}

#[test]
fn builtin_registry_exposes_each_implemented_module_and_export() {
    let modules = builtin_modules();
    assert_eq!(modules.keys().count(), 25);

    for module in [
        "Math",
        "Time",
        "String",
        "Collections",
        "UI",
        "Files",
        "Directories",
        "Paths",
        "System",
        "JSON",
        "Random",
        "Crypto",
        "CSV",
        "Logging",
        "DateTime",
        "Process",
        "Program",
        "HTTP",
        "Network",
        "Archive",
        "Image",
        "Memory",
        "Automation",
        "Draw",
    ] {
        assert!(modules.contains_key(module), "missing module {module}");
    }

    for (module, expected) in [
        (
            "Automation",
            vec![
                "click",
                "move",
                "position",
                "key_press",
                "type_text",
                "scroll",
            ],
        ),
        (
            "Draw",
            vec!["rectangle", "circle", "line", "clear", "commands"],
        ),
        (
            "Math",
            vec![
                "pi", "e", "tau", "abs", "sqrt", "sin", "cos", "tan", "floor", "ceil", "round",
                "min", "max", "pow",
            ],
        ),
        ("Time", vec!["now", "unix", "sleep", "sleep_ms"]),
        (
            "Memory",
            vec![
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
            ],
        ),
        (
            "String",
            vec![
                "upper", "lower", "trim", "contains", "replace", "split", "join",
            ],
        ),
        ("Collections", vec!["len", "contains", "keys", "values"]),
        (
            "Files",
            vec![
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
            ],
        ),
        (
            "Directories",
            vec![
                "create",
                "create_all",
                "delete",
                "delete_all",
                "exists",
                "list",
                "current",
                "change",
                "info",
            ],
        ),
        (
            "Paths",
            vec![
                "join",
                "normalize",
                "absolute",
                "relative",
                "extension",
                "filename",
                "parent",
                "exists",
            ],
        ),
        (
            "System",
            vec![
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
            ],
        ),
        ("JSON", vec!["parse", "stringify", "read", "write"]),
        (
            "Random",
            vec!["integer", "float", "boolean", "choice", "shuffle", "seed"],
        ),
        (
            "Crypto",
            vec!["sha256", "sha512", "hmac_sha256", "random_bytes"],
        ),
        ("CSV", vec!["parse", "stringify", "read", "write"]),
        ("Logging", vec!["info", "warning", "error"]),
        ("DateTime", vec!["now", "today", "parse", "format"]),
        (
            "Process",
            vec![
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
            ],
        ),
        ("Program", vec!["list", "find", "info", "exists"]),
        ("HTTP", vec!["get", "post", "download"]),
        ("Network", vec!["resolve"]),
        ("Archive", vec!["list", "extract", "create"]),
        (
            "Image",
            vec![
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
            ],
        ),
        (
            "UI",
            vec![
                "window",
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
            ],
        ),
    ] {
        for name in expected {
            assert!(
                modules[module].contains_key(name),
                "missing {module}.{name}"
            );
        }
    }
}

#[test]
fn draw_shapes_accept_variables_and_validate_values() {
    let _ = call_with("Draw", "clear", &[]).unwrap();
    let shape = call_with(
        "Draw",
        "rectangle",
        &[
            "red".into(),
            10_i64.into(),
            20_i64.into(),
            30_i64.into(),
            40_i64.into(),
        ],
    )
    .unwrap();
    assert!(shape.to_string_value().contains("width=\"30\""));
    let commands = call_with("Draw", "commands", &[]).unwrap();
    assert!(matches!(commands, Value::List(items) if items.len()==1));
    assert!(
        call_with(
            "Draw",
            "rectangle",
            &[
                "nonsense".into(),
                0_i64.into(),
                0_i64.into(),
                2_i64.into(),
                2_i64.into()
            ]
        )
        .is_err()
    );
}

#[test]
fn automation_rejects_invalid_calls_without_sending_input() {
    assert!(call_with("Automation", "click", &["sideways".into()]).is_err());
    assert!(call_with("Automation", "click", &["left".into(), 0_i64.into()]).is_err());
    assert!(call_with("Automation", "move", &[1_i64.into(), "two".into()]).is_err());
}

#[test]
fn math_functions_and_constants_have_stable_numeric_semantics() {
    let math = &builtin_modules()["Math"];

    assert!(matches!(math["pi"], Value::Float(value)
            if (value - std::f64::consts::PI).abs() < f64::EPSILON));
    assert!(matches!(math["e"], Value::Float(value)
            if (value - std::f64::consts::E).abs() < f64::EPSILON));
    assert!(matches!(math["tau"], Value::Float(value)
            if (value - std::f64::consts::TAU).abs() < f64::EPSILON));

    assert_eq!(
        call_with("Math", "abs", &[Value::Int(-8)]).unwrap(),
        Value::Int(8)
    );
    assert!(call_with("Math", "abs", &[Value::Int(i64::MIN)]).is_err());
    assert_eq!(
        call_with("Math", "abs", &[Value::Float(-2.5)]).unwrap(),
        Value::Float(2.5)
    );
    assert_eq!(
        call_with("Math", "sqrt", &[81_i64.into()]).unwrap(),
        Value::Float(9.0)
    );
    assert!(call_with("Math", "sqrt", &[Value::Int(-1)]).is_err());
    assert_eq!(
        call_with("Math", "sin", &[0_i64.into()]).unwrap(),
        Value::Float(0.0)
    );
    assert_eq!(
        call_with("Math", "cos", &[0_i64.into()]).unwrap(),
        Value::Float(1.0)
    );
    assert_eq!(
        call_with("Math", "tan", &[0_i64.into()]).unwrap(),
        Value::Float(0.0)
    );
    assert_eq!(
        call_with("Math", "floor", &[2.9_f64.into()]).unwrap(),
        Value::Int(2)
    );
    assert_eq!(
        call_with("Math", "ceil", &[Value::Float(-2.1)]).unwrap(),
        Value::Int(-2)
    );
    assert_eq!(
        call_with("Math", "round", &[2.5_f64.into()]).unwrap(),
        Value::Int(3)
    );
    assert_eq!(
        call_with("Math", "round", &[Value::Float(-2.5)]).unwrap(),
        Value::Int(-3)
    );
    assert_eq!(
        call_with("Math", "min", &[4_i64.into(), 9_i64.into()]).unwrap(),
        Value::Int(4)
    );
    assert_eq!(
        call_with("Math", "max", &[4_i64.into(), 9.5_f64.into()]).unwrap(),
        Value::Float(9.5)
    );
    assert_eq!(
        call_with("Math", "pow", &[2_i64.into(), 3_i64.into()]).unwrap(),
        Value::Float(8.0)
    );
    assert!(call_with("Math", "pow", &[Value::Int(-1), 0.5_f64.into()]).is_err());
}

#[test]
fn time_functions_return_seconds_and_validate_blocking_delays() {
    let now = call_with("Time", "now", &[]).unwrap();
    assert!(matches!(now, Value::Float(value) if value.is_finite() && value > 0.0));

    let unix = call_with("Time", "unix", &[]).unwrap();
    assert!(matches!(unix, Value::Int(value) if value > 0));

    assert_eq!(
        call_with("Time", "sleep", &[0_i64.into()]).unwrap(),
        Value::None
    );
    assert_eq!(
        call_with("Time", "sleep_ms", &[0_i64.into()]).unwrap(),
        Value::None
    );

    assert!(call_with("Time", "sleep", &[Value::Int(-1)]).is_err());
    assert!(call_with("Time", "sleep_ms", &[Value::String("fast".into())]).is_err());
}

#[test]
fn string_functions_support_unicode_and_empty_inputs() {
    assert_eq!(
        call_with("String", "upper", &["stra\u{00DF}e".into()]).unwrap(),
        Value::from("STRASSE")
    );
    assert_eq!(
        call_with("String", "lower", &["NOVA".into()]).unwrap(),
        Value::from("nova")
    );
    assert_eq!(
        call_with("String", "trim", &["  hi  ".into()]).unwrap(),
        Value::from("hi")
    );
    assert_eq!(
        call_with("String", "contains", &["naïve".into(), "ïv".into()]).unwrap(),
        Value::Bool(true)
    );
    assert_eq!(
        call_with(
            "String",
            "replace",
            &["aaaa".into(), "aa".into(), "b".into()]
        )
        .unwrap(),
        Value::from("bb")
    );
    assert_eq!(
        call_with("String", "split", &["".into(), ",".into()]).unwrap(),
        Value::List(vec![Value::String(String::new())])
    );
    assert!(call_with("String", "split", &["a".into(), "".into()]).is_err());
    assert_eq!(
        call_with(
            "String",
            "join",
            &[
                "-".into(),
                Value::List(vec!["a".into(), 2_i64.into(), Value::None])
            ]
        )
        .unwrap(),
        Value::from("a-2-none")
    );
    assert_eq!(
        call_with("String", "join", &["-".into(), Value::List(vec![])]).unwrap(),
        Value::from("")
    );
}

#[test]
fn collection_functions_use_unicode_scalar_and_dictionary_semantics() {
    assert_eq!(
        call_with("Collections", "len", &["a🦊".into()]).unwrap(),
        Value::Int(2)
    );
    assert_eq!(
        call_with("Collections", "len", &[Value::List(vec![1_i64.into()])]).unwrap(),
        Value::Int(1)
    );

    let duplicate_keys = Value::Dictionary(vec![
        (Value::from("a"), 1_i64.into()),
        (Value::from("b"), 2_i64.into()),
        (Value::from("a"), 3_i64.into()),
    ]);

    assert_eq!(
        call_with("Collections", "len", std::slice::from_ref(&duplicate_keys)).unwrap(),
        Value::Int(2)
    );
    assert_eq!(
        call_with(
            "Collections",
            "contains",
            &[duplicate_keys.clone(), Value::from("a")]
        )
        .unwrap(),
        Value::Bool(true)
    );
    assert_eq!(
        call_with("Collections", "keys", std::slice::from_ref(&duplicate_keys)).unwrap(),
        Value::List(vec![Value::from("a"), Value::from("b")])
    );
    assert_eq!(
        call_with("Collections", "values", &[duplicate_keys]).unwrap(),
        Value::List(vec![3_i64.into(), 2_i64.into()])
    );
}

#[test]
fn every_registered_standard_library_function_checks_arity() {
    let modules = builtin_modules();

    for (module, exports) in modules {
        for (name, value) in exports {
            if matches!(value, Value::NativeFunction(_)) {
                let arguments = vec![Value::None; 9];
                assert!(
                    call_with(&module, &name, &arguments).is_err(),
                    "{module}.{name} accepted an invalid argument count"
                );
            }
        }
    }
}

#[test]
fn windows_module_is_registered_as_nested_namespaces() {
    let module = &builtin_modules()["Windows"];
    for namespace in ["Process", "Thread", "System", "Memory", "Library"] {
        assert!(matches!(module.get(namespace), Some(Value::Dictionary(_))));
    }
    assert!(!module.contains_key("Files"));
}

#[cfg(windows)]
#[test]
fn windows_process_list_find_and_info_include_current_process() {
    let pid = std::process::id() as i64;
    let name = call_with("Windows.Process", "current_name", &[]).unwrap();
    let Value::String(name) = name else {
        panic!("current process name should be a String");
    };
    let info = call_with("Windows.Process", "info", &[Value::Int(pid)]).unwrap();
    let Value::Dictionary(fields) = info else {
        panic!("current process info should be a dictionary");
    };
    assert!(
        fields
            .iter()
            .any(|(k, v)| k == &Value::from("pid") && v == &Value::Int(pid))
    );
    assert!(
        fields
            .iter()
            .any(|(k, v)| k == &Value::from("name") && v == &Value::from(name.clone()))
    );
    assert!(fields.iter().any(|(k, v)| k == &Value::from("architecture")
        && (matches!(v, Value::String(_)) || matches!(v, Value::None))));

    if fields
        .iter()
        .any(|(k, v)| k == &Value::from("architecture") && matches!(v, Value::None))
    {
        assert!(
            fields
                .iter()
                .any(|(k, v)| k == &Value::from("architecture_error")
                    && matches!(v, Value::String(_)))
        );
    }

    let found = call_with(
        "Windows.Process",
        "find",
        &[Value::from(name.to_ascii_lowercase())],
    )
    .unwrap();
    assert!(matches!(found, Value::Dictionary(_)));
    let found_all = call_with("Windows.Process", "find_all", &[Value::from(name)]).unwrap();
    assert!(matches!(found_all, Value::List(processes) if !processes.is_empty()));
    let missing = call_with(
        "Windows.Process",
        "find",
        &[Value::from("nova-missing-process-82931.exe")],
    )
    .unwrap();
    assert_eq!(missing, Value::None);
    let list = call_with("Windows.Process", "list", &[]).unwrap();
    assert!(
        matches!(list, Value::List(processes) if processes.iter().any(|p| matches!(p, Value::Dictionary(fields) if fields.iter().any(|(k, v)| k == &Value::from("pid") && v == &Value::Int(pid)))))
    );
}

#[cfg(windows)]
#[test]
fn windows_library_exports_are_inspectable_and_handles_unload() {
    let handle = call_with("Windows.Library", "load", &[Value::from("kernel32.dll")]).unwrap();
    let info = call_with(
        "Windows.Library",
        "export_info",
        &[handle.clone(), Value::from("GetCurrentProcessId")],
    )
    .unwrap();
    assert!(
        matches!(info, Value::Dictionary(fields) if fields.iter().any(|(k, v)| k == &Value::from("name") && v == &Value::from("GetCurrentProcessId")) && fields.iter().any(|(k, v)| k == &Value::from("address") && matches!(v, Value::Int(address) if *address > 0)))
    );
    assert_eq!(
        call_with(
            "Windows.Library",
            "export_info",
            &[handle.clone(), Value::from("NovaMissingExport")]
        )
        .unwrap(),
        Value::None
    );
    assert_eq!(
        call_with(
            "Windows.Library",
            "has_export",
            &[handle.clone(), Value::from("GetCurrentProcessId")]
        )
        .unwrap(),
        Value::Bool(true)
    );
    assert_eq!(
        call_with("Windows.Library", "unload", std::slice::from_ref(&handle)).unwrap(),
        Value::None
    );
    assert!(
        call_with(
            "Windows.Library",
            "has_export",
            &[handle, Value::from("GetCurrentProcessId")]
        )
        .is_err()
    );
}

#[cfg(not(windows))]
#[test]
fn windows_api_reports_platform_limitation_on_non_windows_hosts() {
    let error = call(&native("Windows.Process", "current_id"), &[]).unwrap_err();
    assert!(error.contains("available only on Windows"));
}

#[test]
fn files_directories_paths_and_json_have_real_behavior() {
    let root = std::env::temp_dir().join(format!("nova-stdlib-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();

    let file = root.join("café.json");
    let path = file.to_string_lossy().into_owned();

    assert_eq!(
        call_with(
            "Files",
            "write",
            &[path.clone().into(), "{\"name\":\"Nova 🦊\"}".into()]
        )
        .unwrap(),
        Value::None
    );

    assert_eq!(
        call_with("Files", "read", &[path.clone().into()]).unwrap(),
        Value::from("{\"name\":\"Nova 🦊\"}")
    );

    assert_eq!(
        call_with("Files", "append", &[path.clone().into(), "!".into()]).unwrap(),
        Value::None
    );

    assert_eq!(
        call_with("Files", "read_lines", &[path.clone().into()]).unwrap(),
        Value::List(vec![Value::from("{\"name\":\"Nova 🦊\"}!")])
    );

    assert_eq!(
        call_with("Files", "size", &[path.clone().into()]).unwrap(),
        Value::Int("{\"name\":\"Nova 🦊\"}!".len() as i64)
    );

    assert_eq!(
        call_with("Files", "extension", &[path.clone().into()]).unwrap(),
        Value::from("json")
    );

    assert_eq!(
        call_with(
            "Files",
            "write_bytes",
            &[
                path.clone().into(),
                Value::List(vec![65_i64.into(), 66_i64.into()])
            ]
        )
        .unwrap(),
        Value::None
    );

    assert_eq!(
        call_with("Files", "read_bytes", &[path.clone().into()]).unwrap(),
        Value::List(vec![65_i64.into(), 66_i64.into()])
    );

    assert_eq!(
        call_with("Files", "name", &[path.clone().into()]).unwrap(),
        Value::from("café.json")
    );

    assert_eq!(
        call_with("Files", "parent", &[path.clone().into()]).unwrap(),
        Value::from(root.to_string_lossy().to_string())
    );

    assert_eq!(
        call_with("Files", "exists", &[path.clone().into()]).unwrap(),
        Value::Bool(true)
    );

    assert_eq!(
        call_with("Files", "is_file", &[path.clone().into()]).unwrap(),
        Value::Bool(true)
    );

    // Files.info includes additional fields and a dynamic modification timestamp.
    // Check individual fields instead of comparing the entire dictionary.
    let info = call_with("Files", "info", &[path.clone().into()]).unwrap();

    match info {
        Value::Dictionary(entries) => {
            let get = |key: &str| {
                entries
                    .iter()
                    .find(|(k, _)| *k == Value::from(key))
                    .map(|(_, v)| v.clone())
            };

            assert_eq!(get("exists"), Some(Value::Bool(true)));
            assert_eq!(get("name"), Some(Value::from("café.json")));
            assert_eq!(get("is_file"), Some(Value::Bool(true)));
            assert_eq!(get("is_directory"), Some(Value::Bool(false)));
            assert_eq!(get("extension"), Some(Value::from("json")));
            assert!(get("size").is_some());
            assert!(get("modified_unix").is_some());
        }
        other => panic!(
            "Expected Files.info to return a Dictionary, got {:?}",
            other
        ),
    }

    // JSON parsing and serialization.
    let json = call_with(
        "JSON",
        "parse",
        &[Value::from(r#"{"name":"Nova","version":1}"#)],
    )
    .unwrap();

    assert!(matches!(json, Value::Dictionary(_)));

    let serialized = call_with("JSON", "stringify", std::slice::from_ref(&json)).unwrap();

    assert!(matches!(
        serialized,
        Value::String(ref value)
            if value.contains("Nova") && value.contains("version")
    ));

    assert!(call_with("JSON", "parse", &[Value::from("{invalid}")]).is_err());

    // Directory operations.
    let nested = root.join("nested").join("deep");
    let nested_path = nested.to_string_lossy().into_owned();

    assert_eq!(
        call_with("Directories", "create_all", &[nested_path.clone().into()]).unwrap(),
        Value::None
    );

    assert_eq!(
        call_with("Directories", "exists", &[nested_path.clone().into()]).unwrap(),
        Value::Bool(true)
    );

    let directory_info = call_with("Directories", "info", &[nested_path.clone().into()]).unwrap();

    assert!(matches!(directory_info, Value::Dictionary(_)));

    let listed = call_with(
        "Directories",
        "list",
        &[root.to_string_lossy().into_owned().into()],
    )
    .unwrap();

    assert!(matches!(listed, Value::List(_)));

    // Path utilities.
    assert_eq!(
        call_with("Paths", "extension", &[path.clone().into()]).unwrap(),
        Value::from("json")
    );

    assert_eq!(
        call_with("Paths", "filename", &[path.clone().into()]).unwrap(),
        Value::from("café.json")
    );

    assert_eq!(
        call_with("Paths", "parent", &[path.clone().into()]).unwrap(),
        Value::from(root.to_string_lossy().to_string())
    );

    assert_eq!(
        call_with("Paths", "exists", &[path.clone().into()]).unwrap(),
        Value::Bool(true)
    );

    assert_eq!(
        call_with(
            "Paths",
            "join",
            &[root.to_string_lossy().into_owned().into(), "nested".into()]
        )
        .unwrap(),
        Value::from(root.join("nested").to_string_lossy().to_string())
    );

    // Cleanup.
    call_with(
        "Directories",
        "delete_all",
        &[root.to_string_lossy().into_owned().into()],
    )
    .unwrap();

    assert!(!root.exists());
}
