//! Native Windows API integration for Nova.
//!
//! The implementation is split across submodules that each own one area of
//! the Windows API surface. All of them are reached through [`call`], using
//! the nested namespace names (`Windows.Process`, `Windows.Memory`, ...)
//! registered in `stdlib.rs`.

mod ffi;
mod handles;
mod library;
mod memory;
mod native;
mod process;
mod registry;
mod system;
mod thread;
mod util;
mod window;

pub fn call(
    module: &str,
    name: &str,
    args: &[crate::value::Value],
) -> Result<crate::value::Value, String> {
    match module {
        "Windows.Process" | "Windows.Inject" => process::call(module, name, args),
        "Windows.Thread" => thread::call(module, name, args),
        "Windows.Memory" => memory::call(module, name, args),
        "Windows.Library" => library::call(module, name, args),
        "Windows.Native" => native::call(module, name, args),
        "Windows.System" | "Windows.Token" | "Windows.Clipboard" => {
            system::call(module, name, args)
        }
        "Windows.Window" => window::call(module, name, args),
        "Windows.Registry" => registry::call(module, name, args),
        _ => Err(format!("Windows module has no function '{module}.{name}'.")),
    }
}
