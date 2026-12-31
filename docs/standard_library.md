# Nova Standard Library

Nova's VM and CLI provide these built-in modules. Import syntax uses Nova's
`get` keyword:

```nova
get Math
root = Math.sqrt(81)

from Math get sqrt
root = sqrt(81)
stop
```

Function calls with the wrong number or type of arguments report runtime
errors. Numeric library functions reject non-finite inputs and results.

## Math

Trigonometric functions use radians. `round` follows Rust's `f64::round`
behavior (half away from zero). Integer-returning operations report an error
when their result is outside Nova's `Int` range.

| Name | Arguments | Return | Behavior and errors |
|---|---|---|---|
| `Math.pi`, `Math.e`, `Math.tau` | none | `Float` | Constants for π, e, and τ. |
| `Math.abs(value)` | one `Int` or finite `Float` | same numeric type | Absolute value; errors for `Int` minimum overflow or invalid type. |
| `Math.sqrt(value)` | one finite number ≥ 0 | `Float` | Square root; negative inputs are errors. |
| `Math.sin(value)`, `Math.cos(value)`, `Math.tan(value)` | one finite number | `Float` | Trigonometric result in radians; non-finite result is an error. |
| `Math.floor(value)`, `Math.ceil(value)`, `Math.round(value)` | one finite number | `Int` | Round down, up, or to nearest; out-of-range result is an error. |
| `Math.min(left, right)`, `Math.max(left, right)` | two finite numbers | `Int` if both inputs are `Int`, otherwise `Float` | Return the smaller or larger value. |
| `Math.pow(base, exponent)` | two finite numbers | `Float` | Exponentiation; invalid/non-finite results are errors. |

```nova
get Math
rounded = Math.round(-2.5)
distance = Math.sqrt(3 * 3 + 4 * 4)
stop
```

## Time

All durations are blocking: the current Nova VM thread pauses during sleep.

| Name | Arguments | Return | Behavior and errors |
|---|---|---|---|
| `Time.now()` | none | `Float` | Current Unix time in seconds, including fractional seconds. |
| `Time.unix()` | none | `Int` | Current Unix time in whole seconds. |
| `Time.sleep(seconds)` | one finite, nonnegative number | `None` | Pauses for seconds; rejects durations too large for the platform. |
| `Time.sleep_ms(milliseconds)` | one finite, nonnegative number | `None` | Pauses for milliseconds; rejects durations too large for the platform. |

```nova
get Time
started = Time.now()
Time.sleep_ms(10)
elapsed = Time.now() - started
stop
```

## String

Strings are Unicode. `upper` and `lower` use Rust's Unicode case conversion;
`split` requires a nonempty separator and preserves empty fields between or at
the ends of separators. `join` converts each list element with Nova's `str`
display conversion.

| Name | Arguments | Return | Behavior and errors |
|---|---|---|---|
| `String.upper(text)`, `String.lower(text)` | one `String` | `String` | Unicode uppercase/lowercase conversion. |
| `String.trim(text)` | one `String` | `String` | Removes leading and trailing Unicode whitespace. |
| `String.contains(text, search)` | two `String`s | `Bool` | Checks for a substring. |
| `String.replace(text, from, to)` | three `String`s | `String` | Replaces every match of `from` with `to`; an empty `from` follows Rust string replacement behavior. |
| `String.split(text, separator)` | two `String`s | `List[String]` | Splits on a nonempty exact substring; empty separators are errors. |
| `String.join(separator, parts)` | `String`, `List` | `String` | Joins each part's string representation with the separator; non-list second arguments are errors. |

```nova
get String
words = String.split("red,green", ",")
label = String.join(" / ", words)
stop
```

## Collections

| Name | Arguments | Return | Behavior and errors |
|---|---|---|---|
| `Collections.len(value)` | one `String`, `List`, or `Dictionary` | `Int` | Counts Unicode scalar values in strings, elements in lists, or unique keys in dictionaries. Other types are errors. |
| `Collections.contains(list, value)` | `List`, any value | `Bool` | Checks list elements using Nova's type-sensitive equality. |
| `Collections.contains(dictionary, key)` | `Dictionary`, any value | `Bool` | Checks for a key. |
| `Collections.keys(dictionary)` | one `Dictionary` | `List` | Returns unique keys in first-insertion order. |
| `Collections.values(dictionary)` | one `Dictionary` | `List` | Returns values in key order; duplicate keys keep their last value. |

Dictionary equality ignores insertion order. Duplicate keys supplied by host
code are canonicalized with last-value-wins behavior while preserving the
first position of each key. Nova source dictionary assignment follows the same
last-value-wins behavior.

```nova
get Collections
count = Collections.len("Nova")
has_key = Collections.contains({"enabled": true}, "enabled")
stop
```

## UI

`UI` provides experimental desktop windows, layouts, controls, callbacks, and
live updates. Its full function signatures, return handles, errors, styles,
and examples are in [the UI guide](ui.md). It requires Windows and the
Microsoft Edge WebView2 Evergreen Runtime.

## Host modules and source imports

A Rust application embedding Nova can register module values with the VM's
`register_module` API. `get` and `from … get` import built-in, host-registered,
or `.nova` source modules. Source module paths are relative to the importing
file, use dots for directory separators, and stay under the entry program's
directory. Each canonical source path is initialized once per VM; import cycles
are reported with their dependency chain. See [the syntax reference](syntax.md)
for namespace, alias, and imported-variable behavior.

## Memory

`get Memory` provides Nova-owned byte buffers. Use `Memory.allocate(size)` to
create a zeroed handle, typed `read_int32` / `write_int32` operations for
little-endian numbers, and `read_bytes`, `write_bytes`, `copy`, and `compare`
for bounded byte access. `get_info`, `get_stats`, `is_valid`, and `free` report
and manage allocations. Handles are registry IDs, never raw pointers. Sizes
are limited to 256 MiB per allocation. Every access checks bounds; freeing a
handle twice is an error. Calls that retain a handle must free it explicitly.
Alignment metadata is validated but the byte-vector allocator does not promise
that requested alignment, and memory pools are not implemented.

For pointer-style arithmetic, `Memory.address(handle, offset)` returns a
diagnostic address and `Memory.read_at(address, length)` / `write_at(address,
bytes)` accept it only while it still points inside a live Nova allocation.
They do not dereference arbitrary process addresses. Do not retain an address
after freeing its allocation.

The `Process` library remains separate from Nova-owned memory.

## Windows API

`get Windows` exposes a Windows-only native API family under nested namespaces:
`Windows.Process`, `Windows.Inject`, `Windows.Thread`, `Windows.System`,
`Windows.Token`, `Windows.Memory`, `Windows.Library`, `Windows.Native`,
`Windows.Registry`, `Windows.Window`, and `Windows.Clipboard`. Import the root
with `get Windows` and call `Windows.<Namespace>.<function>(...)`. Calls use
the Win32 API directly and report failures as errors containing the Windows
error code and system message. These APIs do not elevate privileges or bypass
access controls: protected processes, services, and secured registry keys still
require the appropriate rights, elevation, or privileges such as
`SeDebugPrivilege`. On non-Windows hosts every function returns a platform
error stating that the API is available only on Windows.

Example programs: `examples/windows_system.nova`,
`examples/windows_memory_library.nova`, `examples/windows_native_ffi.nova`,
`examples/windows_inject.nova`, and `examples/windows_registry_window.nova`.
See `examples/windows_inject.nova` for remote-memory and shellcode usage.

### Processes, threads, and injection

Process functions accept a process reference: a PID `Int`, an executable name
`String` (which must match exactly one running process), a process dictionary
with a `pid` field, or a `ProcessHandle` from `Windows.Process.open`,
`Windows.Process.start`, or the legacy `Memory.attach` / `Process` APIs.
Handles opened with `Windows.Process.open` should be released with
`Windows.Process.close`. Operations that need specific rights open a
short-lived handle with those rights and close it when finished.

- `Windows.Process.current_id()`, `current_name()`, `path([target])`,
  `list()`, `find(name)`, `find_all(name)`, `info(target)`.
- `Windows.Process.open(target[, {"access": name_or_int}])` returns a
  `ProcessHandle`; `close(process)` releases it.
- `Windows.Process.start(program[, arguments[, options]])` launches a process
  without a shell and returns a `ProcessHandle`. Options: `directory`/`cwd`,
  `suspended`, `hidden`, `new_console`, `detached`, `no_window`,
  `inherit_handles`, `show_window`, and `wait`.
- `Windows.Process.wait(target[, timeout_ms])` returns `Bool` (`-1` or omitted
  waits indefinitely); `exit_code(target)` returns the exit code;
  `terminate(target[, code])`; `suspend(target)` and `resume(target)`.
- `Windows.Process.modules(target)` returns `{name, path, base, size, entry}`
  records; `module_base(target, module)` returns a base address;
  `export(target, module, name_or_ordinal)` returns the export address in the
  target process or `None`; `threads(target)` returns `{tid, owner_pid,
  base_priority, delta_priority, flags}` records.
- `Windows.Thread.current_id()`, `open(tid[, {"access": ...}])`,
  `close(handle)`, `suspend(handle)`, `resume(handle)`,
  `wait(handle[, timeout_ms])`, `exit_code(handle)`, `priority(handle)`,
  `set_priority(handle, priority)`, `context(handle)`, and
  `set_context(handle, edits)`. `context` returns register values and
  `set_context` applies register edits; context operations avoid suspending the
  calling thread itself.
- `Windows.Thread.create(start_address[, parameter][, options])` creates a
  native thread in Nova's process and returns `{handle, thread_id, suspended}`.
  Options: `stack_size` and `suspended`. `create_remote(process,
  start_address[, parameter][, options])` calls `CreateRemoteThread` and
  returns the same dictionary shape. The started address must point to native
  code; Nova functions cannot be used as thread start routines.
- `Windows.Inject.dll(target, dll_path[, {"timeout_ms": ms}])` starts
  `LoadLibraryW` in the target process and returns `{success, exit_code,
  thread_id, timed_out, module_base}`. `Windows.Inject.shellcode(target, bytes[,
  options])` (also `Windows.Inject.code` and
  `Windows.Process.inject_code` / `inject_shellcode`) allocates executable
  memory with `VirtualAllocEx`, writes the bytes with `WriteProcessMemory`,
  starts a remote thread, and returns `{address, thread_id, thread, exit_code,
  timed_out, completed, freed}`. Options: `wait` (default false), `timeout_ms`,
  `suspended`, `free`, `protection`, and `argument`. `Process.inject_dll` is an
  alias for `Inject.dll`.
- `Windows.Native.error_text([code])`, `last_error()`, and `set_last_error(code)`
  access the Win32 error code and message table.

### Memory

`Windows.Memory.allocate(size)` reserves and commits up to 256 MiB in the Nova
process and returns `{handle, size, address}`; `free(allocation)` releases it.
The newer raw process-memory calls work on Nova's own address space when the
leading process argument is omitted, or on a target process:

- `alloc([process,] size[, protection])` returns a raw address;
  `free([process,] address[, size])` releases the region when `size` is omitted
  or zero, or decommits `size` bytes otherwise.
- `read([process,] address, length)` and `write([process,] address, bytes)`
  transfer raw bytes (lists of byte values). `flush([process,] address, size)`
  flushes the instruction cache.
- Typed accessors: `read_int8`, `read_uint8`, `read_int16`, `read_uint16`,
  `read_int32`, `read_uint32`, `read_int64`, `read_uint64`, `read_float32`,
  `read_float64`, with matching `write_*` functions (aliases `u8`, `u32`,
  `u64`, `f32`, `f64` are also registered). Each takes
  `([process,] address)` or `([process,] address, value)`.
- `read_string([process,] address[, max_units])` and `write_string([process,]
  address, text)` handle UTF-16 strings; `read_cstring` / `read_ascii` and
  `write_cstring` / `write_ascii` handle single-byte strings.
- `protect([process,] address, size, protection)` returns the previous
  protection value. Protection accepts names such as `"readwrite"`, `"rw"`,
  `"rwx"`, `"execute_read"`, or numeric page-protection constants.
- `query([process,] address)` returns a region dictionary with `base`,
  `allocation_base`, `end`, `size`, `state`, `protect`, `protection`, `kind`,
  `readable`, `writable`, and `executable`; `regions([process][, filter])`
  lists committed regions with optional filters (`readable`, `writable`,
  `executable`, `anonymous`, `file_backed`, `image`).
- `scan(process, pattern[, options])` and `scan_one(process, pattern[,
  options])` search readable memory of an open `ProcessHandle`. Patterns are
  byte lists, strings, or wildcard patterns; options include `start`, `size`,
  `limit`, `module`, and the region filters above. `scan` returns a list of
  addresses and `scan_one` returns the first address or `None`.
- `Windows.Memory.info()` reports `page_size`, `allocation_granularity`, and
  `active_processors`.

### Libraries and typed native calls

`Windows.Library.load(path)` loads a DLL into Nova's process and returns an
opaque integer handle; it does not load into another process. `load_ex(path[,
flags])` accepts raw flags, `"altered"`-style flag strings, or a boolean options
dictionary (`datafile`, `altered`, `dont_resolve`, `dll_load_dir`,
`default_dirs`). `has_export(handle, name_or_ordinal)`,
`export_info(handle, name_or_ordinal)` (a `{name, address}` dictionary or
`None` if absent), `exports(handle)` (entries with `name`, `ordinal`,
`address`, `forwarder`), `address(handle, name_or_ordinal)` (returns `None` if
absent), and `unload(handle)` inspect and release the library. Explicitly unload
libraries when finished.

DLL exports can be invoked with typed signatures:

- `Windows.Library.call(handle, name_or_ordinal, signature, args)` resolves an
  export in a loaded library and calls it.
- `Windows.Native.call(address, signature, args)` calls an arbitrary address,
  for example one obtained from `Windows.Library.address`,
  `Windows.Process.export`, or `Windows.Process.module_base`.

A signature has the form `"return_type(arg_type, ...)"`, for example
`"int(int, str, str, uint)"`, `"uint()"`, or `"int(wstr)"`. `args` is a list of
values matching the argument types. Supported type names include `void`,
`bool`, `int8`/`uint8` (`byte`), `int16`/`uint16`, `int`/`int32`/`long`,
`uint`/`uint32`, `int64`/`uint64`, `float`, `double`, `ptr`/`handle`/`address`,
`str`/`wstr` (wide strings), and `cstr` (single-byte strings). Calls follow the
x86_64 Windows calling convention with up to 16 arguments (four register
arguments and remaining stack arguments) and support integer, float, and double
returns. Non-finite float results and arguments, and `uint64` values beyond
`i64::MAX`, are rejected. Typed calls are unavailable on non-x86_64 hosts.

```nova
get Windows
kernel32 = Windows.Library.load("kernel32.dll")
pid = Windows.Library.call(kernel32, "GetCurrentProcessId", "uint()", [])
length = Windows.Library.call(kernel32, "lstrlenW", "int(wstr)", ["Nova"])
Windows.Library.unload(kernel32)
```

### System, token, registry, window, and clipboard

- `Windows.System.version()` returns `"major.minor.build"`; `version_info()`
  returns `{major, minor, build, platform, service_pack, version}`;
  `architecture()`, `processor_count()`, `memory_status()`, `computer_name()`,
  `username()`, `tick_count()`, `is_debugger_present()`, and
  `beep(frequency, duration)`. `environment()` with no argument returns all
  environment values; `environment(name)` returns a string or `None`;
  `set_environment(name[, value])` sets or (without a value) removes a
  variable.
- `Windows.Token.is_admin()`, `is_elevated()`, `enable_privilege(name)`,
  `privileges()`, `integrity_level()` (`{rid, level, sid}`), and `user()`
  (`{name, domain, sid, type}`) inspect the current process token.
- `Windows.Registry` uses paths such as `"HKCU\\Software\\Example"` with the
  standard root abbreviations (`HKCR`, `HKCU`, `HKLM`, `HKU`, `HKCC`):
  `read(path, name)`, `read_all(path)`, `write(path, name, value[, type])`,
  `create_key(path)`, `delete_value(path, name)`,
  `delete_key(path[, recursive_or_options])`, `delete_key_empty(path)`,
  `exists(path)`, `value_exists(path, name)`, `list_keys(path)`, and
  `list_values(path)`. Types include string (`REG_SZ`), expanded string,
  multi-string, DWORD, QWORD, binary, and none; without an explicit type the
  type is inferred from the Nova value. `delete_key` is recursive by default
  and also accepts `{"recursive": false}`.
- `Windows.Window.list([options])` enumerates top-level windows (`all`,
  `visible`, `pid` options) and returns dictionaries with `hwnd`, `title`,
  `class`, `pid`, `thread_id`, `visible`, `enabled`, `minimized`, `maximized`,
  `rect`, and `client_rect`. `find(text[, options])` returns one window
  dictionary or `None`; `find_all(text[, options])` returns all matches;
  `info(hwnd)`, `valid(hwnd)`, `title`, `class_name`, `pid`, `thread_id`,
  `rect`, `client_rect`, `visible`, `enabled`, `minimized`, `maximized`,
  `show`, `hide`, `minimize`, `maximize`, `restore`, `close`, `focus`,
  `activate`, `move(hwnd, x, y, width, height)`, `set_title`, `text`,
  `set_text`, `send`, `post`, `children`, `foreground()`, `message_box(text,
  title[, options])`, `screen_size()`, `cursor_position()`, and
  `set_cursor_position(x, y)` provide window inspection and desktop actions.
  Window handles are raw integer HWND values.
- `Windows.Clipboard.get_text()` and `set_text(text)` read and write Unicode
  clipboard text.

The legacy `Windows.Process` discovery functions (`current_id`, `current_name`,
`list`, `info`, `find`, `find_all`) and `Windows.Thread.current_id()` remain
available. Architecture detection uses `IsWow64Process2` when Windows provides
it and falls back to `IsWow64Process`; when query access is denied or a process
exits during enumeration, `architecture` is `None` and `architecture_error`
describes the failure.

## Automation and drawing

On Windows, `get Automation` can send active-desktop input: `click(button,
count)` (count defaults to one), `move(x, y)`, `position()`, `key_press(name)`,
`type_text(text)`, and `scroll(amount)`. Use integer variables for screen
coordinates. Click count is limited to 1–1000. Automation is Windows-only.

Create a canvas inside a window with `canvas = UI.canvas(window, width,
height)`. Pass that canvas handle to `Draw.rectangle(canvas, color, x, y,
width, height)`, `Draw.circle(canvas, color, x, y, radius)`, or
`Draw.line(canvas, color, x1, y1, x2, y2, width)`. Shapes are rendered inside
the window and stored per canvas. `Draw.commands(canvas)` returns its shape
markup and `Draw.clear(canvas)` empties it. Coordinates and dimensions accept
integer or finite float values. Add an optional final settings dictionary to
each shape call: `{"opacity": 0.4}` makes it partially transparent. Rectangles
and circles accept `{"fill": false, "stroke_width": 3}` to draw only their
outline. Opacity must be between 0 and 1. To show a drawing over the desktop,
create the window with `UI.window("Overlay", width, height,
{"decorations": false, "always_on_top": true, "transparent": true})`, add a
`UI.canvas`, and draw into it as usual.

## Files

`get Files` exposes synchronous filesystem operations using host path rules.
`read(path)` returns UTF-8 text; `read_bytes(path)` returns byte values as
`List[Int]`; `read_lines(path)` returns lines. `write(path, text)` overwrites,
`append(path, text)` appends, and `write_bytes(path, bytes)` writes bytes.
`exists`, `is_file`, `size`, `extension`, `name`, `parent`, and `info` inspect
paths. `copy`, `move`, and `rename` refuse existing destinations. `create`
refuses to replace an existing file. `delete` removes a file only. I/O failures
include the path and operating-system error. Reads currently load the file into
memory.

## Directories

`get Directories` provides `create(path)` for one new directory,
`create_all(path)` for recursive creation, `delete(path)` for an empty
directory, and explicitly recursive `delete_all(path)`. `list(path)` returns
sorted entry names. `current()` returns the process working directory and
`change(path)` changes it for the Nova process. `exists(path)` and `info(path)`
provide directory metadata. Calls are synchronous and follow host permissions.

## Paths

`get Paths` provides `join(path, ...)`, `normalize(path)`, `absolute(path)`,
`relative(path)`, `extension(path)`, `filename(path)`, `parent(path)`, and
`exists(path)`. Paths use Rust's host-platform path implementation; returned
paths are lossy UTF-8 strings when OS paths are not valid UTF-8. `relative`
returns a path relative to the current directory when possible and otherwise
returns an absolute path.

## System

`get System` exposes `os()`, `architecture()`, `username()`, `hostname()`,
`current_directory()`, `executable_path()`, `home_directory()`,
`temporary_directory()`, `environment(name)`, `set_environment(name, value)`,
and `available_parallelism()`. Missing environment values return `None`.
Environment changes affect only the current Nova process. Username, hostname,
and home-directory lookups can error when host information is unavailable.

## JSON

`get JSON` provides `parse(text)`, `stringify(value)`, `read(path)`, and
`write(path, value)`. JSON objects become dictionaries with string keys;
arrays become lists; `null` becomes `None`. Serialization rejects non-string
dictionary keys, non-finite floats, and runtime-only values such as UI handles
and functions. File operations are synchronous; `write` overwrites its path.

These modules use the portable Rust standard library plus the existing
`serde_json` dependency. They were exercised on Windows; the CI matrix is
intended to verify the portable core on Linux as well.

## Random

`Random.integer(min, max)` returns an inclusive integer; `float()` returns a
value in `[0, 1)`; `boolean()` returns a pseudorandom `Bool`; `choice(list)`
returns one element; `shuffle(list)` returns a shuffled copy; `seed(int)` sets
the deterministic pseudorandom generator seed. This generator is **not
cryptographically secure**. Use `Crypto.random_bytes` for secret material.

## Crypto

`Crypto.sha256(text)`, `Crypto.sha512(text)`, and `Crypto.hmac_sha256(key, text)`
return lowercase hexadecimal strings. `Crypto.random_bytes(count)` returns
operating-system secure random bytes as `List[Int]`; the accepted count is 0
through 1,048,576. Hashes are one-way digests, not encryption. Secure random
uses the OS CSPRNG (`/dev/urandom` on Unix-like systems and BCrypt on Windows).
SHA-256 and HMAC-SHA-256 are implemented without external dependencies and work
in both the native compiler and the legacy VM; SHA-512 uses the OS crypto API
(Windows BCrypt or the system `sha512sum` utility) in the native backend.

## CSV

`CSV.parse(text)` and `CSV.read(path)` return rows as lists of strings.
`CSV.stringify(rows)` returns RFC-style escaped comma-separated text, and
`CSV.write(path, rows)` overwrites a file. Quoted fields, doubled quotes,
commas, and line breaks are handled. Rows must be lists; cell values use Nova's
string conversion.

## Logging

`Logging.info(message)`, `Logging.warning(message)`, and `Logging.error(message)`
write timestamped messages to stdout or stderr and return `None`. Logging is
synchronous and currently has no file rotation or structured secret redaction;
avoid passing secrets in messages.

## DateTime

`DateTime.now()` returns the current Unix timestamp in whole seconds,
`DateTime.today()` returns the current UTC date as `YYYY-MM-DD`,
`DateTime.parse(text)` accepts `YYYY-MM-DD` or UTC
`YYYY-MM-DDTHH:MM:SSZ` and returns Unix seconds, and
`DateTime.format(timestamp, pattern)` formats UTC values using `%Y`, `%m`,
`%d`, `%H`, `%M`, and `%S`. Time zones, fractional seconds, named formats, and
date arithmetic are not implemented yet.

## Process and Program discovery

`Process.list()` returns dictionaries containing process `name`, `pid`, and
`running`; `Process.find(name_or_pid)` returns all exact name matches or the
matching PID; `Process.info(name_or_pid)` requires exactly one match;
`Process.exists(name_or_pid)` and `Process.is_running(pid)` return booleans.
`Process.start(path)` or `Process.start(path, arguments)` launches a child
without a shell and returns its PID. Arguments must be a `List[String]`.
Listing uses PowerShell `Get-Process` on Windows and `ps` on Unix-like systems. Process
metadata is limited to what these commands provide.

Simple process lookup by executable name:

- `Process.pid(name)` returns the PID as an `Int` when **exactly one** process
  matches the (case-insensitive) name, and `none` when zero or multiple match.
  Use `Process.pids(name)` when multiple matches are possible — it always
  returns a `List[Int]` (empty when none). `Process.pid(pid)`/`Process.pids(pid)`
  also accept a PID directly.
- `Process.pids(name)` returns a `List[Int]` of every matching PID.
- `Process.open(target)` opens a process by PID or name and returns a process
  dictionary, or `none` when the process cannot be opened or the name does not
  match exactly one process. The dictionary has `name`, `id`/`pid`, `running`,
  plus `memory_info` and `close` callable methods. `Process.open` on Windows
  opens the process with access sufficient for memory inspection and DLL
  injection.
- `Process.memory_info(target)` returns a dictionary with `working_set`,
  `peak_working_set`, `pagefile_usage`, `peak_pagefile_usage`, `page_faults`,
  and `pid` (Windows). `target` may be a PID or a process from `Process.open`.
- `Process.close(target)` closes a process opened by `Process.open` (idempotent).
  On Windows the handle is detached from the shared registry.
- `Process.inject_dll(target, dll_path[, options])` injects a DLL into a process
  (same behavior as `Windows.Inject.dll`). It returns `{success, exit_code,
  thread_id, timed_out, module_base}`; `module_base` is the DLL's load address
  inside the target. When the DLL loads, its `DllMain(DLL_PROCESS_ATTACH)` runs
  *inside the target process*, so that is where your code executes. Requirements:
  build the DLL for the target's architecture (x64 for current Spotify.exe), run
  Nova at the same integrity/permission level as the target (elevate both if the
  target is elevated), and be aware antivirus/AMSI may block injection.
  `Process.kill`/`suspend`/`resume` terminate, suspend, or resume a process
  (same as the corresponding `Windows.Process` functions).
- A process object also supports the method form, so
  `proc.memory_info()`, `proc.close()`, `proc.name`, `proc.id`, and
  `proc.running` work directly.

Multiple matches are never resolved arbitrarily: `Process.pid` and
`Process.open` by name return `none` unless exactly one process matches, and
`Process.pids` lists all of them so the caller can choose a PID. On non-Windows
platforms `pid`/`pids`/`exists`/`list`/`find`/`info`/`start`/`is_running` work,
while handle-based operations (`open`, `close`, `memory_info`, `inject_dll`,
`kill`/`suspend`/`resume`) are Windows-only.

`Program.list/find/info/exists` currently provide process-based application
discovery only. They do not enumerate desktop windows, capture screens, or
identify a visible window by title. `Program.view` and the `Window` module are
not exposed until a consent-aware native window backend and capture lifecycle
are implemented. For raw process memory manipulation (read/write arbitrary
addresses, allocating remote memory, shellcode injection) use the `Windows`
API namespace above.

## HTTP and Network

`HTTP.get(url)` and `HTTP.post(url, text)` return dictionaries containing
`status`, UTF-8 `body`, `headers`, and final `url`. `HTTP.download(url, path)`
streams a successful response to a new destination and returns its byte count;
existing destinations are refused and incomplete temporary files are removed.
Requests use HTTPS certificate verification, HTTP/HTTPS schemes only, a
15-second request timeout, and at most five redirects. Text responses are
limited to 16 MiB; downloads are limited to 100 MiB with a 30-second timeout.
Calls are synchronous and cannot be cancelled while in progress. Binary body
access, custom headers, query builders, and progress callbacks are not yet
implemented. Requests to local addresses are permitted, so Nova programs
should only make requests their user intends.

`Network.resolve(host)` returns unique IP addresses from the operating system
resolver. It does not make an HTTP request.

Native compiler support: `HTTP.get` and `HTTP.post` are supported for
`http://` URLs in the native backend (plain TCP; `https://` requires TLS and
remains VM-only). `HTTP.download` and `Network.resolve` are supported in both
backends.

## Image

`Image.load(path)` validates and decodes PNG, JPEG, WebP, or BMP and returns a
descriptor dictionary containing the source path and dimensions. The
descriptor can be passed to `width`, `height`, `dimensions`, and `pixel`.
`resize(image, destination, width, height)`,
`crop(image, destination, x, y, width, height)`,
`rotate(image, destination, degrees)`, `flip(image, destination, axis)`, and
`convert(image, destination, format)` write new images and return descriptors.
Outputs refuse to overwrite existing paths. Inputs are limited to 32 MiB,
dimensions to 8192 per side, decoded allocation to 256 MiB, and total pixels to
40 megapixels. Rotation supports 90, 180, or 270 degrees; flip axes are
`horizontal` and `vertical`. This is a synchronous file-based API; image data
is not yet a first-class Nova value or live UI stream.

## Archive

`Archive.create(path, files)` creates a ZIP archive from a `List[String]` of
file paths (entries use each source filename). `Archive.list(path)` returns
entry names. `Archive.extract(path, destination)` requires a new destination,
rejects unsafe archive paths, refuses existing extracted files, and enforces
100 MiB per entry and 500 MiB expanded total. It cleans up its destination if
extraction fails. Extraction supports ZIP only; broader archive formats and
directory creation are planned.
