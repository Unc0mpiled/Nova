//! JSON Lines subprocess backend runtime.
use crate::value::{Value, normalize_dictionary};
use serde_json::{Map, Value as Json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::Duration;

struct Backend {
    child: Child,
    input: std::process::ChildStdin,
    output: Receiver<Result<String, String>>,
    next_id: u64,
    timeout: Duration,
    max_bytes: usize,
}

#[derive(Default)]
pub struct Runtime {
    backends: HashMap<u64, Backend>,
    next_handle: u64,
    base_dir: Option<PathBuf>,
}

impl Runtime {
    pub fn new(base_dir: Option<PathBuf>) -> Self {
        Self {
            backends: HashMap::new(),
            next_handle: 0,
            base_dir,
        }
    }

    pub fn call(&mut self, name: &str, a: &[Value]) -> Result<Value, String> {
        match name {
            "start" => self.start(a),
            "call" => {
                if a.len() < 2 {
                    return Err("Backend.call expects a backend and method, followed by optional arguments.".into());
                }
                let id = handle(&a[0])?;
                let method = string(&a[1], "Backend.call method")?;
                self.request(
                    id,
                    "call",
                    Some(method),
                    None,
                    Some(a[2..].iter().map(to_json).collect::<Result<_, _>>()?),
                )
            }
            "get" => {
                arity(name, a, 2)?;
                let id = handle(&a[0])?;
                let key = string(&a[1], "Backend.get key")?.to_owned();
                self.request(id, "get", None, Some(key), None)
            }
            "set" => {
                arity(name, a, 3)?;
                let id = handle(&a[0])?;
                let key = string(&a[1], "Backend.set key")?.to_owned();
                self.request(id, "set", None, Some(key), Some(vec![to_json(&a[2])?]))
            }
            "is_running" => {
                arity(name, a, 1)?;
                let id = handle(&a[0])?;
                let b = self.backends.get_mut(&id).ok_or_else(invalid)?;
                Ok(Value::Bool(
                    b.child.try_wait().map_err(|e| e.to_string())?.is_none(),
                ))
            }
            "pid" => {
                arity(name, a, 1)?;
                let id = handle(&a[0])?;
                let b = self.backends.get_mut(&id).ok_or_else(invalid)?;
                if b.child.try_wait().map_err(|e| e.to_string())?.is_some() {
                    return Ok(Value::None);
                }
                Ok(Value::Int(b.child.id() as i64))
            }
            "stop" => {
                arity(name, a, 1)?;
                self.stop(handle(&a[0])?)?;
                Ok(Value::None)
            }
            _ => Err(format!("Backend has no function '{}'.", name)),
        }
    }

    fn start(&mut self, a: &[Value]) -> Result<Value, String> {
        if a.is_empty() || a.len() > 3 {
            return Err(
                "Backend.start expects command, optional args list and options dictionary.".into(),
            );
        }
        let cmd = string(&a[0], "Backend.start command")?;
        let mut args = Vec::new();
        let mut opts = HashMap::new();
        if let Some(v) = a.get(1) {
            if let Value::List(list) = v {
                for x in list {
                    args.push(string(x, "Backend.start argument")?.to_owned())
                }
            } else if !matches!(v, Value::None) {
                return Err("Backend.start args must be a list.".into());
            }
        }
        if let Some(v) = a.get(2).filter(|v| !matches!(v, Value::None)) {
            if let Value::Dictionary(d) = v {
                for (k, v) in normalize_dictionary(d) {
                    let Value::String(k) = k else {
                        return Err("Backend.start option names must be strings.".into());
                    };
                    opts.insert(k, v);
                }
            } else {
                return Err("Backend.start options must be a dictionary.".into());
            }
        }
        let timeout = option_u64(&opts, "timeout_ms", 30_000)?;
        let max = option_u64(&opts, "max_message_bytes", 1_048_576)? as usize;
        if max == 0 || max > 16 * 1024 * 1024 {
            return Err("Backend.start max_message_bytes must be between 1 and 16777216.".into());
        }
        let mut command = Command::new(resolve_command(&cmd, self.base_dir.as_deref()));
        command
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(v) = opts.get("cwd") {
            let p = string(v, "Backend.start cwd")?;
            let path = PathBuf::from(p);
            command.current_dir(if path.is_relative() {
                self.base_dir
                    .as_ref()
                    .map_or(path.clone(), |b| b.join(path))
            } else {
                path
            });
        }
        if let Some(Value::Dictionary(env)) = opts.get("env") {
            for (k, v) in env {
                let Value::String(k) = k else {
                    return Err("Backend env names must be strings.".into());
                };
                command.env(k, string(v, "Backend env value")?);
            }
        }
        let mut child = command
            .spawn()
            .map_err(|e| format!("Backend failed to start '{}': {}", cmd, e))?;
        let input = child.stdin.take().ok_or("Backend stdin unavailable.")?;
        let out = child.stdout.take().ok_or("Backend stdout unavailable.")?;
        let err = child.stderr.take().ok_or("Backend stderr unavailable.")?;
        thread::spawn(move || {
            for line in BufReader::new(err).lines() {
                match line {
                    Ok(line) => eprintln!("[Backend] {}", line),
                    Err(_) => break,
                }
            }
        });
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(out).lines() {
                if tx.send(line.map_err(|e| e.to_string())).is_err() {
                    break;
                }
            }
        });
        let id = self
            .next_handle
            .checked_add(1)
            .ok_or("Backend handle space exhausted.")?;
        self.next_handle = id;
        self.backends.insert(
            id,
            Backend {
                child,
                input,
                output: rx,
                next_id: 0,
                timeout: Duration::from_millis(timeout),
                max_bytes: max,
            },
        );
        Ok(Value::BackendHandle(id))
    }

    fn request(
        &mut self,
        handle: u64,
        op: &str,
        method: Option<&str>,
        key: Option<String>,
        args: Option<Vec<Json>>,
    ) -> Result<Value, String> {
        let b = self.backends.get_mut(&handle).ok_or_else(invalid)?;
        if b.child.try_wait().map_err(|e| e.to_string())?.is_some() {
            return Err("Backend exited unexpectedly.".into());
        }
        b.next_id = b
            .next_id
            .checked_add(1)
            .ok_or("Backend request ID space exhausted.")?;
        let id = b.next_id;
        let mut req = Map::new();
        req.insert("protocol".into(), Json::from(1));
        req.insert("id".into(), Json::from(id));
        req.insert("op".into(), Json::from(op));
        if let Some(m) = method {
            req.insert("method".into(), Json::from(m));
        }
        if let Some(k) = key {
            req.insert("key".into(), Json::from(k));
        }
        if let Some(args) = args {
            if op == "call" {
                req.insert("args".into(), Json::Array(args));
            } else if op == "set" {
                req.insert("value".into(), args.into_iter().next().unwrap());
            }
        }
        let mut bytes = serde_json::to_vec(&req).map_err(|e| e.to_string())?;
        if bytes.len() > b.max_bytes {
            return Err("Backend request exceeds max_message_bytes.".into());
        }
        bytes.push(b'\n');
        b.input
            .write_all(&bytes)
            .and_then(|_| b.input.flush())
            .map_err(|e| format!("Backend request write failed: {}", e))?;
        let line = match b.output.recv_timeout(b.timeout) {
            Ok(Ok(line)) => line,
            Ok(Err(e)) => return Err(format!("Backend response read failed: {}", e)),
            Err(RecvTimeoutError::Timeout) => {
                let _ = b.child.kill();
                return Err("Backend request timed out; backend stopped to prevent response desynchronization.".into());
            }
            Err(_) => return Err("Backend exited before responding.".into()),
        };
        if line.len() > b.max_bytes {
            let _ = b.child.kill();
            return Err("Backend response exceeds max_message_bytes.".into());
        }
        let response: Json = serde_json::from_str(&line)
            .map_err(|e| format!("Backend returned malformed JSON: {}", e))?;
        let obj = response
            .as_object()
            .ok_or("Backend response must be a JSON object.")?;
        if obj.get("protocol").and_then(Json::as_u64) != Some(1) {
            return Err("Backend response uses an unsupported protocol version.".into());
        }
        if obj.get("id").and_then(Json::as_u64) != Some(id) {
            let _ = b.child.kill();
            return Err("Backend response has the wrong request ID; backend stopped.".into());
        }
        if obj.get("ok").and_then(Json::as_bool) != Some(true) {
            return Err(format!(
                "Backend error: {}",
                obj.get("error")
                    .and_then(|e| e.get("message"))
                    .and_then(Json::as_str)
                    .unwrap_or("unspecified error")
            ));
        }
        let result = obj
            .get("result")
            .ok_or("Backend response is missing result.")?;
        from_json(result)
    }
    fn stop(&mut self, id: u64) -> Result<(), String> {
        let Some(mut b) = self.backends.remove(&id) else {
            return Err(invalid());
        };
        let _ = b
            .input
            .write_all(b"{\"protocol\":1,\"id\":0,\"op\":\"shutdown\"}\n");
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        loop {
            if b.child.try_wait().map_err(|e| e.to_string())?.is_some() {
                return Ok(());
            }
            if std::time::Instant::now() >= deadline {
                b.child.kill().map_err(|e| e.to_string())?;
                let _ = b.child.wait();
                return Ok(());
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        for (_, mut b) in self.backends.drain() {
            let _ = b
                .input
                .write_all(b"{\"protocol\":1,\"id\":0,\"op\":\"shutdown\"}\n");
            let _ = b.child.kill();
            let _ = b.child.wait();
        }
    }
}
fn invalid() -> String {
    "Invalid or stopped Backend handle.".into()
}
fn handle(v: &Value) -> Result<u64, String> {
    if let Value::BackendHandle(id) = v {
        Ok(*id)
    } else {
        Err(format!(
            "Expected Backend handle, received {}.",
            v.type_name()
        ))
    }
}
fn string<'a>(v: &'a Value, what: &str) -> Result<&'a str, String> {
    if let Value::String(s) = v {
        Ok(s)
    } else {
        Err(format!("{} must be a String.", what))
    }
}
fn arity(name: &str, a: &[Value], n: usize) -> Result<(), String> {
    if a.len() == n {
        Ok(())
    } else {
        Err(format!(
            "Backend.{} expects {} arguments, received {}.",
            name,
            n,
            a.len()
        ))
    }
}
fn option_u64(o: &HashMap<String, Value>, k: &str, d: u64) -> Result<u64, String> {
    match o.get(k) {
        None => Ok(d),
        Some(Value::Int(n)) if *n > 0 => Ok(*n as u64),
        _ => Err(format!("Backend.start {} must be a positive integer.", k)),
    }
}
fn resolve_command(s: &str, base: Option<&Path>) -> PathBuf {
    let p = PathBuf::from(s);
    if p.is_relative() && s.contains(['\\', '/']) {
        let candidate = base.map_or(p.clone(), |b| b.join(&p));
        if candidate.exists() { candidate } else { p }
    } else {
        p
    }
}
fn to_json(v: &Value) -> Result<Json, String> {
    Ok(match v {
        Value::Int(n) => Json::from(*n),
        Value::Float(n) if n.is_finite() => Json::from(*n),
        Value::Float(_) => return Err("Non-finite Float cannot be sent to a backend.".into()),
        Value::String(s) => Json::from(s.clone()),
        Value::Bool(b) => Json::from(*b),
        Value::None => Json::Null,
        Value::List(xs) => Json::Array(xs.iter().map(to_json).collect::<Result<_, _>>()?),
        Value::Dictionary(entries) => {
            let entries = normalize_dictionary(entries);
            if entries.iter().all(|(k, _)| matches!(k, Value::String(_))) {
                let mut m = Map::new();
                for (k, v) in entries {
                    let Value::String(k) = k else { unreachable!() };
                    m.insert(k, to_json(&v)?);
                }
                Json::Object(m)
            } else {
                Json::Object(Map::from_iter([
                    ("$nova".into(), Json::from("dictionary")),
                    (
                        "entries".into(),
                        Json::Array(
                            entries
                                .iter()
                                .map(|(k, v)| Ok(Json::Array(vec![to_json(k)?, to_json(v)?])))
                                .collect::<Result<_, String>>()?,
                        ),
                    ),
                ]))
            }
        }
        _ => {
            return Err(format!(
                "{} values cannot be sent as backend JSON arguments.",
                v.type_name()
            ));
        }
    })
}
fn from_json(v: &Json) -> Result<Value, String> {
    Ok(match v {
        Json::Null => Value::None,
        Json::Bool(b) => Value::Bool(*b),
        Json::Number(n) => {
            if let Some(i) = n.as_i64() {
                Value::Int(i)
            } else {
                Value::Float(
                    n.as_f64()
                        .filter(|x| x.is_finite())
                        .ok_or("Backend number is outside the supported range.")?,
                )
            }
        }
        Json::String(s) => Value::String(s.clone()),
        Json::Array(xs) => Value::List(xs.iter().map(from_json).collect::<Result<_, _>>()?),
        Json::Object(m) => {
            if m.get("$nova").and_then(Json::as_str) == Some("dictionary") {
                let entries = m
                    .get("entries")
                    .and_then(Json::as_array)
                    .ok_or("Invalid tagged dictionary response.")?;
                let mut out = Vec::new();
                for p in entries {
                    let pair = p
                        .as_array()
                        .filter(|x| x.len() == 2)
                        .ok_or("Invalid tagged dictionary entry.")?;
                    out.push((from_json(&pair[0])?, from_json(&pair[1])?));
                }
                Value::Dictionary(out)
            } else {
                Value::Dictionary(
                    m.iter()
                        .map(|(k, v)| Ok((Value::String(k.clone()), from_json(v)?)))
                        .collect::<Result<_, String>>()?,
                )
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_backend_supports_calls_state_and_stop() {
        let script =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples/backend/python_backend.py");
        let mut runtime = Runtime::new(Some(PathBuf::from(env!("CARGO_MANIFEST_DIR"))));
        let (python, py_args) = if std::process::Command::new("python")
            .arg("--version")
            .output()
            .is_ok()
        {
            (
                "python",
                vec![Value::String(script.to_string_lossy().into_owned())],
            )
        } else if std::process::Command::new("py")
            .args(["-3", "--version"])
            .output()
            .is_ok_and(|result| result.status.success())
        {
            (
                "py",
                vec![
                    Value::String("-3".into()),
                    Value::String(script.to_string_lossy().into_owned()),
                ],
            )
        } else {
            return;
        };
        let handle = runtime
            .call(
                "start",
                &[
                    Value::String(python.into()),
                    Value::List(py_args),
                    Value::None,
                ],
            )
            .unwrap();
        assert_eq!(
            runtime
                .call(
                    "call",
                    &[
                        handle.clone(),
                        Value::String("add".into()),
                        Value::Int(10),
                        Value::Int(20)
                    ]
                )
                .unwrap(),
            Value::Int(30)
        );
        assert_eq!(
            runtime
                .call("call", &[handle.clone(), Value::String("get_pair".into())])
                .unwrap(),
            Value::List(vec![Value::String("NOVA".into()), Value::Int(42)])
        );
        assert_eq!(
            runtime
                .call("get", &[handle.clone(), Value::String("volume".into())])
                .unwrap(),
            Value::Int(50)
        );
        assert_eq!(
            runtime
                .call(
                    "set",
                    &[
                        handle.clone(),
                        Value::String("volume".into()),
                        Value::Int(80)
                    ]
                )
                .unwrap(),
            Value::Bool(true)
        );
        assert_eq!(
            runtime
                .call("get", &[handle.clone(), Value::String("volume".into())])
                .unwrap(),
            Value::Int(80)
        );
        runtime.call("stop", &[handle]).unwrap();
    }

    #[test]
    fn rejects_non_json_values_and_invalid_handles() {
        assert!(to_json(&Value::BackendHandle(1)).is_err());
        let mut runtime = Runtime::default();
        assert!(
            runtime
                .call("is_running", &[Value::BackendHandle(1)])
                .is_err()
        );
    }
}
