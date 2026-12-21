use std::fs;
use std::path::PathBuf;

fn marker_path() -> PathBuf {
    std::env::var_os("NOVA_INJECT_MARKER")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("nova_injected_marker.txt"))
}

#[no_mangle]
pub extern "system" fn DllMain(_module: *mut u8, reason: u32, _reserved: *mut u8) -> i32 {
    if reason == 1 {
        // Spawn a thread so we do not hold the loader lock while doing I/O.
        std::thread::spawn(|| {
            let _ = fs::write(
                marker_path(),
                "marker_dll DllMain ran inside the target process\n",
            );
        });
    }
    1
}