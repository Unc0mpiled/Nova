use std::env;
use std::fs;
use std::path::PathBuf;

use nova::compiler;
use nova::lexer::Lexer;
use nova::parser::Parser;
use nova::vm::Vm;

fn main() {
    if let Err(error) = run() {
        eprintln!("Nova error: {}", error);
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let mut arguments = env::args_os().skip(1);
    let Some(path) = arguments.next() else {
        return Err(
            "Usage: nova <file.nova> | nova build <file.nova> --target roblox [-o output.luau]"
                .into(),
        );
    };
    let command = path.to_string_lossy().into_owned();
    let path = PathBuf::from(path);
    if command == "build" {
        let Some(input) = arguments.next() else {
            return Err("Usage: nova build <file.nova> --target roblox [-o output.luau]".into());
        };
        let mut target = None;
        let mut output = None;
        while let Some(argument) = arguments.next() {
            match argument.to_string_lossy().as_ref() {
                "--target" => {
                    target = arguments
                        .next()
                        .map(|value| value.to_string_lossy().into_owned())
                }
                "-o" | "--output" => output = arguments.next().map(PathBuf::from),
                other => return Err(format!("Unknown build option '{}'.", other)),
            }
        }
        if target.as_deref() != Some("roblox") {
            return Err("Select an explicit target with --target roblox.".into());
        }
        return nova::roblox::build_file(&PathBuf::from(input), output.as_deref());
    }

    if arguments.next().is_some() {
        return Err(
            "Usage: nova <file.nova> | nova build <file.nova> --target roblox [-o output.luau]"
                .into(),
        );
    }
    let source = fs::read_to_string(&path)
        .map_err(|error| format!("Cannot read '{}': {}", path.display(), error))?;

    let mut lexer = Lexer::new(&source);
    let tokens = lexer
        .tokenize()
        .map_err(|error| format!("{}: Lexer: {}", path.display(), error))?;
    let mut parser = Parser::new(tokens);
    let program = parser
        .parse()
        .map_err(|error| format!("{}: Parser: {}", path.display(), error))?;
    let chunk = compiler::compile(&program)
        .map_err(|error| format!("{}: Compiler: {}", path.display(), error))?;

    let mut vm = Vm::with_source_path(chunk, &path);
    vm.run()
        .map_err(|error| format!("{}: Runtime: {}", path.display(), error))?;
    for line in vm.take_output() {
        println!("{}", line);
    }

    Ok(())
}
