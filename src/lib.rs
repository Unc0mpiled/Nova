pub mod ast;
pub mod bytecode;
pub mod compiler;
pub mod lexer;
pub mod parser;
pub mod roblox;
pub mod runtime;
pub mod stdlib;
#[cfg(windows)]
mod stdlib_windows;
pub mod tokens;
pub mod ui;
pub mod updater;
pub mod value;
pub mod version;
pub mod vm;

/// Program arguments passed to the running `.nova` script (set by the CLI).
/// Exposed to programs via `System.args()`.
pub static PROGRAM_ARGS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
