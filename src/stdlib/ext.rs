use crate::portable_ext::{directories, files, json, paths, system};
use crate::value::Value;

pub fn call(module: &str, name: &str, args: &[Value]) -> Result<Value, String> {
    match module {
        "Files" => files(name, args),
        "Directories" => directories(name, args),
        "Paths" => paths(name, args),
        "System" => system(name, args),
        "JSON" => json(name, args),
        _ => Err(format!("Unknown standard library module '{}'.", module)),
    }
}
