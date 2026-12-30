use crate::value::{Value, normalize_dictionary};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub(crate) fn call_math(name: &str, arguments: &[Value]) -> Result<Value, String> {
    match name {
        "abs" => {
            expect_arity("Math.abs", arguments, 1)?;
            match &arguments[0] {
                Value::Int(value) => value
                    .checked_abs()
                    .map(Value::Int)
                    .ok_or_else(|| "Math.abs integer result is out of range.".into()),

                Value::Float(value) if value.is_finite() => Ok(Value::Float(value.abs())),

                value => Err(type_error("Math.abs", value)),
            }
        }

        "sqrt" => {
            expect_arity("Math.sqrt", arguments, 1)?;
            let value = finite_number("Math.sqrt", &arguments[0])?;

            if value < 0.0 {
                return Err("Math.sqrt requires a nonnegative value.".into());
            }

            Ok(Value::Float(value.sqrt()))
        }

        "sin" | "cos" | "tan" => {
            expect_arity(&format!("Math.{}", name), arguments, 1)?;
            let value = finite_number(&format!("Math.{}", name), &arguments[0])?;

            let result = match name {
                "sin" => value.sin(),
                "cos" => value.cos(),
                "tan" => value.tan(),
                _ => unreachable!(),
            };

            checked_float(&format!("Math.{}", name), result)
        }

        "floor" | "ceil" | "round" => {
            expect_arity(&format!("Math.{}", name), arguments, 1)?;
            let value = finite_number(&format!("Math.{}", name), &arguments[0])?;

            let result = match name {
                "floor" => value.floor(),
                "ceil" => value.ceil(),
                "round" => value.round(),
                _ => unreachable!(),
            };

            float_to_int(&format!("Math.{}", name), result).map(Value::Int)
        }

        "min" | "max" => {
            expect_arity(&format!("Math.{}", name), arguments, 2)?;

            let left = finite_number(&format!("Math.{}", name), &arguments[0])?;
            let right = finite_number(&format!("Math.{}", name), &arguments[1])?;

            if let (Value::Int(a), Value::Int(b)) = (&arguments[0], &arguments[1]) {
                return Ok(Value::Int(if name == "min" {
                    (*a).min(*b)
                } else {
                    (*a).max(*b)
                }));
            }

            Ok(Value::Float(if name == "min" {
                left.min(right)
            } else {
                left.max(right)
            }))
        }

        "pow" => {
            expect_arity("Math.pow", arguments, 2)?;

            let base = finite_number("Math.pow", &arguments[0])?;
            let exponent = finite_number("Math.pow", &arguments[1])?;

            checked_float("Math.pow", base.powf(exponent))
        }

        _ => Err(format!("Math has no function '{}'.", name)),
    }
}

pub(crate) fn call_time(name: &str, arguments: &[Value]) -> Result<Value, String> {
    match name {
        "now" | "unix" => {
            expect_arity(&format!("Time.{}", name), arguments, 0)?;

            let elapsed = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|_| "System clock is earlier than the Unix epoch.")?;

            if name == "now" {
                Ok(Value::Float(elapsed.as_secs_f64()))
            } else {
                let seconds = i64::try_from(elapsed.as_secs())
                    .map_err(|_| "Unix timestamp is outside the Int range.")?;

                Ok(Value::Int(seconds))
            }
        }

        "sleep" | "sleep_ms" => {
            expect_arity(&format!("Time.{}", name), arguments, 1)?;

            let value = finite_number(&format!("Time.{}", name), &arguments[0])?;

            if value < 0.0 {
                return Err(format!("Time.{} requires a nonnegative duration.", name));
            }

            let seconds = if name == "sleep_ms" {
                value / 1_000.0
            } else {
                value
            };

            let duration = Duration::try_from_secs_f64(seconds)
                .map_err(|_| format!("Time.{} duration is too large.", name))?;

            std::thread::sleep(duration);

            Ok(Value::None)
        }

        _ => Err(format!("Time has no function '{}'.", name)),
    }
}

pub(crate) fn call_string(name: &str, arguments: &[Value]) -> Result<Value, String> {
    match name {
        "upper" | "lower" | "trim" => {
            expect_arity(&format!("String.{}", name), arguments, 1)?;

            let text = expect_string(&format!("String.{}", name), &arguments[0])?;

            let result = match name {
                "upper" => text.to_uppercase(),
                "lower" => text.to_lowercase(),
                "trim" => text.trim().to_string(),
                _ => unreachable!(),
            };

            Ok(Value::String(result))
        }

        "contains" | "starts_with" | "ends_with" => {
            expect_arity(&format!("String.{}", name), arguments, 2)?;

            let text = expect_string(&format!("String.{}", name), &arguments[0])?;
            let search = expect_string(&format!("String.{}", name), &arguments[1])?;

            let result = match name {
                "contains" => text.contains(search),
                "starts_with" => text.starts_with(search),
                "ends_with" => text.ends_with(search),
                _ => unreachable!(),
            };

            Ok(Value::Bool(result))
        }

        "find" => {
            expect_arity("String.find", arguments, 2)?;

            let text = expect_string("String.find", &arguments[0])?;
            let search = expect_string("String.find", &arguments[1])?;

            match text.find(search) {
                Some(byte_index) => {
                    let character_index = text[..byte_index].chars().count();

                    let index = i64::try_from(character_index)
                        .map_err(|_| "String.find result is outside the Int range.")?;

                    Ok(Value::Int(index))
                }

                None => Ok(Value::None),
            }
        }

        "count" => {
            expect_arity("String.count", arguments, 2)?;

            let text = expect_string("String.count", &arguments[0])?;
            let search = expect_string("String.count", &arguments[1])?;

            if search.is_empty() {
                return Err("String.count search text cannot be empty.".into());
            }

            let count = i64::try_from(text.matches(search).count())
                .map_err(|_| "String.count result is outside the Int range.")?;

            Ok(Value::Int(count))
        }

        "lines" => {
            expect_arity("String.lines", arguments, 1)?;

            let text = expect_string("String.lines", &arguments[0])?;

            Ok(Value::List(
                text.lines()
                    .map(|line| Value::String(line.to_string()))
                    .collect(),
            ))
        }

        "replace" => {
            expect_arity("String.replace", arguments, 3)?;

            let text = expect_string("String.replace", &arguments[0])?;
            let from = expect_string("String.replace", &arguments[1])?;
            let to = expect_string("String.replace", &arguments[2])?;

            Ok(Value::String(text.replace(from, to)))
        }

        "split" => {
            expect_arity("String.split", arguments, 2)?;

            let text = expect_string("String.split", &arguments[0])?;
            let separator = expect_string("String.split", &arguments[1])?;

            if separator.is_empty() {
                return Err("String.split separator cannot be empty.".into());
            }

            Ok(Value::List(
                text.split(separator)
                    .map(|part| Value::String(part.to_string()))
                    .collect(),
            ))
        }

        "join" => {
            expect_arity("String.join", arguments, 2)?;

            let separator = expect_string("String.join", &arguments[0])?;

            let Value::List(parts) = &arguments[1] else {
                return Err(format!(
                    "String.join expects a List as its second argument, received {}.",
                    arguments[1].type_name()
                ));
            };

            Ok(Value::String(
                parts
                    .iter()
                    .map(Value::to_string_value)
                    .collect::<Vec<_>>()
                    .join(separator),
            ))
        }

        _ => Err(format!("String has no function '{}'.", name)),
    }
}

// ---------------------------------------------------------
// Collections
// ---------------------------------------------------------

pub(crate) fn call_collections(name: &str, arguments: &[Value]) -> Result<Value, String> {
    match name {
        "len" => {
            expect_arity("Collections.len", arguments, 1)?;

            let length = match &arguments[0] {
                Value::String(value) => value.chars().count(),
                Value::List(values) => values.len(),
                Value::Dictionary(entries) => normalize_dictionary(entries).len(),

                value => {
                    return Err(format!(
                        "Collections.len does not support {} values.",
                        value.type_name()
                    ));
                }
            };

            let length = i64::try_from(length)
                .map_err(|_| "Collections.len result is outside the Int range.")?;

            Ok(Value::Int(length))
        }

        "contains" => {
            expect_arity("Collections.contains", arguments, 2)?;

            let found = match &arguments[0] {
                Value::List(values) => values.iter().any(|value| value == &arguments[1]),

                Value::Dictionary(entries) => entries.iter().any(|(key, _)| key == &arguments[1]),

                value => {
                    return Err(format!(
                        "Collections.contains does not support {} values.",
                        value.type_name()
                    ));
                }
            };

            Ok(Value::Bool(found))
        }

        "keys" | "values" => {
            expect_arity(&format!("Collections.{}", name), arguments, 1)?;

            let Value::Dictionary(entries) = &arguments[0] else {
                return Err(format!(
                    "Collections.{} expects a Dictionary, received {}.",
                    name,
                    arguments[0].type_name()
                ));
            };

            let values = normalize_dictionary(entries)
                .iter()
                .map(|(key, value)| {
                    if name == "keys" {
                        key.clone()
                    } else {
                        value.clone()
                    }
                })
                .collect();

            Ok(Value::List(values))
        }

        "get" => {
            if !(2..=3).contains(&arguments.len()) {
                return Err(format!(
                    "Collections.get expects 2 or 3 arguments but received {}.",
                    arguments.len()
                ));
            }

            let Value::Dictionary(entries) = &arguments[0] else {
                return Err(format!(
                    "Collections.get expects a Dictionary, received {}.",
                    arguments[0].type_name()
                ));
            };

            Ok(entries
                .iter()
                .rev()
                .find(|(key, _)| key == &arguments[1])
                .map(|(_, value)| value.clone())
                .or_else(|| arguments.get(2).cloned())
                .unwrap_or(Value::None))
        }

        "first" | "last" => {
            expect_arity(&format!("Collections.{}", name), arguments, 1)?;

            let values = expect_list(&format!("Collections.{}", name), &arguments[0])?;

            let value = if name == "first" {
                values.first()
            } else {
                values.last()
            };

            Ok(value.cloned().unwrap_or(Value::None))
        }

        "index_of" => {
            expect_arity("Collections.index_of", arguments, 2)?;

            let values = expect_list("Collections.index_of", &arguments[0])?;

            match values.iter().position(|value| value == &arguments[1]) {
                Some(index) => {
                    let index = i64::try_from(index)
                        .map_err(|_| "Collections.index_of result is outside the Int range.")?;

                    Ok(Value::Int(index))
                }

                None => Ok(Value::None),
            }
        }

        "append" => {
            expect_arity("Collections.append", arguments, 2)?;

            let values = expect_list("Collections.append", &arguments[0])?;

            let capacity = values
                .len()
                .checked_add(1)
                .ok_or("Collections.append list is too large.")?;

            let mut result = Vec::with_capacity(capacity);

            result.extend(values.iter().cloned());
            result.push(arguments[1].clone());

            Ok(Value::List(result))
        }

        "insert" => {
            expect_arity("Collections.insert", arguments, 3)?;

            let values = expect_list("Collections.insert", &arguments[0])?;

            let index = expect_list_index("Collections.insert", &arguments[1], values.len(), true)?;

            let capacity = values
                .len()
                .checked_add(1)
                .ok_or("Collections.insert list is too large.")?;

            let mut result = Vec::with_capacity(capacity);

            result.extend(values[..index].iter().cloned());
            result.push(arguments[2].clone());
            result.extend(values[index..].iter().cloned());

            Ok(Value::List(result))
        }

        "remove_at" => {
            expect_arity("Collections.remove_at", arguments, 2)?;

            let values = expect_list("Collections.remove_at", &arguments[0])?;

            let index =
                expect_list_index("Collections.remove_at", &arguments[1], values.len(), false)?;

            let mut result = Vec::with_capacity(values.len() - 1);

            result.extend(values[..index].iter().cloned());
            result.extend(values[index + 1..].iter().cloned());

            Ok(Value::List(result))
        }

        "reverse" => {
            expect_arity("Collections.reverse", arguments, 1)?;

            let values = expect_list("Collections.reverse", &arguments[0])?;

            Ok(Value::List(values.iter().rev().cloned().collect()))
        }

        _ => Err(format!("Collections has no function '{}'.", name)),
    }
}

fn expect_list<'a>(name: &str, value: &'a Value) -> Result<&'a [Value], String> {
    match value {
        Value::List(values) => Ok(values),

        _ => Err(format!(
            "{} expects a List, received {}.",
            name,
            value.type_name()
        )),
    }
}

fn expect_list_index(
    name: &str,
    value: &Value,
    length: usize,
    allow_end: bool,
) -> Result<usize, String> {
    let Value::Int(index) = value else {
        return Err(format!(
            "{} index must be Int, received {}.",
            name,
            value.type_name()
        ));
    };

    let index =
        usize::try_from(*index).map_err(|_| format!("{} index cannot be negative.", name))?;

    if index > length || (!allow_end && index == length) {
        return Err(format!(
            "{} index {} is out of range for a list of length {}.",
            name, index, length
        ));
    }

    Ok(index)
}

// ---------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------

fn expect_arity(name: &str, arguments: &[Value], expected: usize) -> Result<(), String> {
    if arguments.len() == expected {
        Ok(())
    } else {
        Err(format!(
            "{} expects {} argument{} but received {}.",
            name,
            expected,
            if expected == 1 { "" } else { "s" },
            arguments.len()
        ))
    }
}

fn expect_string<'a>(name: &str, value: &'a Value) -> Result<&'a str, String> {
    match value {
        Value::String(value) => Ok(value),

        _ => Err(format!(
            "{} expects String values, received {}.",
            name,
            value.type_name()
        )),
    }
}

fn finite_number(name: &str, value: &Value) -> Result<f64, String> {
    let number = match value {
        Value::Int(value) => *value as f64,
        Value::Float(value) => *value,

        _ => return Err(type_error(name, value)),
    };

    if number.is_finite() {
        Ok(number)
    } else {
        Err(format!("{} requires a finite number.", name))
    }
}

fn float_to_int(name: &str, value: f64) -> Result<i64, String> {
    if value.is_finite() && value >= i64::MIN as f64 && value < 9_223_372_036_854_775_808.0 {
        Ok(value as i64)
    } else {
        Err(format!("{} result is outside the Int range.", name))
    }
}

fn checked_float(name: &str, value: f64) -> Result<Value, String> {
    if value.is_finite() {
        Ok(Value::Float(value))
    } else {
        Err(format!("{} produced a non-finite result.", name))
    }
}

fn type_error(name: &str, value: &Value) -> String {
    format!(
        "{} expects a numeric value, received {}.",
        name,
        value.type_name()
    )
}

// ---------------------------------------------------------
// Tests
// ---------------------------------------------------------
