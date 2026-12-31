use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Directory(PathBuf);
impl Directory {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "nova-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Directory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn check_format(path: &Path) {
    let bytes = std::fs::read(path).unwrap();
    if cfg!(windows) {
        assert_eq!(&bytes[..2], b"MZ");
        let offset = u32::from_le_bytes(bytes[0x3c..0x40].try_into().unwrap()) as usize;
        assert_eq!(&bytes[offset..offset + 4], b"PE\0\0");
        assert_eq!(
            u16::from_le_bytes(bytes[offset + 4..offset + 6].try_into().unwrap()),
            0x8664
        );
        assert_eq!(
            u16::from_le_bytes(bytes[offset + 24..offset + 26].try_into().unwrap()),
            0x20b
        );
    } else {
        assert_eq!(&bytes[..4], b"\x7fELF");
        assert_eq!(bytes[4], 2);
        assert_eq!(u16::from_le_bytes(bytes[18..20].try_into().unwrap()), 62);
    }
}

#[cfg(feature = "legacy-vm")]
fn vm_output(path: &Path) -> String {
    let source = std::fs::read_to_string(path).unwrap();
    let tokens = nova::lexer::Lexer::new(&source).tokenize().unwrap();
    let program = nova::parser::Parser::new(tokens).parse().unwrap();
    let chunk = nova::compiler::compile(&program).unwrap();
    let mut vm = nova::vm::Vm::with_source_path(chunk, path);
    vm.run().unwrap();
    let lines = vm.take_output();
    if lines.is_empty() {
        String::new()
    } else {
        lines.join("\n") + "\n"
    }
}

#[test]
fn native_programs_match_vm_and_are_executables() {
    let dir = Directory::new();
    let cases = [
        (
            "hello",
            "print(\"Hello from Nova!\")\nstop\n",
            "Hello from Nova!\n",
        ),
        (
            "numbers",
            "a = 7\nb = 2.5\nprint(a + b, a / 2)\nstop\n",
            "9.5 3.5\n",
        ),
        (
            "dynamic",
            "a = 3\na = \"three\"\nprint(a, true, false, none)\nstop\n",
            "three true false none\n",
        ),
        (
            "function",
            "function add(a, b=2):\n    return a + b\nprint(add(3), add(4, 5))\nstop\n",
            "5 9\n",
        ),
        (
            "nested",
            "function twice(x):\n    return x * 2\nfunction four(x):\n    return twice(twice(x))\nprint(four(3))\nstop\n",
            "12\n",
        ),
        (
            "condition",
            "x = 4\nif x < 2:\n    print(\"low\")\nelif x == 4:\n    print(\"four\")\nelse:\n    print(\"other\")\nstop\n",
            "four\n",
        ),
        (
            "loop",
            "total = 0\nloop.repeat 5:\n    total += 2\nprint(total)\nstop\n",
            "10\n",
        ),
        (
            "for",
            "sum = 0\nfor x in [1, 2, 3]:\n    sum += x\nprint(sum)\nstop\n",
            "6\n",
        ),
        (
            "collections",
            "xs = [1, 2, 3]\nxs[1] += 5\nd = {\"ok\": false}\nd[\"ok\"] = true\nprint(xs, d[\"ok\"])\nstop\n",
            "[1, 7, 3] true\n",
        ),
        (
            "class",
            "class Point:\n    function init(self, x):\n        self.x = x\n    function value(self):\n        return self.x\np = Point(9)\nprint(p.value())\nstop\n",
            "9\n",
        ),
        (
            "exception",
            "function fail():\n    raise \"failure\"\ntry:\n    fail()\ncatch error:\n    print(error)\nfinally:\n    print(\"done\")\nstop\n",
            "failure\ndone\n",
        ),
        (
            "stdlib",
            "get Math\nget Collections\nprint(Math.sqrt(9), Collections.len([1, 2]))\nstop\n",
            "3 2\n",
        ),
        ("lambda", "f = lambda y: y + 3\nprint(f(4))\nstop\n", "7\n"),
        (
            "imports",
            "get helper\nfrom helper get square\nprint(helper.square(4), square(3))\nstop\n",
            "16 9\n",
        ),
        (
            "recursion",
            "function factorial(n):\n    if n <= 1:\n        return 1\n    return n * factorial(n - 1)\nprint(factorial(5))\nstop\n",
            "120\n",
        ),
        (
            "short_circuit",
            "print(false and (1 / 0), true or (1 / 0))\nstop\n",
            "false true\n",
        ),
        (
            "category",
            "try:\n    x = 1 / 0\ncatch \"division_by_zero\" as e:\n    print(\"caught\")\ncatch error:\n    print(\"wrong\")\nfinally:\n    print(\"finally\")\nstop\n",
            "caught\nfinally\n",
        ),
        (
            "module_state",
            "get pkg.state\nfrom pkg get state\nstate.value = 8\nprint(state.value, state.read())\nstop\n",
            "8 8\n",
        ),
        (
            "named_import",
            "get helper.nova\nfrom Math get sqrt, pi as circle\nprint(helper.square(3), sqrt(16), circle > 3)\nstop\n",
            "9 4 true\n",
        ),
        (
            "closure_after_mutation",
            "function make():\n    x = 0\n    f = lambda ignored: x\n    x = 5\n    return f\ng = make()\nprint(g(0))\nstop\n",
            "5\n",
        ),
        (
            "closure_siblings",
            "function make():\n    x = 0\n    a = lambda ignored: x\n    x = 5\n    b = lambda ignored: x\n    return a, b\na, b = make()\nprint(a(0), b(0))\nstop\n",
            "5 5\n",
        ),
        (
            "closure_nested",
            "function outer(a):\n    return lambda b: lambda c: a + b + c\nh = outer(1)\ninner = h(2)\nprint(inner(3))\nstop\n",
            "6\n",
        ),
        (
            "function_reads_module_global",
            "x = 4\nfunction getx():\n    return x\nprint(getx())\nstop\n",
            "4\n",
        ),
        (
            "function_assignment_is_local",
            "x = 4\nfunction change():\n    x = 9\n    return x\nprint(change(), x)\nstop\n",
            "9 4\n",
        ),
    ];
    std::fs::write(
        dir.0.join("helper.nova"),
        "function square(x):\n    return x * x\nstop\n",
    )
    .unwrap();
    std::fs::create_dir(dir.0.join("pkg")).unwrap();
    std::fs::write(
        dir.0.join("pkg/state.nova"),
        "value = 1\nfunction read():\n    return value\nstop\n",
    )
    .unwrap();
    for (name, source, expected) in cases {
        let input = dir.0.join(format!("{name}.nova"));
        std::fs::write(&input, source).unwrap();
        #[cfg(feature = "legacy-vm")]
        let reference = vm_output(&input);
        #[cfg(not(feature = "legacy-vm"))]
        let reference = expected.to_string();
        assert_eq!(reference, expected, "VM reference for {name}");
        let modes: &[&str] = if name == "hello" {
            &["--debug", "--release"]
        } else {
            &["--debug"]
        };
        for mode in modes {
            let output = dir.0.join(if cfg!(windows) {
                format!("{name}.exe")
            } else {
                name.into()
            });
            let build = Command::new(env!("CARGO_BIN_EXE_nova"))
                .arg("build")
                .arg(&input)
                .arg(mode)
                .arg("-o")
                .arg(&output)
                .output()
                .unwrap();
            assert!(
                build.status.success(),
                "{name} {mode}: {}",
                String::from_utf8_lossy(&build.stderr)
            );
            check_format(&output);
            let run = Command::new(&output).current_dir(&dir.0).output().unwrap();
            assert!(
                run.status.success(),
                "{name}: {}",
                String::from_utf8_lossy(&run.stderr)
            );
            assert_eq!(String::from_utf8_lossy(&run.stdout), reference, "{name}");
        }
    }
}

#[test]
fn native_run_and_diagnostics() {
    let dir = Directory::new();
    let input = dir.0.join("hello.nova");
    std::fs::write(&input, "print(\"native\")\nstop\n").unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_nova"))
        .arg("run")
        .arg(&input)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(run.stdout, b"native\n");
    std::fs::write(&input, "get MissingModule\nstop\n").unwrap();
    let build = Command::new(env!("CARGO_BIN_EXE_nova"))
        .arg("build")
        .arg(&input)
        .output()
        .unwrap();
    assert!(!build.status.success());
    assert!(String::from_utf8_lossy(&build.stderr).contains("ImportError"));
    std::fs::write(&input, "from Math get sqrt as value, pi as value\nstop\n").unwrap();
    let duplicate = Command::new(env!("CARGO_BIN_EXE_nova"))
        .arg("build")
        .arg(&input)
        .output()
        .unwrap();
    assert!(!duplicate.status.success());
    assert!(String::from_utf8_lossy(&duplicate.stderr).contains("duplicate imported name"));

    std::fs::write(&input, "get System\nprint(System.args())\nstop\n").unwrap();
    let args = Command::new(env!("CARGO_BIN_EXE_nova"))
        .arg("run")
        .arg(&input)
        .arg("example")
        .output()
        .unwrap();
    assert!(
        args.status.success(),
        "{}",
        String::from_utf8_lossy(&args.stderr)
    );
    assert_eq!(args.stdout, b"[example]\n");

    std::fs::write(&input, "x = 1\nprint(x / 0)\nstop\n").unwrap();
    let failure = Command::new(env!("CARGO_BIN_EXE_nova"))
        .arg("run")
        .arg(&input)
        .output()
        .unwrap();
    let message = String::from_utf8_lossy(&failure.stderr);
    assert!(!failure.status.success());
    assert!(
        message.contains("Division by zero") && message.contains("hello.nova:2:"),
        "{message}"
    );
}

#[test]
fn native_closure_captures_function_locals() {
    let dir = Directory::new();
    let input = dir.0.join("closure.nova");
    std::fs::write(
        &input,
        "function make(x):\n    return lambda y: x + y\nf = make(3)\nprint(f(4))\nstop\n",
    )
    .unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_nova"))
        .arg("run")
        .arg(&input)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(run.stdout, b"7\n");
}

#[test]
fn module_functions_cannot_read_another_modules_variables() {
    let dir = Directory::new();
    std::fs::write(dir.0.join("secret.nova"), "hidden = 7\nstop\n").unwrap();
    std::fs::write(
        dir.0.join("reader.nova"),
        "function peek():\n    return hidden\nstop\n",
    )
    .unwrap();
    let input = dir.0.join("main.nova");
    std::fs::write(&input, "get reader\nprint(reader.peek())\nstop\n").unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_nova"))
        .arg("run")
        .arg(&input)
        .output()
        .unwrap();
    assert!(!run.status.success());
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(
        stderr.contains("Undefined variable 'hidden'"),
        "unexpected error: {stderr}"
    );
}
