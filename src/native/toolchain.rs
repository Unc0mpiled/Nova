use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildMode {
    Debug,
    Release,
}

static NEXT: AtomicU64 = AtomicU64::new(0);
struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Result<Self, String> {
        let base = std::env::temp_dir();
        for _ in 0..100 {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = base.join(format!("nova-native-{}-{n}", std::process::id()));
            match std::fs::create_dir(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(format!("Cannot create build directory: {e}")),
            }
        }
        Err("Cannot allocate a build directory.".into())
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn compiler() -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os("NOVA_RUSTC") {
        return Ok(path.into());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let bundled = exe
        .parent()
        .unwrap_or(Path::new("."))
        .join("native-toolchain")
        .join("bin")
        .join(if cfg!(windows) { "rustc.exe" } else { "rustc" });
    if bundled.is_file() {
        return Ok(bundled);
    }
    Ok(PathBuf::from(if cfg!(windows) {
        "rustc.exe"
    } else {
        "rustc"
    }))
}

fn compile(
    source: &str,
    directory: &Path,
    mode: BuildMode,
    pdb_name: Option<&std::ffi::OsStr>,
) -> Result<PathBuf, String> {
    let target = match (std::env::consts::ARCH, std::env::consts::OS) {
        ("x86_64", "windows") => "x86_64-pc-windows-msvc",
        ("x86_64", "linux") => "x86_64-unknown-linux-gnu",
        _ => return Err("Native builds require x86-64 Windows or Linux.".into()),
    };
    std::fs::write(directory.join("program.rs"), source)
        .map_err(|e| format!("Write native source: {e}"))?;
    let rustc = compiler()?;
    let executable = if cfg!(windows) {
        "program.exe"
    } else {
        "program"
    };
    let object = if cfg!(windows) {
        "program.obj"
    } else {
        "program.o"
    };
    let mut command = Command::new(&rustc);
    command
        .current_dir(directory)
        .args([
            "program.rs",
            "--edition=2024",
            "--crate-name",
            "nova_program",
            "--target",
            target,
        ])
        .arg(format!("--emit=obj={object},link={executable}"))
        .args([
            "-C",
            if mode == BuildMode::Release {
                "opt-level=3"
            } else {
                "opt-level=0"
            },
        ]);
    if mode == BuildMode::Debug {
        command.args(["-C", "debuginfo=2"]);
        if cfg!(windows) {
            if let Some(name) = pdb_name {
                command
                    .arg("-C")
                    .arg(format!("link-arg=/PDBALTPATH:{}", name.to_string_lossy()));
            }
        }
    }
    if cfg!(windows) {
        command.args(["-C", "target-feature=+crt-static"]);
    }
    if let Some(root) = rustc.parent().and_then(Path::parent) {
        let linker = root
            .join("lib")
            .join("rustlib")
            .join("x86_64-pc-windows-msvc")
            .join("bin")
            .join("rust-lld.exe");
        if linker.is_file() {
            command
                .arg("-C")
                .arg(format!("linker={}", linker.display()));
            let libs = root.join("native-libs");
            if libs.is_dir() {
                command.arg("-L").arg(format!("native={}", libs.display()));
            }
        }
    }
    let output = command.output().map_err(|e| format!(
        "Cannot start native compiler '{}': {e}. Install the complete Nova distribution or set NOVA_RUSTC for development.", rustc.display()))?;
    if !output.status.success() {
        return Err(format!(
            "Native compiler/linker failed ({}):\n{}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let result = directory.join(executable);
    if !result.is_file() || !directory.join(object).is_file() {
        return Err("Native compiler did not produce the executable and object file.".into());
    }
    Ok(result)
}

pub fn build(input: &Path, output: Option<&Path>, mode: BuildMode) -> Result<PathBuf, String> {
    let source = super::generate(input)?;
    let destination = output.map(Path::to_path_buf).unwrap_or_else(|| {
        if cfg!(windows) {
            input.with_extension("exe")
        } else {
            input.with_extension("")
        }
    });
    let pdb_path = destination.with_extension("pdb");
    let scratch = Scratch::new()?;
    let executable = compile(&source, &scratch.0, mode, pdb_path.file_name())?;
    std::fs::copy(&executable, &destination)
        .map_err(|e| format!("Cannot write '{}': {e}", destination.display()))?;
    if cfg!(windows) && mode == BuildMode::Debug {
        let pdb = executable.with_extension("pdb");
        if pdb.is_file() {
            std::fs::copy(pdb, pdb_path).map_err(|e| format!("Cannot write debug symbols: {e}"))?;
        }
    }
    Ok(destination)
}

pub fn run(input: &Path, args: &[String]) -> Result<ExitStatus, String> {
    let source = super::generate(input)?;
    let scratch = Scratch::new()?;
    let executable = compile(&source, &scratch.0, BuildMode::Debug, None)?;
    Command::new(executable)
        .args(args)
        .status()
        .map_err(|e| format!("Cannot run native executable: {e}"))
}

pub fn doctor() -> String {
    match compiler() {
        Ok(path) => match Command::new(&path).arg("--version").output() {
            Ok(output) if output.status.success() => format!(
                "Native backend: LLVM via {} ({})",
                String::from_utf8_lossy(&output.stdout).trim(),
                path.display()
            ),
            Ok(output) => format!(
                "Native backend unavailable: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ),
            Err(e) => format!("Native backend unavailable ({}): {e}", path.display()),
        },
        Err(e) => format!("Native backend unavailable: {e}"),
    }
}
