use nova::{compiler, lexer::Lexer, parser::Parser, vm::Vm};

fn run(src: &str) -> Result<Vm, String> {
    let t = Lexer::new(src).tokenize()?;
    let p = Parser::new(t).parse()?;
    let c = compiler::compile(&p)?;
    let mut v = Vm::new(c);
    v.run().map_err(|e| e.to_string())?;
    Ok(v)
}

#[test]
fn memory_roundtrip_copy_stats_and_free() {
    let v = run(
        "get Memory\na = Memory.allocate(16)\nb = Memory.allocate(16)\nMemory.write_int32(a, 0, 12345)\nMemory.copy(b, 0, a, 0, 4)\nx = Memory.read_int32(b, 0)\nsame = Memory.compare(a, 0, b, 0, 4)\nstats = Memory.get_stats()\nMemory.free(a)\nvalid = Memory.is_valid(a)\nMemory.free(b)\nstop",
    )
    .unwrap();

    assert_eq!(v.globals()["x"], 12345.into());
    assert_eq!(v.globals()["same"], true.into());
    assert_eq!(v.globals()["valid"], false.into());
}

#[test]
fn memory_bounds_and_double_free_are_errors() {
    let a = run("get Memory\nb = Memory.allocate(8)\nx = Memory.read_int64(b, 1)\nstop")
        .err()
        .unwrap();

    assert!(a.contains("boundaries"));

    let b = run("get Memory\nx = Memory.allocate(8)\nMemory.free(x)\nMemory.free(x)\nstop")
        .err()
        .unwrap();

    assert!(b.contains("already been released"));
}

#[test]
fn typed_floats_and_raw_bytes_roundtrip() {
    let v = run(
        "get Memory\nb = Memory.allocate(16)\nMemory.write_float64(b, 0, 1.25)\nMemory.write_bytes(b, 8, [1, 2, 255])\nf = Memory.read_float64(b, 0)\nbytes = Memory.read_bytes(b, 8, 3)\ninfo = Memory.get_info(b)\nMemory.free(b)\nstop",
    )
    .unwrap();

    assert_eq!(v.globals()["f"], 1.25.into());
    assert_eq!(
        v.globals()["bytes"],
        nova::value::Value::List(vec![1.into(), 2.into(), 255.into()])
    );
}

#[test]
fn invalid_allocation_and_imported_function_are_supported() {
    let e = run("get Memory\nb = Memory.allocate(0)\nstop")
        .err()
        .unwrap();

    assert!(e.contains("greater than zero"));

    let v = run("from Memory get allocate\nb = allocate(4)\nstop").unwrap();

    assert!(matches!(
        v.globals()["b"],
        nova::value::Value::MemoryHandle(_)
    ));
}

#[test]
fn raw_addresses_can_only_access_live_nova_allocations() {
    let v = run(
        "get Memory\nb = Memory.allocate(8)\np = Memory.address(b, 2)\nMemory.write_at(p, [65, 66])\nr = Memory.read_at(p, 2)\nMemory.free(b)\nstop",
    )
    .unwrap();

    assert_eq!(
        v.globals()["r"],
        nova::value::Value::List(vec![65.into(), 66.into()])
    );

    let err = run("get Memory\nx = Memory.read_at(1234, 1)\nstop")
        .err()
        .unwrap();

    assert!(err.contains("not within a live Nova allocation"));
}

#[test]
fn external_process_attach_read_write_and_detach_current_process() {
    let pid = std::process::id();

    let source = format!(
        r#"get Memory
get Collections
buffer = Memory.allocate(8)
Memory.write_int32(buffer, 0, 12345)
address = Memory.address(buffer)
process = Memory.attach({pid})
before = Memory.read_int32(process, address)
raw_before = Memory.read(process, address, 4)
Memory.write(process, address, [57, 48, 0, 0])
raw_after = Memory.read_int32(buffer, 0)
Memory.write_int32(process, address, 54321)
after = Memory.read_int32(buffer, 0)
info = Memory.process_info(process)
attached = Memory.is_attached(process)
regions = Memory.get_regions(process)
region_count = Collections.len(regions)
Memory.detach(process)
detached = Memory.is_attached(process)
Memory.free(buffer)
stop"#
    );

    let vm = run(&source).expect("self-process memory access should work");

    assert_eq!(vm.globals()["before"], 12345.into());

    assert_eq!(
        vm.globals()["raw_before"],
        nova::value::Value::List(vec![57.into(), 48.into(), 0.into(), 0.into()])
    );

    assert_eq!(vm.globals()["raw_after"], 12345.into());
    assert_eq!(vm.globals()["after"], 54321.into());
    assert_eq!(vm.globals()["attached"], true.into());
    assert_eq!(vm.globals()["detached"], false.into());

    assert!(matches!(
        vm.globals()["region_count"],
        nova::value::Value::Int(n) if n > 0
    ));

    assert!(matches!(
        vm.globals()["info"],
        nova::value::Value::Dictionary(_)
    ));
}

#[test]
fn process_handles_cannot_be_freed_as_nova_allocations() {
    let error = nova::stdlib::call(
        &nova::value::NativeFunction::new("Memory", "free"),
        &[nova::value::Value::ProcessHandle(1)],
    )
    .err()
    .expect("process handles must not be accepted by Memory.free");

    assert!(error.contains("expects a memory handle"));
}

#[test]
fn attach_rejects_invalid_process_ids() {
    let error = run("get Memory\nprocess = Memory.attach(0)\nstop")
        .err()
        .expect("PID zero must be rejected");

    assert!(error.contains("positive process ID"));
}

#[test]
fn get_regions_supports_named_permission_filters_and_global_len() {
    let pid = std::process::id();

    let source = format!(
        "get Memory\nprocess = Memory.attach({pid})\nregions = Memory.get_regions(process, writable: true, executable: false)\ncount = len(regions)\nMemory.detach(process)\nstop"
    );

    let vm = run(&source).expect("filtered process regions should be returned");

    assert!(matches!(
        vm.globals()["count"],
        nova::value::Value::Int(n) if n >= 0
    ));

    let nova::value::Value::List(regions) = &vm.globals()["regions"] else {
        panic!("regions should be a list");
    };

    assert!(
        !regions.is_empty(),
        "current process should have writable non-executable regions"
    );

    for region in regions {
        let nova::value::Value::Dictionary(fields) = region else {
            panic!("each region should be a dictionary");
        };

        let writable = fields.iter().find_map(|(key, value)| {
            (key == &nova::value::Value::from("writable")).then_some(value)
        });

        let executable = fields.iter().find_map(|(key, value)| {
            (key == &nova::value::Value::from("executable")).then_some(value)
        });

        assert_eq!(writable, Some(&nova::value::Value::Bool(true)));

        assert_eq!(executable, Some(&nova::value::Value::Bool(false)));
    }
}

#[test]
fn compact_scalar_aliases_roundtrip_in_a_local_allocation() {
    let vm = run(
        "get Memory\nbuffer = Memory.allocate(16)\nMemory.write_u32(buffer, 0, 123456)\ninteger = Memory.read_u32(buffer, 0)\nMemory.write_f32(buffer, 8, 12.5)\nfloat_value = Memory.read_f32(buffer, 8)\nMemory.free(buffer)\nstop",
    )
    .expect("compact typed aliases should work");

    assert_eq!(vm.globals()["integer"], 123456.into());
    assert_eq!(vm.globals()["float_value"], 12.5.into());
}
