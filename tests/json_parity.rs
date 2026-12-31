use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Directory(PathBuf);
impl Directory {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "nova-json-parity-{}-{}",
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

fn native_output(dir: &Directory, input: &Path, name: &str) -> String {
    let output = dir.0.join(if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.into()
    });
    let build = Command::new(env!("CARGO_BIN_EXE_nova"))
        .arg("build")
        .arg(input)
        .arg("--debug")
        .arg("-o")
        .arg(&output)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "native JSON build failed: {}",
        String::from_utf8_lossy(&build.stderr)
    );
    let run = Command::new(&output).current_dir(&dir.0).output().unwrap();
    assert!(
        run.status.success(),
        "native JSON program failed: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    String::from_utf8_lossy(&run.stdout).into_owned()
}

const JSON_PROGRAM: &str = r#"get JSON
parsed = JSON.parse("{\"name\":\"Nova\",\"nested\":{\"items\":[1,2,3],\"ok\":true,\"missing\":null},\"unicode\":\"caf\\u00e9\",\"escaped\":\"line\\nquote\\\"end\"}")
print(parsed["name"])
print(parsed["nested"]["items"][1])
print(parsed["nested"]["ok"])
print(parsed["nested"]["missing"] == none)
print(parsed["unicode"])
print(parsed["escaped"])
print(JSON.stringify(parsed["nested"]["items"]))
print(JSON.stringify(parsed["nested"]["ok"]))
print(JSON.stringify(parsed["nested"]["missing"]))
print(JSON.stringify("a\"b\\c\n"))
print(JSON.stringify(3.5))
print(JSON.stringify(42))
raw = JSON.stringify(parsed)
roundtrip = JSON.parse(raw)
print(roundtrip["name"])
print(roundtrip["nested"]["items"][2])
try:
    JSON.parse("{bad")
catch error:
    print("ERR:" + str(error))
stop
"#;

#[test]
fn json_native_and_vm_match() {
    let dir = Directory::new();
    let input = dir.0.join("json.nova");
    std::fs::write(&input, JSON_PROGRAM).unwrap();

    let native = native_output(&dir, &input, "json");
    let expected = "Nova\n2\ntrue\ntrue\ncaf\u{e9}\nline\nquote\"end\n[1,2,3]\ntrue\nnull\n\"a\\\"b\\\\c\\n\"\n3.5\n42\nNova\n3\nERR:Expected string.\n";
    assert_eq!(native, expected, "native JSON output");

    #[cfg(feature = "legacy-vm")]
    {
        let vm = vm_output(&input);
        assert_eq!(vm, native, "legacy VM and native JSON output differ");
        assert_eq!(vm, expected, "legacy VM JSON output");
    }
}

const JSON_EDGE_PROGRAM: &str = r#"get JSON
print(JSON.parse("\"\\uD83D\\uDE00\""))
print(JSON.parse("\"\\u00e9\""))
print(JSON.stringify(JSON.parse("1e2")))
print(JSON.stringify(JSON.parse("-1.5E-2")))
stop
"#;

#[test]
fn json_edge_cases_native_and_vm_match() {
    let dir = Directory::new();
    let input = dir.0.join("json_edges.nova");
    std::fs::write(&input, JSON_EDGE_PROGRAM).unwrap();

    let native = native_output(&dir, &input, "json_edges");
    let expected = "\u{1F600}\né\n100\n-0.015\n";
    assert_eq!(native, expected, "native JSON edge output");

    #[cfg(feature = "legacy-vm")]
    {
        let vm = vm_output(&input);
        assert_eq!(vm, native, "legacy VM and native JSON edge output differ");
    }
}

#[test]
fn json_malformed_inputs_match_across_backends() {
    let cases = [
        (r#""\"\\uD83D\"""#, "Unpaired high surrogate."),
        (r#""\"\\uDE00\"""#, "Unpaired low surrogate."),
        (r#""\"\\x\"""#, "Unknown escape."),
        ("\"01\"", "Invalid number: leading zero."),
        ("\"1.\"", "Invalid number: incomplete fraction."),
        ("\"1e\"", "Invalid number: incomplete exponent."),
        ("\"1e+\"", "Invalid number: incomplete exponent."),
    ];
    for (index, (json_literal, expected_error)) in cases.into_iter().enumerate() {
        let dir = Directory::new();
        let source = format!(
            "get JSON\ntry:\n    JSON.parse({json_literal})\ncatch error:\n    print(str(error))\nstop\n"
        );
        let input = dir.0.join(format!("json_error_{index}.nova"));
        std::fs::write(&input, source).unwrap();
        let native = native_output(&dir, &input, &format!("json_error_{index}"));
        assert_eq!(native, format!("{expected_error}\n"), "native case {index}");
        #[cfg(feature = "legacy-vm")]
        {
            let vm = vm_output(&input);
            assert_eq!(vm, native, "legacy VM case {index} differs from native");
        }
    }
}
