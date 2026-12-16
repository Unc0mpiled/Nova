# NOVA process backends

Backends are separate programs speaking protocol version 1 as JSON Lines over stdin/stdout. Each request has `protocol`, a monotonically increasing `id`, and `op` (`call`, `get`, `set`, or `shutdown`). A successful response echoes protocol and id and contains `ok:true,result`; an error contains `ok:false,error.message`. Write diagnostics only to stderr. `call` adds `method` and JSON `args`; `get` adds `key`; `set` adds `key` and `value`. A shutdown request uses id 0 and has no response.

Run the Python sample from the repository root with `cargo run -- examples/backend/simple_call.nova`. Python 3 is needed only for this sample. `values_and_state.nova` demonstrates unpacking, nested values, and state.

## C++ on Windows (MSYS2 UCRT64)

Open the **MSYS2 UCRT64** terminal, install the compiler and header-only JSON library, then compile:

```sh
pacman -S --needed mingw-w64-ucrt-x86_64-gcc mingw-w64-ucrt-x86_64-nlohmann-json
g++ -std=c++20 -O2 -Wall -Wextra examples/backend/cpp_backend.cpp -o examples/backend/cpp_backend.exe
```

Use `Backend.start("examples/backend/cpp_backend.exe")` in a NOVA program. No CMake is required.

## NOVA API

`Backend.start(command, args?, options?)` returns a typed handle. Options currently include `cwd`, `timeout_ms` (default 30000), `max_message_bytes` (default 1048576, maximum 16777216), and `env` (string dictionary). Relative executable paths and cwd resolve from the NOVA source directory; bare executable names use normal PATH lookup.

`Backend.call(handle, method, ...args)` returns the backend result as a NOVA value. Return multiple values as a JSON array, which NOVA can unpack. `Backend.get(handle,key)` reads backend-owned state; `Backend.set(handle,key,value)` writes it and returns the backend's result (samples acknowledge with `true`). `Backend.is_running(handle)` returns a bool, `Backend.pid(handle)` returns a process id or `none` after exit, and `Backend.stop(handle)` requests shutdown, waits two seconds, then kills if needed. VM cleanup also closes remaining processes.

Supported JSON values are integers, finite floats, strings, booleans, none/null, lists/arrays and dictionaries/objects. Dictionaries with non-string keys use NOVA's tagged `$nova:dictionary` encoding. Functions and runtime handles are rejected. Request timeout stops that backend to prevent late responses matching later calls. Calls inside UI callbacks keep the existing NOVA callback behavior; requests are bounded, though a slow call occupies callback execution until its response or timeout.

`ui_calculator.nova` demonstrates a live UI callback. Other languages can implement the same line-oriented protocol without any NOVA runtime dependency.
