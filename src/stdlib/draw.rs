use crate::value::Value;
use std::sync::{Mutex, OnceLock};
static COMMANDS: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
fn commands() -> &'static Mutex<Vec<String>> {
    COMMANDS.get_or_init(|| Mutex::new(Vec::new()))
}
fn number(v: &Value) -> Result<f64, String> {
    match v {
        Value::Int(n) => Ok(*n as f64),
        Value::Float(n) if n.is_finite() => Ok(*n),
        _ => Err("Draw coordinates and sizes must be finite numbers.".into()),
    }
}
fn color(v: &Value) -> Result<&str, String> {
    let Value::String(s) = v else {
        return Err("Draw color must be a String.".into());
    };
    let valid = matches!(
        s.to_lowercase().as_str(),
        "red"
            | "green"
            | "blue"
            | "black"
            | "white"
            | "yellow"
            | "orange"
            | "purple"
            | "pink"
            | "gray"
            | "grey"
            | "transparent"
    ) || (s.starts_with('#')
        && matches!(s.len(), 4 | 5 | 7 | 9)
        && s[1..].chars().all(|c| c.is_ascii_hexdigit()));
    if valid {
        Ok(s)
    } else {
        Err("Draw color must be a supported named color or hex color.".into())
    }
}
pub(crate) fn shape_markup(name: &str, args: &[Value]) -> Result<String, String> {
    let (tag, count) = match name {
        "rectangle" => ("rect", 5),
        "circle" => ("circle", 4),
        "line" => ("line", 6),
        _ => return Err(format!("Draw has no shape '{}'.", name)),
    };
    if !(count..=count + 1).contains(&args.len()) {
        return Err(format!(
            "Draw.{} expects {} or {} arguments, received {}.",
            name,
            count,
            count + 1,
            args.len()
        ));
    }
    let c = color(&args[0])?;
    let (filled, opacity, stroke_width) = if args.len() == count + 1 {
        let Value::Dictionary(options) = &args[count] else {
            return Err("Draw options must be a Dictionary.".into());
        };
        let mut filled = true;
        let mut opacity = 1.0;
        let mut stroke_width = 1.0;
        for (key, value) in options {
            let Value::String(key) = key else {
                return Err("Draw option names must be Strings.".into());
            };
            match key.as_str() {
                "fill" => {
                    let Value::Bool(value) = value else {
                        return Err("Draw fill option must be Bool.".into());
                    };
                    filled = *value;
                }
                "opacity" => {
                    opacity = number(value)?;
                    if !(0.0..=1.0).contains(&opacity) {
                        return Err("Draw opacity must be between 0 and 1.".into());
                    }
                }
                "stroke_width" => {
                    stroke_width = number(value)?;
                    if stroke_width <= 0.0 {
                        return Err("Draw stroke_width must be positive.".into());
                    }
                }
                _ => return Err(format!("Unknown Draw option '{}'.", key)),
            }
        }
        (filled, opacity, stroke_width)
    } else {
        (true, 1.0, 1.0)
    };
    let v = args[1..count]
        .iter()
        .map(number)
        .collect::<Result<Vec<_>, _>>()?;
    let shape = match tag {
        "rect" if v[2] >= 0.0 && v[3] >= 0.0 => format!(
            "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"{}\" stroke=\"{}\" stroke-width=\"{}\" opacity=\"{}\"/>",
            v[0],
            v[1],
            v[2],
            v[3],
            if filled { c } else { "none" },
            if filled { "none" } else { c },
            stroke_width,
            opacity
        ),
        "circle" if v[2] >= 0.0 => format!(
            "<circle cx=\"{}\" cy=\"{}\" r=\"{}\" fill=\"{}\" stroke=\"{}\" stroke-width=\"{}\" opacity=\"{}\"/>",
            v[0],
            v[1],
            v[2],
            if filled { c } else { "none" },
            if filled { "none" } else { c },
            stroke_width,
            opacity
        ),
        "line" if v[4] >= 0.0 => format!(
            "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"{}\" stroke-width=\"{}\" opacity=\"{}\"/>",
            v[0], v[1], v[2], v[3], c, v[4], opacity
        ),
        _ => return Err("Draw dimensions must be nonnegative.".into()),
    };
    Ok(shape)
}
fn push(name: &str, args: &[Value]) -> Result<Value, String> {
    let shape = shape_markup(name, args)?;
    commands()
        .lock()
        .map_err(|_| "Draw command list unavailable.")?
        .push(shape.clone());
    Ok(Value::String(shape))
}
pub fn call(name: &str, a: &[Value]) -> Result<Value, String> {
    match name {
        "rectangle" | "circle" | "line" => push(name, a),
        "clear" => {
            if !a.is_empty() {
                return Err("Draw.clear expects no arguments.".into());
            }
            commands()
                .lock()
                .map_err(|_| "Draw command list unavailable.")?
                .clear();
            Ok(Value::None)
        }
        "commands" => {
            if !a.is_empty() {
                return Err("Draw.commands expects no arguments.".into());
            }
            Ok(Value::List(
                commands()
                    .lock()
                    .map_err(|_| "Draw command list unavailable.")?
                    .iter()
                    .cloned()
                    .map(Value::String)
                    .collect(),
            ))
        }
        _ => Err(format!("Draw has no function '{}'.", name)),
    }
}
