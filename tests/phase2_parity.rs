use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Directory(PathBuf);
impl Directory {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "nova-phase2-parity-{}-{}",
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
        "native build failed: {}",
        String::from_utf8_lossy(&build.stderr)
    );
    let run = Command::new(&output).current_dir(&dir.0).output().unwrap();
    assert!(
        run.status.success(),
        "native program failed: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    String::from_utf8_lossy(&run.stdout).into_owned()
}

fn run_parity(name: &str, source: &str, checks: impl Fn(&str)) {
    let dir = Directory::new();
    let input = dir.0.join(format!("{name}.nova"));
    std::fs::write(&input, source).unwrap();
    let native = native_output(&dir, &input, name);
    checks(&native);
    #[cfg(feature = "legacy-vm")]
    {
        let vm = vm_output(&input);
        assert_eq!(vm, native, "{name}: legacy VM and native output differ");
    }
}

#[test]
fn random_native_and_vm_match() {
    run_parity(
        "random",
        r#"get Random
Random.seed(424242)
a = Random.integer(1, 100)
b = Random.integer(-5, 5)
c = Random.boolean()
d = Random.choice(["x", "y", "z"])
e = Random.shuffle([1, 2, 3, 4, 5])
f = Random.float()
print(a)
print(b)
print(c)
print(d)
print(e)
print(f)
stop
"#,
        |out| {
            assert!(out.contains("true") || out.contains("false"));
            assert!(out.contains("[") && out.contains("]"));
        },
    );
}

#[test]
fn csv_native_and_vm_match() {
    run_parity(
        "csv",
        r#"get CSV
data = "name,note\r\nNova,\"hello, world\"\r\nAlice,\"say \"\"hi\"\"\"\r\n"
rows = CSV.parse(data)
print(rows[0][0])
print(rows[0][1])
print(rows[1][0])
print(rows[1][1])
print(CSV.stringify(rows))
try:
    CSV.parse("\"unterminated")
catch error:
    print("ERR:" + str(error))
stop
"#,
        |out| {
            assert!(
                out.contains("Nova\nhello, world"),
                "unexpected CSV output: {out:?}"
            );
            assert!(
                out.contains("ERR:Invalid CSV: unterminated quoted field."),
                "missing CSV error: {out:?}"
            );
        },
    );
}

#[test]
fn datetime_native_and_vm_match() {
    run_parity(
        "datetime",
        r#"get DateTime
t = DateTime.parse("2020-02-29T12:34:56Z")
print(t)
print(DateTime.format(t, "%Y-%m-%d %H:%M:%S"))
try:
    DateTime.parse("2021-02-29")
catch error:
    print("ERR:" + str(error))
stop
"#,
        |out| {
            assert!(out.contains("1582979696"));
            assert!(out.contains("2020-02-29 12:34:56"));
            assert!(out.contains("ERR:DateTime.parse received an invalid calendar date."));
        },
    );
}

#[test]
fn network_resolve_native_and_vm_match() {
    run_parity(
        "network",
        "get Network\nget Collections\nresult = Network.resolve(\"localhost\")\nprint(Collections.len(result) > 0)\nstop\n",
        |out| {
            assert!(out.trim() == "true");
        },
    );
}

#[test]
fn crypto_native_and_vm_match() {
    run_parity(
        "crypto",
        "get Crypto\nget Collections\nprint(Crypto.sha256(\"abc\"))\nprint(Crypto.sha512(\"abc\"))\nprint(Crypto.hmac_sha256(\"key\", \"The quick brown fox jumps over the lazy dog\"))\nprint(Collections.len(Crypto.random_bytes(16)))\nstop\n",
        |out| {
            assert!(
                out.contains("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
            );
            assert!(out.contains(
                "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"
            ));
            assert!(
                out.contains("f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8")
            );
            assert!(out.contains("16"));
        },
    );
}

#[test]
fn process_program_native_and_vm_match() {
    let source = r#"get Process
get Program
get Collections
started = Process.start("powershell", ["-NoProfile", "-Command", "Start-Sleep -Seconds 8"])
print(Process.is_running(started))
print(Process.exists(started))
Process.kill(started)
print("killed")
print("PC", Collections.len(Process.list()))
print("PG", Collections.len(Program.list()))
stop
"#;

    let count_from = |output: &str, prefix: &str| -> usize {
        output
            .lines()
            .find(|l| l.starts_with(prefix))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|n| n.parse::<usize>().ok())
            .unwrap_or(0)
    };

    // Native execution
    let dir = Directory::new();
    let input = dir.0.join("process.nova");
    std::fs::write(&input, source).unwrap();
    let native = native_output(&dir, &input, "process");
    let lines: Vec<&str> = native.lines().collect();
    assert_eq!(
        lines.get(0),
        Some(&"true"),
        "native: started process should be running"
    );
    assert_eq!(lines.get(1), Some(&"true"), "native: exists should be true");
    assert_eq!(
        lines.get(2),
        Some(&"killed"),
        "native: kill should return without error"
    );
    let pc = count_from(&native, "PC");
    let pg = count_from(&native, "PG");
    assert!(pc > 0, "native: process list count missing or zero");
    assert!(pg > 0, "native: program list count missing or zero");
    assert_eq!(
        pc, pg,
        "native: Process and Program list counts should match"
    );

    // Legacy VM execution
    #[cfg(feature = "legacy-vm")]
    {
        let vm = vm_output(&input);
        let vlines: Vec<&str> = vm.lines().collect();
        assert_eq!(
            vlines.get(0),
            Some(&"true"),
            "vm: started process should be running"
        );
        assert_eq!(vlines.get(1), Some(&"true"), "vm: exists should be true");
        assert_eq!(
            vlines.get(2),
            Some(&"killed"),
            "vm: kill should return without error"
        );
        let vpc = count_from(&vm, "PC");
        let vpg = count_from(&vm, "PG");
        assert!(vpc > 0, "vm: process list count missing or zero");
        assert!(vpg > 0, "vm: program list count missing or zero");
        assert_eq!(vpc, vpg, "vm: Process and Program list counts should match");
    }
}

#[test]
fn http_local_server_parity() {
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::Arc;
    use std::thread;

    fn serve_once(listener: TcpListener, respond: Arc<dyn Fn(&[u8]) -> Vec<u8> + Send + Sync>) {
        thread::spawn(move || {
            for stream in listener.incoming() {
                match stream {
                    Ok(mut stream) => {
                        let respond = respond.clone();
                        thread::spawn(move || {
                            let mut buf = Vec::new();
                            loop {
                                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                                    break;
                                }
                                let mut chunk = [0u8; 4096];
                                match stream.read(&mut chunk) {
                                    Ok(0) => break,
                                    Ok(n) => buf.extend_from_slice(&chunk[..n]),
                                    Err(_) => break,
                                }
                                if buf.len() > 1_000_000 {
                                    break;
                                }
                            }
                            let header_end = buf
                                .windows(4)
                                .position(|w| w == b"\r\n\r\n")
                                .unwrap_or(buf.len());
                            let head_end = header_end + 4;
                            let mut body = buf[head_end..].to_vec();
                            let mut content_length: Option<usize> = None;
                            let head = String::from_utf8_lossy(&buf[..header_end]);
                            for line in head.lines().skip(1) {
                                if let Some((k, v)) = line.split_once(':') {
                                    if k.trim().eq_ignore_ascii_case("content-length") {
                                        content_length = v.trim().parse().ok();
                                    }
                                }
                            }
                            if let Some(cl) = content_length {
                                while body.len() < cl {
                                    let mut chunk = [0u8; 4096];
                                    match stream.read(&mut chunk) {
                                        Ok(0) => break,
                                        Ok(n) => body.extend_from_slice(&chunk[..n]),
                                        Err(_) => break,
                                    }
                                }
                                body.truncate(cl);
                            }
                            let resp = respond(&body);
                            let _ = stream.write_all(&resp);
                            let _ = stream.flush();
                        });
                    }
                    Err(_) => break,
                }
            }
        });
    }

    // GET endpoint
    let get_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let get_port = get_listener.local_addr().unwrap().port();
    serve_once(
        get_listener,
        Arc::new(|_req| {
            b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 11\r\n\r\nHello World"
                .to_vec()
        }),
    );

    // POST echo endpoint
    let post_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let post_port = post_listener.local_addr().unwrap().port();
    serve_once(
        post_listener,
        Arc::new(|req| {
            let body_len = req.len();
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\n\r\n{}",
                body_len,
                String::from_utf8_lossy(req)
            )
            .into_bytes()
        }),
    );

    let get_source = format!(
        r#"get HTTP
r = HTTP.get("http://127.0.0.1:{}/hello")
print(r["status"])
print(r["body"])
stop
"#,
        get_port
    );
    let post_source = format!(
        r#"get HTTP
r = HTTP.post("http://127.0.0.1:{}/echo", "echo-me")
print(r["status"])
print(r["body"])
stop
"#,
        post_port
    );

    for (name, source) in [("http_get", get_source), ("http_post", post_source)] {
        let dir = Directory::new();
        let input = dir.0.join(format!("{name}.nova"));
        std::fs::write(&input, source).unwrap();
        let native = native_output(&dir, &input, name);

        #[cfg(feature = "legacy-vm")]
        {
            let vm = vm_output(&input);
            assert_eq!(
                vm, native,
                "{name}: legacy VM and native HTTP output differ"
            );
        }

        let lines: Vec<&str> = native.lines().collect();
        assert_eq!(
            lines.get(0),
            Some(&"200"),
            "{name}: expected status 200, lines={:?}",
            lines
        );
        assert!(
            !lines.get(1).unwrap_or(&"").is_empty(),
            "{name}: expected non-empty body, lines={:?}",
            lines
        );
    }
}
