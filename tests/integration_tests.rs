use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use nova::compiler;
use nova::lexer::Lexer;
use nova::parser::Parser;
use nova::vm::Vm;

fn run_source(source: &str, path: &Path) -> Result<Vec<String>, String> {
    let tokens = Lexer::new(source).tokenize()?;
    let program = Parser::new(tokens).parse()?;
    let chunk = compiler::compile(&program)?;
    let mut vm = Vm::with_source_path(chunk, path);
    vm.run().map_err(|error| error.to_string())?;
    Ok(vm.take_output())
}

#[cfg(windows)]
#[test]
fn process_lookup_method_syntax_and_none_literal() {
    use nova::stdlib::builtin_modules;

    // The new Process exports must be registered.
    let modules = builtin_modules();
    for name in ["pid", "pids", "open", "close", "memory_info", "inject_dll"] {
        assert!(
            modules["Process"].contains_key(name),
            "missing Process.{name}"
        );
    }

    let script = r#"
get Process
get Files
get System
get Random
get Time

ok = true

Random.seed(int(Time.now() * 1000000))
suffix = Random.integer(100000, 999999)
temp = System.temporary_directory()
name = "nova-int-" + str(suffix) + ".exe"
Files.copy("C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe", temp + "\\" + name)
child = Process.start(temp + "\\" + name, ["-NoProfile", "-Command", "Start-Sleep -Seconds 30"])

if Process.pid(name) != child:
    ok = false
    print("FAIL pid")
if Process.exists(name) != true:
    ok = false
    print("FAIL exists")
if len(Process.pids(name)) != 1:
    ok = false
    print("FAIL pids")

proc = Process.open(child)
if proc == none:
    ok = false
    print("FAIL open none")
else:
    if proc.id != child:
        ok = false
        print("FAIL id")
    if proc.running != true:
        ok = false
        print("FAIL running")
    mem = proc.memory_info()
    if mem["pid"] != child:
        ok = false
        print("FAIL mem pid")
    if mem["working_set"] <= 0:
        ok = false
        print("FAIL working_set")
    if Process.memory_info(proc)["pid"] != child:
        ok = false
        print("FAIL module mem pid")

    by_name = Process.open(name)
    if by_name == none:
        ok = false
        print("FAIL open by name")
    else:
        if by_name.id != child:
            ok = false
            print("FAIL by_name id")
        inj = Process.inject_dll(child, "C:\\Windows\\System32\\kernel32.dll")
        if inj["success"] != true:
            ok = false
            print("FAIL inject")
        Process.close(by_name)

    proc.close()
    if Process.close(proc) != none:
        ok = false
        print("FAIL close")

if Process.pid("nova-absent-928374.exe") != none:
    ok = false
    print("FAIL missing pid not none")
if len(Process.pids("nova-absent-928374.exe")) != 0:
    ok = false
    print("FAIL missing pids not empty")

a = Process.start("powershell", ["-NoProfile", "-Command", "Start-Sleep -Seconds 30"])
b = Process.start("powershell", ["-NoProfile", "-Command", "Start-Sleep -Seconds 30"])
if Process.pid("powershell.exe") != none:
    ok = false
    print("FAIL multiple not none")

Process.kill(child)
Process.kill(a)
Process.kill(b)

if ok == true:
    print("PROCESS_LOOKUP_INTEGRATION_OK")
else:
    print("PROCESS_LOOKUP_INTEGRATION_FAILED")
stop
"#;

    match run_source(script, Path::new("process_lookup_test.nova")) {
        Ok(lines) => {
            let joined = lines.join("\n");
            assert!(
                joined.contains("PROCESS_LOOKUP_INTEGRATION_OK"),
                "process lookup integration did not succeed; output:\n{joined}"
            );
        }
        Err(err) => panic!("script failed: {err}"),
    }
}

#[cfg(windows)]
#[test]
fn process_lookup_spotify_example_runs() {
    // The user-facing Spotify example. On a machine without Spotify it should
    // cleanly report that Spotify is not running; with Spotify installed it
    // opens and inspects it. Either way it must run to completion and mention
    // Spotify.
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("examples")
        .join("process_lookup_spotify.nova");
    let output = run_source(&fs::read_to_string(&path).unwrap(), &path)
        .unwrap_or_else(|error| panic!("process_lookup_spotify.nova failed: {error}"));
    let joined = output.join("\n");
    assert!(
        joined.contains("Spotify"),
        "Spotify example output should mention Spotify; got:\n{joined}"
    );
}

#[cfg(windows)]
#[test]
fn process_inject_dll_executes_inside_target_process() {
    // Build the demo marker DLL (writes a file when loaded into a target) and
    // inject it into a live process, then verify the marker appears - proving
    // the injected DLL's DllMain executes inside the target process.
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let source = manifest.join("examples/inject_dll_source/marker_dll.rs");
    if !source.exists() {
        return; // demo source not present; nothing to verify
    }
    let dir = std::env::temp_dir().join(format!("nova_inject_test_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let dll = dir.join("marker.dll");
    let marker = dir.join("marker.txt");
    let _ = std::fs::remove_file(&marker);

    // Build the DLL with the system rustc (skip if unavailable).
    let built = Command::new("rustc")
        .args(["--crate-type", "cdylib", "-O"])
        .arg(&source)
        .arg("-o")
        .arg(&dll)
        .output();
    let Ok(built) = built else { return };
    if !built.status.success() {
        let _ = std::fs::remove_file(&dll);
        return; // toolchain unavailable; skip rather than fail
    }

    // The portable DLL reads NOVA_INJECT_MARKER from its environment; the
    // target inherits it and writes the marker there.
    // SAFETY: test-only env tweak for the spawned target, cleaned up below.
    unsafe { std::env::set_var("NOVA_INJECT_MARKER", &marker) };

    let dll_arg = dll.to_string_lossy().replace('\\', "\\\\");
    let marker_arg = marker.to_string_lossy().replace('\\', "\\\\");
    let script = format!(
        r#"
get Process
get Files
get Time

child = Process.start("powershell", ["-NoProfile", "-Command", "Start-Sleep -Seconds 30"])
result = Process.inject_dll(child, "{dll}", {{"timeout_ms": 5000}})
Time.sleep(1.5)
if result["success"] and Files.exists("{marker}"):
    print("INJECT_EXECUTED_IN_TARGET_OK")
else:
    print("INJECT_FAILED success=", result["success"], "exists=", Files.exists("{marker}"))
Process.kill(child)
stop
"#,
        dll = dll_arg,
        marker = marker_arg
    );

    match run_source(&script, Path::new("inject_target_test.nova")) {
        Ok(lines) => {
            let joined = lines.join("\n");
            assert!(
                joined.contains("INJECT_EXECUTED_IN_TARGET_OK"),
                "DLL did not execute inside the target process; output:\n{joined}"
            );
        }
        Err(err) => panic!("inject test script failed: {err}"),
    }

    unsafe { std::env::remove_var("NOVA_INJECT_MARKER") };
    let _ = std::fs::remove_file(&marker);
    let _ = std::fs::remove_file(&dll);
    let _ = std::fs::remove_dir(&dir);
}

#[cfg(windows)]
#[test]
fn process_inject_spotify_example_runs() {
    // The Spotify injection example is a demo: it may report that Spotify or
    // the sample DLL is absent, but it must run to completion and print output
    // (the actual injection path is covered end-to-end by
    // process_inject_dll_executes_inside_target_process).
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("examples")
        .join("inject_spotify.nova");
    let output = run_source(&fs::read_to_string(&path).unwrap(), &path)
        .unwrap_or_else(|error| panic!("inject_spotify.nova failed: {error}"));
    assert!(!output.is_empty(), "inject_spotify.nova produced no output");
}

#[test]
fn every_non_ui_example_compiles_and_runs_with_expected_output() {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
    let mut paths = fs::read_dir(&examples)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            let Some(stem) = path.file_stem().and_then(|name| name.to_str()) else {
                return false;
            };
            path.extension().and_then(|extension| extension.to_str()) == Some("nova")
                && !stem.starts_with("ui_")
                && !stem.starts_with("windows_")
                // process_lookup_spotify.nova / inject_spotify.nova are conditional demos
                // whose output depends on whether Spotify / a DLL are present, so
                // they are not part of the deterministic snapshot (covered by the
                // *_example_runs smoke tests below).
                && stem != "process_lookup_spotify"
                && stem != "inject_spotify"
        })
        .collect::<Vec<_>>();
    paths.sort();

    let expected = [
        (
            "built_in_libraries",
            "9 5 4 NOVA math | time | string 3 true",
        ),
        ("classes", "Alex\n75"),
        ("collections", "[1, 7, 3] {enabled: true}"),
        ("conditions", "Passed"),
        ("hello", "Hello from Nova!"),
        ("imports", "25 9 nested Nova module"),
        ("memory", "12345 16 16"),
        ("point_module", "7"),
        ("variables", "fifteen true"),
    ];
    assert_eq!(
        paths.len(),
        expected.len(),
        "update expected example outputs"
    );
    for path in paths {
        let name = path.file_stem().unwrap().to_str().unwrap();
        let output = run_source(&fs::read_to_string(&path).unwrap(), &path)
            .unwrap_or_else(|error| panic!("{} failed: {error}", path.display()));
        let expected_output = expected
            .iter()
            .find(|(example, _)| *example == name)
            .unwrap_or_else(|| panic!("no expected output recorded for {name}"))
            .1;
        let output_joined = output.join("\n");
        assert_eq!(output_joined, expected_output, "{}", path.display());
    }
}

fn windows_example_paths() -> Vec<PathBuf> {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
    let mut paths = fs::read_dir(&examples)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.extension().and_then(|extension| extension.to_str()) == Some("nova")
                && path
                    .file_stem()
                    .and_then(|name| name.to_str())
                    .is_some_and(|stem| stem.starts_with("windows_"))
        })
        .collect::<Vec<_>>();
    paths.sort();
    assert!(!paths.is_empty(), "expected Windows example programs");
    paths
}

#[cfg(windows)]
#[test]
fn windows_examples_run_and_produce_output() {
    // Windows examples print live process IDs, memory sizes, and other
    // machine-specific values, so verify that they execute and print output
    // instead of matching an exact transcript.
    for path in windows_example_paths() {
        let output = run_source(&fs::read_to_string(&path).unwrap(), &path)
            .unwrap_or_else(|error| panic!("{} failed: {error}", path.display()));
        assert!(
            !output.is_empty() && output.iter().any(|line| !line.trim().is_empty()),
            "{} produced no output",
            path.display()
        );
    }
}

#[cfg(not(windows))]
#[test]
fn windows_examples_report_platform_errors_off_windows() {
    for path in windows_example_paths() {
        let error = run_source(&fs::read_to_string(&path).unwrap(), &path)
            .expect_err("Windows examples should not run on this platform");
        assert!(
            error.contains("available only on Windows"),
            "{} returned an unexpected error: {error}",
            path.display()
        );
    }
}

#[test]
fn cli_accepts_a_source_path_containing_spaces() {
    let directory = std::env::temp_dir().join(format!("nova cli smoke {}", std::process::id()));
    fs::create_dir_all(&directory).unwrap();
    let source_path: PathBuf = directory.join("program with spaces.nova");
    fs::write(&source_path, "print(\"space path works\")\nstop\n").unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_nova"))
        .arg(&source_path)
        .output()
        .expect("Nova CLI should start");
    let _ = fs::remove_dir_all(&directory);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "space path works\n"
    );
}

#[test]
fn cli_errors_include_the_source_path_and_runtime_location() {
    let directory = std::env::temp_dir().join(format!("nova cli error {}", std::process::id()));
    fs::create_dir_all(&directory).unwrap();
    let source_path: PathBuf = directory.join("bad program.nova");
    fs::write(&source_path, "value = 10 / 0\nstop\n").unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_nova"))
        .arg(&source_path)
        .output()
        .expect("Nova CLI should start");
    let _ = fs::remove_dir_all(&directory);
    assert!(!output.status.success());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains(&source_path.display().to_string()));
    assert!(stderr.contains("line 1, column 12"));
}

#[test]
fn cli_resolves_imports_from_the_source_file_when_cwd_differs() {
    let project = std::env::temp_dir().join(format!("nova imports project {}", std::process::id()));
    let other = std::env::temp_dir().join(format!("nova imports cwd {}", std::process::id()));
    fs::create_dir_all(project.join("src")).unwrap();
    fs::create_dir_all(&other).unwrap();
    let source_path = project.join("main.nova");
    fs::write(
        &source_path,
        "from src.settings get version\nprint(version)\nstop\n",
    )
    .unwrap();
    fs::write(
        project.join("src/settings.nova"),
        "version = \"1.0\"\nstop\n",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_nova"))
        .arg(&source_path)
        .current_dir(&other)
        .output()
        .expect("Nova CLI should start");
    let _ = fs::remove_dir_all(project);
    let _ = fs::remove_dir_all(other);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "1.0\n");
}
