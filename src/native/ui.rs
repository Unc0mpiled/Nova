//! Native Windows controls for the basic UI layout API.
use crate::value::Value;
use std::cell::RefCell;
use std::collections::HashMap;

#[derive(Clone)]
struct Node {
    kind: String,
    text: String,
    options: Value,
    children: Vec<u64>,
}

#[derive(Default)]
struct State {
    next: u64,
    nodes: HashMap<u64, Node>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn option(value: &Value, name: &str) -> Option<Value> {
    if let Value::Dictionary(entries) = value {
        entries.iter().find_map(|(k, v)| match k {
            Value::String(s) if s == name => Some(v.clone()),
            _ => None,
        })
    } else {
        None
    }
}

fn dimension(options: &Value, name: &str, default: i32) -> i32 {
    match option(options, name) {
        Some(Value::Int(n)) => n.clamp(0, 32767) as i32,
        _ => default,
    }
}

pub fn call(name: &str, args: &[Value]) -> crate::rt::R<Value> {
    use crate::rt::Fault;
    if !cfg!(windows) {
        return Err(Fault::new(
            "Native UI is currently available on Windows only.",
        ));
    }
    match name {
        "window" if (3..=4).contains(&args.len()) => {
            let title = args[0].to_string_value();
            let width = args[1].to_int()?.clamp(1, 32767) as i32;
            let height = args[2].to_int()?.clamp(1, 32767) as i32;
            let options = args.get(3).cloned().unwrap_or(Value::None);
            Ok(STATE.with(|state| {
                let mut s = state.borrow_mut();
                s.next += 1;
                let id = s.next;
                s.nodes.insert(
                    id,
                    Node {
                        kind: "window".into(),
                        text: title,
                        options: Value::List(vec![
                            Value::Int(width as i64),
                            Value::Int(height as i64),
                            options,
                        ]),
                        children: Vec::new(),
                    },
                );
                Value::UiWindow(id)
            }))
        }
        "row" | "column" | "container" | "text" => {
            let min = if name == "text" { 2 } else { 1 };
            if args.len() < min || args.len() > min + 1 {
                return Err(Fault::new(format!("Invalid arguments for UI.{name}.")));
            }
            let parent = match args[0] {
                Value::UiWindow(id) | Value::UiComponent(id) => id,
                _ => return Err(Fault::new("UI parent must be a window or component.")),
            };
            let text = if name == "text" {
                args[1].to_string_value()
            } else {
                String::new()
            };
            let options = args.get(min).cloned().unwrap_or(Value::None);
            STATE.with(|state| {
                let mut s = state.borrow_mut();
                if !s.nodes.contains_key(&parent) {
                    return Err(Fault::new("Unknown UI parent."));
                }
                s.next += 1;
                let id = s.next;
                s.nodes.insert(
                    id,
                    Node {
                        kind: name.into(),
                        text,
                        options,
                        children: Vec::new(),
                    },
                );
                s.nodes.get_mut(&parent).unwrap().children.push(id);
                Ok(Value::UiComponent(id))
            })
        }
        "show" if args.len() == 1 => {
            let Value::UiWindow(id) = args[0] else {
                return Err(Fault::new("UI.show expects a window."));
            };
            let nodes = STATE.with(|s| s.borrow().nodes.clone());
            let window = nodes
                .get(&id)
                .ok_or_else(|| Fault::new("Unknown UI window."))?;
            platform::show(window, &nodes)?;
            if let Some(Value::String(callback)) = match &window.options {
                Value::List(settings) => settings.get(2).and_then(|v| option(v, "on_close")),
                _ => None,
            } {
                crate::dispatch("m0", &callback, Vec::new(), None)?;
            }
            Ok(Value::None)
        }
        _ => Err(Fault::new(format!(
            "UI.{name} is not supported by the native UI backend."
        ))),
    }
}

#[cfg(not(windows))]
mod platform {
    use super::*;
    pub fn show(_: &Node, _: &HashMap<u64, Node>) -> crate::rt::R<()> {
        Err(crate::rt::Fault::new("Native UI requires Windows."))
    }
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};
    type H = *mut c_void;
    #[repr(C)]
    struct WndClass {
        style: u32,
        proc: Option<unsafe extern "system" fn(H, u32, usize, isize) -> isize>,
        cls_extra: i32,
        wnd_extra: i32,
        instance: H,
        icon: H,
        cursor: H,
        background: H,
        menu: *const u16,
        name: *const u16,
    }
    #[repr(C)]
    struct Msg {
        hwnd: H,
        message: u32,
        wparam: usize,
        lparam: isize,
        time: u32,
        x: i32,
        y: i32,
        private: u32,
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn RegisterClassW(class: *const WndClass) -> u16;
        fn DefWindowProcW(hwnd: H, msg: u32, w: usize, l: isize) -> isize;
        fn CreateWindowExW(
            ex: u32,
            class: *const u16,
            title: *const u16,
            style: u32,
            x: i32,
            y: i32,
            width: i32,
            height: i32,
            parent: H,
            menu: H,
            instance: H,
            param: H,
        ) -> H;
        fn ShowWindow(hwnd: H, cmd: i32) -> i32;
        fn GetMessageW(msg: *mut Msg, hwnd: H, min: u32, max: u32) -> i32;
        fn TranslateMessage(msg: *const Msg) -> i32;
        fn DispatchMessageW(msg: *const Msg) -> isize;
        fn PostQuitMessage(code: i32);
        fn LoadCursorW(instance: H, name: *const u16) -> H;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleW(name: *const u16) -> H;
    }
    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }
    unsafe extern "system" fn wndproc(hwnd: H, msg: u32, w: usize, l: isize) -> isize {
        if msg == 0x0002 {
            unsafe { PostQuitMessage(0) };
            return 0;
        }
        unsafe { DefWindowProcW(hwnd, msg, w, l) }
    }
    fn children(
        parent: H,
        node: &Node,
        nodes: &HashMap<u64, Node>,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
    ) -> crate::rt::R<()> {
        let padding = dimension(&node.options, "padding", 0);
        let gap = dimension(&node.options, "gap", 0);
        let mut cx = x + padding;
        let mut cy = y + padding;
        for id in &node.children {
            let child = &nodes[id];
            let row = node.kind == "row";
            let w = dimension(
                &child.options,
                "width",
                if row {
                    120
                } else {
                    (width - 2 * padding).max(1)
                },
            );
            let h = dimension(
                &child.options,
                "height",
                if child.kind == "text" {
                    24
                } else {
                    (height - 2 * padding).max(1)
                },
            );
            if child.kind == "text" {
                let class = wide("STATIC");
                let title = wide(&child.text);
                let hwnd = unsafe {
                    CreateWindowExW(
                        0,
                        class.as_ptr(),
                        title.as_ptr(),
                        0x50000000,
                        cx,
                        cy,
                        w,
                        h,
                        parent,
                        null_mut(),
                        GetModuleHandleW(null()),
                        null_mut(),
                    )
                };
                if hwnd.is_null() {
                    return Err(crate::rt::Fault::new("Could not create UI text control."));
                }
            } else {
                children(parent, child, nodes, cx, cy, w, h)?;
            }
            if row {
                cx += w + gap;
            } else {
                cy += h + gap;
            }
        }
        Ok(())
    }
    pub fn show(window: &Node, nodes: &HashMap<u64, Node>) -> crate::rt::R<()> {
        let Value::List(settings) = &window.options else {
            return Err(crate::rt::Fault::new("Invalid window."));
        };
        let width = settings[0].to_int()? as i32;
        let height = settings[1].to_int()? as i32;
        let class = wide("NovaNativeWindow");
        let title = wide(&window.text);
        unsafe {
            let instance = GetModuleHandleW(null());
            let wc = WndClass {
                style: 0,
                proc: Some(wndproc),
                cls_extra: 0,
                wnd_extra: 0,
                instance,
                icon: null_mut(),
                cursor: LoadCursorW(null_mut(), 32512usize as *const u16),
                background: 6usize as H,
                menu: null(),
                name: class.as_ptr(),
            };
            RegisterClassW(&wc);
            let hwnd = CreateWindowExW(
                0,
                class.as_ptr(),
                title.as_ptr(),
                0x00cf0000,
                i32::MIN,
                i32::MIN,
                width,
                height,
                null_mut(),
                null_mut(),
                instance,
                null_mut(),
            );
            if hwnd.is_null() {
                return Err(crate::rt::Fault::new("Could not create native UI window."));
            }
            let root = Node {
                kind: "column".into(),
                text: String::new(),
                options: Value::None,
                children: window.children.clone(),
            };
            children(hwnd, &root, nodes, 0, 0, width, height)?;
            ShowWindow(hwnd, 1);
            let mut msg: Msg = std::mem::zeroed();
            loop {
                let status = GetMessageW(&mut msg, null_mut(), 0, 0);
                if status == 0 {
                    break;
                }
                if status < 0 {
                    return Err(crate::rt::Fault::new("UI message loop failed."));
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        Ok(())
    }
}
