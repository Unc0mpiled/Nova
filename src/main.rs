use std::env;
use std::path::{Path, PathBuf};

use nova::native::{self, BuildMode};
use nova::updater::{self, UpdateConfig};
use nova::version;

const USAGE: &str = "
Nova - a small, fast programming language.

Usage:
  nova run <file.nova> [args...]     Run a Nova program (with program arguments)
  nova <file.nova> [args...]         Run a Nova program
  nova build <file.nova> [--debug|--release] [-o output]
  nova compile <file.nova> [--debug|--release] [-o output]
  nova build <file.nova> --target roblox [-o out.luau]
  nova --version                     Print the Nova version
  nova update --check                Check for an official update (no download)
  nova update --version              Print the latest available version
  nova update                        Install the latest official update (asks confirmation)
  nova update --yes                  Apply without confirmation
  nova update --channel              Show the update channel (stable|dev)
  nova update --channel dev|stable   Set the update channel
  nova doctor                        Show environment/installation diagnostics
  nova help                          Show this help

Options:
  -h, --help                         Show this help
  -V, --version                      Print the version

Program arguments are passed after the script path and readable in Nova via
System.args(). Use -- to separate Nova options from program arguments when
needed.

Exit codes:
  0  success
  1  runtime/compile error or update failure
  2  usage error
";

fn print_help() {
    print!("{USAGE}");
    #[cfg(feature = "legacy-vm")]
    println!("  nova legacy-run <file.nova> [args...]  Run with the opt-in legacy VM");
}

fn print_version() {
    println!("nova {} (native LLVM)", version::VERSION);
}

fn doctor() -> i32 {
    let exe = std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    println!("Nova version:      {}", version::VERSION);
    println!("Executable:        {}", exe);
    println!(
        "Platform:          {} {}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    println!("Stdlib:            embedded in the executable");
    println!("Native target:     x86-64 {}", std::env::consts::OS);
    println!("{}", native::doctor());
    println!(
        "Install directory: {}",
        updater::default_install_dir().display()
    );
    println!("Update manifest:   {}", {
        UpdateConfig::from_env()
            .map(|c| cfg_summary(&c))
            .unwrap_or_else(|e| format!("(unavailable: {e})"))
    });
    println!("Update channel:    {}", updater::saved_channel());
    0
}

fn cfg_summary(cfg: &UpdateConfig) -> String {
    let configured = !cfg.manifest_url.starts_with("OFFICIAL_RELEASE_URL")
        && !cfg.public_key_hex.starts_with("OFFICIAL_PUBLIC_KEY");
    format!(
        "{} (channel {}, update source {})",
        if configured {
            "configured"
        } else {
            "NOT configured (no official releases yet)"
        },
        cfg.channel,
        if configured { "set" } else { "placeholder" }
    )
}

fn run_program(path: &Path, program_args: &[String]) -> Result<(), String> {
    let status = native::run(path, program_args)?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("Program exited with {status}."))
    }
}

#[cfg(feature = "legacy-vm")]
fn run_legacy_program(path: &Path, program_args: &[String]) -> Result<(), String> {
    let source = std::fs::read_to_string(path)
        .map_err(|e| format!("Cannot read '{}': {e}", path.display()))?;
    let tokens = nova::lexer::Lexer::new(&source)
        .tokenize()
        .map_err(|e| format!("{}: Lexer: {e}", path.display()))?;
    let program = nova::parser::Parser::new(tokens)
        .parse()
        .map_err(|e| format!("{}: Parser: {e}", path.display()))?;
    let chunk = nova::compiler::compile(&program)
        .map_err(|e| format!("{}: Compiler: {e}", path.display()))?;
    *nova::PROGRAM_ARGS.lock().unwrap() = program_args.to_vec();
    let mut vm = nova::vm::Vm::with_source_path(chunk, path);
    vm.run()
        .map_err(|e| format!("{}: Runtime: {e}", path.display()))?;
    for line in vm.take_output() {
        println!("{line}");
    }
    Ok(())
}

/// Dispatch a single command line. Returns the process exit code.
fn dispatch(args: &[String]) -> i32 {
    let Some(first) = args.first() else {
        eprint!("{USAGE}");
        return 2;
    };

    match first.as_str() {
        "--help" | "-h" | "help" => {
            print_help();
            0
        }
        "--version" | "-V" | "version" => {
            print_version();
            0
        }
        "doctor" => doctor(),
        #[cfg(feature = "legacy-vm")]
        "legacy-run" => {
            let Some(file) = args.get(1) else {
                eprintln!("nova legacy-run: missing <file.nova>");
                return 2;
            };
            match run_legacy_program(&PathBuf::from(file), &args[2..]) {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("Nova error: {e}");
                    1
                }
            }
        }
        "run" => {
            let Some(file) = args.get(1) else {
                eprintln!("nova run: missing <file.nova>");
                eprint!("{USAGE}");
                return 2;
            };
            let path = PathBuf::from(file);
            let program_args: Vec<String> = args.get(2..).unwrap_or(&[]).to_vec();
            match run_program(&path, &program_args) {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("Nova error: {e}");
                    1
                }
            }
        }
        "build" => dispatch_build(&args[1..]),
        "compile" => dispatch_build(&args[1..]),
        "update" => dispatch_update(&args[1..]),
        other if other.ends_with(".nova") => {
            let path = PathBuf::from(other);
            let program_args: Vec<String> = args.get(1..).unwrap_or(&[]).to_vec();
            match run_program(&path, &program_args) {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("Nova error: {e}");
                    1
                }
            }
        }
        flag if flag.starts_with('-') => {
            eprintln!("nova: unknown option '{flag}'");
            eprint!("{USAGE}");
            2
        }
        other => {
            eprintln!(
                "nova: cannot run '{}' (not a .nova file or known command)",
                other
            );
            eprint!("{USAGE}");
            2
        }
    }
}

fn dispatch_build(args: &[String]) -> i32 {
    let Some(input) = args.first() else {
        eprintln!("nova build: missing <file.nova>");
        return 2;
    };
    let mut target = None;
    let mut output = None;
    let mut mode = BuildMode::Debug;
    let mut mode_set = false;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--target" => {
                if args.get(i + 1).is_none() {
                    eprintln!("nova build: missing target.");
                    return 2;
                }
                target = args.get(i + 1).cloned();
                i += 2;
            }
            "-o" | "--output" => {
                if args.get(i + 1).is_none() {
                    eprintln!("nova build: missing output path.");
                    return 2;
                }
                output = args.get(i + 1).cloned().map(PathBuf::from);
                i += 2;
            }
            "--debug" | "--release" => {
                if mode_set {
                    eprintln!("nova build: select one build mode.");
                    return 2;
                }
                mode = if args[i] == "--release" {
                    BuildMode::Release
                } else {
                    BuildMode::Debug
                };
                mode_set = true;
                i += 1;
            }
            other => {
                eprintln!("nova build: unknown option '{other}'");
                return 2;
            }
        }
    }
    if target.is_none() || target.as_deref() == Some("native") {
        return match native::build(&PathBuf::from(input), output.as_deref(), mode) {
            Ok(path) => {
                println!("{}", path.display());
                0
            }
            Err(e) => {
                eprintln!("Nova error: {e}");
                1
            }
        };
    }
    if target.as_deref() != Some("roblox") {
        eprintln!("nova build: unknown target.");
        return 2;
    }
    match nova::roblox::build_file(&PathBuf::from(input), output.as_deref()) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("Nova error: {e}");
            1
        }
    }
}

fn dispatch_update(args: &[String]) -> i32 {
    // Channel inspection/setting: `nova update --channel` (show) or
    // `nova update --channel <stable|dev>` (set).
    let mut rest: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--channel" {
            match args.get(i + 1) {
                Some(v) if v == "stable" || v == "dev" => {
                    if let Err(e) = updater::set_channel(v) {
                        eprintln!("Nova error: {e}");
                        return 1;
                    }
                    println!("Update channel set to: {v}");
                    return 0;
                }
                _ => {
                    println!("Update channel: {}", updater::saved_channel());
                    return 0;
                }
            }
        }
        rest.push(args[i].clone());
        i += 1;
    }
    let args = rest.as_slice();

    let installed = version::VERSION.to_string();
    let config = match UpdateConfig::from_env() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Nova error: {e}");
            return 1;
        }
    };

    // `update --version` / `update --check`: report only, never install.
    if args.iter().any(|a| a == "--version") {
        match updater::check(&config, &installed) {
            Ok(status) if status.has_update => {
                println!("{}", status.available_version);
                0
            }
            Ok(_) => {
                println!("{installed}");
                0
            }
            Err(e) => {
                // No configured/working release source: report installed version
                // and explain, without failing hard in a way that hides the cause.
                eprintln!("nova update: {e}");
                println!("{installed}");
                0
            }
        }
    } else if args.iter().any(|a| a == "--check") {
        match updater::check(&config, &installed) {
            Ok(status) if status.has_update => {
                println!(
                    "Update available: {} -> {} (channel {})",
                    status.installed_version, status.available_version, status.channel
                );
                if !status.release_notes.is_empty() {
                    println!("{}", status.release_notes);
                }
                0
            }
            Ok(_) => {
                println!("Nova is up to date ({installed}).");
                0
            }
            Err(e) => {
                eprintln!("Nova update check failed: {e}");
                1
            }
        }
    } else {
        // Full update.
        match updater::check(&config, &installed) {
            Ok(status) if !status.has_update => {
                println!("Nova is up to date ({installed}).");
                0
            }
            Ok(status) => {
                println!(
                    "Updating Nova {} -> {} (channel {})",
                    status.installed_version, status.available_version, status.channel
                );
                if !status.release_notes.is_empty() {
                    println!("{}", status.release_notes);
                }
                let assume_yes = args.iter().any(|a| a == "--yes");
                if !assume_yes {
                    print!("Apply this update? [y/N]: ");
                    let _ = std::io::Write::flush(&mut std::io::stdout());
                    let mut input = String::new();
                    let ok = std::io::stdin().read_line(&mut input).is_ok()
                        && input.trim().eq_ignore_ascii_case("y");
                    if !ok {
                        println!("Update cancelled.");
                        return 0;
                    }
                }
                match perform_update(&config, &status) {
                    Ok(new_version) => {
                        println!("Nova updated to {new_version}.");
                        0
                    }
                    Err(e) => {
                        eprintln!("Nova update failed: {e}");
                        1
                    }
                }
            }
            Err(e) => {
                eprintln!("Nova update check failed: {e}");
                1
            }
        }
    }
}

/// Download, verify, stage, and apply an update. When the running binary owns
/// the installation, the actual file swap is delegated to the standalone
/// `nova-updater` helper (a separate process, so the running `nova.exe` is not
/// locked). If the helper is unavailable, we apply in-process and warn.
fn perform_update(config: &UpdateConfig, status: &updater::UpdateStatus) -> Result<String, String> {
    let staging = std::env::temp_dir().join(format!("nova-update-{}", status.available_version));
    let _ = std::fs::remove_dir_all(&staging);

    // 1. Download + verify SHA-256 + extract to staging.
    let manifest = updater::fetch_verified_manifest(&config.manifest_url, &config.public_key()?)?;
    updater::download_and_stage(&manifest, &staging)?;

    // 2. Apply via the standalone helper so the running nova.exe is not replaced
    //    in place (helper is a separate process). Fall back to in-process apply.
    let install_dir = &config.install_dir;
    let helper = std::env::current_exe()
        .map(|p| p.with_file_name("nova-updater.exe"))
        .unwrap_or_else(|_| PathBuf::from("nova-updater.exe"));

    // When the running binary is the installed nova.exe it locks the install
    // directory, so delegate to the helper with --wait and exit immediately;
    // the helper swaps everything except the running exes, waits for this
    // process to exit, then replaces nova.exe and verifies.
    let self_is_installed = std::env::current_exe()
        .ok()
        .map(|p| {
            p.file_name().and_then(|f| f.to_str()) == Some("nova.exe")
                && p.parent().map(|d| d == install_dir).unwrap_or(false)
        })
        .unwrap_or(false);
    if self_is_installed && helper.exists() {
        let _ = std::process::Command::new(&helper)
            .arg("--apply")
            .arg(&staging)
            .arg("--install-dir")
            .arg(install_dir)
            .arg("--wait")
            .spawn();
        println!(
            "Update applying in the background; this process is exiting so the running executable can be replaced."
        );
        std::process::exit(0);
    }

    let apply_via_helper = helper.exists();
    if apply_via_helper {
        let output = std::process::Command::new(&helper)
            .arg("--apply")
            .arg(&staging)
            .arg("--install-dir")
            .arg(install_dir)
            .output()
            .map_err(|e| format!("run nova-updater: {e}"))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let _ = std::fs::remove_dir_all(&staging);
            return Err(format!("nova-updater failed: {stderr}"));
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        let new_version = stdout.trim().to_string();
        let _ = std::fs::remove_dir_all(&staging);
        Ok(if new_version.is_empty() {
            status.available_version.clone()
        } else {
            new_version
        })
    } else {
        // No helper: apply in-process. Note this cannot replace the running
        // nova.exe; the rest of the install (resources/config) can still update.
        eprintln!(
            "nova update: nova-updater.exe not found; applying in-process (the running nova.exe will not be replaced until restart/relaunch)."
        );
        let backup = install_dir.with_file_name("nova-backup-tmp");
        let _ = std::fs::remove_dir_all(&backup);
        match updater::apply_and_rollback(install_dir, &staging, &backup) {
            Ok(v) => {
                let _ = std::fs::remove_dir_all(&backup);
                let _ = std::fs::remove_dir_all(&staging);
                Ok(v)
            }
            Err(e) => {
                let _ = std::fs::remove_dir_all(&staging);
                Err(e)
            }
        }
    }
}

fn swap_pending_helper() {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let new_helper = dir.join("nova-updater.new.exe");
            let cur_helper = dir.join("nova-updater.exe");
            if new_helper.exists() {
                let _ = std::fs::rename(&new_helper, &cur_helper);
            }
        }
    }
}

fn main() {
    swap_pending_helper();
    let args: Vec<String> = env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let code = dispatch(&args);
    std::process::exit(code);
}
