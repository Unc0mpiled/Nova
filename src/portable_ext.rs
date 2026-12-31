use crate::value::{Value, normalize_dictionary};
use std::fs;
use std::io::Read;
use std::net::TcpStream;
use std::path::{Path, PathBuf};

pub(crate) fn arity(label: &str, args: &[Value], count: usize) -> Result<(), String> {
    if args.len() == count {
        Ok(())
    } else {
        Err(format!(
            "{} expects {} argument(s), received {}.",
            label,
            count,
            args.len()
        ))
    }
}
pub(crate) fn string<'a>(label: &str, value: &'a Value) -> Result<&'a str, String> {
    if let Value::String(s) = value {
        Ok(s)
    } else {
        Err(format!(
            "{} expects String, received {}.",
            label,
            value.type_name()
        ))
    }
}
pub(crate) fn int(label: &str, v: &Value) -> Result<i64, String> {
    if let Value::Int(n) = v {
        Ok(*n)
    } else {
        Err(format!(
            "{} expects Int, received {}.",
            label,
            v.type_name()
        ))
    }
}
pub(crate) fn path_arg<'a>(
    label: &str,
    args: &'a [Value],
    count: usize,
    index: usize,
) -> Result<&'a Path, String> {
    arity(label, args, count)?;
    Ok(Path::new(string(label, &args[index])?))
}
pub(crate) fn io_error(action: &str, path: &Path, error: std::io::Error) -> String {
    format!("{} '{}': {}", action, path.display(), error)
}
fn metadata(path: &Path) -> Result<fs::Metadata, String> {
    fs::metadata(path).map_err(|e| io_error("Cannot inspect", path, e))
}

pub(crate) fn files(name: &str, a: &[Value]) -> Result<Value, String> {
    match name {
        "read" => {
            let p = path_arg("Files.read", a, 1, 0)?;
            fs::read_to_string(p)
                .map(Value::String)
                .map_err(|e| io_error("Cannot read text file", p, e))
        }
        "read_bytes" => {
            let p = path_arg("Files.read_bytes", a, 1, 0)?;
            fs::read(p)
                .map(|b| Value::List(b.into_iter().map(|x| Value::Int(x as i64)).collect()))
                .map_err(|e| io_error("Cannot read file", p, e))
        }
        "read_lines" => {
            let p = path_arg("Files.read_lines", a, 1, 0)?;
            fs::read_to_string(p)
                .map(|s| Value::List(s.lines().map(|l| Value::String(l.into())).collect()))
                .map_err(|e| io_error("Cannot read text file", p, e))
        }
        "write" | "append" => {
            arity(&format!("Files.{}", name), a, 2)?;
            let p = Path::new(string("Files", &a[0])?);
            let data = string("Files", &a[1])?;
            let result = if name == "write" {
                fs::write(p, data)
            } else {
                use std::io::Write;
                fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(p)
                    .and_then(|mut f| f.write_all(data.as_bytes()))
            };
            result.map_err(|e| io_error("Cannot write file", p, e))?;
            Ok(Value::None)
        }
        "write_bytes" => {
            arity("Files.write_bytes", a, 2)?;
            let p = Path::new(string("Files", &a[0])?);
            let Value::List(bytes) = &a[1] else {
                return Err("Files.write_bytes expects a List of integers.".into());
            };
            let bytes =
                bytes
                    .iter()
                    .map(|v| match v {
                        Value::Int(n) if (0..=255).contains(n) => Ok(*n as u8),
                        _ => Err("Files.write_bytes requires byte values from 0 through 255."
                            .to_string()),
                    })
                    .collect::<Result<Vec<_>, _>>()?;
            fs::write(p, bytes).map_err(|e| io_error("Cannot write file", p, e))?;
            Ok(Value::None)
        }
        "exists" | "is_file" => {
            let p = path_arg(&format!("Files.{}", name), a, 1, 0)?;
            Ok(Value::Bool(if name == "exists" {
                p.exists()
            } else {
                p.is_file()
            }))
        }
        "size" => {
            let p = path_arg("Files.size", a, 1, 0)?;
            let n = metadata(p)?.len();
            Ok(Value::Int(
                i64::try_from(n).map_err(|_| "File is too large for Nova Int.")?,
            ))
        }
        "extension" | "name" | "parent" => {
            let p = path_arg(&format!("Files.{}", name), a, 1, 0)?;
            let s = match name {
                "extension" => p.extension().and_then(|x| x.to_str()),
                "name" => p.file_name().and_then(|x| x.to_str()),
                _ => p.parent().and_then(Path::to_str),
            };
            Ok(s.map(|x| Value::String(x.into())).unwrap_or(Value::None))
        }
        "info" => {
            let p = path_arg("Files.info", a, 1, 0)?;
            if !p.exists() {
                return Ok(Value::Dictionary(vec![(
                    "exists".into(),
                    Value::Bool(false),
                )]));
            }
            let m = metadata(p)?;
            let mut e = vec![
                ("exists".into(), Value::Bool(true)),
                (
                    "name".into(),
                    p.file_name()
                        .and_then(|x| x.to_str())
                        .map(|x| Value::String(x.into()))
                        .unwrap_or(Value::None),
                ),
                (
                    "size".into(),
                    Value::Int(i64::try_from(m.len()).unwrap_or(i64::MAX)),
                ),
                ("is_file".into(), Value::Bool(m.is_file())),
                ("is_directory".into(), Value::Bool(m.is_dir())),
                (
                    "extension".into(),
                    p.extension()
                        .and_then(|x| x.to_str())
                        .map(|x| Value::String(x.into()))
                        .unwrap_or(Value::None),
                ),
            ];
            if let Ok(t) = m.modified().and_then(|t| {
                t.duration_since(std::time::UNIX_EPOCH)
                    .map_err(std::io::Error::other)
            }) {
                e.push((
                    "modified_unix".into(),
                    Value::Int(t.as_secs().min(i64::MAX as u64) as i64),
                ))
            }
            Ok(Value::Dictionary(normalize_dictionary(&e)))
        }
        "copy" | "move" => {
            arity(&format!("Files.{}", name), a, 2)?;
            let src = Path::new(string("Files", &a[0])?);
            let dst = Path::new(string("Files", &a[1])?);
            if dst.exists() {
                return Err(format!("Destination '{}' already exists.", dst.display()));
            }
            let r = if name == "copy" {
                fs::copy(src, dst).map(|_| ())
            } else {
                fs::rename(src, dst)
            };
            r.map_err(|e| io_error("File operation failed", src, e))?;
            Ok(Value::None)
        }
        "rename" => {
            arity("Files.rename", a, 2)?;
            let p = Path::new(string("Files", &a[0])?);
            let new = string("Files", &a[1])?;
            if Path::new(new).components().count() != 1 {
                return Err("Files.rename expects a filename, not a path.".into());
            }
            let dst = p.parent().unwrap_or(Path::new(".")).join(new);
            if dst.exists() {
                return Err(format!("Destination '{}' already exists.", dst.display()));
            }
            fs::rename(p, &dst).map_err(|e| io_error("Cannot rename", p, e))?;
            Ok(Value::None)
        }
        "delete" => {
            let p = path_arg("Files.delete", a, 1, 0)?;
            fs::remove_file(p).map_err(|e| io_error("Cannot delete file", p, e))?;
            Ok(Value::None)
        }
        "create" => {
            let p = path_arg("Files.create", a, 1, 0)?;
            fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(p)
                .map_err(|e| io_error("Cannot create file", p, e))?;
            Ok(Value::None)
        }
        _ => Err(format!("Files has no function '{}'.", name)),
    }
}

pub(crate) fn directories(name: &str, a: &[Value]) -> Result<Value, String> {
    match name {
        "current" => {
            arity("Directories.current", a, 0)?;
            Ok(Value::String(
                std::env::current_dir()
                    .map_err(|e| format!("Cannot get current directory: {}", e))?
                    .to_string_lossy()
                    .into_owned(),
            ))
        }
        "change" => {
            let p = path_arg("Directories.change", a, 1, 0)?;
            std::env::set_current_dir(p).map_err(|e| io_error("Cannot change directory", p, e))?;
            Ok(Value::None)
        }
        "create" | "create_all" => {
            let p = path_arg(&format!("Directories.{}", name), a, 1, 0)?;
            if name == "create" {
                fs::create_dir(p)
            } else {
                fs::create_dir_all(p)
            }
            .map_err(|e| io_error("Cannot create directory", p, e))?;
            Ok(Value::None)
        }
        "delete" | "delete_all" => {
            let p = path_arg(&format!("Directories.{}", name), a, 1, 0)?;
            let r = if name == "delete" {
                fs::remove_dir(p)
            } else {
                fs::remove_dir_all(p)
            };
            r.map_err(|e| io_error("Cannot delete directory", p, e))?;
            Ok(Value::None)
        }
        "exists" => {
            let p = path_arg("Directories.exists", a, 1, 0)?;
            Ok(Value::Bool(p.is_dir()))
        }
        "list" => {
            let p = path_arg("Directories.list", a, 1, 0)?;
            let iter = fs::read_dir(p).map_err(|e| io_error("Cannot list directory", p, e))?;
            let mut entries = iter
                .map(|x| {
                    x.map(|e| Value::String(e.file_name().to_string_lossy().into_owned()))
                        .map_err(|e| format!("Cannot read directory entry: {}", e))
                })
                .collect::<Result<Vec<_>, _>>()?;
            entries.sort_by_key(Value::to_string_value);
            Ok(Value::List(entries))
        }
        "info" => {
            let p = path_arg("Directories.info", a, 1, 0)?;
            let m = metadata(p)?;
            Ok(Value::Dictionary(vec![
                (
                    "path".into(),
                    Value::String(p.to_string_lossy().into_owned()),
                ),
                ("is_directory".into(), Value::Bool(m.is_dir())),
                (
                    "modified_unix".into(),
                    m.modified()
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|t| Value::Int(t.as_secs().min(i64::MAX as u64) as i64))
                        .unwrap_or(Value::None),
                ),
            ]))
        }
        _ => Err(format!("Directories has no function '{}'.", name)),
    }
}

pub(crate) fn paths(name: &str, a: &[Value]) -> Result<Value, String> {
    let label = format!("Paths.{}", name);
    match name {
        "join" => {
            if a.len() < 2 {
                return Err("Paths.join expects at least 2 arguments.".into());
            }
            let mut p = PathBuf::new();
            for x in a {
                p.push(string(&label, x)?)
            }
            Ok(Value::String(p.to_string_lossy().into_owned()))
        }
        "normalize" | "absolute" | "relative" => {
            let p = path_arg(&label, a, 1, 0)?;
            let result = if name == "absolute" {
                if p.is_absolute() {
                    p.to_path_buf()
                } else {
                    std::env::current_dir()
                        .map_err(|e| format!("Cannot get current directory: {}", e))?
                        .join(p)
                }
            } else if name == "relative" {
                let abs = if p.is_absolute() {
                    p.to_path_buf()
                } else {
                    std::env::current_dir()
                        .map_err(|e| format!("Cannot get current directory: {}", e))?
                        .join(p)
                };
                let cwd = std::env::current_dir()
                    .map_err(|e| format!("Cannot get current directory: {}", e))?;
                abs.strip_prefix(cwd).map(Path::to_path_buf).unwrap_or(abs)
            } else {
                normalize(p)
            };
            Ok(Value::String(result.to_string_lossy().into_owned()))
        }
        "extension" | "filename" | "parent" => {
            let p = path_arg(&label, a, 1, 0)?;
            let s = match name {
                "extension" => p.extension().and_then(|x| x.to_str()),
                "filename" => p.file_name().and_then(|x| x.to_str()),
                _ => p.parent().and_then(Path::to_str),
            };
            Ok(s.map(|s| Value::String(s.into())).unwrap_or(Value::None))
        }
        "exists" => {
            let p = path_arg(&label, a, 1, 0)?;
            Ok(Value::Bool(p.exists()))
        }
        _ => Err(format!("Paths has no function '{}'.", name)),
    }
}
fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            _ => out.push(c.as_os_str()),
        }
    }
    out
}

pub(crate) fn system(name: &str, a: &[Value]) -> Result<Value, String> {
    let label = format!("System.{}", name);
    match name {
        "os" => {
            arity(&label, a, 0)?;
            Ok(Value::String(std::env::consts::OS.into()))
        }
        "architecture" => {
            arity(&label, a, 0)?;
            Ok(Value::String(std::env::consts::ARCH.into()))
        }
        "username" => {
            arity(&label, a, 0)?;
            let v = std::env::var("USERNAME")
                .or_else(|_| std::env::var("USER"))
                .map_err(|_| "Username is unavailable.")?;
            Ok(Value::String(v))
        }
        "hostname" => {
            arity(&label, a, 0)?;
            let v = std::env::var("COMPUTERNAME")
                .or_else(|_| std::env::var("HOSTNAME"))
                .map_err(|_| "Hostname is unavailable.")?;
            Ok(Value::String(v))
        }
        "current_directory" | "executable_path" | "home_directory" | "temporary_directory" => {
            arity(&label, a, 0)?;
            let p = match name {
                "current_directory" => std::env::current_dir().map_err(|e| e.to_string())?,
                "executable_path" => std::env::current_exe().map_err(|e| e.to_string())?,
                "home_directory" => PathBuf::from(
                    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
                        .ok_or("Home directory is unavailable.")?,
                ),
                _ => std::env::temp_dir(),
            };
            Ok(Value::String(p.to_string_lossy().into_owned()))
        }
        "environment" => {
            arity(&label, a, 1)?;
            let k = string(&label, &a[0])?;
            Ok(std::env::var(k)
                .ok()
                .map(Value::String)
                .unwrap_or(Value::None))
        }
        "set_environment" => {
            arity(&label, a, 2)?;
            let k = string(&label, &a[0])?;
            let v = string(&label, &a[1])?;
            if k.is_empty() || k.contains('=') || k.contains('\0') {
                return Err("System.set_environment received an invalid variable name.".into());
            }
            unsafe { std::env::set_var(k, v) };
            Ok(Value::None)
        }
        "available_parallelism" => {
            arity(&label, a, 0)?;
            Ok(Value::Int(
                std::thread::available_parallelism()
                    .map(|n| n.get() as i64)
                    .unwrap_or(1),
            ))
        }
        "args" => {
            arity(&label, a, 0)?;
            let args = crate::PROGRAM_ARGS.lock().unwrap().clone();
            Ok(Value::List(args.into_iter().map(Value::String).collect()))
        }
        _ => Err(format!("System has no function '{}'.", name)),
    }
}

pub(crate) fn json(name: &str, a: &[Value]) -> Result<Value, String> {
    use std::fs;
    use std::path::Path;
    match name {
        "parse" | "read" => {
            let text = if name == "parse" {
                arity("JSON.parse", a, 1)?;
                string("JSON.parse", &a[0])?.to_owned()
            } else {
                let p = path_arg("JSON.read", a, 1, 0)?;
                fs::read_to_string(p).map_err(|e| io_error("Cannot read JSON", p, e))?
            };
            parse_json(&text)
        }
        "stringify" | "write" => {
            let (value, dest) = if name == "stringify" {
                arity("JSON.stringify", a, 1)?;
                (&a[0], None)
            } else {
                arity("JSON.write", a, 2)?;
                (&a[1], Some(Path::new(string("JSON.write", &a[0])?)))
            };
            let text = stringify_json(value)?;
            if let Some(p) = dest {
                fs::write(p, text).map_err(|e| io_error("Cannot write JSON", p, e))?;
                Ok(Value::None)
            } else {
                Ok(Value::String(text))
            }
        }
        _ => Err(format!("JSON has no function '{}'.", name)),
    }
}

struct JsonParser {
    chars: Vec<char>,
    pos: usize,
}
impl JsonParser {
    fn new(s: &str) -> Self {
        Self {
            chars: s.chars().collect(),
            pos: 0,
        }
    }
    fn skip_ws(&mut self) {
        while self.pos < self.chars.len() && self.chars[self.pos].is_whitespace() {
            self.pos += 1;
        }
    }
    fn parse_value(&mut self) -> Result<Value, String> {
        self.skip_ws();
        if self.pos >= self.chars.len() {
            return Err("Unexpected end of JSON.".into());
        }
        match self.chars[self.pos] {
            'n' => self.parse_null(),
            't' | 'f' => self.parse_bool(),
            '"' => self.parse_string().map(Value::String),
            '[' => self.parse_array(),
            '{' => self.parse_object(),
            _ => self.parse_number(),
        }
    }
    fn parse_null(&mut self) -> Result<Value, String> {
        if self.chars[self.pos..].starts_with(&['n', 'u', 'l', 'l']) {
            self.pos += 4;
            Ok(Value::None)
        } else {
            Err("Invalid JSON value.".into())
        }
    }
    fn parse_bool(&mut self) -> Result<Value, String> {
        if self.chars[self.pos..].starts_with(&['t', 'r', 'u', 'e']) {
            self.pos += 4;
            Ok(Value::Bool(true))
        } else if self.chars[self.pos..].starts_with(&['f', 'a', 'l', 's', 'e']) {
            self.pos += 5;
            Ok(Value::Bool(false))
        } else {
            Err("Invalid JSON boolean.".into())
        }
    }
    fn parse_string(&mut self) -> Result<String, String> {
        if self.chars[self.pos] != '"' {
            return Err("Expected string.".into());
        }
        self.pos += 1;
        let mut out = String::new();
        while self.pos < self.chars.len() {
            let c = self.chars[self.pos];
            self.pos += 1;
            if c == '"' {
                return Ok(out);
            }
            if (c as u32) < 0x20 {
                return Err("Unescaped control character in string.".into());
            }
            if c == '\\' {
                if self.pos >= self.chars.len() {
                    return Err("Bad escape.".into());
                }
                let e = self.chars[self.pos];
                self.pos += 1;
                match e {
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    '/' => out.push('/'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    'b' => out.push('\u{0008}'),
                    'f' => out.push('\u{000C}'),
                    'u' => {
                        let cp = self.parse_hex4()?;
                        if (0xD800..=0xDBFF).contains(&cp) {
                            if self.pos + 2 > self.chars.len()
                                || self.chars[self.pos] != '\\'
                                || self.chars[self.pos + 1] != 'u'
                            {
                                return Err("Unpaired high surrogate.".into());
                            }
                            self.pos += 2;
                            let low = self.parse_hex4()?;
                            if !(0xDC00..=0xDFFF).contains(&low) {
                                return Err("Invalid low surrogate.".into());
                            }
                            let scalar = 0x10000 + ((cp - 0xD800) << 10) + (low - 0xDC00);
                            let ch = char::from_u32(scalar)
                                .ok_or("Invalid unicode scalar value.".to_string())?;
                            out.push(ch);
                        } else if (0xDC00..=0xDFFF).contains(&cp) {
                            return Err("Unpaired low surrogate.".into());
                        } else {
                            let ch = char::from_u32(cp)
                                .ok_or("Invalid unicode scalar value.".to_string())?;
                            out.push(ch);
                        }
                    }
                    _ => return Err("Unknown escape.".into()),
                }
            } else {
                out.push(c);
            }
        }
        Err("Unterminated string.".into())
    }
    fn parse_hex4(&mut self) -> Result<u32, String> {
        if self.pos + 4 > self.chars.len() {
            return Err("Bad unicode escape.".into());
        }
        let hex: String = self.chars[self.pos..self.pos + 4].iter().collect();
        if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err("Bad unicode escape.".into());
        }
        self.pos += 4;
        u32::from_str_radix(&hex, 16).map_err(|_| "Bad unicode escape.".to_string())
    }
    fn parse_number(&mut self) -> Result<Value, String> {
        let start = self.pos;
        if self.pos < self.chars.len() && self.chars[self.pos] == '-' {
            self.pos += 1;
        }
        if self.pos >= self.chars.len() {
            return Err("Invalid number.".into());
        }
        if self.chars[self.pos] == '0' {
            self.pos += 1;
            if self.pos < self.chars.len() && self.chars[self.pos].is_ascii_digit() {
                return Err("Invalid number: leading zero.".into());
            }
        } else if self.chars[self.pos].is_ascii_digit() {
            while self.pos < self.chars.len() && self.chars[self.pos].is_ascii_digit() {
                self.pos += 1;
            }
        } else {
            return Err("Invalid number.".into());
        }
        let mut float = false;
        if self.pos < self.chars.len() && self.chars[self.pos] == '.' {
            float = true;
            self.pos += 1;
            if self.pos >= self.chars.len() || !self.chars[self.pos].is_ascii_digit() {
                return Err("Invalid number: incomplete fraction.".into());
            }
            while self.pos < self.chars.len() && self.chars[self.pos].is_ascii_digit() {
                self.pos += 1;
            }
        }
        if self.pos < self.chars.len()
            && (self.chars[self.pos] == 'e' || self.chars[self.pos] == 'E')
        {
            float = true;
            self.pos += 1;
            if self.pos < self.chars.len()
                && (self.chars[self.pos] == '+' || self.chars[self.pos] == '-')
            {
                self.pos += 1;
            }
            if self.pos >= self.chars.len() || !self.chars[self.pos].is_ascii_digit() {
                return Err("Invalid number: incomplete exponent.".into());
            }
            while self.pos < self.chars.len() && self.chars[self.pos].is_ascii_digit() {
                self.pos += 1;
            }
        }
        let s: String = self.chars[start..self.pos].iter().collect();
        if float {
            let f: f64 = s.parse().map_err(|_| "Invalid number.".to_string())?;
            Ok(Value::Float(f))
        } else {
            let i: i64 = s.parse().map_err(|_| "Invalid number.".to_string())?;
            Ok(Value::Int(i))
        }
    }
    fn parse_array(&mut self) -> Result<Value, String> {
        self.pos += 1;
        self.skip_ws();
        let mut items = Vec::new();
        if self.pos < self.chars.len() && self.chars[self.pos] == ']' {
            self.pos += 1;
            return Ok(Value::List(items));
        }
        loop {
            let v = self.parse_value()?;
            items.push(v);
            self.skip_ws();
            if self.pos >= self.chars.len() {
                return Err("Unterminated array.".into());
            }
            if self.chars[self.pos] == ',' {
                self.pos += 1;
                continue;
            }
            if self.chars[self.pos] == ']' {
                self.pos += 1;
                break;
            }
            return Err("Expected , or ].".into());
        }
        Ok(Value::List(items))
    }
    fn parse_object(&mut self) -> Result<Value, String> {
        self.pos += 1;
        self.skip_ws();
        let mut entries = Vec::new();
        if self.pos < self.chars.len() && self.chars[self.pos] == '}' {
            self.pos += 1;
            return Ok(Value::Dictionary(entries));
        }
        loop {
            self.skip_ws();
            let key = self.parse_string()?;
            self.skip_ws();
            if self.pos >= self.chars.len() || self.chars[self.pos] != ':' {
                return Err("Expected :.".into());
            }
            self.pos += 1;
            let val = self.parse_value()?;
            entries.push((Value::String(key), val));
            self.skip_ws();
            if self.pos >= self.chars.len() {
                return Err("Unterminated object.".into());
            }
            if self.chars[self.pos] == ',' {
                self.pos += 1;
                continue;
            }
            if self.chars[self.pos] == '}' {
                self.pos += 1;
                break;
            }
            return Err("Expected , or }.".into());
        }
        Ok(Value::Dictionary(entries))
    }
}
fn parse_json(s: &str) -> Result<Value, String> {
    let mut p = JsonParser::new(s);
    let v = p.parse_value()?;
    p.skip_ws();
    if p.pos != p.chars.len() {
        return Err("Trailing data in JSON.".into());
    }
    Ok(v)
}

fn stringify_json(v: &Value) -> Result<String, String> {
    use crate::value::normalize_dictionary;
    match v {
        Value::None => Ok("null".into()),
        Value::Bool(true) => Ok("true".into()),
        Value::Bool(false) => Ok("false".into()),
        Value::Int(x) => Ok(x.to_string()),
        Value::Float(x) => {
            if x.is_finite() {
                Ok(x.to_string())
            } else {
                Err("JSON cannot encode a non-finite Float.".into())
            }
        }
        Value::String(s) => Ok(format!("\"{}\"", escape_json(s))),
        Value::List(xs) => {
            let mut out = String::from("[");
            for (i, x) in xs.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&stringify_json(x)?);
            }
            out.push(']');
            Ok(out)
        }
        Value::Dictionary(xs) => {
            let mut out = String::from("{");
            let mut first = true;
            for (k, val) in normalize_dictionary(xs) {
                let Value::String(k) = k else {
                    return Err("JSON objects require String dictionary keys.".into());
                };
                if !first {
                    out.push(',');
                }
                first = false;
                out.push_str(&format!(
                    "\"{}\":{}",
                    escape_json(&k),
                    stringify_json(&val)?
                ));
            }
            out.push('}');
            Ok(out)
        }
        _ => Err(format!("JSON cannot encode {} values.", v.type_name())),
    }
}
fn escape_json(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}
static RNG_STATE: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0x9e37_79b9_7f4a_7c15);

fn next_random() -> u64 {
    use std::sync::atomic::Ordering;
    let mut old = RNG_STATE.load(Ordering::Relaxed);
    loop {
        if old == 0 {
            old = 0x9e37_79b9_7f4a_7c15;
        }
        let mut next = old;
        next ^= next << 13;
        next ^= next >> 7;
        next ^= next << 17;
        match RNG_STATE.compare_exchange_weak(old, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return next,
            Err(actual) => old = actual,
        }
    }
}

pub(crate) fn random(name: &str, a: &[Value]) -> Result<Value, String> {
    use std::sync::atomic::Ordering;
    let int_arg = |label: &str, v: &Value| -> Result<i64, String> {
        if let Value::Int(n) = v {
            Ok(*n)
        } else {
            Err(format!("{label} expects Int, received {}.", v.type_name()))
        }
    };
    match name {
        "seed" => {
            arity("Random.seed", a, 1)?;
            RNG_STATE.store(int_arg("Random.seed", &a[0])? as u64, Ordering::Relaxed);
            Ok(Value::None)
        }
        "integer" => {
            arity("Random.integer", a, 2)?;
            let lo = int_arg("Random.integer", &a[0])?;
            let hi = int_arg("Random.integer", &a[1])?;
            if lo > hi {
                return Err("Random.integer minimum must not exceed maximum.".into());
            }
            let span = (hi as i128 - lo as i128 + 1) as u128;
            Ok(Value::Int(
                (lo as i128 + (next_random() as u128 % span) as i128) as i64,
            ))
        }
        "float" => {
            arity("Random.float", a, 0)?;
            Ok(Value::Float(
                (next_random() >> 11) as f64 / ((1u64 << 53) as f64),
            ))
        }
        "boolean" => {
            arity("Random.boolean", a, 0)?;
            Ok(Value::Bool(next_random() & 1 == 1))
        }
        "choice" => {
            arity("Random.choice", a, 1)?;
            let Value::List(xs) = &a[0] else {
                return Err("Random.choice expects a List.".into());
            };
            if xs.is_empty() {
                return Err("Random.choice cannot select from an empty List.".into());
            }
            Ok(xs[(next_random() as usize) % xs.len()].clone())
        }
        "shuffle" => {
            arity("Random.shuffle", a, 1)?;
            let Value::List(xs) = &a[0] else {
                return Err("Random.shuffle expects a List.".into());
            };
            let mut xs = xs.clone();
            for i in (1..xs.len()).rev() {
                xs.swap(i, (next_random() as usize) % (i + 1));
            }
            Ok(Value::List(xs))
        }
        _ => Err(format!("Random has no function '{}'.", name)),
    }
}

pub(crate) fn logging(name: &str, a: &[Value]) -> Result<Value, String> {
    arity(&format!("Logging.{}", name), a, 1)?;
    let msg = a[0].to_string_value();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    match name {
        "info" => println!("[{}] INFO {}", stamp, msg),
        "warning" => eprintln!("[{}] WARNING {}", stamp, msg),
        "error" => eprintln!("[{}] ERROR {}", stamp, msg),
        _ => return Err(format!("Logging has no function '{}'.", name)),
    }
    Ok(Value::None)
}

pub(crate) fn csv(name: &str, a: &[Value]) -> Result<Value, String> {
    match name {
        "parse" | "read" => {
            let text = if name == "parse" {
                arity("CSV.parse", a, 1)?;
                string("CSV.parse", &a[0])?.to_owned()
            } else {
                arity("CSV.read", a, 1)?;
                let p = string("CSV.read", &a[0])?;
                fs::read_to_string(p).map_err(|e| format!("Cannot read CSV '{}': {}", p, e))?
            };
            Ok(Value::List(
                parse_csv(&text)?
                    .into_iter()
                    .map(|r| Value::List(r.into_iter().map(Value::String).collect()))
                    .collect(),
            ))
        }
        "stringify" | "write" => {
            let (rows, path) = if name == "stringify" {
                arity("CSV.stringify", a, 1)?;
                (&a[0], None)
            } else {
                arity("CSV.write", a, 2)?;
                (&a[1], Some(string("CSV.write", &a[0])?))
            };
            let Value::List(rows) = rows else {
                return Err("CSV expects a List of rows.".into());
            };
            let mut out = String::new();
            for (ri, row) in rows.iter().enumerate() {
                let Value::List(cells) = row else {
                    return Err(format!("CSV row {} is not a List.", ri));
                };
                for (ci, cell) in cells.iter().enumerate() {
                    if ci > 0 {
                        out.push(',')
                    }
                    let s = cell.to_string_value();
                    if s.contains([',', '"', '\n', '\r']) {
                        out.push('"');
                        for c in s.chars() {
                            if c == '"' {
                                out.push('"')
                            }
                            out.push(c)
                        }
                        out.push('"')
                    } else {
                        out.push_str(&s)
                    }
                }
                out.push_str("\r\n")
            }
            if let Some(p) = path {
                fs::write(p, &out).map_err(|e| format!("Cannot write CSV '{}': {}", p, e))?;
                Ok(Value::None)
            } else {
                Ok(Value::String(out))
            }
        }
        _ => Err(format!("CSV has no function '{}'.", name)),
    }
}

fn parse_csv(s: &str) -> Result<Vec<Vec<String>>, String> {
    let mut rows = Vec::new();
    let (mut row, mut field, mut chars, mut quoted, mut after_quote) = (
        Vec::new(),
        String::new(),
        s.chars().peekable(),
        false,
        false,
    );
    while let Some(c) = chars.next() {
        if quoted {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"')
                } else {
                    quoted = false;
                    after_quote = true
                }
            } else {
                field.push(c)
            }
            continue;
        }
        if after_quote && !matches!(c, ',' | '\r' | '\n') {
            return Err("Invalid CSV: unexpected character after closing quote.".into());
        }
        match c {
            '"' if field.is_empty() => quoted = true,
            ',' => {
                row.push(std::mem::take(&mut field));
                after_quote = false
            }
            '\n' | '\r' => {
                if c == '\r' && chars.peek() == Some(&'\n') {
                    chars.next();
                }
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
                after_quote = false
            }
            _ => field.push(c),
        }
    }
    if quoted {
        return Err("Invalid CSV: unterminated quoted field.".into());
    }
    if !field.is_empty() || !row.is_empty() || s.is_empty() || !s.ends_with(['\n', '\r']) {
        row.push(field);
        rows.push(row)
    }
    Ok(rows)
}
pub(crate) fn network(name: &str, a: &[Value]) -> Result<Value, String> {
    match name {
        "resolve" => {
            arity("Network.resolve", a, 1)?;
            let host = string("Network.resolve", &a[0])?;
            let addresses = std::net::ToSocketAddrs::to_socket_addrs(&(host, 0))
                .map_err(|e| format!("Cannot resolve host '{}': {}", host, e))?;
            let mut values = Vec::new();
            for addr in addresses {
                let s = addr.ip().to_string();
                if !values.iter().any(|v| v == &Value::String(s.clone())) {
                    values.push(Value::String(s));
                }
            }
            Ok(Value::List(values))
        }
        _ => Err(format!("Network has no function '{}'.", name)),
    }
}

pub(crate) fn datetime(name: &str, a: &[Value]) -> Result<Value, String> {
    use std::time::{SystemTime, UNIX_EPOCH};
    match name {
        "now" => {
            arity("DateTime.now", a, 0)?;
            let s = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|e| format!("System clock error: {}", e))?
                .as_secs();
            Ok(Value::Int(
                i64::try_from(s).map_err(|_| "Timestamp exceeds Nova Int range.")?,
            ))
        }
        "today" => {
            arity("DateTime.today", a, 0)?;
            let s = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|e| format!("System clock error: {}", e))?
                .as_secs() as i64;
            Ok(Value::String(format_date(s, "%Y-%m-%d")))
        }
        "parse" => {
            arity("DateTime.parse", a, 1)?;
            let text = string("DateTime.parse", &a[0])?;
            parse_iso(text).map(Value::Int)
        }
        "format" => {
            arity("DateTime.format", a, 2)?;
            let stamp = match &a[0] {
                Value::Int(n) => *n,
                v => {
                    return Err(format!(
                        "DateTime.format expects Int, received {}.",
                        v.type_name()
                    ));
                }
            };
            let fmt = string("DateTime.format", &a[1])?;
            Ok(Value::String(format_date(stamp, fmt)))
        }
        _ => Err(format!("DateTime has no function '{}'.", name)),
    }
}
fn format_date(timestamp: i64, fmt: &str) -> String {
    let days = timestamp.div_euclid(86400);
    let secs = timestamp.rem_euclid(86400);
    let (year, month, day) = civil_from_days(days);
    let hour = secs / 3600;
    let minute = (secs % 3600) / 60;
    let second = secs % 60;
    fmt.replace("%Y", &format!("{:04}", year))
        .replace("%m", &format!("{:02}", month))
        .replace("%d", &format!("{:02}", day))
        .replace("%H", &format!("{:02}", hour))
        .replace("%M", &format!("{:02}", minute))
        .replace("%S", &format!("{:02}", second))
}
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719468;
    let era = (if z >= 0 { z } else { z - 146096 }) / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let mut y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    if m <= 2 {
        y += 1
    }
    (y, m, d)
}
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = year - if month <= 2 { 1 } else { 0 };
    let era = (if y >= 0 { y } else { y - 399 }) / 400;
    let yoe = y - era * 400;
    let mp = month + if month > 2 { -3 } else { 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}
fn parse_iso(text: &str) -> Result<i64, String> {
    let clean = text.strip_suffix('Z').unwrap_or(text);
    let (date, time) = clean.split_once('T').unwrap_or((clean, "00:00:00"));
    let mut d = date.split('-');
    let year = d.next().and_then(|x| x.parse::<i64>().ok());
    let month = d.next().and_then(|x| x.parse::<i64>().ok());
    let day = d.next().and_then(|x| x.parse::<i64>().ok());
    if d.next().is_some() {
        return Err(
            "DateTime.parse expects ISO date/time like YYYY-MM-DD or YYYY-MM-DDTHH:MM:SSZ.".into(),
        );
    }
    let (Some(y), Some(m), Some(day)) = (year, month, day) else {
        return Err(
            "DateTime.parse expects ISO date/time like YYYY-MM-DD or YYYY-MM-DDTHH:MM:SSZ.".into(),
        );
    };
    if !(1..=12).contains(&m) || day < 1 || day > days_in_month(y, m) {
        return Err("DateTime.parse received an invalid calendar date.".into());
    }
    let mut t = time.split(':');
    let h = t
        .next()
        .and_then(|x| x.parse::<i64>().ok())
        .ok_or("Invalid ISO time.")?;
    let min = t
        .next()
        .and_then(|x| x.parse::<i64>().ok())
        .ok_or("Invalid ISO time.")?;
    let sec = t
        .next()
        .and_then(|x| x.parse::<i64>().ok())
        .ok_or("Invalid ISO time.")?;
    if t.next().is_some()
        || !(0..24).contains(&h)
        || !(0..60).contains(&min)
        || !(0..60).contains(&sec)
    {
        return Err("DateTime.parse received an invalid UTC time.".into());
    }
    days_from_civil(y, m, day)
        .checked_mul(86400)
        .and_then(|n| n.checked_add(h * 3600 + min * 60 + sec))
        .ok_or_else(|| "DateTime timestamp is outside Nova Int range.".into())
}
fn days_in_month(y: i64, m: i64) -> i64 {
    match m {
        4 | 6 | 9 | 11 => 30,
        2 => {
            if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) {
                29
            } else {
                28
            }
        }
        _ => 31,
    }
}
fn sha256_digest(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut msg = data.to_vec();
    let bit_len = (data.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.chunks(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) =
            (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    let mut out = [0u8; 32];
    for (i, v) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_be_bytes());
    }
    out
}
fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{:02x}", b)).collect()
}
fn secure_random_bytes(out: &mut [u8]) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::io::Read;
        return std::fs::File::open("/dev/urandom")
            .and_then(|mut f| f.read_exact(out))
            .map_err(|e| format!("Operating system secure random source failed: {}", e));
    }
    #[cfg(windows)]
    {
        #[link(name = "bcrypt")]
        unsafe extern "system" {
            fn BCryptGenRandom(
                algorithm: *mut core::ffi::c_void,
                buffer: *mut u8,
                length: u32,
                flags: u32,
            ) -> i32;
        }
        let len = u32::try_from(out.len()).map_err(|_| "Random request too large.")?;
        let status = unsafe { BCryptGenRandom(std::ptr::null_mut(), out.as_mut_ptr(), len, 2) };
        if status < 0 {
            Err(format!(
                "Operating system secure random source failed with status {}.",
                status
            ))
        } else {
            Ok(())
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = out;
        Err("Secure random bytes are unsupported on this operating system.".into())
    }
}
pub(crate) fn crypto(name: &str, a: &[Value]) -> Result<Value, String> {
    match name {
        "sha256" => {
            arity("Crypto.sha256", a, 1)?;
            Ok(Value::String(hex_encode(&sha256_digest(
                string("Crypto.sha256", &a[0])?.as_bytes(),
            ))))
        }
        "sha512" => {
            arity("Crypto.sha512", a, 1)?;
            let data = string("Crypto.sha512", &a[0])?.as_bytes();
            Ok(Value::String(hex_encode(&sha512_digest(data)?)))
        }
        "hmac_sha256" => {
            arity("Crypto.hmac_sha256", a, 2)?;
            let key = string("Crypto.hmac_sha256", &a[0])?.as_bytes();
            let data = string("Crypto.hmac_sha256", &a[1])?.as_bytes();
            let mut block = [0u8; 64];
            if key.len() > 64 {
                block[..32].copy_from_slice(&sha256_digest(key));
            } else {
                block[..key.len()].copy_from_slice(key);
            }
            let mut inner = Vec::with_capacity(64 + data.len());
            inner.extend(block.iter().map(|b| b ^ 0x36));
            inner.extend_from_slice(data);
            let inner_hash = sha256_digest(&inner);
            let mut outer = Vec::with_capacity(96);
            outer.extend(block.iter().map(|b| b ^ 0x5c));
            outer.extend_from_slice(&inner_hash);
            Ok(Value::String(hex_encode(&sha256_digest(&outer))))
        }
        "random_bytes" => {
            arity("Crypto.random_bytes", a, 1)?;
            let n = match &a[0] {
                Value::Int(n) => *n,
                v => {
                    return Err(format!(
                        "Crypto.random_bytes expects Int, received {}.",
                        v.type_name()
                    ));
                }
            };
            if !(0..=1_048_576).contains(&n) {
                return Err("Crypto.random_bytes size must be between 0 and 1048576.".into());
            }
            let mut bytes = vec![0u8; n as usize];
            secure_random_bytes(&mut bytes)?;
            Ok(Value::List(
                bytes.into_iter().map(|b| Value::Int(b as i64)).collect(),
            ))
        }
        _ => Err(format!("Crypto has no function '{}'.", name)),
    }
}
fn read_http_headers(stream: &mut TcpStream, buf: &mut Vec<u8>) -> Result<usize, String> {
    use std::io::Read;
    use std::net::TcpStream;
    let mut scanned = 0;
    loop {
        if let Some(pos) = buf[scanned..].windows(4).position(|w| w == b"\r\n\r\n") {
            return Ok(scanned + pos);
        }
        let mut chunk = [0u8; 4096];
        let n = stream
            .read(&mut chunk)
            .map_err(|e| format!("Cannot read HTTP response: {}", e))?;
        if n == 0 {
            return Err("HTTP connection closed before headers complete.".into());
        }
        scanned = buf.len();
        buf.extend_from_slice(&chunk[..n]);
        if buf.len() > 1_000_000 {
            return Err("HTTP headers too large.".into());
        }
    }
}

pub(crate) fn http(name: &str, a: &[Value]) -> Result<Value, String> {
    use std::io::{Read, Write};
    use std::net::TcpStream;
    use std::time::Duration;
    let (method, body) = match name {
        "get" => {
            arity("HTTP.get", a, 1)?;
            ("GET", None)
        }
        "post" => {
            arity("HTTP.post", a, 2)?;
            ("POST", Some(string("HTTP.post", &a[1])?.to_owned()))
        }
        "download" => return Err("HTTP.download is unavailable in native builds.".into()),
        _ => return Err(format!("HTTP has no function '{}'.", name)),
    };
    let raw = string(&format!("HTTP.{}", name), &a[0])?;
    let rest = raw.strip_prefix("http://").ok_or("Native HTTP supports only http:// URLs; https:// requires TLS support unavailable in the embedded runtime.")?;
    let (hostport, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) => (h, p.parse::<u16>().map_err(|_| "Invalid URL port.")?),
        None => (hostport, 80),
    };
    if host.is_empty() || host.contains('@') {
        return Err("Invalid HTTP URL.".into());
    }
    let mut stream =
        TcpStream::connect((host, port)).map_err(|e| format!("HTTP connection failed: {}", e))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(15)));
    let host_header = if port == 80 {
        host.to_string()
    } else {
        format!("{}:{}", host, port)
    };
    let mut req = format!(
        "{} {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n",
        method, path, host_header
    );
    if let Some(b) = &body {
        req.push_str(&format!(
            "Content-Type: text/plain\r\nContent-Length: {}\r\n",
            b.len()
        ));
    }
    req.push_str("\r\n");
    if let Some(b) = &body {
        req.push_str(b);
    }
    stream
        .write_all(req.as_bytes())
        .map_err(|e| format!("HTTP request failed: {}", e))?;
    let mut buf = Vec::new();
    let header_end = read_http_headers(&mut stream, &mut buf)?;
    let head = String::from_utf8_lossy(&buf[..header_end]);
    let mut lines = head.lines();
    let status_line = lines.next().ok_or("Invalid HTTP response.")?;
    let status: i64 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or("Invalid HTTP status.")?;
    let mut content_length: Option<usize> = None;
    for line in lines.skip(1) {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse().ok();
            }
        }
    }
    let header_bytes = header_end + 4;
    let mut response_body = buf[header_bytes..].to_vec();
    if let Some(cl) = content_length {
        while response_body.len() < cl {
            let mut chunk = [0u8; 4096];
            let n = stream
                .read(&mut chunk)
                .map_err(|e| format!("Cannot read HTTP body: {}", e))?;
            if n == 0 {
                break;
            }
            response_body.extend_from_slice(&chunk[..n]);
        }
        response_body.truncate(cl);
    }
    let text_body = String::from_utf8_lossy(&response_body);
    let mut lines = head.lines();
    let status_line = lines.next().ok_or("Invalid HTTP response.")?;
    let status: i64 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or("Invalid HTTP status.")?;
    let mut headers = Vec::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.push((
                Value::String(k.trim().to_ascii_lowercase()),
                Value::String(v.trim().to_string()),
            ));
        }
    }
    Ok(Value::Dictionary(vec![
        (Value::from("status"), Value::Int(status)),
        (Value::from("body"), Value::String(text_body.to_string())),
        (Value::from("headers"), Value::Dictionary(headers)),
        (Value::from("url"), Value::String(raw.to_string())),
    ]))
}
#[cfg(windows)]
fn sha512_digest(data: &[u8]) -> Result<[u8; 64], String> {
    #[link(name = "bcrypt")]
    unsafe extern "system" {
        fn BCryptOpenAlgorithmProvider(
            ph_algorithm: *mut *mut core::ffi::c_void,
            psz_algorithm: *const u16,
            psz_implementation: *const u16,
            dw_flags: u32,
        ) -> i32;
        fn BCryptHash(
            h_algorithm: *mut core::ffi::c_void,
            pb_secret: *mut u8,
            cb_secret: u32,
            pb_input: *mut u8,
            cb_input: u32,
            pb_output: *mut u8,
            cb_output: u32,
        ) -> i32;
        fn BCryptCloseAlgorithmProvider(h_algorithm: *mut core::ffi::c_void, dw_flags: u32) -> i32;
    }
    let alg: Vec<u16> = "SHA512\0".encode_utf16().collect();
    let mut handle: *mut core::ffi::c_void = std::ptr::null_mut();
    let status =
        unsafe { BCryptOpenAlgorithmProvider(&mut handle, alg.as_ptr(), std::ptr::null(), 0) };
    if status < 0 {
        return Err(format!("SHA-512 provider failed with status {status}."));
    }
    let mut output = [0u8; 64];
    let len = u32::try_from(data.len()).map_err(|_| "SHA-512 input is too large.")?;
    let status = unsafe {
        BCryptHash(
            handle,
            std::ptr::null_mut(),
            0,
            data.as_ptr() as *mut u8,
            len,
            output.as_mut_ptr(),
            64,
        )
    };
    unsafe { BCryptCloseAlgorithmProvider(handle, 0) };
    if status < 0 {
        return Err(format!("SHA-512 hashing failed with status {status}."));
    }
    Ok(output)
}

#[cfg(unix)]
fn sha512_digest(data: &[u8]) -> Result<[u8; 64], String> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut child = Command::new("sha512sum")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Cannot start SHA-512 implementation: {e}"))?;
    child
        .stdin
        .as_mut()
        .ok_or("Cannot open SHA-512 stdin.")?
        .write_all(data)
        .map_err(|e| format!("SHA-512 input failed: {e}"))?;
    drop(child.stdin.take());
    let result = child
        .wait_with_output()
        .map_err(|e| format!("SHA-512 implementation failed: {e}"))?;
    if !result.status.success() {
        return Err("SHA-512 implementation failed.".into());
    }
    let text = String::from_utf8_lossy(&result.stdout);
    let hex = text
        .split_whitespace()
        .next()
        .ok_or("Empty SHA-512 output.")?;
    let bytes = hex.as_bytes();
    if bytes.len() != 128 {
        return Err("Invalid SHA-512 output length.".into());
    }
    let mut out = [0u8; 64];
    for i in 0..64 {
        let part =
            std::str::from_utf8(&bytes[i * 2..i * 2 + 2]).map_err(|_| "Invalid SHA-512 hex.")?;
        out[i] = u8::from_str_radix(part, 16).map_err(|_| "Invalid SHA-512 hex.")?;
    }
    Ok(out)
}

#[cfg(not(any(unix, windows)))]
fn sha512_digest(_: &[u8]) -> Result<[u8; 64], String> {
    Err("SHA-512 is unsupported on this operating system.".into())
}
// ============================================================================
// Process / Program — dependency-free native implementation
// Mirrors the VM behaviour in src/stdlib/extra.rs but uses only std plus
// platform FFI (Windows Toolhelp/kernel32/psapi; Unix `ps`/`kill`).
// ============================================================================

#[derive(Clone, Debug)]
struct ProcInfo {
    pid: i64,
    name: String,
}

fn proc_value(p: ProcInfo) -> Value {
    Value::Dictionary(vec![
        (Value::from("pid"), Value::Int(p.pid)),
        (Value::from("name"), Value::String(p.name)),
        (Value::from("running"), Value::Bool(true)),
    ])
}

fn proc_names_match(actual: &str, query: &str) -> bool {
    fn normalize(name: &str) -> &str {
        let base = name.rsplit(['\\', '/']).next().unwrap_or(name);
        if base.len() >= 4 && base[base.len() - 4..].eq_ignore_ascii_case(".exe") {
            &base[..base.len() - 4]
        } else {
            base
        }
    }
    normalize(actual)
        .chars()
        .flat_map(char::to_lowercase)
        .eq(normalize(query).chars().flat_map(char::to_lowercase))
}

#[cfg(windows)]
fn proc_list_windows() -> Result<Vec<ProcInfo>, String> {
    use std::ffi::c_void;
    use std::mem::{size_of, zeroed};

    const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
    const INVALID_HANDLE_VALUE: *mut c_void = -1_isize as *mut c_void;
    #[repr(C)]
    struct ProcessEntry32W {
        size: u32,
        usage: u32,
        process_id: u32,
        default_heap_id: usize,
        module_id: u32,
        threads: u32,
        parent_process_id: u32,
        base_priority: i32,
        flags: u32,
        exe_file: [u16; 260],
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateToolhelp32Snapshot(flags: u32, process_id: u32) -> *mut c_void;
        fn Process32FirstW(snapshot: *mut c_void, entry: *mut ProcessEntry32W) -> i32;
        fn Process32NextW(snapshot: *mut c_void, entry: *mut ProcessEntry32W) -> i32;
        fn CloseHandle(handle: *mut c_void) -> i32;
        fn GetLastError() -> u32;
    }
    struct Snapshot(*mut c_void);
    impl Drop for Snapshot {
        fn drop(&mut self) {
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
    let raw = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if raw == INVALID_HANDLE_VALUE || raw.is_null() {
        return Err(format!(
            "Cannot create process snapshot (Windows error {}).",
            unsafe { GetLastError() }
        ));
    }
    let snapshot = Snapshot(raw);
    let mut entry: ProcessEntry32W = unsafe { zeroed() };
    entry.size = size_of::<ProcessEntry32W>() as u32;
    if unsafe { Process32FirstW(snapshot.0, &mut entry) } == 0 {
        let code = unsafe { GetLastError() };
        if code == 18 {
            return Ok(Vec::new());
        }
        return Err(format!(
            "Cannot enumerate process snapshot (Windows error {}).",
            code
        ));
    }
    let mut out = Vec::new();
    loop {
        let len = entry
            .exe_file
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(entry.exe_file.len());
        let mut name = String::from_utf16_lossy(&entry.exe_file[..len]);
        if name.len() >= 4 && name[name.len() - 4..].eq_ignore_ascii_case(".exe") {
            name.truncate(name.len() - 4);
        }
        out.push(ProcInfo {
            pid: entry.process_id as i64,
            name,
        });
        entry.size = size_of::<ProcessEntry32W>() as u32;
        if unsafe { Process32NextW(snapshot.0, &mut entry) } == 0 {
            let code = unsafe { GetLastError() };
            if code != 18 {
                return Err(format!(
                    "Process enumeration failed (Windows error {}).",
                    code
                ));
            }
            break;
        }
    }
    drop(snapshot);
    Ok(out)
}

#[cfg(unix)]
fn proc_list_unix() -> Result<Vec<ProcInfo>, String> {
    let output = std::process::Command::new("ps")
        .args(["-e", "-o", "pid=,comm="])
        .output()
        .map_err(|e| format!("Cannot list processes: {}", e))?;
    if !output.status.success() {
        return Err("The ps command failed while listing processes.".into());
    }
    let text = String::from_utf8_lossy(&output.stdout);
    Ok(text
        .lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let pid = parts.next()?.parse().ok()?;
            Some(ProcInfo {
                pid,
                name: parts.collect::<Vec<_>>().join(" "),
            })
        })
        .collect())
}

#[cfg(not(any(windows, unix)))]
fn proc_list_other() -> Result<Vec<ProcInfo>, String> {
    Err("Process listing is unsupported on this operating system.".into())
}

fn proc_list() -> Result<Vec<ProcInfo>, String> {
    #[cfg(windows)]
    {
        return proc_list_windows();
    }
    #[cfg(unix)]
    {
        return proc_list_unix();
    }
    #[cfg(not(any(windows, unix)))]
    {
        return proc_list_other();
    }
}

// ---- Windows native process operations (FFI) ------------------------------

#[cfg(windows)]
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ProcMemoryCounters {
    cb: u32,
    page_fault_count: u32,
    peak_working_set_size: usize,
    working_set_size: usize,
    quota_peak_paged_pool_usage: usize,
    quota_paged_pool_usage: usize,
    quota_peak_non_paged_pool_usage: usize,
    quota_non_paged_pool_usage: usize,
    pagefile_usage: usize,
    peak_pagefile_usage: usize,
}

#[cfg(windows)]
struct Handle(*mut std::ffi::c_void);
#[cfg(windows)]
unsafe impl Send for Handle {}
#[cfg(windows)]
unsafe impl Sync for Handle {}

#[cfg(windows)]
static PROC_OPENED: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<u32, Handle>>> =
    std::sync::OnceLock::new();

#[cfg(windows)]
fn proc_tracked() -> &'static std::sync::Mutex<std::collections::HashMap<u32, Handle>> {
    PROC_OPENED.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn OpenProcess(
        desired_access: u32,
        inherit_handle: i32,
        process_id: u32,
    ) -> *mut std::ffi::c_void;
    fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
    fn GetLastError() -> u32;
    fn TerminateProcess(handle: *mut std::ffi::c_void, exit_code: u32) -> i32;
}

#[cfg(windows)]
#[link(name = "psapi")]
unsafe extern "system" {
    fn GetProcessMemoryInfo(
        process: *mut std::ffi::c_void,
        counters: *mut ProcMemoryCounters,
        size: u32,
    ) -> i32;
}

#[cfg(windows)]
const PROC_QUERY_LIMITED: u32 = 0x1000;
#[cfg(windows)]
const PROC_QUERY_INFO: u32 = 0x0400;
#[cfg(windows)]
const PROC_VM_READ: u32 = 0x0010;
#[cfg(windows)]
const PROC_VM_OP: u32 = 0x0008;
#[cfg(windows)]
const PROC_VM_WRITE: u32 = 0x0020;
#[cfg(windows)]
const PROC_CREATE_THREAD: u32 = 0x0002;
#[cfg(windows)]
const PROC_TERMINATE: u32 = 0x0001;
#[cfg(windows)]
const PROC_SUSPEND_RESUME: u32 = 0x0800;

#[cfg(windows)]
fn proc_open_handle(pid: u32, access: u32, label: &str) -> Result<*mut std::ffi::c_void, String> {
    let handle = unsafe { OpenProcess(access, 0, pid) };
    if handle.is_null() {
        let code = unsafe { GetLastError() };
        return Err(format!(
            "{label} could not open process {pid} (Windows error {code})."
        ));
    }
    Ok(handle)
}

#[cfg(windows)]
fn proc_memory_info(handle: *mut std::ffi::c_void, pid: u32) -> Result<Value, String> {
    let mut counters = ProcMemoryCounters {
        cb: std::mem::size_of::<ProcMemoryCounters>() as u32,
        ..Default::default()
    };
    let ok = unsafe {
        GetProcessMemoryInfo(
            handle,
            &mut counters,
            std::mem::size_of::<ProcMemoryCounters>() as u32,
        )
    };
    if ok == 0 {
        return Err(format!(
            "Could not read memory info for process {pid} (Windows error {}).",
            unsafe { GetLastError() }
        ));
    }
    Ok(Value::Dictionary(vec![
        (
            Value::from("working_set"),
            Value::Int(counters.working_set_size as i64),
        ),
        (
            Value::from("peak_working_set"),
            Value::Int(counters.peak_working_set_size as i64),
        ),
        (
            Value::from("pagefile_usage"),
            Value::Int(counters.pagefile_usage as i64),
        ),
        (
            Value::from("peak_pagefile_usage"),
            Value::Int(counters.peak_pagefile_usage as i64),
        ),
        (
            Value::from("page_faults"),
            Value::Int(counters.page_fault_count as i64),
        ),
        (Value::from("pid"), Value::Int(pid as i64)),
    ]))
}

#[cfg(windows)]
fn proc_terminate(pid: u32) -> Result<Value, String> {
    let handle = proc_open_handle(pid, PROC_TERMINATE, "Process.kill")?;
    let ok = unsafe { TerminateProcess(handle, 1) };
    let _ = unsafe { CloseHandle(handle) };
    if ok == 0 {
        let code = unsafe { GetLastError() };
        return Err(format!(
            "Process.kill failed for pid {pid} (Windows error {code})."
        ));
    }
    Ok(Value::None)
}

#[cfg(windows)]
fn proc_close(pid: u32) -> Result<Value, String> {
    if let Some(Handle(id)) = proc_tracked()
        .lock()
        .map_err(|_| "Process handle tracker unavailable.")?
        .remove(&pid)
    {
        let _ = unsafe { CloseHandle(id) };
    }
    Ok(Value::None)
}

#[cfg(windows)]
fn proc_register(pid: u32, name: String, handle: *mut std::ffi::c_void) -> Result<Value, String> {
    let id = next_proc_handle_id();
    proc_tracked()
        .lock()
        .map_err(|_| "Process handle tracker unavailable.")?
        .insert(pid, Handle(handle));
    Ok(Value::Dictionary(vec![
        (Value::from("name"), Value::String(name)),
        (Value::from("id"), Value::Int(id)),
        (Value::from("pid"), Value::Int(pid as i64)),
        (Value::from("running"), Value::Bool(true)),
    ]))
}

#[cfg(windows)]
static PROC_HANDLE_NEXT: std::sync::OnceLock<std::sync::atomic::AtomicU64> =
    std::sync::OnceLock::new();
#[cfg(windows)]
fn next_proc_handle_id() -> i64 {
    let cell = PROC_HANDLE_NEXT.get_or_init(|| std::sync::atomic::AtomicU64::new(1));
    let id = cell.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    id as i64
}

// ---- Suspend / resume (Windows via ntdll) ---------------------------------

#[cfg(windows)]
#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtSuspendProcess(process_handle: *mut std::ffi::c_void) -> i32;
    fn NtResumeProcess(process_handle: *mut std::ffi::c_void) -> i32;
}

#[cfg(windows)]
fn proc_suspend(pid: u32) -> Result<Value, String> {
    let handle = proc_open_handle(pid, PROC_SUSPEND_RESUME, "Process.suspend")?;
    let status = unsafe { NtSuspendProcess(handle) };
    let _ = unsafe { CloseHandle(handle) };
    if status < 0 {
        return Err(format!(
            "Process.suspend failed for pid {pid} (status {status})."
        ));
    }
    Ok(Value::None)
}

#[cfg(windows)]
fn proc_resume(pid: u32) -> Result<Value, String> {
    let handle = proc_open_handle(pid, PROC_SUSPEND_RESUME, "Process.resume")?;
    let status = unsafe { NtResumeProcess(handle) };
    let _ = unsafe { CloseHandle(handle) };
    if status < 0 {
        return Err(format!(
            "Process.resume failed for pid {pid} (status {status})."
        ));
    }
    Ok(Value::None)
}

// ---- Cross-platform process API -------------------------------------------

fn proc_resolve_pid(label: &str, target: &Value) -> Result<Option<u32>, String> {
    match target {
        Value::Int(pid) => Ok(u32::try_from(*pid).ok()),
        Value::Dictionary(entries) => {
            let pid_value = entries
                .iter()
                .find(|(key, _)| key == &Value::from("id") || key == &Value::from("pid"))
                .map(|(_, value)| value);
            match pid_value {
                Some(Value::Int(pid)) => Ok(u32::try_from(*pid).ok()),
                _ => Err(format!(
                    "{label} expects a process PID, a process name, or a process opened by Process.open."
                )),
            }
        }
        Value::String(name) => {
            let matches = proc_list()?
                .into_iter()
                .filter(|p| proc_names_match(&p.name, name))
                .collect::<Vec<_>>();
            match matches.len() {
                0 => Ok(None),
                1 => Ok(matches[0].pid.try_into().ok()),
                _ => Err(format!(
                    "{label} matched multiple processes named '{name}'; use Process.pids to pick a PID."
                )),
            }
        }
        other => Err(format!(
            "{label} expects a PID, process name, or Process.open result, received {}.",
            other.type_name()
        )),
    }
}

pub(crate) fn process_api(module: &str, name: &str, args: &[Value]) -> Result<Value, String> {
    let label = format!("{module}.{name}");
    match name {
        "list" => {
            arity(&label, args, 0)?;
            Ok(Value::List(
                proc_list()?.into_iter().map(proc_value).collect(),
            ))
        }
        "find" | "info" | "exists" => {
            arity(&label, args, 1)?;
            let query = &args[0];
            if !matches!(query, Value::Int(_) | Value::String(_)) {
                return Err(format!("{label} expects a process name or PID."));
            }
            let all = proc_list()?;
            if name == "find" {
                if let Value::Int(pid) = query {
                    return Ok(Value::List(
                        all.into_iter()
                            .filter(|p| p.pid == *pid)
                            .map(proc_value)
                            .collect(),
                    ));
                }
                let Value::String(q) = query else {
                    return Ok(Value::List(Vec::new()));
                };
                return Ok(Value::List(
                    all.into_iter()
                        .filter(|p| proc_names_match(&p.name, q))
                        .map(proc_value)
                        .collect(),
                ));
            }
            if name == "exists" {
                return Ok(Value::Bool(all.into_iter().any(|p| match query {
                    Value::Int(pid) => p.pid == *pid,
                    Value::String(q) => proc_names_match(&p.name, q),
                    _ => false,
                })));
            }
            let mut matches = all.into_iter().filter(|p| match query {
                Value::Int(pid) => p.pid == *pid,
                Value::String(q) => proc_names_match(&p.name, q),
                _ => false,
            });
            match (matches.next(), matches.next()) {
                (None, _) => Err(format!("{label} found no matching process.")),
                (Some(process), None) => Ok(proc_value(process)),
                (Some(_), Some(_)) => Err(format!(
                    "{label} matched multiple processes; use find() and select a PID."
                )),
            }
        }
        "is_running" => {
            arity(&label, args, 1)?;
            let pid = int(&label, &args[0])?;
            Ok(Value::Bool(proc_list()?.iter().any(|p| p.pid == pid)))
        }
        "start" => {
            if args.is_empty() || args.len() > 2 {
                return Err(
                    "Process.start expects a program path and optional List[String] arguments."
                        .into(),
                );
            }
            let program = string(&label, &args[0])?;
            let mut cmd = std::process::Command::new(program);
            if args.len() == 2 {
                let Value::List(args_list) = &args[1] else {
                    return Err("Process.start arguments must be a List[String].".into());
                };
                for arg in args_list {
                    cmd.arg(string(&label, arg)?);
                }
            }
            let child = cmd
                .spawn()
                .map_err(|e| format!("Cannot start process '{program}': {e}"))?;
            Ok(Value::Int(child.id() as i64))
        }
        "kill" => {
            arity(&label, args, 1)?;
            match &args[0] {
                Value::Int(pid) => {
                    let pid =
                        u32::try_from(*pid).map_err(|_| format!("{label} PID is out of range."))?;
                    #[cfg(windows)]
                    {
                        return proc_terminate(pid);
                    }
                    #[cfg(unix)]
                    {
                        let _ = std::process::Command::new("kill")
                            .arg(pid.to_string())
                            .status()
                            .map_err(|e| format!("Process.kill failed: {e}"))?;
                        return Ok(Value::None);
                    }
                    #[cfg(not(any(windows, unix)))]
                    {
                        Err("Process.kill is unsupported on this operating system.".into())
                    }
                }
                Value::String(name) => {
                    let matches = proc_list()?
                        .into_iter()
                        .filter(|p| proc_names_match(&p.name, name))
                        .collect::<Vec<_>>();
                    if matches.len() != 1 {
                        return Err(format!(
                            "{label} matched {n} processes named '{name}'; use pids() to pick a PID.",
                            n = matches.len()
                        ));
                    }
                    let pid = u32::try_from(matches[0].pid)
                        .map_err(|_| format!("{label} PID is out of range."))?;
                    #[cfg(windows)]
                    {
                        return proc_terminate(pid);
                    }
                    #[cfg(unix)]
                    {
                        let _ = std::process::Command::new("kill")
                            .arg(pid.to_string())
                            .status()
                            .map_err(|e| format!("Process.kill failed: {e}"))?;
                        return Ok(Value::None);
                    }
                    #[cfg(not(any(windows, unix)))]
                    {
                        Err("Process.kill is unsupported on this operating system.".into())
                    }
                }
                other => Err(format!(
                    "{label} expects a PID or process name, received {}.",
                    other.type_name()
                )),
            }
        }
        "suspend" | "resume" => {
            arity(&label, args, 1)?;
            match &args[0] {
                Value::Int(pid) => {
                    let pid =
                        u32::try_from(*pid).map_err(|_| format!("{label} PID is out of range."))?;
                    #[cfg(windows)]
                    {
                        return if name == "suspend" {
                            proc_suspend(pid)
                        } else {
                            proc_resume(pid)
                        };
                    }
                    #[cfg(unix)]
                    {
                        let signal = if name == "suspend" { "STOP" } else { "CONT" };
                        let _ = std::process::Command::new("kill")
                            .args(["-".to_string() + signal, pid.to_string()])
                            .status()
                            .map_err(|e| format!("Process.{name} failed: {e}"))?;
                        return Ok(Value::None);
                    }
                    #[cfg(not(any(windows, unix)))]
                    {
                        Err(format!(
                            "Process.{name} is unsupported on this operating system."
                        ))
                    }
                }
                Value::String(name_q) => {
                    let matches = proc_list()?
                        .into_iter()
                        .filter(|p| proc_names_match(&p.name, name_q))
                        .collect::<Vec<_>>();
                    if matches.len() != 1 {
                        return Err(format!(
                            "{label} matched {n} processes named '{name_q}'; use pids() to pick a PID.",
                            n = matches.len()
                        ));
                    }
                    let pid = u32::try_from(matches[0].pid)
                        .map_err(|_| format!("{label} PID is out of range."))?;
                    #[cfg(windows)]
                    {
                        return if name == "suspend" {
                            proc_suspend(pid)
                        } else {
                            proc_resume(pid)
                        };
                    }
                    #[cfg(unix)]
                    {
                        let signal = if name == "suspend" { "STOP" } else { "CONT" };
                        let _ = std::process::Command::new("kill")
                            .args(["-".to_string() + signal, pid.to_string()])
                            .status()
                            .map_err(|e| format!("Process.{name} failed: {e}"))?;
                        return Ok(Value::None);
                    }
                    #[cfg(not(any(windows, unix)))]
                    {
                        Err(format!(
                            "Process.{name} is unsupported on this operating system."
                        ))
                    }
                }
                other => Err(format!(
                    "{label} expects a PID or process name, received {}.",
                    other.type_name()
                )),
            }
        }
        "open" | "close" | "memory_info" => {
            #[cfg(windows)]
            {
                match name {
                    "open" => {
                        if args.len() != 1 {
                            return Err(format!(
                                "{label} expects 1 argument (a PID, process name, or Process.open result), received {}.",
                                args.len()
                            ));
                        }
                        let pid: u32 = match &args[0] {
                            Value::Int(pid) => u32::try_from(*pid)
                                .map_err(|_| format!("{label} PID is out of range."))?,
                            Value::String(name_q) => {
                                let matches = proc_list()?
                                    .into_iter()
                                    .filter(|p| proc_names_match(&p.name, name_q))
                                    .collect::<Vec<_>>();
                                if matches.len() != 1 {
                                    return Ok(Value::None);
                                }
                                matches[0]
                                    .pid
                                    .try_into()
                                    .map_err(|_| format!("{label} PID is out of range."))?
                            }
                            Value::Dictionary(entries) => {
                                let pid_value = entries
                                    .iter()
                                    .find(|(key, _)| {
                                        key == &Value::from("id") || key == &Value::from("pid")
                                    })
                                    .map(|(_, value)| value);
                                match pid_value {
                                    Some(Value::Int(pid)) => u32::try_from(*pid)
                                        .map_err(|_| format!("{label} PID is out of range."))?,
                                    _ => {
                                        return Err(format!(
                                            "{label} expects a PID, process name, or a process from Process.open."
                                        ));
                                    }
                                }
                            }
                            other => {
                                return Err(format!(
                                    "{label} expects a PID, process name, or a process from Process.open, received {}.",
                                    other.type_name()
                                ));
                            }
                        };
                        let access = PROC_CREATE_THREAD
                            | PROC_VM_OP
                            | PROC_VM_WRITE
                            | PROC_VM_READ
                            | PROC_QUERY_INFO
                            | PROC_QUERY_LIMITED;
                        let handle = match proc_open_handle(pid, access, &label) {
                            Ok(handle) => handle,
                            Err(_) => return Ok(Value::None),
                        };
                        let name_text = proc_list()?
                            .into_iter()
                            .find(|p| p.pid == pid as i64)
                            .map(|p| p.name)
                            .unwrap_or_default();
                        let id = proc_register(pid, name_text.clone(), handle)?;
                        Ok(Value::Dictionary(vec![
                            (Value::from("name"), Value::String(name_text)),
                            (Value::from("id"), id.clone()),
                            (Value::from("pid"), Value::Int(pid as i64)),
                            (Value::from("running"), Value::Bool(true)),
                            (
                                Value::from("memory_info"),
                                Value::NativeFunction(crate::value::NativeFunction::new(
                                    "Process",
                                    "memory_info",
                                )),
                            ),
                            (
                                Value::from("close"),
                                Value::NativeFunction(crate::value::NativeFunction::new(
                                    "Process", "close",
                                )),
                            ),
                        ]))
                    }
                    "close" => {
                        if args.len() != 1 {
                            return Err(format!(
                                "{label} expects 1 argument, received {}.",
                                args.len()
                            ));
                        }
                        if let Some(pid) = proc_resolve_pid(&label, &args[0])? {
                            let _ = proc_close(pid);
                        }
                        Ok(Value::None)
                    }
                    "memory_info" => {
                        if args.len() != 1 {
                            return Err(format!(
                                "{label} expects 1 argument, received {}.",
                                args.len()
                            ));
                        }
                        let Some(pid) = proc_resolve_pid(&label, &args[0])? else {
                            return Ok(Value::None);
                        };
                        let handle = proc_open_handle(pid, PROC_QUERY_INFO | PROC_VM_READ, &label)?;
                        let result = proc_memory_info(handle, pid);
                        let _ = unsafe { CloseHandle(handle) };
                        result
                    }
                    _ => unreachable!(),
                }
            }
            #[cfg(not(windows))]
            {
                let _ = args;
                Err(format!(
                    "{label} is available only on Windows (process handles and memory info)."
                ))
            }
        }
        "inject_dll" => {
            Err("Process.inject_dll is VM-only (requires the full Windows injector).".into())
        }
        "pid" => {
            arity(&label, args, 1)?;
            match &args[0] {
                Value::Int(pid) => {
                    let pid = *pid;
                    let running = proc_list()?.iter().any(|p| p.pid == pid);
                    Ok(if running {
                        Value::Int(pid)
                    } else {
                        Value::None
                    })
                }
                Value::String(name_q) => {
                    let matches = proc_list()?
                        .into_iter()
                        .filter(|p| proc_names_match(&p.name, name_q))
                        .collect::<Vec<_>>();
                    Ok(match matches.len() {
                        1 => Value::Int(matches[0].pid),
                        _ => Value::None,
                    })
                }
                other => Err(format!(
                    "{label} expects a process name (String) or PID (Int), received {}.",
                    other.type_name()
                )),
            }
        }
        "pids" => {
            arity(&label, args, 1)?;
            match &args[0] {
                Value::Int(pid) => {
                    let pid = *pid;
                    let running = proc_list()?.iter().any(|p| p.pid == pid);
                    Ok(Value::List(if running {
                        vec![Value::Int(pid)]
                    } else {
                        Vec::new()
                    }))
                }
                Value::String(name_q) => {
                    let pids = proc_list()?
                        .into_iter()
                        .filter(|p| proc_names_match(&p.name, name_q))
                        .map(|p| Value::Int(p.pid))
                        .collect();
                    Ok(Value::List(pids))
                }
                other => Err(format!(
                    "{label} expects a process name (String) or PID (Int), received {}.",
                    other.type_name()
                )),
            }
        }
        _ => Err(format!("{module} has no function '{name}'.")),
    }
}
