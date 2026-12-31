#![cfg(windows)]
//! Integration tests for the extended Windows API surface.

use nova::stdlib::{builtin_modules, call};
use nova::value::{NativeFunction, Value};

fn try_call(module: &str, name: &str, args: &[Value]) -> Result<Value, String> {
    call(&NativeFunction::new(module, name), args)
}

fn call_ok(module: &str, name: &str, args: &[Value]) -> Value {
    try_call(module, name, args).unwrap_or_else(|error| panic!("{module}.{name} failed: {error}"))
}

fn fields(value: &Value) -> &[(Value, Value)] {
    match value {
        Value::Dictionary(fields) => fields,
        other => panic!("expected Dictionary, received {}", other.type_name()),
    }
}

fn field<'a>(value: &'a Value, key: &str) -> &'a Value {
    fields(value)
        .iter()
        .find_map(|(name, item)| (name == &Value::from(key)).then_some(item))
        .unwrap_or_else(|| panic!("missing dictionary field '{key}' in {value}"))
}

fn int_field(value: &Value, key: &str) -> i64 {
    match field(value, key) {
        Value::Int(number) => *number,
        other => panic!(
            "field '{key}' should be Int, received {}",
            other.type_name()
        ),
    }
}

fn str_field(value: &Value, key: &str) -> String {
    match field(value, key) {
        Value::String(text) => text.clone(),
        other => panic!(
            "field '{key}' should be String, received {}",
            other.type_name()
        ),
    }
}

fn bool_field(value: &Value, key: &str) -> bool {
    match field(value, key) {
        Value::Bool(flag) => *flag,
        other => panic!(
            "field '{key}' should be Bool, received {}",
            other.type_name()
        ),
    }
}

fn list(value: &Value) -> &[Value] {
    match value {
        Value::List(items) => items,
        other => panic!("expected List, received {}", other.type_name()),
    }
}

fn as_int(value: &Value) -> i64 {
    match value {
        Value::Int(number) => *number,
        other => panic!("expected Int, received {}", other.type_name()),
    }
}

fn as_string(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => panic!("expected String, received {}", other.type_name()),
    }
}

// ---------------------------------------------------------------------------
// Registration
// ---------------------------------------------------------------------------

#[test]
fn windows_registers_every_namespace_and_function_with_arity_checks() {
    let windows = &builtin_modules()["Windows"];
    let namespaces = [
        "Process",
        "Inject",
        "Thread",
        "System",
        "Memory",
        "Library",
        "Native",
        "Token",
        "Registry",
        "Window",
        "Clipboard",
    ];
    for namespace in namespaces {
        let Some(Value::Dictionary(functions)) = windows.get(namespace) else {
            panic!("Windows.{namespace} should be a Dictionary");
        };
        let mut checked = 0usize;
        for (name, value) in functions {
            let Value::String(name) = name else {
                panic!("namespace keys should be Strings");
            };
            let Value::NativeFunction(function) = value else {
                panic!("Windows.{namespace}.{name} should be a NativeFunction");
            };
            assert_eq!(function.module, format!("Windows.{namespace}"));
            assert_eq!(function.name, *name);

            let wrong = vec![Value::None; 9];
            let error = try_call(&function.module, &function.name, &wrong)
                .expect_err("wrong arity must fail");
            assert!(
                !error.contains("has no function"),
                "Windows.{namespace}.{name} is missing from the dispatcher: {error}"
            );
            checked += 1;
        }
        assert!(checked > 0, "Windows.{namespace} should expose functions");
    }
    assert!(!windows.contains_key("Files"));
}

// ---------------------------------------------------------------------------
// System
// ---------------------------------------------------------------------------

#[test]
fn windows_system_reports_versions_and_machine_information() {
    let version = as_string(&call_ok("Windows.System", "version", &[]));
    let parts: Vec<&str> = version.split('.').collect();
    assert_eq!(parts.len(), 3, "unexpected version string {version}");
    assert!(parts.iter().all(|part| part.parse::<u32>().is_ok()));

    let info = call_ok("Windows.System", "version_info", &[]);
    assert!(int_field(&info, "major") >= 1);
    assert!(int_field(&info, "build") > 0);
    assert_eq!(str_field(&info, "version"), version);
    assert!(matches!(field(&info, "service_pack"), Value::String(_)));
    assert!(matches!(field(&info, "platform"), Value::Int(_)));

    let architecture = as_string(&call_ok("Windows.System", "architecture", &[]));
    assert!(
        ["x86", "x86_64", "ARM", "ARM64"].contains(&architecture.as_str()),
        "unexpected architecture {architecture}"
    );
    assert!(as_int(&call_ok("Windows.System", "processor_count", &[])) > 0);

    let memory = call_ok("Windows.System", "memory_status", &[]);
    let total = int_field(&memory, "total_physical");
    let available = int_field(&memory, "available_physical");
    assert!(total > 0);
    assert!(available > 0 && available <= total);
    let load = int_field(&memory, "memory_load");
    assert!((0..=100).contains(&load));
    assert!(int_field(&memory, "total_virtual") >= total);
    assert!(int_field(&memory, "total_page_file") > 0);

    assert!(!as_string(&call_ok("Windows.System", "computer_name", &[])).is_empty());
    assert!(!as_string(&call_ok("Windows.System", "username", &[])).is_empty());
    assert!(as_int(&call_ok("Windows.System", "tick_count", &[])) > 0);
    assert!(matches!(
        call_ok("Windows.System", "is_debugger_present", &[]),
        Value::Bool(_)
    ));

    let path = call_ok("Windows.System", "environment", &[Value::from("PATH")]);
    assert!(matches!(path, Value::String(ref text) if !text.is_empty()));
    assert_eq!(
        call_ok(
            "Windows.System",
            "environment",
            &[Value::from("NOVA_MISSING_VARIABLE_82931")]
        ),
        Value::None
    );
    let all = call_ok("Windows.System", "environment", &[]);
    assert!(fields(&all).len() > 3);
    assert_eq!(
        all,
        call_ok("Windows.System", "environment", &[Value::None])
    );

    let name = format!("NOVA_TEST_VAR_{}", std::process::id());
    call_ok(
        "Windows.System",
        "set_environment",
        &[Value::from(name.as_str()), Value::from("hello")],
    );
    assert_eq!(
        std::env::var(&name).as_deref(),
        Ok("hello"),
        "set_environment should update the process environment"
    );
    call_ok(
        "Windows.System",
        "set_environment",
        &[Value::from(name.as_str()), Value::None],
    );
    assert!(std::env::var_os(&name).is_none());
    assert!(try_call("Windows.System", "environment", &[Value::from("BAD=NAME")]).is_err());
}

#[test]
fn windows_token_reports_user_privileges_and_integrity() {
    assert!(matches!(
        call_ok("Windows.Token", "is_admin", &[]),
        Value::Bool(_)
    ));
    assert!(matches!(
        call_ok("Windows.Token", "is_elevated", &[]),
        Value::Bool(_)
    ));

    let privileges = call_ok("Windows.Token", "privileges", &[]);
    let entries = list(&privileges);
    assert!(!entries.is_empty());
    for entry in entries {
        assert!(matches!(field(entry, "name"), Value::String(_)));
        assert!(matches!(field(entry, "attributes"), Value::Int(_)));
        assert!(matches!(field(entry, "enabled"), Value::Bool(_)));
        assert!(matches!(field(entry, "enabled_by_default"), Value::Bool(_)));
        assert!(matches!(field(entry, "used_for_access"), Value::Bool(_)));
    }

    let integrity = call_ok("Windows.Token", "integrity_level", &[]);
    let level = str_field(&integrity, "level");
    assert!(!level.is_empty());
    let sid = str_field(&integrity, "sid");
    assert!(sid.starts_with("S-1-16-"), "unexpected integrity SID {sid}");

    let user = call_ok("Windows.Token", "user", &[]);
    assert!(!str_field(&user, "name").is_empty());
    assert!(str_field(&user, "sid").starts_with("S-1-"));
    assert_eq!(str_field(&user, "type"), "user");

    // Looking up a bogus privilege must fail without touching any state.
    assert!(
        try_call(
            "Windows.Token",
            "enable_privilege",
            &[Value::from("SeNovaNonexistentPrivilege")]
        )
        .is_err()
    );
}

// ---------------------------------------------------------------------------
// Library / Native
// ---------------------------------------------------------------------------

#[test]
fn windows_library_lists_exports_and_calls_them() {
    let handle = call_ok("Windows.Library", "load", &[Value::from("kernel32.dll")]);
    let exports = call_ok("Windows.Library", "exports", std::slice::from_ref(&handle));
    let entries = list(&exports);
    assert!(entries.len() > 100);
    let create_file = entries
        .iter()
        .find(|entry| str_field(entry, "name") == "CreateFileW")
        .expect("kernel32 should export CreateFileW");
    assert!(int_field(create_file, "address") > 0);
    assert!(int_field(create_file, "ordinal") > 0);
    assert!(matches!(
        field(create_file, "forwarder"),
        Value::None | Value::String(_)
    ));

    let pid = std::process::id() as i64;
    let current = call_ok(
        "Windows.Library",
        "call",
        &[
            handle.clone(),
            Value::from("GetCurrentProcessId"),
            Value::from("uint()"),
            Value::List(vec![]),
        ],
    );
    assert_eq!(current, Value::Int(pid));

    let length = call_ok(
        "Windows.Library",
        "call",
        &[
            handle.clone(),
            Value::from("lstrlenW"),
            Value::from("int(wstr)"),
            Value::List(vec![Value::from("héllo")]),
        ],
    );
    assert_eq!(length, Value::Int(5));

    let ascii = call_ok(
        "Windows.Library",
        "call",
        &[
            handle.clone(),
            Value::from("lstrlenA"),
            Value::from("int(cstr)"),
            Value::List(vec![Value::from("hello")]),
        ],
    );
    assert_eq!(ascii, Value::Int(5));

    let address = call_ok(
        "Windows.Library",
        "address",
        &[handle.clone(), Value::from("GetCurrentProcessId")],
    );
    assert!(as_int(&address) > 0);
    assert_eq!(
        call_ok(
            "Windows.Library",
            "address",
            &[handle.clone(), Value::from("NovaMissingExport")]
        ),
        Value::None
    );
    assert_eq!(
        call_ok("Windows.Library", "unload", std::slice::from_ref(&handle)),
        Value::None
    );

    let second = call_ok(
        "Windows.Library",
        "load_ex",
        &[Value::from("kernel32.dll"), Value::from("altered")],
    );
    assert!(matches!(second, Value::Int(_)));
    call_ok("Windows.Library", "unload", &[second]);

    assert!(
        try_call(
            "Windows.Library",
            "load",
            &[Value::from("nova-missing-library-82931.dll")]
        )
        .is_err()
    );
}

#[test]
fn windows_native_calls_arbitrary_functions_and_tracks_last_error() {
    let handle = call_ok("Windows.Library", "load", &[Value::from("kernel32.dll")]);
    let tick_address = call_ok(
        "Windows.Library",
        "address",
        &[handle.clone(), Value::from("GetTickCount64")],
    );
    let ticks = call_ok(
        "Windows.Native",
        "call",
        &[tick_address, Value::from("uint64()"), Value::List(vec![])],
    );
    assert!(as_int(&ticks) > 0);

    let pid_address = call_ok(
        "Windows.Library",
        "address",
        &[handle.clone(), Value::from("GetCurrentProcessId")],
    );
    assert_eq!(
        call_ok(
            "Windows.Native",
            "call",
            &[
                pid_address.clone(),
                Value::from("uint()"),
                Value::List(vec![])
            ]
        ),
        Value::Int(std::process::id() as i64)
    );

    // MulDiv is a pure integer helper exported by kernel32 (rounds to nearest).
    let mul_div = call_ok(
        "Windows.Library",
        "call",
        &[
            handle.clone(),
            Value::from("MulDiv"),
            Value::from("int(int, int, int)"),
            Value::List(vec![Value::Int(7), Value::Int(3), Value::Int(2)]),
        ],
    );
    assert_eq!(mul_div, Value::Int(11));

    call_ok("Windows.Native", "set_last_error", &[Value::Int(1234)]);
    assert_eq!(
        call_ok("Windows.Native", "last_error", &[]),
        Value::Int(1234)
    );
    let text = as_string(&call_ok("Windows.Native", "error_text", &[Value::Int(2)]));
    assert!(text.to_ascii_lowercase().contains("cannot find the file"));
    assert_eq!(
        call_ok("Windows.Native", "error_text", &[Value::Int(0)]),
        Value::from("The operation completed successfully")
    );

    for bad in [
        "nonsense()",
        "int(",
        "int(nope)",
        "int(int,)",
        "int(int) trailing",
    ] {
        assert!(
            try_call(
                "Windows.Native",
                "call",
                &[pid_address.clone(), Value::from(bad), Value::List(vec![])]
            )
            .is_err(),
            "signature {bad:?} should be rejected"
        );
    }
    assert!(
        try_call(
            "Windows.Native",
            "call",
            &[pid_address, Value::from("int()"), Value::from("not a list")]
        )
        .is_err()
    );
    call_ok("Windows.Library", "unload", &[handle]);
}

// ---------------------------------------------------------------------------
// Memory
// ---------------------------------------------------------------------------

#[test]
fn windows_memory_legacy_allocation_and_local_access() {
    let allocated = call_ok("Windows.Memory", "allocate", &[Value::Int(4096)]);
    assert!(int_field(&allocated, "handle") > 0);
    assert_eq!(int_field(&allocated, "size"), 4096);
    let address = field(&allocated, "address").clone();
    let address_int = as_int(&address);
    assert!(address_int > 0);

    call_ok(
        "Windows.Memory",
        "write_u32",
        &[address.clone(), Value::Int(0x1122_3344)],
    );
    assert_eq!(
        call_ok("Windows.Memory", "read_u32", std::slice::from_ref(&address)),
        Value::Int(0x1122_3344)
    );
    call_ok(
        "Windows.Memory",
        "write_int32",
        &[address.clone(), Value::Int(-123_456)],
    );
    assert_eq!(
        call_ok(
            "Windows.Memory",
            "read_int32",
            std::slice::from_ref(&address)
        ),
        Value::Int(-123_456)
    );
    call_ok(
        "Windows.Memory",
        "write_f64",
        &[address.clone(), Value::Float(3.25)],
    );
    assert_eq!(
        call_ok("Windows.Memory", "read_f64", std::slice::from_ref(&address)),
        Value::Float(3.25)
    );

    let bytes = Value::List((0u8..8).map(|byte| Value::Int(byte as i64)).collect());
    call_ok(
        "Windows.Memory",
        "write",
        &[Value::Int(address_int + 32), bytes.clone()],
    );
    assert_eq!(
        call_ok(
            "Windows.Memory",
            "read",
            &[Value::Int(address_int + 32), Value::Int(8)]
        ),
        bytes
    );

    let mut offset = 64;
    let wide_len = call_ok(
        "Windows.Memory",
        "write_string",
        &[Value::Int(address_int + offset), Value::from("héllo 世界")],
    );
    assert!(as_int(&wide_len) >= 16);
    assert_eq!(
        call_ok(
            "Windows.Memory",
            "read_string",
            &[Value::Int(address_int + offset)]
        ),
        Value::from("héllo 世界")
    );
    offset += as_int(&wide_len) + 2;
    call_ok(
        "Windows.Memory",
        "write_cstring",
        &[Value::Int(address_int + offset), Value::from("ascii text")],
    );
    assert_eq!(
        call_ok(
            "Windows.Memory",
            "read_cstring",
            &[Value::Int(address_int + offset)]
        ),
        Value::from("ascii text")
    );

    let queried = call_ok("Windows.Memory", "query", &[Value::Int(address_int)]);
    assert_eq!(str_field(&queried, "state"), "commit");
    assert_eq!(str_field(&queried, "kind"), "private");
    assert!(bool_field(&queried, "readable"));
    assert!(bool_field(&queried, "writable"));
    assert!(!bool_field(&queried, "executable"));
    assert!(int_field(&queried, "size") >= 4096);
    assert!(int_field(&queried, "protect") & 0xFF == 0x04);

    let regions = call_ok("Windows.Memory", "regions", &[]);
    assert!(
        list(&regions)
            .iter()
            .any(|region| int_field(region, "base") == address_int),
        "regions() should include the fresh allocation"
    );
    let filtered = call_ok(
        "Windows.Memory",
        "regions",
        &[Value::Dictionary(vec![(
            "anonymous".into(),
            Value::Bool(true),
        )])],
    );
    assert!(
        list(&filtered)
            .iter()
            .any(|region| int_field(region, "base") == address_int)
    );

    let old = call_ok(
        "Windows.Memory",
        "protect",
        &[
            Value::Int(address_int),
            Value::Int(4096),
            Value::from("read"),
        ],
    );
    assert!(as_int(&old) & 0xFF == 0x04);
    let after = call_ok("Windows.Memory", "query", &[Value::Int(address_int)]);
    assert_eq!(int_field(&after, "protect") & 0xFF, 0x02);
    assert!(!bool_field(&after, "writable"));
    // The page is now read-only, so writing to it must fail.
    assert!(
        try_call(
            "Windows.Memory",
            "write_u32",
            &[Value::Int(address_int), Value::Int(1)]
        )
        .is_err()
    );
    call_ok(
        "Windows.Memory",
        "protect",
        &[
            Value::Int(address_int),
            Value::Int(4096),
            Value::from("readwrite"),
        ],
    );
    let after = call_ok("Windows.Memory", "query", &[Value::Int(address_int)]);
    assert_eq!(int_field(&after, "protect") & 0xFF, 0x04);
    assert!(bool_field(&after, "writable"));

    call_ok(
        "Windows.Memory",
        "flush",
        &[Value::Int(address_int), Value::Int(4096)],
    );
    call_ok("Windows.Memory", "free", &[allocated]);
    assert!(try_call("Windows.Memory", "free", &[Value::Int(address_int)]).is_err());
}

#[test]
fn windows_memory_remote_access_regions_and_scan() {
    let pid = std::process::id() as i64;
    let process = call_ok("Windows.Process", "open", &[Value::Int(pid)]);
    assert!(matches!(process, Value::ProcessHandle(_)));

    let region = call_ok(
        "Windows.Memory",
        "alloc",
        &[process.clone(), Value::Int(8192)],
    );
    let region_address = as_int(&region);
    assert!(region_address > 0);

    let magic: [u8; 8] = [0xDE, 0xAD, 0xBE, 0xEF, 0x13, 0x37, 0x42, 0x99];
    let magic_list = Value::List(magic.iter().map(|byte| Value::Int(*byte as i64)).collect());
    call_ok(
        "Windows.Memory",
        "write",
        &[process.clone(), Value::Int(region_address + 64), magic_list],
    );
    assert_eq!(
        call_ok(
            "Windows.Memory",
            "read",
            &[
                process.clone(),
                Value::Int(region_address + 64),
                Value::Int(8)
            ]
        ),
        Value::List(magic.iter().map(|byte| Value::Int(*byte as i64)).collect())
    );

    call_ok(
        "Windows.Memory",
        "write_u32",
        &[
            process.clone(),
            Value::Int(region_address),
            Value::Int(0xABCD_0123),
        ],
    );
    assert_eq!(
        call_ok(
            "Windows.Memory",
            "read_u32",
            &[process.clone(), Value::Int(region_address)]
        ),
        Value::Int(0xABCD_0123)
    );

    let text_address = region_address + 1024;
    call_ok(
        "Windows.Memory",
        "write_string",
        &[
            process.clone(),
            Value::Int(text_address),
            Value::from("remote ✓"),
        ],
    );
    assert_eq!(
        call_ok(
            "Windows.Memory",
            "read_string",
            &[process.clone(), Value::Int(text_address)]
        ),
        Value::from("remote ✓")
    );

    let queried = call_ok(
        "Windows.Memory",
        "query",
        &[process.clone(), Value::Int(region_address)],
    );
    assert_eq!(str_field(&queried, "state"), "commit");
    assert!(int_field(&queried, "size") >= 8192);

    let regions = call_ok(
        "Windows.Memory",
        "regions",
        &[
            process.clone(),
            Value::Dictionary(vec![
                ("writable".into(), Value::Bool(true)),
                ("anonymous".into(), Value::Bool(true)),
            ]),
        ],
    );
    assert!(
        list(&regions)
            .iter()
            .any(|item| int_field(item, "base") == region_address)
    );

    let scanned = call_ok(
        "Windows.Memory",
        "scan",
        &[
            process.clone(),
            Value::from("DE AD BE EF 13 37 42 99"),
            Value::Dictionary(vec![
                ("start".into(), Value::Int(region_address)),
                ("size".into(), Value::Int(8192)),
                ("limit".into(), Value::Int(8)),
            ]),
        ],
    );
    let addresses: Vec<i64> = list(&scanned).iter().map(as_int).collect();
    assert!(
        addresses.contains(&(region_address + 64)),
        "scan results: {addresses:?}"
    );

    let wildcard = call_ok(
        "Windows.Memory",
        "scan_one",
        &[
            process.clone(),
            Value::List(vec![
                Value::Int(0xDE),
                Value::Int(0xAD),
                Value::from("??"),
                Value::Int(0xEF),
            ]),
            Value::Dictionary(vec![
                ("start".into(), Value::Int(region_address)),
                ("size".into(), Value::Int(8192)),
            ]),
        ],
    );
    assert_eq!(wildcard, Value::Int(region_address + 64));

    let missing = call_ok(
        "Windows.Memory",
        "scan_one",
        &[
            process.clone(),
            Value::from("01 02 03 04 05 06 07 08 09 0A 0B 0C"),
            Value::Dictionary(vec![
                ("start".into(), Value::Int(region_address)),
                ("size".into(), Value::Int(8192)),
            ]),
        ],
    );
    assert_eq!(missing, Value::None);

    // Module-scoped scan should not fail for the main executable.
    let current_name = as_string(&call_ok("Windows.Process", "current_name", &[]));
    let module_scan = call_ok(
        "Windows.Memory",
        "scan",
        &[
            process.clone(),
            Value::from("4D 5A"),
            Value::Dictionary(vec![
                ("module".into(), Value::from(current_name.as_str())),
                ("limit".into(), Value::Int(4)),
            ]),
        ],
    );
    assert!(
        !list(&module_scan).is_empty(),
        "MZ header should be found in the main module"
    );

    call_ok(
        "Windows.Memory",
        "protect",
        &[
            process.clone(),
            Value::Int(region_address),
            Value::Int(8192),
            Value::from("execute_readwrite"),
        ],
    );
    call_ok(
        "Windows.Memory",
        "flush",
        &[
            process.clone(),
            Value::Int(region_address),
            Value::Int(8192),
        ],
    );
    call_ok(
        "Windows.Memory",
        "free",
        &[process.clone(), Value::Int(region_address)],
    );
    // The released region is no longer committed and can no longer be read.
    let after_free = call_ok(
        "Windows.Memory",
        "query",
        &[process.clone(), Value::Int(region_address)],
    );
    assert_eq!(str_field(&after_free, "state"), "free");
    assert!(
        try_call(
            "Windows.Memory",
            "read",
            &[process.clone(), Value::Int(region_address), Value::Int(4)]
        )
        .is_err()
    );
    assert_eq!(call_ok("Windows.Process", "close", &[process]), Value::None);
}

// ---------------------------------------------------------------------------
// Process / Thread / Inject
// ---------------------------------------------------------------------------

#[test]
fn windows_process_inspects_current_process_modules_exports_and_threads() {
    let pid = std::process::id() as i64;
    let handle = call_ok("Windows.Process", "open", &[Value::Int(pid)]);
    assert!(matches!(handle, Value::ProcessHandle(_)));

    let info = call_ok("Windows.Process", "info", std::slice::from_ref(&handle));
    assert_eq!(int_field(&info, "pid"), pid);
    assert!(bool_field(&info, "attached"));

    let path = as_string(&call_ok("Windows.Process", "path", &[]));
    assert!(path.to_ascii_lowercase().ends_with(".exe"));
    assert_eq!(
        as_string(&call_ok(
            "Windows.Process",
            "path",
            std::slice::from_ref(&handle)
        )),
        path
    );

    let modules = call_ok("Windows.Process", "modules", std::slice::from_ref(&handle));
    let entries = list(&modules);
    assert!(entries.len() >= 2);
    let kernel32 = entries
        .iter()
        .find(|entry| str_field(entry, "name").eq_ignore_ascii_case("kernel32.dll"))
        .expect("kernel32.dll should be loaded");
    let kernel32_base = int_field(kernel32, "base");
    assert!(kernel32_base > 0);
    assert!(int_field(kernel32, "size") > 0);

    assert_eq!(
        call_ok(
            "Windows.Process",
            "module_base",
            &[handle.clone(), Value::from("kernel32.dll")]
        ),
        Value::Int(kernel32_base)
    );
    assert_eq!(
        call_ok(
            "Windows.Process",
            "module_base",
            &[handle.clone(), Value::from("kernel32")]
        ),
        Value::Int(kernel32_base)
    );
    assert_eq!(
        call_ok(
            "Windows.Process",
            "module_base",
            &[handle.clone(), Value::from("nova-missing-module.dll")]
        ),
        Value::None
    );

    let export = call_ok(
        "Windows.Process",
        "export",
        &[
            handle.clone(),
            Value::from("kernel32.dll"),
            Value::from("GetCurrentProcessId"),
        ],
    );
    assert!(as_int(&export) > kernel32_base as i64);
    assert_eq!(
        call_ok(
            "Windows.Process",
            "export",
            &[
                handle.clone(),
                Value::from("kernel32.dll"),
                Value::from("NovaMissingExport")
            ]
        ),
        Value::None
    );
    assert!(
        try_call(
            "Windows.Process",
            "export",
            &[
                handle.clone(),
                Value::from("nova-missing-module.dll"),
                Value::from("X")
            ]
        )
        .is_err()
    );

    let threads = call_ok("Windows.Process", "threads", std::slice::from_ref(&handle));
    let thread_entries = list(&threads);
    assert!(!thread_entries.is_empty());
    let main_thread = std::thread::current().id();
    let _ = main_thread;
    let current_tid = as_int(&call_ok("Windows.Thread", "current_id", &[]));
    assert!(
        thread_entries
            .iter()
            .any(|entry| int_field(entry, "tid") == current_tid
                && int_field(entry, "owner_pid") == pid),
        "current thread should be listed"
    );

    assert_eq!(
        call_ok("Windows.Process", "close", std::slice::from_ref(&handle)),
        Value::None
    );
    assert!(try_call("Windows.Process", "info", &[handle]).is_err());
}

#[test]
fn windows_process_start_control_and_terminate() {
    let cmd = std::env::var("ComSpec").unwrap_or_else(|_| "cmd.exe".into());
    let started = call_ok(
        "Windows.Process",
        "start",
        &[
            Value::from(cmd.as_str()),
            Value::List(vec![
                Value::from("/C"),
                Value::from("ping"),
                Value::from("-n"),
                Value::from("60"),
                Value::from("127.0.0.1"),
            ]),
            Value::Dictionary(vec![
                ("no_window".into(), Value::Bool(true)),
                ("suspended".into(), Value::Bool(false)),
            ]),
        ],
    );
    assert!(matches!(started, Value::ProcessHandle(_)));
    let info = call_ok("Windows.Process", "info", std::slice::from_ref(&started));
    let child_pid = int_field(&info, "pid");
    assert!(child_pid > 0);
    assert_ne!(child_pid, std::process::id() as i64);
    assert!(bool_field(&info, "attached"));

    let path = as_string(&call_ok(
        "Windows.Process",
        "path",
        std::slice::from_ref(&started),
    ));
    assert!(path.to_ascii_lowercase().ends_with(".exe"));

    assert_eq!(
        call_ok("Windows.Process", "wait", &[started.clone(), Value::Int(0)]),
        Value::Bool(false)
    );
    assert_eq!(
        call_ok("Windows.Process", "suspend", std::slice::from_ref(&started)),
        Value::None
    );
    assert_eq!(
        call_ok("Windows.Process", "resume", std::slice::from_ref(&started)),
        Value::None
    );

    call_ok(
        "Windows.Process",
        "terminate",
        &[started.clone(), Value::Int(4321)],
    );
    assert_eq!(
        call_ok(
            "Windows.Process",
            "wait",
            &[started.clone(), Value::Int(10_000)]
        ),
        Value::Bool(true)
    );
    assert_eq!(
        call_ok(
            "Windows.Process",
            "exit_code",
            std::slice::from_ref(&started)
        ),
        Value::Int(4321)
    );
    assert_eq!(call_ok("Windows.Process", "close", &[started]), Value::None);

    // Starting a missing executable must report an error, not a handle.
    assert!(
        try_call(
            "Windows.Process",
            "start",
            &[Value::from("nova-missing-executable-82931.exe")]
        )
        .is_err()
    );
    assert!(try_call("Windows.Process", "open", &[Value::Int(0)]).is_err());
    assert!(try_call("Windows.Process", "open", &[Value::Int(0x7FFF_FFF0)]).is_err());
}

fn kernel32_export(name: &str) -> i64 {
    let handle = call_ok("Windows.Library", "load", &[Value::from("kernel32.dll")]);
    let address = call_ok(
        "Windows.Library",
        "address",
        &[handle.clone(), Value::from(name)],
    );
    call_ok("Windows.Library", "unload", &[handle]);
    as_int(&address)
}

#[test]
fn windows_threads_open_priority_context_and_create() {
    let current_tid = as_int(&call_ok("Windows.Thread", "current_id", &[]));
    assert!(current_tid > 0);

    let opened = call_ok("Windows.Thread", "open", &[Value::Int(current_tid)]);
    assert!(matches!(opened, Value::Int(_)));
    let priority = call_ok("Windows.Thread", "priority", std::slice::from_ref(&opened));
    assert!(matches!(field(&priority, "value"), Value::Int(_)));
    assert!(matches!(field(&priority, "name"), Value::String(_)));

    let original = field(&priority, "value").clone();
    call_ok(
        "Windows.Thread",
        "set_priority",
        &[opened.clone(), Value::from("normal")],
    );
    assert_eq!(
        int_field(
            &call_ok("Windows.Thread", "priority", std::slice::from_ref(&opened)),
            "value"
        ),
        0
    );
    call_ok(
        "Windows.Thread",
        "set_priority",
        &[opened.clone(), original],
    );
    assert!(
        try_call(
            "Windows.Thread",
            "set_priority",
            &[opened.clone(), Value::from("not-a-priority")]
        )
        .is_err()
    );

    let context = call_ok("Windows.Thread", "context", std::slice::from_ref(&opened));
    assert!(int_field(&context, "rip") > 0);
    assert!(int_field(&context, "rsp") > 0);
    let cs = int_field(&context, "cs");
    let ss = int_field(&context, "ss");
    assert!(
        (0..=0xFFFF).contains(&cs),
        "cs should be a 16-bit selector: {cs}"
    );
    assert!(
        (0..=0xFFFF).contains(&ss),
        "ss should be a 16-bit selector: {ss}"
    );
    assert!(cs != 0 && ss != 0, "code/stack selectors should be nonzero");
    assert_eq!(as_int(field(&context, "context_flags")), 0x0010_001F);
    assert_eq!(list(field(&context, "xmm0")).len(), 16);
    assert!(int_field(&context, "eflags") >= 0);
    assert!(
        try_call(
            "Windows.Thread",
            "set_context",
            &[
                opened.clone(),
                Value::Dictionary(vec![("bogus".into(), Value::Int(1))])
            ]
        )
        .is_err()
    );
    assert!(
        try_call(
            "Windows.Thread",
            "set_context",
            &[
                opened.clone(),
                Value::Dictionary(vec![("cs".into(), Value::Int(70_000))])
            ]
        )
        .is_err()
    );
    assert_eq!(
        call_ok("Windows.Thread", "close", std::slice::from_ref(&opened)),
        Value::None
    );
    assert!(try_call("Windows.Thread", "priority", &[opened]).is_err());

    // Create a suspended local thread starting at GetCurrentProcessId (which
    // ignores its argument and returns the PID as its exit code).
    let start = kernel32_export("GetCurrentProcessId");
    let created = call_ok(
        "Windows.Thread",
        "create",
        &[
            Value::Int(start),
            Value::None,
            Value::Dictionary(vec![("suspended".into(), Value::Bool(true))]),
        ],
    );
    assert!(bool_field(&created, "suspended"));
    assert!(int_field(&created, "thread_id") > 0);
    let handle = field(&created, "handle").clone();
    assert!(matches!(handle, Value::Int(_)));

    let child_context = call_ok("Windows.Thread", "context", std::slice::from_ref(&handle));
    // The kernel starts new threads in ntdll!RtlUserThreadStart and passes
    // the requested start routine in RCX.
    assert!(int_field(&child_context, "rip") > 0);
    assert_eq!(int_field(&child_context, "rcx"), start);
    call_ok(
        "Windows.Thread",
        "set_priority",
        &[handle.clone(), Value::from("below_normal")],
    );
    assert_eq!(
        str_field(
            &call_ok("Windows.Thread", "priority", std::slice::from_ref(&handle)),
            "name"
        ),
        "below_normal"
    );
    // Patch RAX in the suspended context and verify it is applied.
    call_ok(
        "Windows.Thread",
        "set_context",
        &[
            handle.clone(),
            Value::Dictionary(vec![("rax".into(), Value::Int(0x1234))]),
        ],
    );
    assert_eq!(
        int_field(
            &call_ok("Windows.Thread", "context", std::slice::from_ref(&handle)),
            "rax"
        ),
        0x1234
    );
    // Resuming a saved suspended context restores the saved registers; resume
    // the thread once to let it run.
    assert_eq!(
        call_ok("Windows.Thread", "resume", std::slice::from_ref(&handle)),
        Value::Int(1)
    );
    assert_eq!(
        call_ok(
            "Windows.Thread",
            "wait",
            &[handle.clone(), Value::Int(10_000)]
        ),
        Value::Bool(true)
    );
    assert_eq!(
        call_ok("Windows.Thread", "exit_code", std::slice::from_ref(&handle)),
        Value::Int(std::process::id() as i64)
    );
    assert_eq!(call_ok("Windows.Thread", "close", &[handle]), Value::None);

    // create_remote in our own process.
    let process = call_ok(
        "Windows.Process",
        "open",
        &[Value::Int(std::process::id() as i64)],
    );
    let remote = call_ok(
        "Windows.Thread",
        "create_remote",
        &[
            process.clone(),
            Value::Int(start),
            Value::Dictionary(vec![("suspended".into(), Value::Bool(false))]),
        ],
    );
    let remote_handle = field(&remote, "handle").clone();
    assert!(!bool_field(&remote, "suspended"));
    assert_eq!(
        call_ok(
            "Windows.Thread",
            "wait",
            &[remote_handle.clone(), Value::Int(10_000)]
        ),
        Value::Bool(true)
    );
    assert_eq!(
        call_ok(
            "Windows.Thread",
            "exit_code",
            std::slice::from_ref(&remote_handle)
        ),
        Value::Int(std::process::id() as i64)
    );
    call_ok("Windows.Thread", "close", &[remote_handle]);
    call_ok("Windows.Process", "close", &[process]);
}

#[test]
fn windows_inject_loads_a_dll_and_runs_shellcode() {
    let pid = std::process::id() as i64;
    let kernel32 = std::env::var("SystemRoot")
        .map(|root| format!("{root}\\System32\\kernel32.dll"))
        .unwrap_or_else(|_| "C:\\Windows\\System32\\kernel32.dll".into());

    let result = call_ok(
        "Windows.Inject",
        "dll",
        &[
            Value::Int(pid),
            Value::from(kernel32.as_str()),
            Value::Dictionary(vec![("timeout_ms".into(), Value::Int(10_000))]),
        ],
    );
    assert!(bool_field(&result, "success"));
    assert!(!bool_field(&result, "timed_out"));
    assert!(int_field(&result, "exit_code") != 0);
    assert!(matches!(field(&result, "module_base"), Value::Int(base) if *base > 0));

    let process = call_ok("Windows.Process", "open", &[Value::Int(pid)]);
    let via_process = call_ok(
        "Windows.Process",
        "inject_dll",
        &[
            process.clone(),
            Value::from(kernel32.as_str()),
            Value::Dictionary(vec![("timeout_ms".into(), Value::Int(10_000))]),
        ],
    );
    assert!(bool_field(&via_process, "success"));

    // x64: mov eax, 1337; ret
    let code = Value::List(vec![
        Value::Int(0xB8),
        Value::Int(0x39),
        Value::Int(0x05),
        Value::Int(0x00),
        Value::Int(0x00),
        Value::Int(0xC3),
    ]);
    let executed = call_ok(
        "Windows.Inject",
        "shellcode",
        &[
            process.clone(),
            code.clone(),
            Value::Dictionary(vec![
                ("wait".into(), Value::Bool(true)),
                ("free".into(), Value::Bool(true)),
                ("timeout_ms".into(), Value::Int(10_000)),
            ]),
        ],
    );
    assert!(bool_field(&executed, "completed"));
    assert_eq!(int_field(&executed, "exit_code"), 1337);
    assert!(bool_field(&executed, "freed"));

    // x64 shellcode: xor eax, eax; ret (thread exit code 0).
    let suspended = call_ok(
        "Windows.Process",
        "inject_shellcode",
        &[
            process.clone(),
            Value::List(vec![Value::Int(0x31), Value::Int(0xC0), Value::Int(0xC3)]),
            Value::Dictionary(vec![
                ("suspended".into(), Value::Bool(true)),
                ("wait".into(), Value::Bool(false)),
                ("free".into(), Value::Bool(false)),
            ]),
        ],
    );
    assert!(!bool_field(&suspended, "completed"));
    assert!(!bool_field(&suspended, "timed_out"));
    let thread_handle = field(&suspended, "thread").clone();
    assert!(matches!(thread_handle, Value::Int(_)));
    let shell_address = as_int(field(&suspended, "address"));
    let bytes = call_ok(
        "Windows.Memory",
        "read",
        &[process.clone(), Value::Int(shell_address), Value::Int(3)],
    );
    assert_eq!(
        bytes,
        Value::List(vec![Value::Int(0x31), Value::Int(0xC0), Value::Int(0xC3)])
    );
    assert_eq!(
        call_ok(
            "Windows.Thread",
            "resume",
            std::slice::from_ref(&thread_handle)
        ),
        Value::Int(1)
    );
    assert_eq!(
        call_ok(
            "Windows.Thread",
            "wait",
            &[thread_handle.clone(), Value::Int(10_000)]
        ),
        Value::Bool(true)
    );
    assert_eq!(
        call_ok(
            "Windows.Thread",
            "exit_code",
            std::slice::from_ref(&thread_handle)
        ),
        Value::Int(0)
    );
    call_ok("Windows.Thread", "close", &[thread_handle]);
    assert_eq!(
        call_ok(
            "Windows.Memory",
            "free",
            &[process.clone(), Value::Int(shell_address)]
        ),
        Value::None
    );

    assert!(
        try_call(
            "Windows.Inject",
            "dll",
            &[Value::Int(pid), Value::from("nova-missing-82931.dll")]
        )
        .is_err()
    );
    assert!(
        try_call(
            "Windows.Inject",
            "shellcode",
            &[Value::Int(pid), Value::List(vec![])]
        )
        .is_err()
    );
    call_ok("Windows.Process", "close", &[process]);
}

// ---------------------------------------------------------------------------
// Registry
// ---------------------------------------------------------------------------

#[test]
fn windows_registry_roundtrips_values_and_enumerates() {
    let base = format!(
        "HKCU\\Software\\NovaApiTest-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let subkey = format!("{base}\\Child");
    let _ = try_call(
        "Windows.Registry",
        "delete_key",
        &[Value::from(base.as_str())],
    );

    assert_eq!(
        call_ok("Windows.Registry", "exists", &[Value::from(base.as_str())]),
        Value::Bool(false)
    );
    assert_eq!(
        call_ok(
            "Windows.Registry",
            "read",
            &[Value::from(base.as_str()), Value::from("X")]
        ),
        Value::None
    );
    assert_eq!(
        call_ok(
            "Windows.Registry",
            "read_all",
            &[Value::from(base.as_str())]
        ),
        Value::None
    );
    assert_eq!(
        call_ok(
            "Windows.Registry",
            "list_keys",
            &[Value::from(base.as_str())]
        ),
        Value::None
    );

    call_ok(
        "Windows.Registry",
        "create_key",
        &[Value::from(base.as_str())],
    );
    assert_eq!(
        call_ok("Windows.Registry", "exists", &[Value::from(base.as_str())]),
        Value::Bool(true)
    );

    let base_value = Value::from(base.as_str());
    call_ok(
        "Windows.Registry",
        "write",
        &[
            base_value.clone(),
            Value::from("Greeting"),
            Value::from("héllo"),
        ],
    );
    call_ok(
        "Windows.Registry",
        "write",
        &[base_value.clone(), Value::from("Count"), Value::Int(42)],
    );
    call_ok(
        "Windows.Registry",
        "write",
        &[
            base_value.clone(),
            Value::from("Big"),
            Value::Int(9_000_000_000),
        ],
    );
    call_ok(
        "Windows.Registry",
        "write",
        &[
            base_value.clone(),
            Value::from("Expanded"),
            Value::from("%SystemRoot%\\Temp"),
            Value::from("expand_string"),
        ],
    );
    call_ok(
        "Windows.Registry",
        "write",
        &[
            base_value.clone(),
            Value::from("Lines"),
            Value::List(vec![Value::from("one"), Value::from("two")]),
        ],
    );
    call_ok(
        "Windows.Registry",
        "write",
        &[
            base_value.clone(),
            Value::from("Blob"),
            Value::List(vec![Value::Int(1), Value::Int(2), Value::Int(255)]),
        ],
    );
    call_ok(
        "Windows.Registry",
        "write",
        &[
            base_value.clone(),
            Value::None,
            Value::from("default value"),
        ],
    );

    assert_eq!(
        call_ok(
            "Windows.Registry",
            "read",
            &[base_value.clone(), Value::from("Greeting")]
        ),
        Value::from("héllo")
    );
    assert_eq!(
        call_ok(
            "Windows.Registry",
            "read",
            &[base_value.clone(), Value::from("Count")]
        ),
        Value::Int(42)
    );
    assert_eq!(
        call_ok(
            "Windows.Registry",
            "read",
            &[base_value.clone(), Value::from("Big")]
        ),
        Value::Int(9_000_000_000)
    );
    assert_eq!(
        call_ok(
            "Windows.Registry",
            "read",
            &[base_value.clone(), Value::from("Expanded")]
        ),
        Value::from("%SystemRoot%\\Temp")
    );
    assert_eq!(
        call_ok(
            "Windows.Registry",
            "read",
            &[base_value.clone(), Value::from("Lines")]
        ),
        Value::List(vec![Value::from("one"), Value::from("two")])
    );
    assert_eq!(
        call_ok(
            "Windows.Registry",
            "read",
            &[base_value.clone(), Value::from("Blob")]
        ),
        Value::List(vec![Value::Int(1), Value::Int(2), Value::Int(255)])
    );
    assert_eq!(
        call_ok(
            "Windows.Registry",
            "read",
            std::slice::from_ref(&base_value)
        ),
        Value::from("default value")
    );
    assert_eq!(
        call_ok(
            "Windows.Registry",
            "read",
            &[base_value.clone(), Value::from("Missing")]
        ),
        Value::None
    );

    assert_eq!(
        call_ok(
            "Windows.Registry",
            "value_exists",
            &[base_value.clone(), Value::from("Greeting")]
        ),
        Value::Bool(true)
    );
    assert_eq!(
        call_ok(
            "Windows.Registry",
            "value_exists",
            &[base_value.clone(), Value::from("Missing")]
        ),
        Value::Bool(false)
    );

    let all = call_ok(
        "Windows.Registry",
        "read_all",
        std::slice::from_ref(&base_value),
    );
    assert_eq!(field(&all, "Greeting"), &Value::from("héllo"));
    assert_eq!(field(&all, "Count"), &Value::Int(42));
    assert_eq!(
        field(&all, "Blob"),
        &Value::List(vec![Value::Int(1), Value::Int(2), Value::Int(255)])
    );

    let values = call_ok(
        "Windows.Registry",
        "list_values",
        std::slice::from_ref(&base_value),
    );
    let value_names: Vec<String> = list(&values)
        .iter()
        .map(|entry| str_field(entry, "name"))
        .collect();
    assert!(value_names.contains(&"Greeting".to_string()));
    assert!(value_names.contains(&"Blob".to_string()));
    let blob_entry = list(&values)
        .iter()
        .find(|entry| str_field(entry, "name") == "Blob")
        .unwrap();
    assert!(blob_entry.to_string_value().contains("Blob"));
    assert_eq!(int_field(blob_entry, "type"), 3);
    assert_eq!(str_field(blob_entry, "type_name"), "binary");

    call_ok(
        "Windows.Registry",
        "write",
        &[
            Value::from(subkey.as_str()),
            Value::from("Nested"),
            Value::from("child value"),
        ],
    );
    let keys = call_ok(
        "Windows.Registry",
        "list_keys",
        std::slice::from_ref(&base_value),
    );
    assert_eq!(list(&keys), &[Value::from("Child")]);
    assert_eq!(
        call_ok(
            "Windows.Registry",
            "list_keys",
            &[Value::from(subkey.as_str())]
        ),
        Value::List(vec![])
    );

    // Non-empty key deletion without recursion must fail...
    assert!(
        try_call(
            "Windows.Registry",
            "delete_key_empty",
            std::slice::from_ref(&base_value)
        )
        .is_err()
    );
    // ...and leave everything intact.
    assert_eq!(
        call_ok(
            "Windows.Registry",
            "exists",
            &[Value::from(subkey.as_str())]
        ),
        Value::Bool(true)
    );

    // Deleting a value.
    call_ok(
        "Windows.Registry",
        "delete_value",
        &[base_value.clone(), Value::from("Count")],
    );
    assert_eq!(
        call_ok(
            "Windows.Registry",
            "value_exists",
            &[base_value.clone(), Value::from("Count")]
        ),
        Value::Bool(false)
    );
    assert!(
        try_call(
            "Windows.Registry",
            "delete_value",
            &[base_value.clone(), Value::from("Count")]
        )
        .is_err()
    );

    // Deleting an empty leaf key without recursion.
    let leaf = format!("{base}\\EmptyLeaf");
    call_ok(
        "Windows.Registry",
        "create_key",
        &[Value::from(leaf.as_str())],
    );
    call_ok(
        "Windows.Registry",
        "delete_key",
        &[Value::from(leaf.as_str()), Value::Bool(false)],
    );
    assert_eq!(
        call_ok("Windows.Registry", "exists", &[Value::from(leaf.as_str())]),
        Value::Bool(false)
    );

    // Recursive deletion of the whole tree.
    call_ok(
        "Windows.Registry",
        "delete_key",
        &[
            base_value.clone(),
            Value::Dictionary(vec![("recursive".into(), Value::Bool(true))]),
        ],
    );
    assert_eq!(
        call_ok("Windows.Registry", "exists", &[base_value]),
        Value::Bool(false)
    );
    assert!(
        try_call(
            "Windows.Registry",
            "delete_key",
            &[Value::from(base.as_str())]
        )
        .is_err()
    );

    assert!(
        try_call(
            "Windows.Registry",
            "read",
            &[Value::from("BOGUS\\Software\\Nova"), Value::from("X")]
        )
        .is_err()
    );
    assert!(try_call("Windows.Registry", "delete_key", &[Value::from("HKCU")]).is_err());
}

// ---------------------------------------------------------------------------
// Window / Clipboard
// ---------------------------------------------------------------------------

#[test]
fn windows_window_queries_screen_and_cursor() {
    let screen = call_ok("Windows.Window", "screen_size", &[]);
    assert!(int_field(&screen, "width") > 0);
    assert!(int_field(&screen, "height") > 0);
    assert!(int_field(&screen, "virtual_width") > 0);
    assert!(int_field(&screen, "virtual_height") > 0);

    let cursor = call_ok("Windows.Window", "cursor_position", &[]);
    assert!(matches!(field(&cursor, "x"), Value::Int(_)));
    assert!(matches!(field(&cursor, "y"), Value::Int(_)));

    assert_eq!(
        call_ok("Windows.Window", "valid", &[Value::Int(0)]),
        Value::Bool(false)
    );
    assert_eq!(
        call_ok("Windows.Window", "valid", &[Value::Int(0x1234_5678)]),
        Value::Bool(false)
    );

    let list_all = call_ok(
        "Windows.Window",
        "list",
        &[Value::Dictionary(vec![("all".into(), Value::Bool(true))])],
    );
    assert!(!list(&list_all).is_empty());

    let visible = call_ok(
        "Windows.Window",
        "list",
        &[Value::Dictionary(vec![(
            "visible".into(),
            Value::Bool(true),
        )])],
    );
    let visible_list = list(&visible);
    assert!(!visible_list.is_empty());
    let sample = &visible_list[0];
    let hwnd = int_field(sample, "hwnd");
    assert!(hwnd > 0);
    assert_eq!(
        call_ok("Windows.Window", "valid", &[Value::Int(hwnd)]),
        Value::Bool(true)
    );
    let info = call_ok("Windows.Window", "info", &[Value::Int(hwnd)]);
    assert_eq!(int_field(&info, "hwnd"), hwnd);
    assert_eq!(
        as_string(&call_ok("Windows.Window", "title", &[Value::Int(hwnd)])),
        str_field(&info, "title")
    );
    assert_eq!(
        as_string(&call_ok(
            "Windows.Window",
            "class_name",
            &[Value::Int(hwnd)]
        )),
        str_field(&info, "class")
    );
    assert_eq!(
        as_int(&call_ok("Windows.Window", "pid", &[Value::Int(hwnd)])),
        int_field(&info, "pid")
    );
    assert!(as_int(&call_ok("Windows.Window", "thread_id", &[Value::Int(hwnd)])) > 0);
    let rect = call_ok("Windows.Window", "rect", &[Value::Int(hwnd)]);
    assert_eq!(
        int_field(&rect, "width"),
        int_field(field(&info, "rect"), "width")
    );
    let client = call_ok("Windows.Window", "client_rect", &[Value::Int(hwnd)]);
    assert!(int_field(&client, "width") >= 0 && int_field(&client, "height") >= 0);
    assert!(matches!(
        call_ok("Windows.Window", "visible", &[Value::Int(hwnd)]),
        Value::Bool(_)
    ));
    assert!(matches!(
        call_ok("Windows.Window", "enabled", &[Value::Int(hwnd)]),
        Value::Bool(_)
    ));
    assert!(matches!(
        call_ok("Windows.Window", "minimized", &[Value::Int(hwnd)]),
        Value::Bool(_)
    ));
    assert!(matches!(
        call_ok("Windows.Window", "maximized", &[Value::Int(hwnd)]),
        Value::Bool(_)
    ));
    assert!(matches!(
        call_ok("Windows.Window", "children", &[Value::Int(hwnd)]),
        Value::List(_)
    ));

    let title = str_field(&info, "title");
    if !title.is_empty() {
        let found = call_ok("Windows.Window", "find", &[Value::from(title.as_str())]);
        assert!(matches!(found, Value::Dictionary(_)));
        let exact = call_ok(
            "Windows.Window",
            "find_all",
            &[
                Value::from(title.as_str()),
                Value::Dictionary(vec![
                    ("exact".into(), Value::Bool(true)),
                    ("visible".into(), Value::Bool(true)),
                    ("pid".into(), Value::Int(int_field(&info, "pid"))),
                ]),
            ],
        );
        assert!(
            list(&exact)
                .iter()
                .any(|entry| int_field(entry, "hwnd") == hwnd)
        );
    }

    assert_eq!(
        call_ok(
            "Windows.Window",
            "find",
            &[Value::from("Nova Missing Window Title 82931")]
        ),
        Value::None
    );
    assert_eq!(
        call_ok(
            "Windows.Window",
            "find_all",
            &[Value::from("Nova Missing Window Title 82931")]
        ),
        Value::List(vec![])
    );

    // Our own process owns no top-level windows during tests.
    let own_windows = call_ok(
        "Windows.Window",
        "list",
        &[Value::Dictionary(vec![
            ("all".into(), Value::Bool(true)),
            ("pid".into(), Value::Int(std::process::id() as i64)),
        ])],
    );
    assert!(list(&own_windows).is_empty());

    assert!(try_call("Windows.Window", "info", &[Value::Int(0)]).is_err());
    assert!(try_call("Windows.Window", "info", &[Value::Int(0x1234_5678)]).is_err());
    assert!(
        try_call(
            "Windows.Window",
            "list",
            &[Value::Dictionary(vec![("bogus".into(), Value::Bool(true))])]
        )
        .is_err()
    );
}

#[test]
fn windows_clipboard_roundtrips_text_and_restores_previous_value() {
    let previous = call_ok("Windows.Clipboard", "get_text", &[]);
    let marker = format!("Nova clipboard test {} ✓", std::process::id());
    call_ok(
        "Windows.Clipboard",
        "set_text",
        &[Value::from(marker.as_str())],
    );
    assert_eq!(
        call_ok("Windows.Clipboard", "get_text", &[]),
        Value::from(marker.as_str())
    );
    let restore = match previous {
        Value::String(text) => Value::String(text),
        _ => Value::String(String::new()),
    };
    call_ok("Windows.Clipboard", "set_text", &[restore]);
    assert!(try_call("Windows.Clipboard", "set_text", &[Value::from("bad\0text")]).is_err());
}

#[test]
fn windows_window_children_ignore_stale_last_error() {
    let visible = call_ok(
        "Windows.Window",
        "list",
        &[Value::Dictionary(vec![(
            "visible".into(),
            Value::Bool(true),
        )])],
    );
    let visible_list = list(&visible);
    assert!(!visible_list.is_empty());

    let mut checked = 0usize;
    for entry in visible_list {
        let hwnd = int_field(entry, "hwnd");
        if !matches!(
            try_call("Windows.Window", "valid", &[Value::Int(hwnd)]),
            Ok(Value::Bool(true))
        ) {
            continue;
        }
        // Seed the thread error with a stale failure code. EnumChildWindows
        // returns FALSE with ERROR_SUCCESS for windows that have no children;
        // that zero return must not be reported as a failure using the stale
        // error from an earlier call.
        call_ok("Windows.Native", "set_last_error", &[Value::Int(87)]);
        assert!(
            try_call("Windows.Window", "children", &[Value::Int(hwnd)]).is_ok(),
            "Windows.Window.children failed for hwnd {hwnd}"
        );
        checked += 1;
    }
    assert!(checked > 0, "expected at least one visible window to query");
}
