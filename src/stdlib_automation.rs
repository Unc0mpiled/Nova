use crate::value::Value;

fn arity(name: &str, args: &[Value], expected: usize) -> Result<(), String> {
    if args.len() == expected {
        Ok(())
    } else {
        Err(format!(
            "Automation.{} expects {} arguments but received {}.",
            name,
            expected,
            args.len()
        ))
    }
}
fn int(name: &str, value: &Value) -> Result<i32, String> {
    match value {
        Value::Int(n) => i32::try_from(*n)
            .map_err(|_| format!("Automation.{} coordinate is out of range.", name)),
        _ => Err(format!("Automation.{} expects integer coordinates.", name)),
    }
}
fn string<'a>(name: &str, value: &'a Value) -> Result<&'a str, String> {
    if let Value::String(s) = value {
        Ok(s)
    } else {
        Err(format!("Automation.{} expects a String.", name))
    }
}

pub fn call(name: &str, args: &[Value]) -> Result<Value, String> {
    match name {
        "move" => {
            arity(name, args, 2)?;
            let x = int(name, &args[0])?;
            let y = int(name, &args[1])?;
            native::move_to(x, y)?;
            Ok(Value::None)
        }
        "position" => {
            arity(name, args, 0)?;
            let (x, y) = native::position()?;
            Ok(Value::Dictionary(vec![
                ("x".into(), x.into()),
                ("y".into(), y.into()),
            ]))
        }
        "click" => {
            if !(1..=2).contains(&args.len()) {
                return Err("Automation.click expects a button and optional count.".into());
            }
            let button = string(name, &args[0])?;
            let count = if args.len() == 2 {
                match args[1] {
                    Value::Int(n) if (1..=1000).contains(&n) => n as u32,
                    _ => return Err("Automation.click count must be from 1 to 1000.".into()),
                }
            } else {
                1
            };
            native::click(button, count)?;
            Ok(Value::None)
        }
        "key_press" => {
            arity(name, args, 1)?;
            native::key_press(string(name, &args[0])?)?;
            Ok(Value::None)
        }
        "type_text" => {
            arity(name, args, 1)?;
            native::type_text(string(name, &args[0])?)?;
            Ok(Value::None)
        }
        "scroll" => {
            arity(name, args, 1)?;
            let amount = int(name, &args[0])?;
            native::scroll(amount)?;
            Ok(Value::None)
        }
        _ => Err(format!("Automation has no function '{}'.", name)),
    }
}

#[cfg(windows)]
mod native {
    use std::mem::size_of;
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Point {
        x: i32,
        y: i32,
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Mouse {
        dx: i32,
        dy: i32,
        data: u32,
        flags: u32,
        time: u32,
        extra: usize,
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Keyboard {
        vk: u16,
        scan: u16,
        flags: u32,
        time: u32,
        extra: usize,
    }
    #[repr(C)]
    union InputData {
        mouse: Mouse,
        keyboard: Keyboard,
    }
    #[repr(C)]
    struct Input {
        kind: u32,
        data: InputData,
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn SendInput(count: u32, input: *const Input, size: i32) -> u32;
        fn SetCursorPos(x: i32, y: i32) -> i32;
        fn GetCursorPos(point: *mut Point) -> i32;
    }
    const MOUSE: u32 = 0;
    const KEYBOARD: u32 = 1;
    const DOWN: u32 = 0x0002;
    const UP: u32 = 0x0004;
    const MOVE: u32 = 0x0001;
    const WHEEL: u32 = 0x0800;
    const UNICODE: u32 = 0x0004;
    const KEYUP: u32 = 0x0002;
    fn send(items: &[Input]) -> Result<(), String> {
        let n = unsafe {
            SendInput(
                items.len() as u32,
                items.as_ptr(),
                size_of::<Input>() as i32,
            )
        };
        if n == items.len() as u32 {
            Ok(())
        } else {
            Err("Windows rejected the requested input; check desktop focus and permissions.".into())
        }
    }
    pub fn move_to(x: i32, y: i32) -> Result<(), String> {
        if unsafe { SetCursorPos(x, y) } == 0 {
            Err("Could not move the mouse cursor.".into())
        } else {
            Ok(())
        }
    }
    pub fn position() -> Result<(i64, i64), String> {
        let mut p = Point { x: 0, y: 0 };
        if unsafe { GetCursorPos(&mut p) } == 0 {
            Err("Could not read the mouse position.".into())
        } else {
            Ok((p.x as i64, p.y as i64))
        }
    }
    pub fn click(button: &str, count: u32) -> Result<(), String> {
        let flag = match button.to_lowercase().as_str() {
            "left" => 0x0002,
            "right" => 0x0008,
            "middle" => 0x0020,
            _ => return Err("Automation.click button must be left, right, or middle.".into()),
        };
        for _ in 0..count {
            send(&[
                Input {
                    kind: MOUSE,
                    data: InputData {
                        mouse: Mouse {
                            dx: 0,
                            dy: 0,
                            data: 0,
                            flags: flag,
                            time: 0,
                            extra: 0,
                        },
                    },
                },
                Input {
                    kind: MOUSE,
                    data: InputData {
                        mouse: Mouse {
                            dx: 0,
                            dy: 0,
                            data: 0,
                            flags: flag << 1,
                            time: 0,
                            extra: 0,
                        },
                    },
                },
            ])?;
        }
        Ok(())
    }
    fn vk(key: &str) -> Option<u16> {
        let k = key.to_uppercase();
        match k.as_str() {
            "ENTER" => Some(0x0D),
            "TAB" => Some(0x09),
            "SPACE" => Some(0x20),
            "ESC" | "ESCAPE" => Some(0x1B),
            "BACKSPACE" => Some(0x08),
            "DELETE" => Some(0x2E),
            "UP" => Some(0x26),
            "DOWN" => Some(0x28),
            "LEFT" => Some(0x25),
            "RIGHT" => Some(0x27),
            _ if k.len() == 1 => Some(k.as_bytes()[0] as u16),
            _ => None,
        }
    }
    pub fn key_press(key: &str) -> Result<(), String> {
        let key = vk(key).ok_or("Unsupported key name.")?;
        send(&[
            Input {
                kind: KEYBOARD,
                data: InputData {
                    keyboard: Keyboard {
                        vk: key,
                        scan: 0,
                        flags: 0,
                        time: 0,
                        extra: 0,
                    },
                },
            },
            Input {
                kind: KEYBOARD,
                data: InputData {
                    keyboard: Keyboard {
                        vk: key,
                        scan: 0,
                        flags: KEYUP,
                        time: 0,
                        extra: 0,
                    },
                },
            },
        ])
    }
    pub fn type_text(text: &str) -> Result<(), String> {
        let mut inputs = Vec::new();
        for ch in text.encode_utf16() {
            inputs.push(Input {
                kind: KEYBOARD,
                data: InputData {
                    keyboard: Keyboard {
                        vk: 0,
                        scan: ch,
                        flags: UNICODE,
                        time: 0,
                        extra: 0,
                    },
                },
            });
            inputs.push(Input {
                kind: KEYBOARD,
                data: InputData {
                    keyboard: Keyboard {
                        vk: 0,
                        scan: ch,
                        flags: UNICODE | KEYUP,
                        time: 0,
                        extra: 0,
                    },
                },
            });
        }
        if inputs.is_empty() {
            return Ok(());
        }
        send(&inputs)
    }
    pub fn scroll(amount: i32) -> Result<(), String> {
        send(&[Input {
            kind: MOUSE,
            data: InputData {
                mouse: Mouse {
                    dx: 0,
                    dy: 0,
                    data: amount as u32,
                    flags: WHEEL,
                    time: 0,
                    extra: 0,
                },
            },
        }])
    }
}
#[cfg(not(windows))]
mod native {
    fn unavailable<T>() -> Result<T, String> {
        Err("Automation input is currently supported on Windows only.".into())
    }
    pub fn move_to(_: i32, _: i32) -> Result<(), String> {
        unavailable()
    }
    pub fn position() -> Result<(i64, i64), String> {
        unavailable()
    }
    pub fn click(_: &str, _: u32) -> Result<(), String> {
        unavailable()
    }
    pub fn key_press(_: &str) -> Result<(), String> {
        unavailable()
    }
    pub fn type_text(_: &str) -> Result<(), String> {
        unavailable()
    }
    pub fn scroll(_: i32) -> Result<(), String> {
        unavailable()
    }
}
