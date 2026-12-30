use crate::portable_ext::{arity, directories, files, io_error, path_arg, paths, string, system};
use std::fs;
use std::path::Path;

use crate::value::{Value, normalize_dictionary};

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

fn json(name: &str, a: &[Value]) -> Result<Value, String> {
    match name {
        "parse" | "read" => {
            let text = if name == "parse" {
                arity("JSON.parse", a, 1)?;
                string("JSON.parse", &a[0])?.to_owned()
            } else {
                let p = path_arg("JSON.read", a, 1, 0)?;
                fs::read_to_string(p).map_err(|e| io_error("Cannot read JSON", p, e))?
            };
            let v: serde_json::Value =
                serde_json::from_str(&text).map_err(|e| format!("Invalid JSON: {}", e))?;
            from_json(v)
        }
        "stringify" | "write" => {
            let (value, dest) = if name == "stringify" {
                arity("JSON.stringify", a, 1)?;
                (&a[0], None)
            } else {
                arity("JSON.write", a, 2)?;
                (&a[1], Some(Path::new(string("JSON.write", &a[0])?)))
            };
            let v = to_json(value)?;
            let text =
                serde_json::to_string(&v).map_err(|e| format!("Cannot encode JSON: {}", e))?;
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
fn from_json(v: serde_json::Value) -> Result<Value, String> {
    Ok(match v {
        serde_json::Value::Null => Value::None,
        serde_json::Value::Bool(x) => Value::Bool(x),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Value::Int(i)
            } else {
                Value::Float(
                    n.as_f64()
                        .ok_or("JSON number is outside Nova's numeric range.")?,
                )
            }
        }
        serde_json::Value::String(s) => Value::String(s),
        serde_json::Value::Array(a) => {
            Value::List(a.into_iter().map(from_json).collect::<Result<_, _>>()?)
        }
        serde_json::Value::Object(o) => Value::Dictionary(
            o.into_iter()
                .map(|(k, v)| Ok((Value::String(k), from_json(v)?)))
                .collect::<Result<_, String>>()?,
        ),
    })
}
fn to_json(v: &Value) -> Result<serde_json::Value, String> {
    Ok(match v {
        Value::None => serde_json::Value::Null,
        Value::Bool(x) => (*x).into(),
        Value::Int(x) => (*x).into(),
        Value::Float(x) => serde_json::Number::from_f64(*x)
            .map(Into::into)
            .ok_or("JSON cannot encode a non-finite Float.")?,
        Value::String(s) => s.clone().into(),
        Value::List(xs) => {
            serde_json::Value::Array(xs.iter().map(to_json).collect::<Result<_, _>>()?)
        }
        Value::Dictionary(xs) => {
            let mut o = serde_json::Map::new();
            for (k, v) in normalize_dictionary(xs) {
                let Value::String(k) = k else {
                    return Err("JSON objects require String dictionary keys.".into());
                };
                o.insert(k, to_json(&v)?);
            }
            serde_json::Value::Object(o)
        }
        _ => return Err(format!("JSON cannot encode {} values.", v.type_name())),
    })
}
