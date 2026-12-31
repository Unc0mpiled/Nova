use crate::value::{Function, Value};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

/// The native runtime's variable environment.
///
/// A function frame holds its own local bindings (`frame`). When a closure is
/// executing, `captured` additionally points at the environment that was shared
/// when the lambda was created, so later assignments in the creating function
/// (and in sibling closures) are visible. Cloning an `Env` shares the maps.
#[derive(Clone)]
pub struct Env {
    frame: Arc<Mutex<HashMap<String, Value>>>,
    captured: Option<Arc<Mutex<HashMap<String, Value>>>>,
}
impl Default for Env {
    fn default() -> Self {
        Self::new()
    }
}
impl Env {
    pub fn new() -> Self {
        Self {
            frame: Arc::new(Mutex::new(HashMap::new())),
            captured: None,
        }
    }
    pub fn with_captured(captured: Arc<Mutex<HashMap<String, Value>>>) -> Self {
        Self {
            frame: Arc::new(Mutex::new(HashMap::new())),
            captured: Some(captured),
        }
    }
    pub fn get(&self, name: &str) -> Option<Value> {
        if let Some(value) = self.frame.lock().unwrap().get(name) {
            return Some(value.clone());
        }
        if let Some(captured) = &self.captured {
            if let Some(value) = captured.lock().unwrap().get(name) {
                return Some(value.clone());
            }
        }
        None
    }
    /// Assign a variable. A name that exists in the shared (captured)
    /// environment of an enclosing closure is updated there; otherwise the
    /// assignment creates or updates a binding in this frame.
    pub fn insert(&self, name: String, value: Value) {
        if let Some(captured) = &self.captured {
            let mut captured = captured.lock().unwrap();
            if let Some(slot) = captured.get_mut(&name) {
                *slot = value;
                return;
            }
        }
        self.frame.lock().unwrap().insert(name, value);
    }
    /// Bind a parameter or local name in this frame, shadowing any captured
    /// binding of the same name.
    pub fn bind(&self, name: String, value: Value) {
        self.frame.lock().unwrap().insert(name, value);
    }
    pub fn contains_key(&self, name: &str) -> bool {
        if self.frame.lock().unwrap().contains_key(name) {
            return true;
        }
        self.captured
            .as_ref()
            .is_some_and(|captured| captured.lock().unwrap().contains_key(name))
    }
    /// The shared environment a lambda created in this scope captures.
    /// A lambda created inside another closure shares that closure's captured
    /// environment and adds the current frame's bindings to it.
    fn capture(&self) -> Arc<Mutex<HashMap<String, Value>>> {
        if let Some(captured) = &self.captured {
            let mut captured_guard = captured.lock().unwrap();
            for (key, value) in self.frame.lock().unwrap().iter() {
                captured_guard.insert(key.clone(), value.clone());
            }
            captured.clone()
        } else {
            self.frame.clone()
        }
    }
}
pub type R<T> = Result<T, Fault>;

#[derive(Debug, Clone)]
pub struct Fault {
    pub message: String,
    pub category: String,
    pub location: Option<(String, usize, usize)>,
}
impl Fault {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            category: "runtime_error".into(),
            location: None,
        }
    }
    pub fn raised(value: Value, category: Option<&str>) -> Self {
        Self {
            message: value.to_string_value(),
            category: category.unwrap_or("user_error").into(),
            location: None,
        }
    }
}
impl From<String> for Fault {
    fn from(message: String) -> Self {
        Self::new(message)
    }
}
impl From<crate::runtime::RuntimeError> for Fault {
    fn from(error: crate::runtime::RuntimeError) -> Self {
        Self::new(error.to_string())
    }
}

pub enum Flow {
    Next,
    Return(Value),
    Break,
    Continue,
}

pub fn located<T>(result: R<T>, ns: &str, line: usize, column: usize) -> R<T> {
    result.map_err(|mut error| {
        if error.location.is_none() {
            error.location = Some((crate::source_path(ns).into(), line, column));
        }
        error
    })
}

thread_local! {
    static MODULES: RefCell<HashMap<String, Env>> = RefCell::new(HashMap::new());
    static INITIALIZING: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
    static IMPORTS: RefCell<HashMap<String, Env>> = RefCell::new(HashMap::new());
    /// Top-level environment of each module, registered as soon as the module
    /// starts initializing so functions can read their own module's variables.
    static MODULE_ENVS: RefCell<HashMap<String, Env>> = RefCell::new(HashMap::new());
}

/// Create and register the top-level environment for a module. Called by the
/// generated module initializer before running the module body.
pub fn begin_module(ns: &str) -> Env {
    let env = Env::new();
    MODULE_ENVS.with(|m| {
        m.borrow_mut().insert(ns.to_string(), env.clone());
    });
    env
}

pub fn truth(v: &Value) -> R<bool> {
    Ok(v.to_bool()?)
}
pub fn binary(op: crate::ast::BinaryOperator, left: Value, right: Value) -> R<Value> {
    use crate::ast::BinaryOperator;
    let zero = matches!(right, Value::Int(0) | Value::Float(0.0));
    crate::runtime::apply_binary(op, left, right).map_err(|error| {
        let category = match op {
            BinaryOperator::Divide if zero => "division_by_zero",
            BinaryOperator::Modulo if zero => "modulo_by_zero",
            _ => "type_error",
        };
        Fault {
            message: error.to_string(),
            category: category.into(),
            location: None,
        }
    })
}
pub fn get(env: &Env, ns: &str, name: &str) -> R<Value> {
    if let Some(v) = env.get(name) {
        return Ok(v.clone());
    }
    if let Some(v) = IMPORTS.with(|m| m.borrow().get(ns).and_then(|e| e.get(name))) {
        return Ok(v);
    }
    if let Some(v) = crate::symbol(ns, name) {
        return Ok(v);
    }
    // Functions can read the top-level variables of the module in which they
    // are defined (the entry module or an imported module). Other modules'
    // variables stay hidden unless accessed through a module reference.
    if let Some(v) = MODULE_ENVS.with(|m| m.borrow().get(ns).and_then(|e| e.get(name))) {
        return Ok(v);
    }
    if builtin_module(name) {
        return Ok(Value::ModuleReference(name.into()));
    }
    Err(Fault {
        message: format!("Undefined variable '{}'.", name),
        category: "undefined_variable".into(),
        location: None,
    })
}
pub fn record_import(env: &mut Env, ns: &str, name: &str, value: Value) {
    env.insert(name.into(), value.clone());
    IMPORTS.with(|m| {
        m.borrow_mut()
            .entry(ns.into())
            .or_default()
            .insert(name.into(), value);
    });
}
/// Bind a function or lambda parameter into the current frame (shadowing any
/// captured binding with the same name).
pub fn bind(env: &Env, name: &str, value: Value) {
    env.bind(name.to_string(), value);
}
pub fn builtin_module(name: &str) -> bool {
    matches!(
        name,
        "Math" | "Time" | "String" | "Collections" | "Files" | "Directories" | "Paths" | "System" | "JSON" | "Random" | "Logging" | "CSV" | "DateTime" | "Network" | "Crypto" | "HTTP" | "Process" | "Program" | "UI"
    )
}
pub fn module(ns: &str, path: &str) -> R<Value> {
    if builtin_module(path) {
        return Ok(Value::ModuleReference(path.into()));
    }
    let id = crate::module_id(ns, path)
        .ok_or_else(|| Fault::new(format!("ImportError: module '{}' not found.", path)))?;
    if !MODULES.with(|m| m.borrow().contains_key(id)) {
        if !INITIALIZING.with(|m| m.borrow_mut().insert(id.into())) {
            return Err(Fault::new(format!(
                "ImportError: circular import of '{}'.",
                path
            )));
        }
        let result = crate::initialize(id);
        INITIALIZING.with(|m| {
            m.borrow_mut().remove(id);
        });
        let exports = result?;
        MODULES.with(|m| {
            m.borrow_mut().insert(id.into(), exports);
        });
    }
    Ok(Value::ModuleReference(id.into()))
}
pub fn import_item(ns: &str, path: &str, item: &str) -> R<Value> {
    let child = format!("{path}.{item}");
    if crate::module_id(ns, &child).is_some() {
        return module(ns, &child);
    }
    member(module(ns, path)?, item)
}
pub fn member(object: Value, name: &str) -> R<Value> {
    match &object {
        Value::ModuleReference(id) if builtin_module(id) => crate::builtin_member(id, name)
            .ok_or_else(|| Fault::new(format!("ImportError: {} does not export '{}'.", id, name))),
        Value::ModuleReference(id) => {
            if let Some(v) = crate::symbol(id, name) {
                return Ok(v);
            }
            MODULES
                .with(|m| m.borrow().get(id).and_then(|e| e.get(name)))
                .ok_or_else(|| Fault::new(format!("Module has no member '{}'.", name)))
        }
        Value::Instance {
            class_name,
            attributes,
        } => {
            if let Some(v) = attributes
                .lock()
                .unwrap()
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.clone())
            {
                return Ok(v);
            }
            if crate::has_method(class_name, name) {
                return Ok(Value::BoundMethod {
                    instance: Box::new(object.clone()),
                    class_name: class_name.clone(),
                    method_name: name.into(),
                });
            }
            Err(Fault::new(format!(
                "Class '{}' has no member '{}'.",
                class_name, name
            )))
        }
        _ => Ok(crate::runtime::read_index(
            &object,
            &Value::String(name.into()),
        )?),
    }
}
pub fn index(object: Value, key: Value) -> R<Value> {
    if matches!(object, Value::Instance { .. } | Value::ModuleReference(_)) {
        if let Value::String(name) = key {
            return member(object, &name);
        }
    }
    Ok(crate::runtime::read_index(&object, &key)?)
}
pub fn set_member(object: Value, name: &str, value: Value) -> R<()> {
    match object {
        Value::ModuleReference(id) if !builtin_module(&id) => MODULES.with(|modules| {
            let mut modules = modules.borrow_mut();
            let env = modules
                .get_mut(&id)
                .ok_or_else(|| Fault::new("Module is not initialized."))?;
            if !env.contains_key(name) {
                return Err(Fault::new(format!("Module has no member '{}'.", name)));
            }
            env.insert(name.into(), value);
            Ok(())
        }),
        Value::Instance { attributes, .. } => {
            let mut attrs = attributes.lock().unwrap();
            if let Some((_, old)) = attrs.iter_mut().find(|(k, _)| k == name) {
                *old = value;
            } else {
                attrs.push((name.into(), value));
            }
            Ok(())
        }
        _ => Err(Fault::new("Member assignment requires an instance.")),
    }
}
pub fn set_index(
    env: &mut Env,
    ns: &str,
    name: &str,
    keys: Vec<Value>,
    op: Option<crate::ast::BinaryOperator>,
    value: Value,
) -> R<()> {
    let old = get(env, ns, name)?;
    let value = if let Some(op) = op {
        binary(op, crate::runtime::read_index_path(&old, &keys)?, value)?
    } else {
        value
    };
    env.insert(
        name.into(),
        crate::runtime::write_index_path(old, &keys, value)?,
    );
    Ok(())
}
pub fn invoke(callee: Value, args: Vec<Value>) -> R<Value> {
    match callee {
        Value::NativeFunction(f) => {
            if f.module == "UI" {
                return crate::native_ui::call(&f.name, &args);
            }
            let result = match f.module.as_str() {
                "Math" => crate::portable::call_math(&f.name, &args),
                "Time" => crate::portable::call_time(&f.name, &args),
                "String" => crate::portable::call_string(&f.name, &args),
                "Collections" => crate::portable::call_collections(&f.name, &args),
                "Files" => crate::portable_ext::files(&f.name, &args),
                "Directories" => crate::portable_ext::directories(&f.name, &args),
                "Paths" => crate::portable_ext::paths(&f.name, &args),
                "System" => crate::portable_ext::system(&f.name, &args),
                "JSON" => crate::portable_ext::json(&f.name, &args),
                "Random" => crate::portable_ext::random(&f.name, &args),
                "Logging" => crate::portable_ext::logging(&f.name, &args),
                "CSV" => crate::portable_ext::csv(&f.name, &args),
                "Crypto" => crate::portable_ext::crypto(&f.name, &args),
                "HTTP" => crate::portable_ext::http(&f.name, &args),
                "DateTime" => crate::portable_ext::datetime(&f.name, &args),
                "Network" => crate::portable_ext::network(&f.name, &args),
                "Process" => crate::portable_ext::process_api(&f.module, &f.name, &args),
                "Program" => crate::portable_ext::process_api(&f.module, &f.name, &args),

                _ => Err(format!(
                    "Native module '{}' is unavailable in native builds.",
                    f.module
                )),

            };
            Ok(result?)
        }
        Value::SourceFunction { module, name } => crate::dispatch(&module, &name, args, None),
        Value::Closure { function, captured } => {
            let env = Env::with_captured(captured);
            crate::dispatch(
                "",
                &format!("@lambda{}", function.entry_point),
                args,
                Some(env),
            )
        }
        Value::BoundMethod {
            instance,
            class_name,
            method_name,
        } => {
            let (ns, class) = class_name
                .split_once("::")
                .ok_or_else(|| Fault::new("Invalid class."))?;
            let mut all = vec![*instance];
            all.extend(args);
            crate::dispatch(ns, &format!("{}.{}", class, method_name), all, None)
        }
        Value::ClassReference(class_name) => {
            let (ns, class) = class_name
                .split_once("::")
                .ok_or_else(|| Fault::new("Invalid class."))?;
            let attrs = crate::class_attributes(&class_name)?;
            let instance = Value::Instance {
                class_name: class_name.clone(),
                attributes: Arc::new(Mutex::new(attrs)),
            };
            if crate::has_method(&class_name, "init") {
                let mut all = vec![instance.clone()];
                all.extend(args);
                crate::dispatch(ns, &format!("{}.init", class), all, None)?;
            } else if !args.is_empty() {
                return Err(Fault::new("Class without init expects no arguments."));
            }
            Ok(instance)
        }
        other => Err(Fault::new(format!(
            "{} is not callable.",
            other.type_name()
        ))),
    }
}
pub fn call_builtin(name: &str, args: Vec<Value>) -> R<Value> {
    if name == "print" {
        let text = args
            .iter()
            .map(|v| match v {
                Value::List(xs) if xs.len() > 16 => format!(
                    "[{}]\n... {} more",
                    xs[..16]
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(", "),
                    xs.len() - 16
                ),
                _ => v.to_string(),
            })
            .collect::<Vec<_>>()
            .join(" ");
        println!("{}", text);
        return Ok(Value::None);
    }
    if name == "delay" {
        if args.len() != 1 {
            return Err(Fault::new("delay expects one argument."));
        }
        sleep(&args[0])?;
        return Ok(Value::None);
    }
    if args.len() != 1 {
        return Err(Fault::new(format!(
            "Function '{}' expects 1 argument but received {}.",
            name,
            args.len()
        )));
    }
    let v = &args[0];
    Ok(match name {
        "int" => Value::Int(v.to_int()?),
        "float" => Value::Float(v.to_float()?),
        "str" => Value::String(v.to_string_value()),
        "bool" => Value::Bool(v.to_bool()?),
        "len" => Value::Int(match v {
            Value::String(s) => s.chars().count(),
            Value::List(xs) => xs.len(),
            Value::Dictionary(xs) => xs.len(),
            _ => {
                return Err(Fault::new(format!(
                    "len() does not support {} values.",
                    v.type_name()
                )));
            }
        } as i64),
        _ => return Err(Fault::new(format!("Undefined function '{}'.", name))),
    })
}
pub fn iterable(v: Value) -> R<Vec<Value>> {
    match v {
        Value::List(xs) => Ok(xs),
        Value::Dictionary(xs) => Ok(xs
            .into_iter()
            .filter_map(|(k, _)| matches!(k, Value::String(_)).then_some(k))
            .collect()),
        Value::String(s) => Ok(s.chars().map(|c| Value::String(c.to_string())).collect()),
        _ => Err(Fault::new("Value is not iterable.")),
    }
}
pub fn limit(v: Value) -> R<usize> {
    match v {
        Value::Int(n) if n >= 0 => Ok(n as usize),
        Value::Float(n) if n >= 0.0 && n.fract() == 0.0 && n < usize::MAX as f64 => Ok(n as usize),
        _ => Err(Fault::new(
            "Loop iteration limit must be a nonnegative whole number.",
        )),
    }
}
pub fn repeat(v: Value, count: usize) -> R<bool> {
    match v {
        Value::Int(n) if n >= 0 => Ok(count < n as usize),
        Value::Float(_) => Ok(count < limit(v)?),
        Value::Bool(b) => Ok(b),
        _ => Err(Fault::new("Repeat expression must be a number or Boolean.")),
    }
}
pub fn sleep(v: &Value) -> R<()> {
    let seconds = match v {
        Value::Int(n) => *n as f64,
        Value::Float(n) => *n,
        _ => return Err(Fault::new("Delay must be numeric.")),
    };
    let duration = std::time::Duration::try_from_secs_f64(seconds)
        .map_err(|_| Fault::new("Invalid delay."))?;
    std::thread::sleep(duration);
    Ok(())
}
pub fn lambda(id: usize, params: Vec<String>, env: &Env) -> Value {
    Value::Closure {
        function: Function {
            parameters: params,
            entry_point: id,
            end_point: 0,
        },
        captured: env.capture(),
    }
}



