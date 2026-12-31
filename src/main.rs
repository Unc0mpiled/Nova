use std::env;
use std::path::{Path, PathBuf};

use nova::native::{self, BuildMode};
use nova::updater;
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
  nova --about                       Print application and build information
  nova --check-update                Check for an update without installing
  nova --update                      Check for and offer to install the latest update
  nova --update --yes                Apply the latest update without confirmation

  nova doctor                        Show environment/installation diagnostics
  nova help                          Show this help

Options:
  -h, --help                         Show this help
  --version                         Print the version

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
    println!(
        "nova {} ({}, {})",
        version::VERSION,
        version::TARGET_TRIPLE,
        version::PROFILE
    );
}

fn print_about() -> i32 {
    let exe = std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    println!("{}", version::build_summary());
    println!("Executable:        {}", exe);
    println!(
        "Platform:          {} {}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    println!(
        "Install directory: {}",
        updater::default_install_dir().display()
    );
    let base = nova::github_release::base_url();
    let source_label = if base == nova::github_release::DEFAULT_BASE_URL {
        "GitHub Releases API (https://github.com/Unc0mpiled/Nova)".to_string()
    } else {
        format!("{base} (NOVA_GITHUB_API_BASE)")
    };
    println!("Update source:     {}", source_label);
    match nova::github_release::fetch_latest_release_default() {
        Ok(release) => {
            println!(
                "Latest release:    {} {}",
                release.tag_name,
                release
                    .published_at
                    .as_deref()
                    .unwrap_or("")
                    .trim_matches(|c| c == 'T' || c == 'Z')
            );
        }
        Err(e) => {
            println!("Latest release:    unavailable ({e})");
        }
    }
    0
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
    0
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
        "--version" => {
            print_version();
            0
        }
        "--about" => print_about(),
        "--check-update" => dispatch_check_update_github(),
        "--update" => dispatch_update_github(&args[1..]),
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

/// Apply a staged package (already extracted into `staging`) into `install_dir`,
/// delegating to the standalone `nova-updater` helper when the running binary
/// owns the install directory so the running `nova.exe` is not replaced in place.
fn apply_staged_package(install_dir: &Path, staging: &Path) -> Result<String, String> {
    let helper = std::env::current_exe()
        .map(|p| p.with_file_name("nova-updater.exe"))
        .unwrap_or_else(|_| PathBuf::from("nova-updater.exe"));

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
            .arg(staging)
            .arg("--install-dir")
            .arg(install_dir)
            .arg("--wait")
            .spawn();
        println!(
            "Update applying in the background; this process is exiting so the running executable can be replaced."
        );
        std::process::exit(0);
    }

    if helper.exists() {
        let output = std::process::Command::new(&helper)
            .arg("--apply")
            .arg(staging)
            .arg("--install-dir")
            .arg(install_dir)
            .output()
            .map_err(|e| format!("run nova-updater: {e}"))?;
        if !output.status.success() {
            let _ = std::fs::remove_dir_all(staging);
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(format!("nova-updater failed: {stderr}"));
        }
        let new_version = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let _ = std::fs::remove_dir_all(staging);
        Ok(if new_version.is_empty() {
            "unknown".to_string()
        } else {
            new_version
        })
    } else {
        eprintln!(
            "nova-updater.exe not found; applying in-process (the running nova.exe will not be replaced until restart/relaunch)."
        );
        let backup = install_dir.with_file_name("nova-backup-tmp");
        let _ = std::fs::remove_dir_all(&backup);
        match updater::apply_and_rollback(install_dir, staging, &backup) {
            Ok(v) => {
                let _ = std::fs::remove_dir_all(&backup);
                let _ = std::fs::remove_dir_all(staging);
                Ok(v)
            }
            Err(e) => {
                let _ = std::fs::remove_dir_all(staging);
                Err(e)
            }
        }
    }
}

/// Perform a GitHub Releases API update: download the Windows x64 asset,
/// verify it against the release SHA256SUMS, stage, and apply.
fn perform_github_update(status: &nova::github_release::UpdateStatus) -> Result<String, String> {
    let release = &status.release;
    let asset = nova::github_release::find_windows_x64_asset(release)
        .ok_or_else(|| "release has no Windows x64 asset".to_string())?;
    let checksums_asset = nova::github_release::find_checksums_asset(release)
        .ok_or_else(|| "release has no SHA256SUMS asset".to_string())?;

    let client = nova::github_release::api_client()?;
    let checksums_bytes =
        nova::github_release::download(&client, &checksums_asset.browser_download_url)?;
    let checksums_text = String::from_utf8_lossy(&checksums_bytes).to_string();

    let staging = std::env::temp_dir().join(format!("nova-update-{}", status.available_version));
    let _ = std::fs::remove_dir_all(&staging);

    // 1. Download + verify SHA-256 + extract to staging.
    let bytes = nova::github_release::download_and_verify(&client, asset, &checksums_text)?;
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).map_err(|e| format!("create staging: {e}"))?;
    updater::extract_zip(&bytes, &staging)?;

    // 2. Apply into the default install directory.
    let install_dir = &updater::default_install_dir();
    apply_staged_package(install_dir, &staging)
}

fn dispatch_check_update_github() -> i32 {
    let installed = version::VERSION.to_string();
    match nova::github_release::check_for_update_default(&installed) {
        Ok(status) if status.has_update => {
            println!("Nova Update Checker");
            println!("Installed version: {}", status.installed_version);
            println!("Latest version: {}", status.available_version);
            if let Some(date) = &status.published_at {
                println!("Release date: {}", date);
            }
            if !status.release_notes.is_empty() {
                println!("Release notes:");
                println!("{}", status.release_notes);
            }
            if let Some(size) = status.download_size {
                println!("Download size: {} bytes", size);
            }
            println!("An update is available!");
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
}

fn dispatch_update_github(args: &[String]) -> i32 {
    let assume_yes = args.iter().any(|a| a == "--yes");
    let check_only = args.iter().any(|a| a == "--check");
    let installed = version::VERSION.to_string();
    match nova::github_release::check_for_update_default(&installed) {
        Ok(status) if !status.has_update => {
            println!("Nova Update");
            println!("Current version: {}", status.installed_version);
            println!("Latest version: {}", status.available_version);
            println!("Nova is up to date.");
            0
        }
        Ok(status) => {
            println!("Nova Update");
            println!("Current version: {}", status.installed_version);
            println!("New version: {}", status.available_version);
            if let Some(date) = &status.published_at {
                println!("Release date: {}", date);
            }
            if !status.release_notes.is_empty() {
                println!("Release notes:");
                println!("{}", status.release_notes);
            }
            if let Some(size) = status.download_size {
                println!("Download size: {} bytes", size);
            }
            if check_only {
                println!("An update is available. Run `nova --update --yes` to install.");
                return 0;
            }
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
            match perform_github_update(&status) {
                Ok(new_version) => {
                    println!("Successfully updated Nova to {new_version}.");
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
