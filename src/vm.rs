use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::ast::{BinaryOperator, UnaryOperator};
use crate::bytecode::{Chunk, IndexCompoundOperator, Instruction};
use crate::runtime::{apply_binary, apply_unary};
use crate::tokens::SourceLocation;
use crate::ui::{UiCallback, UiRuntime};
use crate::value::{Function, NativeFunction, Value, normalize_dictionary};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VmError {
    message: String,
    location: Option<SourceLocation>,
    category: String,
    file: Option<String>,
}

impl VmError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            location: None,
            category: "runtime_error".to_string(),
            file: None,
        }
    }

    fn with_category(mut self, category: impl Into<String>) -> Self {
        self.category = category.into();
        self
    }

    fn with_location(mut self, location: Option<SourceLocation>) -> Self {
        if self.location.is_none() {
            self.location = location;
        }
        self
    }

    fn with_file(mut self, file: impl Into<String>) -> Self {
        if self.file.is_none() {
            self.file = Some(file.into());
        }
        self
    }

    pub fn location(&self) -> Option<SourceLocation> {
        self.location
    }

    pub fn category(&self) -> &str {
        &self.category
    }

    pub fn file(&self) -> Option<&str> {
        self.file.as_deref()
    }
}

impl fmt::Display for VmError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)?;
        if let Some(location) = self.location {
            write!(
                formatter,
                " at line {}, column {}",
                location.line, location.column
            )?;
        }
        if let Some(file) = &self.file {
            write!(formatter, " (file: {})", file)?;
        }
        Ok(())
    }
}

impl std::error::Error for VmError {}

#[derive(Debug, Clone)]
struct ClassDef {
    /// Method name -> source function reference (module is the class name).
    methods: HashMap<String, Value>,
    /// Class-level attributes.
    attributes: HashMap<String, Value>,
}

#[derive(Clone)]
struct SourceModule {
    path: PathBuf,
    chunk: Chunk,
    globals: HashMap<String, Value>,
    imported_names: HashSet<String>,
    functions: HashMap<String, Function>,
    exports: HashMap<String, Value>,
}

#[derive(Clone)]
#[allow(clippy::large_enum_variant)]
enum ModuleState {
    Initializing,
    Ready(SourceModule),
}

#[derive(Debug)]
struct CallFrame {
    return_ip: usize,
    stack_base: usize,
    loop_base: usize,
    end_point: usize,
    ui_callback: bool,
    /// When set, this frame is a class constructor and `perform_return`
    // returns the newly constructed instance instead of the constructor's
    // own return value.
    constructor_instance: Option<Value>,
    /// The closure environment that was active before this frame was entered,
    /// so it can be restored when the frame returns (nested closures).
    closure_env: Option<Arc<Mutex<HashMap<String, Value>>>>,
}

#[derive(Debug)]
struct LoopFrame {
    iterations: u64,
    max_iterations: Option<u64>,
    delay: Duration,
}

#[derive(Debug)]
struct ForInFrame {
    iterator: Value,
}

/// A unified loop entry that can be either a regular loop or a for-in loop.
#[derive(Debug)]
enum LoopEntry {
    Regular(LoopFrame),
    ForIn(ForInFrame),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HandlerPhase {
    Normal,
    Catch,
    Finally,
}

struct HandlerFrame {
    index: usize,
    /// None for the top-level frame, otherwise the index into `call_frames`.
    call_frame: Option<usize>,
    try_start: usize,
    try_end: usize,
    phase: HandlerPhase,
    /// Stack/locals/loops bases captured at TryBegin, used to reset the frame
    /// when entering a catch or finally.
    stack_base: usize,
    locals_len: usize,
    loops_len: usize,
    /// Catch variable and its previous value, for scoped restore.
    bound_variable: Option<(String, Option<Value>)>,
}

#[derive(Debug, Clone)]
enum FinallyAction {
    Return(Vec<Value>),
    Break(usize),
}

struct PendingFinally {
    action: FinallyAction,
    /// Handler indices for the current frame with a finally, innermost first.
    handlers: Vec<usize>,
    next: usize,
    current: usize,
}

/// Executes Nova bytecode with a value stack, global variables, function
/// frames, and independent loop frames.
pub struct Vm {
    chunk: Chunk,
    ip: usize,
    stack: Vec<Value>,
    globals: HashMap<String, Value>,
    imported_names: HashSet<String>,
    locals: Vec<Arc<Mutex<HashMap<String, Value>>>>,
    functions: HashMap<String, Function>,
    call_frames: Vec<CallFrame>,
    loops: Vec<LoopEntry>,
    output: Vec<String>,
    modules: HashMap<String, HashMap<String, Value>>,
    ui: UiRuntime,
    halted: bool,
    current_file: Option<PathBuf>,
    project_root: Option<PathBuf>,
    source_cache: Arc<Mutex<HashMap<PathBuf, ModuleState>>>,
    import_chain: Arc<Mutex<Vec<PathBuf>>>,
    single_call: bool,
    /// Captured environment for the currently executing closure, if any.
    /// Used for lexical closure variable capture and mutation.
    closure_env: Option<Arc<Mutex<HashMap<String, Value>>>>,
    // Exception handling state.
    handlers: Vec<HandlerFrame>,
    current_error: Option<VmError>,
    caught: bool,
    pending_finally: Option<PendingFinally>,
    current_finally_handler: Option<usize>,
    pending_redispatch: Option<(VmError, usize)>,
    fatal_error: Option<VmError>,
    /// Class definitions registered in this VM, keyed by class name.
    classes: HashMap<String, ClassDef>,
}

impl Vm {
    pub fn new(chunk: Chunk) -> Self {
        Self::with_source_path_optional(chunk, None)
    }

    pub fn with_source_path(chunk: Chunk, path: impl AsRef<Path>) -> Self {
        Self::with_source_path_optional(chunk, Some(path.as_ref().to_path_buf()))
    }

    fn with_source_path_optional(chunk: Chunk, path: Option<PathBuf>) -> Self {
        let path = path.map(|path| fs::canonicalize(&path).unwrap_or(path));
        let project_root = path
            .as_ref()
            .and_then(|path| path.parent().map(Path::to_path_buf));
        Self {
            chunk,
            ip: 0,
            stack: Vec::new(),
            globals: HashMap::new(),
            imported_names: HashSet::new(),
            locals: Vec::new(),
            functions: HashMap::new(),
            call_frames: Vec::new(),
            loops: Vec::new(),
            output: Vec::new(),
            modules: crate::stdlib::builtin_modules(),
            ui: UiRuntime::new(),
            halted: false,
            current_file: path,
            project_root,
            source_cache: Arc::new(Mutex::new(HashMap::new())),
            import_chain: Arc::new(Mutex::new(Vec::new())),
            single_call: false,
            // Captured environment for the currently executing closure, if any.
            closure_env: None,
            handlers: Vec::new(),
            current_error: None,
            caught: false,
            pending_finally: None,
            current_finally_handler: None,
            pending_redispatch: None,
            fatal_error: None,
            classes: HashMap::new(),
        }
    }

    pub fn register_module(&mut self, name: impl Into<String>, exports: HashMap<String, Value>) {
        self.modules.insert(name.into(), exports);
    }

    pub fn globals(&self) -> &HashMap<String, Value> {
        &self.globals
    }

    pub fn output(&self) -> &[String] {
        &self.output
    }

    pub fn take_output(&mut self) -> Vec<String> {
        std::mem::take(&mut self.output)
    }

    pub fn run(&mut self) -> Result<(), VmError> {
        loop {
            while !self.halted {
                if let Some(frame) = self.call_frames.last() {
                    if self.ip >= frame.end_point {
                        return Err(VmError::new(
                            "Function reached its end without executing a return.",
                        )
                        .with_location(self.chunk.source_location(self.ip.saturating_sub(1))));
                    }
                }

                let instruction_ip = self.ip;
                let instruction = self
                    .chunk
                    .get_instruction(instruction_ip)
                    .cloned()
                    .ok_or_else(|| {
                        VmError::new("Bytecode ended without a stop instruction.").with_location(
                            self.chunk.source_location(instruction_ip.saturating_sub(1)),
                        )
                    })?;

                self.ip += 1;

                if let Some(fatal) = self.fatal_error.take() {
                    return Err(fatal);
                }

                match self.execute(instruction) {
                    Ok(()) => {}
                    Err(mut error) => {
                        if error.location().is_none() {
                            error = error.with_location(self.chunk.source_location(instruction_ip));
                        }
                        if error.file().is_none() {
                            if let Some(file) = &self.current_file {
                                error = error.with_file(file.display().to_string());
                            }
                        }
                        match self.handle_error(error, instruction_ip) {
                            Ok(()) => {}
                            Err(error) => return Err(error),
                        }
                    }
                }
            }

            match self.ui.wait_for_callback().map_err(VmError::new)? {
                Some(callback) => self.start_ui_callback(callback)?,
                None => return Ok(()),
            }
        }
    }

    fn start_ui_callback(&mut self, callback: UiCallback) -> Result<(), VmError> {
        let function = self.functions.get(&callback.name).cloned().ok_or_else(|| {
            VmError::new(format!(
                "UI callback '{}' is no longer available.",
                callback.name
            ))
        })?;

        if function.parameters.len() != callback.arguments.len() {
            return Err(VmError::new(format!(
                "UI callback '{}' expects {} arguments but received {}.",
                callback.name,
                function.parameters.len(),
                callback.arguments.len()
            )));
        }

        let stack_base = self.stack.len();

        let locals = Arc::new(Mutex::new(
            function
                .parameters
                .iter()
                .cloned()
                .zip(callback.arguments)
                .collect(),
        ));

        self.call_frames.push(CallFrame {
            return_ip: self.ip,
            stack_base,
            loop_base: self.loops.len(),
            end_point: function.end_point,
            ui_callback: true,
            constructor_instance: None,
            closure_env: None,
        });

        self.locals.push(locals);
        self.ip = function.entry_point;
        self.halted = false;

        Ok(())
    }

    fn execute(&mut self, instruction: Instruction) -> Result<(), VmError> {
        match instruction {
            Instruction::LoadConstant(index) => {
                let value =
                    self.chunk.get_constant(index).cloned().ok_or_else(|| {
                        VmError::new(format!("Invalid constant index {}.", index))
                    })?;

                value.validate_finite().map_err(VmError::new)?;
                self.stack.push(value);
            }

            Instruction::LoadNone => self.stack.push(Value::None),

            Instruction::DefineVariable(name) | Instruction::StoreVariable(name) => {
                let value = self.pop("store variable")?;
                self.store_variable(name, value);
            }

            Instruction::LoadVariable(name) => {
                let value = self.load_variable(&name)?;
                self.stack.push(value);
            }

            Instruction::DeleteVariable(name) => {
                self.delete_variable(&name)?;
            }

            Instruction::Add => self.binary(BinaryOperator::Add)?,
            Instruction::Subtract => self.binary(BinaryOperator::Subtract)?,
            Instruction::Multiply => self.binary(BinaryOperator::Multiply)?,
            Instruction::Divide => self.binary(BinaryOperator::Divide)?,
            Instruction::Modulo => self.binary(BinaryOperator::Modulo)?,
            Instruction::Power => self.binary(BinaryOperator::Power)?,
            Instruction::Negate => self.unary(UnaryOperator::Negative)?,

            Instruction::Equal => self.binary(BinaryOperator::Equal)?,
            Instruction::NotEqual => self.binary(BinaryOperator::NotEqual)?,
            Instruction::GreaterThan => self.binary(BinaryOperator::GreaterThan)?,
            Instruction::LessThan => self.binary(BinaryOperator::LessThan)?,
            Instruction::GreaterThanOrEqual => self.binary(BinaryOperator::GreaterEqual)?,
            Instruction::LessThanOrEqual => self.binary(BinaryOperator::LessEqual)?,

            Instruction::And => self.binary(BinaryOperator::And)?,
            Instruction::Or => self.binary(BinaryOperator::Or)?,
            Instruction::Not => self.unary(UnaryOperator::Not)?,

            Instruction::Jump(target) => self.jump(target)?,

            Instruction::JumpIfFalse(target) => {
                if !self.pop_truthy("conditional jump")? {
                    self.jump(target)?;
                }
            }

            Instruction::JumpIfTrue(target) => {
                if self.pop_truthy("conditional jump")? {
                    self.jump(target)?;
                }
            }

            Instruction::TryBegin(index) => {
                let meta = &self.chunk.handlers[index];
                let call_frame = if self.call_frames.is_empty() {
                    None
                } else {
                    Some(self.call_frames.len() - 1)
                };
                self.handlers.push(HandlerFrame {
                    index,
                    call_frame,
                    try_start: meta.try_start,
                    try_end: meta.try_end,
                    phase: HandlerPhase::Normal,
                    stack_base: self.stack.len(),
                    locals_len: self.locals.len(),
                    loops_len: self.loops.len(),
                    bound_variable: None,
                });
            }

            Instruction::TryEnd(index) => {
                if let Some(position) = self
                    .handlers
                    .iter()
                    .position(|handler| handler.index == index)
                {
                    let handler = self.handlers.remove(position);
                    if let Some((variable, previous)) = handler.bound_variable {
                        match previous {
                            Some(value) => self.frame_set(handler.call_frame, &variable, value),
                            None => self.frame_delete(handler.call_frame, &variable),
                        }
                    }
                }
            }

            Instruction::Raise => {
                let category = self.pop("raise")?;
                let value = self.pop("raise")?;
                let category = match category {
                    Value::String(category) => category,
                    Value::None => "user_error".to_string(),
                    other => other.to_string_value(),
                };
                let message = value.to_string_value();
                return Err(VmError::new(message).with_category(category));
            }

            Instruction::FinallyEnd => return self.finish_finally(),

            Instruction::LoopStart => self.loops.push(LoopEntry::Regular(LoopFrame {
                iterations: 0,
                max_iterations: None,
                delay: Duration::ZERO,
            })),

            Instruction::LoopSetLimit => {
                let value = self.pop("set loop iteration limit")?;
                let limit = iteration_count(&value, "Loop iteration limit")?;
                self.current_regular_loop_mut()?.max_iterations = Some(limit);
            }

            Instruction::LoopSetDelay => {
                let value = self.pop("set loop delay")?;
                let seconds = numeric_seconds(&value, "loop delay")?;

                let delay = Duration::try_from_secs_f64(seconds)
                    .map_err(|_| VmError::new("Loop delay is too large."))?;

                self.current_regular_loop_mut()?.delay = delay;
            }

            Instruction::LoopLimitCheck(target) => {
                let frame = self
                    .loops
                    .last_mut()
                    .ok_or_else(|| VmError::new("Loop limit check has no active loop."))?;

                let LoopEntry::Regular(frame) = frame else {
                    return Err(VmError::new(
                        "Loop limit check has a for-in loop as its innermost loop.",
                    ));
                };

                if frame
                    .max_iterations
                    .is_some_and(|limit| frame.iterations >= limit)
                {
                    self.loops.pop();
                    self.jump(target)?;
                }
            }

            Instruction::LoopCheck(target) => {
                let value = self.pop("check loop condition")?;

                let frame = self
                    .loops
                    .last_mut()
                    .ok_or_else(|| VmError::new("Loop check has no active loop."))?;

                let LoopEntry::Regular(frame) = frame else {
                    return Err(VmError::new(
                        "Loop check has a for-in loop as its innermost loop.",
                    ));
                };

                let keep_running = repeat_value(&value, frame.iterations)?;

                if !keep_running {
                    self.loops.pop();
                    self.jump(target)?;
                } else if frame.iterations > 0 && !frame.delay.is_zero() {
                    std::thread::sleep(frame.delay);
                }
            }

            Instruction::LoopEnd(target) => {
                let frame = self.current_regular_loop_mut()?;

                frame.iterations = frame
                    .iterations
                    .checked_add(1)
                    .ok_or_else(|| VmError::new("Loop iteration count overflow."))?;

                self.jump(target)?;
            }

            Instruction::Break(target) => {
                if self.begin_pending_finally(FinallyAction::Break(target)) {
                    return Ok(());
                }

                let loop_base = self.call_frames.last().map_or(0, |frame| frame.loop_base);

                if self.loops.len() <= loop_base {
                    return Err(VmError::new("'break' has no active loop in this function."));
                }

                self.loops.pop();
                self.jump(target)?;
            }

            Instruction::Continue(target) => {
                if self.begin_pending_finally(FinallyAction::Break(target)) {
                    return Ok(());
                }

                let loop_base = self.call_frames.last().map_or(0, |frame| frame.loop_base);

                if self.loops.len() <= loop_base {
                    return Err(VmError::new(
                        "'continue' has no active loop in this function.",
                    ));
                }

                // For continue, we jump to the loop condition check (target)
                // but we don't pop the loop frame - the loop continues
                self.jump(target)?;
            }

            Instruction::ForInStart => {
                // Pop the iterable and create an iterator
                let iterable = self.pop("for-in iterable")?;
                let iterator = self.make_iterator(iterable)?;
                self.loops.push(LoopEntry::ForIn(ForInFrame { iterator }));
            }

            Instruction::ForInIter(target) => {
                // Check if we have an active for-in loop
                let frame = self
                    .loops
                    .last_mut()
                    .ok_or_else(|| VmError::new("ForInIter has no active for-in loop."))?;

                let LoopEntry::ForIn(for_in) = frame else {
                    return Err(VmError::new(
                        "ForInIter has a regular loop as its innermost loop.",
                    ));
                };

                // Get the next item from the iterator
                match iterator_next(&mut for_in.iterator) {
                    Ok(Some(item)) => {
                        // Push the item for the loop variable to store
                        self.stack.push(item);
                    }
                    Ok(None) => {
                        // Iterator exhausted, jump to end
                        self.loops.pop();
                        self.jump(target)?;
                    }
                    Err(e) => return Err(e),
                }
            }

            Instruction::ForInEnd(target) => {
                // Jump back to ForInIter
                self.jump(target)?;
            }

            Instruction::DefineFunction {
                name,
                parameters,
                entry_point,
                end_point,
            } => {
                if entry_point >= end_point || end_point > self.chunk.instruction_count() {
                    return Err(VmError::new(format!(
                        "Function '{}' has invalid bytecode boundaries.",
                        name
                    )));
                }

                self.functions.insert(
                    name,
                    Function {
                        parameters,
                        entry_point,
                        end_point,
                    },
                );
            }

            Instruction::DefineClass {
                name,
                methods,
                attributes,
            } => {
                let mut method_table = HashMap::new();
                for (method_name, mangled) in &methods {
                    if !self.functions.contains_key(mangled) {
                        return Err(VmError::new(format!(
                            "Method '{}' of class '{}' is not defined.",
                            method_name, name
                        )));
                    }
                    method_table.insert(
                        method_name.clone(),
                        Value::SourceFunction {
                            module: name.clone(),
                            name: mangled.clone(),
                        },
                    );
                }

                let mut attribute_table = HashMap::new();
                for (attribute_name, value) in &attributes {
                    attribute_table.insert(attribute_name.clone(), value.clone());
                }

                self.classes.insert(
                    name.clone(),
                    ClassDef {
                        methods: method_table,
                        attributes: attribute_table,
                    },
                );

                self.stack.push(Value::ClassReference(name));
            }

            Instruction::MakeClosure { function } => {
                let func =
                    self.functions.get(&function).cloned().ok_or_else(|| {
                        VmError::new(format!("Undefined function '{}'.", function))
                    })?;

                // Capture the current lexical environment.
                //
                // Inside a function, the function's locals Arc is the captured
                // environment itself (shared, so assignments made after the
                // lambda is created are visible to it). Inside another closure
                // the outer closure environment is shared and the current
                // locals are merged into it. The two Arcs are the same object
                // in the first case, so they must not be locked twice here.
                let captured = if let Some(env) = &self.closure_env {
                    let mut captured_guard = env.lock().unwrap();
                    if let Some(locals) = self.locals.last() {
                        if !Arc::ptr_eq(env, locals) {
                            for (key, value) in locals.lock().unwrap().iter() {
                                captured_guard.insert(key.clone(), value.clone());
                            }
                        }
                    }
                    env.clone()
                } else if let Some(locals) = self.locals.last() {
                    locals.clone()
                } else {
                    Arc::new(Mutex::new(HashMap::new()))
                };

                self.stack.push(Value::Closure {
                    function: func,
                    captured,
                });
            }

            Instruction::CallFunction {
                name,
                argument_count,
            } => self.call_function(&name, argument_count)?,

            Instruction::Return { value_count } => {
                let values = self.pop_many(value_count, "return")?;
                if self.begin_pending_finally(FinallyAction::Return(values.clone())) {
                    return Ok(());
                }
                self.perform_return(values)?
            }

            Instruction::BuildList(count) => {
                let values = self.pop_many(count, "build list")?;
                self.stack.push(Value::List(values));
            }

            Instruction::BuildDictionary(count) => {
                let values = self.pop_many(count.saturating_mul(2), "build dictionary")?;
                let mut entries: Vec<(Value, Value)> = Vec::with_capacity(count);

                for pair in values.chunks_exact(2) {
                    if let Some((_, existing_value)) =
                        entries.iter_mut().find(|(key, _)| key == &pair[0])
                    {
                        *existing_value = pair[1].clone();
                    } else {
                        entries.push((pair[0].clone(), pair[1].clone()));
                    }
                }

                self.stack.push(Value::Dictionary(entries));
            }

            Instruction::IndexGet => {
                let index = self.pop("index collection")?;
                let collection = self.pop("index collection")?;
                self.stack
                    .push(self.read_module_index(&collection, &index)?);
            }

            Instruction::IndexSet { name, index_count } => {
                if index_count == 0 {
                    return Err(VmError::new(
                        "Index assignment requires at least one index.",
                    ));
                }

                let value = self.pop("set collection index")?;
                let indices = self.pop_many(index_count, "set collection index")?;
                let collection = self.load_variable(&name)?;

                match collection {
                    Value::ModuleReference(key) => {
                        if indices.len() != 1 {
                            return Err(VmError::new(
                                "Module member assignment requires exactly one index.",
                            ));
                        }
                        let Value::String(member) = &indices[0] else {
                            return Err(VmError::new("Module member names must be strings."));
                        };
                        let path = PathBuf::from(key.clone());
                        let mut cache = self
                            .source_cache
                            .lock()
                            .map_err(|_| VmError::new("Module cache is unavailable."))?;
                        let Some(ModuleState::Ready(source)) = cache.get_mut(&path) else {
                            return Err(VmError::new(format!(
                                "Module '{}' is not initialized.",
                                key
                            )));
                        };
                        source.globals.insert(member.clone(), value.clone());
                        source.exports.insert(member.clone(), value);
                    }
                    collection => {
                        let collection = write_index_path(collection, &indices, value)?;
                        self.store_variable(name, collection);
                    }
                }
            }

            Instruction::IndexCompoundSet {
                name,
                index_count,
                operator,
            } => {
                if index_count == 0 {
                    return Err(VmError::new(
                        "Index assignment requires at least one index.",
                    ));
                }

                let right = self.pop("update collection index")?;
                let indices = self.pop_many(index_count, "update collection index")?;

                let collection = self.load_variable(&name)?;
                let old_value = read_index_path(&collection, &indices)?;

                let operator = match operator {
                    IndexCompoundOperator::Add => BinaryOperator::Add,
                    IndexCompoundOperator::Subtract => BinaryOperator::Subtract,
                    IndexCompoundOperator::Multiply => BinaryOperator::Multiply,
                    IndexCompoundOperator::Divide => BinaryOperator::Divide,
                    IndexCompoundOperator::Modulo => BinaryOperator::Modulo,
                    IndexCompoundOperator::Power => BinaryOperator::Power,
                };

                let value = apply_binary(operator, old_value, right)
                    .map_err(|error| VmError::new(error.to_string()))?;

                let collection = write_index_path(collection, &indices, value)?;
                self.store_variable(name, collection);
            }

            Instruction::Unpack(count) => {
                let value = self.pop("unpack values")?;

                let Value::List(values) = value else {
                    return Err(VmError::new(
                        "Multiple assignment requires a list or multiple return value.",
                    ));
                };

                if values.len() != count {
                    return Err(VmError::new(format!(
                        "Cannot unpack {} values into {} variables.",
                        values.len(),
                        count
                    )));
                }

                self.stack.extend(values.into_iter().rev());
            }

            Instruction::Pop => {
                self.pop("pop")?;
            }

            Instruction::Duplicate => {
                let value = self
                    .stack
                    .last()
                    .cloned()
                    .ok_or_else(|| VmError::new("Operand stack underflow during duplicate."))?;

                self.stack.push(value);
            }

            Instruction::Swap => {
                if self.stack.len() < 2 {
                    return Err(VmError::new("Operand stack underflow during swap."));
                }

                let length = self.stack.len();
                self.stack.swap(length - 1, length - 2);
            }

            Instruction::HasLocal(name) => {
                let exists = self
                    .locals
                    .last()
                    .map(|locals| locals.lock().unwrap().contains_key(&name))
                    .unwrap_or(false);
                self.stack.push(Value::Bool(exists));
            }

            Instruction::Print { argument_count } => {
                let arguments = self.pop_many(argument_count, "print")?;

                self.output.push(
                    arguments
                        .iter()
                        .map(format_print_value)
                        .collect::<Vec<_>>()
                        .join(" "),
                );

                self.stack.push(Value::None);
            }

            Instruction::ImportModule(name) => {
                self.import_module(&name, None)?;
            }

            Instruction::ImportItem { module, item } => {
                self.import_items(&module, &[(item, None)])?;
            }

            Instruction::ImportModuleAs { module, alias } => {
                self.import_module(&module, Some(&alias))?
            }
            Instruction::ImportItems { module, items } => self.import_items(&module, &items)?,
            Instruction::StoreModuleMember { module, member } => {
                let value = self.pop("assign module member")?;
                let Some(Value::ModuleReference(key)) = self.lookup_variable(&module) else {
                    return Err(VmError::new(format!(
                        "'{}' is not a source module namespace.",
                        module
                    )));
                };
                let path = PathBuf::from(&key);
                let mut cache = self
                    .source_cache
                    .lock()
                    .map_err(|_| VmError::new("Module cache is unavailable."))?;
                let Some(ModuleState::Ready(source)) = cache.get_mut(&path) else {
                    return Err(VmError::new(format!(
                        "Module '{}' is not initialized.",
                        key
                    )));
                };
                source.globals.insert(member.clone(), value.clone());
                source.exports.insert(member, value);
            }

            Instruction::Stop => self.halted = true,
        }

        Ok(())
    }

    fn import_module(&mut self, name: &str, alias: Option<&str>) -> Result<(), VmError> {
        if let Some(exports) = self.modules.get(name).cloned() {
            for value in exports.values() {
                value.validate_finite().map_err(VmError::new)?;
            }
            let entries = exports
                .into_iter()
                .map(|(key, value)| (Value::String(key), value))
                .collect();
            self.store_import(
                alias.unwrap_or(name).to_string(),
                Value::Dictionary(entries),
            );
            return Ok(());
        }
        let module = self.load_source_module(name)?;
        let module_key = module.path.to_string_lossy().into_owned();
        let binding = alias
            .map(str::to_owned)
            .or_else(|| {
                module
                    .path
                    .file_stem()
                    .map(|n| n.to_string_lossy().into_owned())
            })
            .unwrap_or_else(|| name.to_string());
        self.store_import(binding, Value::ModuleReference(module_key));
        Ok(())
    }

    fn import_items(
        &mut self,
        module_name: &str,
        items: &[(String, Option<String>)],
    ) -> Result<(), VmError> {
        let builtin = self.modules.get(module_name).cloned();
        if builtin.is_none() && self.is_module_directory(module_name) {
            for (file, alias) in items {
                let path = format!("{}.{}", module_name, file);
                self.import_module(&path, alias.as_deref().or(Some(file)))?;
            }
            return Ok(());
        }
        let source = if builtin.is_none() {
            Some(self.load_source_module(module_name)?)
        } else {
            None
        };
        let mut bindings = HashSet::new();
        for (item, alias) in items {
            let binding = alias.as_deref().unwrap_or(item);
            if !bindings.insert(binding.to_string()) {
                return Err(VmError::new(format!(
                    "ImportError: duplicate imported name '{}'.",
                    binding
                )));
            }
            let value = if let Some(exports) = &builtin {
                exports.get(item).cloned()
            } else {
                source
                    .as_ref()
                    .and_then(|module| module.exports.get(item).cloned())
            };
            let value = value.ok_or_else(|| {
                VmError::new(format!(
                    "ImportError: {} does not export '{}'.",
                    module_name, item
                ))
            })?;
            value.validate_finite().map_err(VmError::new)?;
            self.store_import(binding.to_string(), value);
        }
        Ok(())
    }

    fn is_module_directory(&self, module_name: &str) -> bool {
        let without_extension = module_name.strip_suffix(".nova").unwrap_or(module_name);
        let relative = without_extension.replace('.', std::path::MAIN_SEPARATOR_STR);
        let path = PathBuf::from(relative);
        if path.is_absolute() {
            return false;
        }
        let base = self
            .current_file
            .as_ref()
            .and_then(|file| file.parent())
            .or(self.project_root.as_deref())
            .unwrap_or_else(|| Path::new("."));
        base.join(path).is_dir()
    }

    fn resolve_source_path(&self, module_name: &str) -> Result<PathBuf, VmError> {
        let without_extension = module_name.strip_suffix(".nova").unwrap_or(module_name);
        let relative = without_extension.replace('.', std::path::MAIN_SEPARATOR_STR);
        let path = PathBuf::from(&relative);
        if path.is_absolute()
            || path.components().any(|part| {
                matches!(
                    part,
                    std::path::Component::ParentDir | std::path::Component::Prefix(_)
                )
            })
        {
            return Err(VmError::new(format!(
                "ImportError: invalid module path '{}'.",
                module_name
            )));
        }
        let base = self
            .current_file
            .as_ref()
            .and_then(|file| file.parent())
            .or(self.project_root.as_deref())
            .unwrap_or_else(|| Path::new("."));
        let unresolved = base.join(path).with_extension("nova");
        let canonical = fs::canonicalize(&unresolved).map_err(|_| {
            VmError::new(format!(
                "ImportError: Unknown module '{}' could not be found. Searched: {}",
                module_name,
                unresolved.display()
            ))
        })?;
        let root = self
            .project_root
            .as_ref()
            .map(|root| fs::canonicalize(root).unwrap_or_else(|_| root.clone()))
            .unwrap_or_else(|| fs::canonicalize(".").unwrap_or_else(|_| PathBuf::from(".")));
        if !canonical.starts_with(&root) {
            return Err(VmError::new(format!(
                "ImportError: module '{}' resolves outside project directory '{}'.",
                module_name,
                root.display()
            )));
        }
        Ok(canonical)
    }

    fn load_source_module(&mut self, name: &str) -> Result<SourceModule, VmError> {
        let path = self.resolve_source_path(name)?;
        if let Some(state) = self
            .source_cache
            .lock()
            .map_err(|_| VmError::new("Module cache is unavailable."))?
            .get(&path)
            .cloned()
        {
            return match state {
                ModuleState::Ready(module) => Ok(module),
                ModuleState::Initializing => {
                    let mut chain = self
                        .import_chain
                        .lock()
                        .map_err(|_| VmError::new("Import chain is unavailable."))?
                        .iter()
                        .map(|p| p.display().to_string())
                        .collect::<Vec<_>>();
                    chain.push(path.display().to_string());
                    Err(VmError::new(format!(
                        "ImportError: circular import detected: {}",
                        chain.join(" -> ")
                    )))
                }
            };
        }
        self.source_cache
            .lock()
            .map_err(|_| VmError::new("Module cache is unavailable."))?
            .insert(path.clone(), ModuleState::Initializing);
        self.import_chain
            .lock()
            .map_err(|_| VmError::new("Import chain is unavailable."))?
            .push(path.clone());
        let result = (|| {
            let source = fs::read_to_string(&path).map_err(|error| {
                VmError::new(format!(
                    "ImportError: cannot read '{}': {}",
                    path.display(),
                    error
                ))
            })?;
            let tokens = crate::lexer::Lexer::new(&source)
                .tokenize()
                .map_err(|error| VmError::new(format!("{}: Lexer: {}", path.display(), error)))?;
            let program = crate::parser::Parser::new(tokens)
                .parse()
                .map_err(|error| VmError::new(format!("{}: Parser: {}", path.display(), error)))?;
            let chunk = crate::compiler::compile(&program).map_err(|error| {
                VmError::new(format!("{}: Compiler: {}", path.display(), error))
            })?;
            let mut child = Vm::with_source_path_optional(chunk.clone(), Some(path.clone()));
            child.project_root = self.project_root.clone();
            child.source_cache = self.source_cache.clone();
            child.import_chain = self.import_chain.clone();
            child
                .run()
                .map_err(|error| VmError::new(format!("{}: {}", path.display(), error)))?;
            self.output.extend(child.output);
            let mut exports = HashMap::new();
            for (key, value) in &child.globals {
                if !child.imported_names.contains(key) {
                    exports.insert(key.clone(), value.clone());
                }
            }
            let module_key = path.to_string_lossy().into_owned();
            for function in child.functions.keys() {
                exports.insert(
                    function.clone(),
                    Value::SourceFunction {
                        module: module_key.clone(),
                        name: function.clone(),
                    },
                );
            }
            Ok(SourceModule {
                path: path.clone(),
                chunk,
                globals: child.globals,
                imported_names: child.imported_names,
                functions: child.functions,
                exports,
            })
        })();
        if let Ok(mut chain) = self.import_chain.lock() {
            let _ = chain.pop();
        }
        match result {
            Ok(module) => {
                self.source_cache
                    .lock()
                    .map_err(|_| VmError::new("Module cache is unavailable."))?
                    .insert(path, ModuleState::Ready(module.clone()));
                Ok(module)
            }
            Err(error) => {
                if let Ok(mut cache) = self.source_cache.lock() {
                    cache.remove(&path);
                }
                Err(error)
            }
        }
    }

    fn read_module_index(&self, collection: &Value, index: &Value) -> Result<Value, VmError> {
        if let (
            Value::Instance {
                class_name,
                attributes,
            },
            Value::String(attr),
        ) = (collection, index)
        {
            // Instance attributes take precedence over class attributes/methods.
            if let Some((_, value)) = attributes
                .lock()
                .unwrap()
                .iter()
                .rev()
                .find(|(key, _)| key == attr)
            {
                return Ok(value.clone());
            }

            let class = self
                .classes
                .get(class_name)
                .ok_or_else(|| VmError::new(format!("Unknown class '{}'.", class_name)))?;

            if let Some(value) = class.attributes.get(attr) {
                return Ok(value.clone());
            }

            if let Some(Value::SourceFunction { .. }) = class.methods.get(attr) {
                return Ok(Value::BoundMethod {
                    instance: Box::new(Value::Instance {
                        class_name: class_name.clone(),
                        attributes: attributes.clone(),
                    }),
                    class_name: class_name.clone(),
                    method_name: attr.clone(),
                });
            }

            return Err(VmError::new(format!(
                "Instance of '{}' has no attribute '{}'.",
                class_name, attr
            )));
        }

        if let (Value::ModuleReference(key), Value::String(name)) = (collection, index) {
            let path = PathBuf::from(key);
            if let Some(ModuleState::Ready(module)) = self
                .source_cache
                .lock()
                .map_err(|_| VmError::new("Module cache is unavailable."))?
                .get(&path)
            {
                return module.exports.get(name).cloned().ok_or_else(|| {
                    VmError::new(format!("Module '{}' does not export '{}'.", key, name))
                });
            }
        }

        read_index(collection, index)
    }

    fn call_source_function(
        &mut self,
        module_key: &str,
        name: &str,
        arguments: Vec<Value>,
    ) -> Result<(), VmError> {
        let path = PathBuf::from(module_key);
        let module = match self
            .source_cache
            .lock()
            .map_err(|_| VmError::new("Module cache is unavailable."))?
            .get(&path)
            .cloned()
        {
            Some(ModuleState::Ready(module)) => module,
            _ => {
                return Err(VmError::new(format!(
                    "Imported module '{}' is not initialized.",
                    module_key
                )));
            }
        };
        let function = module.functions.get(name).cloned().ok_or_else(|| {
            VmError::new(format!(
                "Module '{}' has no function '{}'.",
                module_key, name
            ))
        })?;
        if function.parameters.len() != arguments.len() {
            return Err(VmError::new(format!(
                "Function '{}' expects {} arguments but received {}.",
                name,
                function.parameters.len(),
                arguments.len()
            ))
            .with_category("arity_mismatch"));
        }
        let mut child =
            Vm::with_source_path_optional(module.chunk.clone(), Some(module.path.clone()));
        child.project_root = self.project_root.clone();
        child.source_cache = self.source_cache.clone();
        child.import_chain = self.import_chain.clone();
        child.globals = module.globals.clone();
        child.imported_names = module.imported_names.clone();
        // A module function reads the top-level variables of the module in
        // which it is defined (the child VM's globals), never another module's.
        // Assignments inside the function stay local.
        child.functions = module.functions.clone();
        child.ip = function.entry_point;
        child.single_call = true;
        child.call_frames.push(CallFrame {
            return_ip: function.end_point,
            stack_base: 0,
            loop_base: 0,
            end_point: function.end_point,
            ui_callback: false,
            constructor_instance: None,
            closure_env: None,
        });
        child.locals.push(Arc::new(Mutex::new(
            function.parameters.into_iter().zip(arguments).collect(),
        )));
        child.run()?;
        let value = child.stack.pop().unwrap_or(Value::None);
        self.output.extend(child.output);
        if let Ok(mut cache) = self.source_cache.lock() {
            if let Some(ModuleState::Ready(current)) = cache.get_mut(&path) {
                current.globals = child.globals;
                current.imported_names = child.imported_names;
                current.exports.extend(
                    current
                        .globals
                        .iter()
                        .filter(|(key, _)| !current.imported_names.contains(*key))
                        .map(|(key, value)| (key.clone(), value.clone())),
                );
            }
        }
        self.stack.push(value);
        Ok(())
    }

    fn binary(&mut self, operator: BinaryOperator) -> Result<(), VmError> {
        let right = self.pop("binary operation")?;
        let left = self.pop("binary operation")?;
        let right_is_zero = matches!(&right, Value::Int(0) | Value::Float(0.0));
        let result = apply_binary(operator, left, right).map_err(|error| {
            let category = match operator {
                BinaryOperator::Divide if right_is_zero => "division_by_zero",
                BinaryOperator::Modulo if right_is_zero => "modulo_by_zero",
                _ => "type_error",
            };
            VmError::new(error.to_string()).with_category(category)
        })?;

        self.stack.push(result);
        Ok(())
    }

    fn unary(&mut self, operator: UnaryOperator) -> Result<(), VmError> {
        let value = self.pop("unary operation")?;

        let result =
            apply_unary(operator, value).map_err(|error| VmError::new(error.to_string()))?;

        self.stack.push(result);
        Ok(())
    }

    fn call_function(&mut self, name: &str, argument_count: usize) -> Result<(), VmError> {
        let arguments = self.pop_many(argument_count, "function call")?;

        // 1. A source function defined in this program (including class methods
        //    invoked by their mangled name).
        if let Some(function) = self.functions.get(name).cloned() {
            return self.enter_function(&function, arguments, None, name);
        }

        // 2. Dotted call: `obj.method(args)` or `module.func(args)`.
        //    The receiver was prepended as the first argument by the compiler.
        if let Some((receiver, method_name)) = name.split_once('.') {
            let mut receiver_value = self.lookup_variable(receiver);

            // Check if receiver is an instance
            if let Some(Value::Instance { class_name, .. }) = &receiver_value {
                let class_name = class_name.clone();
                let instance_value = receiver_value.take().unwrap();
                let method_args = arguments[1..].to_vec();
                return self.call_method(&class_name, method_name, instance_value, method_args);
            }

            // Check if receiver is a module dictionary
            if let Some(Value::Dictionary(exports)) = receiver_value {
                if let Some(Value::SourceFunction { module, name }) =
                    dictionary_get_string(&exports, method_name)
                {
                    // Module function call: drop the receiver (first argument)
                    let func_args = arguments[1..].to_vec();
                    return self.call_source_function(module, name, func_args);
                }
                if let Some(Value::NativeFunction(function)) =
                    dictionary_get_string(&exports, method_name)
                {
                    let call_args = self.prepare_call_args(name, &arguments);
                    let value = if function.module == "UI" {
                        let arities: HashMap<_, _> = self
                            .functions
                            .iter()
                            .map(|(name, function)| (name.clone(), function.parameters.len()))
                            .collect();

                        self.ui
                            .call(function, &call_args, |callback| {
                                arities.get(callback).copied()
                            })
                            .map_err(VmError::new)?
                    } else if function.module == "Draw" {
                        self.ui
                            .draw_call(&function.name, &call_args)
                            .map_err(VmError::new)?
                    } else {
                        crate::stdlib::call(function, &call_args).map_err(VmError::new)?
                    };
                    self.stack.push(value);
                    return Ok(());
                }
                // If not found in this module dictionary, fall through to other handlers
            }
        }

        // 3. Native function (possibly stored in a variable or reached through a
        //    module namespace).
        if let Some(native) = self.resolve_native_function(name) {
            let call_args = self.prepare_call_args(name, &arguments);

            let value = if native.module == "UI" {
                let arities: HashMap<_, _> = self
                    .functions
                    .iter()
                    .map(|(name, function)| (name.clone(), function.parameters.len()))
                    .collect();

                self.ui
                    .call(&native, &call_args, |callback| {
                        arities.get(callback).copied()
                    })
                    .map_err(VmError::new)?
            } else if native.module == "Draw" {
                self.ui
                    .draw_call(&native.name, &call_args)
                    .map_err(VmError::new)?
            } else {
                crate::stdlib::call(&native, &call_args).map_err(VmError::new)?
            };

            self.stack.push(value);
            return Ok(());
        }

        // 4. Imported module source function.
        if let Some((module_key, function_name)) = self.resolve_source_function(name) {
            // For module function calls (module.func), the first argument is the module,
            // which should not be passed to the function. For direct function calls
            // (imported functions), all arguments are passed as-is.
            let func_args = if name.contains('.') {
                arguments[1..].to_vec()
            } else {
                arguments
            };
            return self.call_source_function(&module_key, &function_name, func_args);
        }

        // 5. Built-in conversion functions.
        if matches!(name, "int" | "float" | "str" | "bool" | "len") {
            return self.call_builtin(name, &arguments);
        }

        // 6. Fallback: a variable holding a callable value (class, bound method,
        //    source function, or native function).
        if let Some(callee) = self.lookup_variable(name) {
            return self.call_callable_value(callee, arguments);
        }

        Err(VmError::new(format!("Undefined function '{}'.", name))
            .with_category("undefined_function"))
    }

    /// Enters a source function, pushing a new call frame and jumping to its
    /// entry point. `constructor_instance` is used for class constructors so
    /// that `perform_return` yields the new instance instead of the
    /// constructor's own return value.
    fn enter_function(
        &mut self,
        function: &Function,
        arguments: Vec<Value>,
        constructor_instance: Option<Value>,
        name: &str,
    ) -> Result<(), VmError> {
        // Strict arity check. Default parameter values are filled in by the
        // compiler at each call site (including constructor calls) before
        // reaching the VM, so the VM always receives the full argument count.
        if function.parameters.len() != arguments.len() {
            return Err(VmError::new(format!(
                "Function '{}' expects {} arguments but received {}.",
                name,
                function.parameters.len(),
                arguments.len()
            )));
        }

        let stack_base = self.stack.len();
        let locals = Arc::new(Mutex::new(
            function.parameters.iter().cloned().zip(arguments).collect(),
        ));

        self.call_frames.push(CallFrame {
            return_ip: self.ip,
            stack_base,
            loop_base: self.loops.len(),
            end_point: function.end_point,
            ui_callback: false,
            constructor_instance,
            closure_env: None,
        });

        self.locals.push(locals);
        self.ip = function.entry_point;

        Ok(())
    }

    /// Enters a closure, sharing its captured environment for lexical variable
    /// capture and mutation. The previous closure environment is saved on the
    /// call frame and restored when the closure returns (nested closures).
    fn enter_closure(
        &mut self,
        function: &Function,
        captured: Arc<Mutex<HashMap<String, Value>>>,
        arguments: Vec<Value>,
        name: &str,
    ) -> Result<(), VmError> {
        if function.parameters.len() != arguments.len() {
            return Err(VmError::new(format!(
                "Function '{}' expects {} arguments but received {}.",
                name,
                function.parameters.len(),
                arguments.len()
            )));
        }

        let previous_closure_env = self.closure_env.take();
        self.closure_env = Some(captured.clone());

        let stack_base = self.stack.len();
        let captured = captured.lock().unwrap().clone();
        let mut locals = captured;
        for (param, arg) in function.parameters.iter().zip(arguments) {
            locals.insert(param.clone(), arg);
        }
        // Remaining parameters without arguments will be handled by prologue.
        let locals = Arc::new(Mutex::new(locals));

        self.call_frames.push(CallFrame {
            return_ip: self.ip,
            stack_base,
            loop_base: self.loops.len(),
            end_point: function.end_point,
            ui_callback: false,
            constructor_instance: None,
            closure_env: previous_closure_env,
        });

        self.locals.push(locals);
        self.ip = function.entry_point;

        Ok(())
    }

    /// Calls a callable value held on the stack (e.g. a class, bound method, or
    /// function stored in a variable).
    fn call_callable_value(&mut self, callee: Value, arguments: Vec<Value>) -> Result<(), VmError> {
        match callee {
            Value::NativeFunction(native) => {
                let value = crate::stdlib::call(&native, &arguments).map_err(VmError::new)?;
                self.stack.push(value);
                Ok(())
            }
            Value::SourceFunction { name, .. } => {
                let function = self
                    .functions
                    .get(&name)
                    .cloned()
                    .ok_or_else(|| VmError::new(format!("Undefined function '{}'.", name)))?;
                self.enter_function(&function, arguments, None, &name)
            }
            Value::BoundMethod {
                instance,
                class_name,
                method_name,
            } => {
                let instance = *instance;
                let mut all_args = vec![instance.clone()];
                all_args.extend(arguments);
                self.call_method(&class_name, &method_name, instance, all_args[1..].to_vec())
            }
            Value::ClassReference(class_name) => self.instantiate_class(&class_name, arguments),
            Value::Closure { function, captured } => {
                self.enter_closure(&function, captured, arguments, "<closure>")
            }
            other => Err(VmError::new(format!(
                "Value of type '{}' is not callable.",
                other.type_name()
            ))
            .with_category("undefined_function")),
        }
    }

    /// Invokes a method on an instance, automatically passing the instance as
    /// `self`.
    fn call_method(
        &mut self,
        class_name: &str,
        method_name: &str,
        instance: Value,
        method_args: Vec<Value>,
    ) -> Result<(), VmError> {
        let class = self
            .classes
            .get(class_name)
            .ok_or_else(|| VmError::new(format!("Unknown class '{}'.", class_name)))?;
        let method = class.methods.get(method_name).ok_or_else(|| {
            VmError::new(format!(
                "Class '{}' has no method '{}'.",
                class_name, method_name
            ))
        })?;
        let Value::SourceFunction { name: mangled, .. } = method else {
            return Err(VmError::new(format!("'{}' is not a method.", method_name)));
        };
        let function = self
            .functions
            .get(mangled)
            .cloned()
            .ok_or_else(|| VmError::new(format!("Method '{}' is not defined.", method_name)))?;

        let mut all_args = vec![instance];
        all_args.extend(method_args);
        self.enter_function(&function, all_args, None, method_name)
    }

    /// Instantiates a class, running its `init` constructor if one exists.
    fn instantiate_class(
        &mut self,
        class_name: &str,
        arguments: Vec<Value>,
    ) -> Result<(), VmError> {
        let class = self
            .classes
            .get(class_name)
            .cloned()
            .ok_or_else(|| VmError::new(format!("Unknown class '{}'.", class_name)))?;

        let attributes = Arc::new(Mutex::new(Vec::new()));
        for (key, value) in &class.attributes {
            attributes
                .lock()
                .unwrap()
                .push((key.clone(), value.clone()));
        }
        let instance = Value::Instance {
            class_name: class_name.to_string(),
            attributes,
        };

        // Run the `init` constructor, if defined, passing the new instance as
        // `self`. The constructed instance (not the constructor's return value)
        // is the result of the instantiation expression.
        if let Some(init_mangled) = class.methods.get("init").and_then(|value| match value {
            Value::SourceFunction { name, .. } => Some(name.clone()),
            _ => None,
        }) {
            if let Some(function) = self.functions.get(&init_mangled).cloned() {
                let mut all_args = vec![instance.clone()];
                all_args.extend(arguments);
                return self.enter_function(&function, all_args, Some(instance.clone()), "init");
            }
        }

        self.stack.push(instance);
        Ok(())
    }

    fn resolve_native_function(&self, name: &str) -> Option<NativeFunction> {
        if let Some(Value::NativeFunction(function)) = self.lookup_variable(name) {
            return Some(function.clone());
        }

        let (module_name, mut path) = name.split_once('.')?;
        let mut current = self.lookup_variable(module_name)?;
        loop {
            let Value::Dictionary(exports) = current else {
                return None;
            };
            if let Some(Value::NativeFunction(function)) = dictionary_get_string(&exports, path) {
                return Some(function.clone());
            }
            let (segment, rest) = path.split_once('.')?;
            current = dictionary_get_string(&exports, segment)?.clone();
            path = rest;
        }
    }

    fn resolve_source_function(&self, name: &str) -> Option<(String, String)> {
        if let Some(Value::SourceFunction { module, name }) = self.lookup_variable(name) {
            return Some((module.clone(), name.clone()));
        }
        let (module_name, item_name) = name.split_once('.')?;
        let Value::ModuleReference(module_key) = self.lookup_variable(module_name)? else {
            return None;
        };
        let module_key_clone = module_key.clone();
        let path = PathBuf::from(module_key);
        let cache = self.source_cache.lock().ok()?;
        let Some(ModuleState::Ready(module)) = cache.get(&path) else {
            return None;
        };
        matches!(
            module.exports.get(item_name),
            Some(Value::SourceFunction { .. })
        )
        .then(|| (module_key_clone, item_name.to_string()))
    }

    fn call_builtin(&mut self, name: &str, arguments: &[Value]) -> Result<(), VmError> {
        if !matches!(name, "int" | "float" | "str" | "bool" | "len") {
            return Err(VmError::new(format!("Undefined function '{}'.", name))
                .with_category("undefined_function"));
        }

        if arguments.len() != 1 {
            return Err(VmError::new(format!(
                "Function '{}' expects 1 argument but received {}.",
                name,
                arguments.len()
            )));
        }

        let value = &arguments[0];

        let converted = match name {
            "int" => Value::Int(value.to_int().map_err(VmError::new)?),
            "float" => Value::Float(value.to_float().map_err(VmError::new)?),
            "str" => Value::String(value.to_string_value()),
            "bool" => Value::Bool(value.to_bool().map_err(VmError::new)?),
            "len" => {
                let length = match &value {
                    Value::String(text) => text.chars().count(),
                    Value::List(items) => items.len(),
                    Value::Dictionary(items) => items.len(),
                    other => {
                        return Err(VmError::new(format!(
                            "len() does not support {} values.",
                            other.type_name()
                        )));
                    }
                };
                Value::Int(
                    i64::try_from(length)
                        .map_err(|_| VmError::new("len() result is too large."))?,
                )
            }
            _ => unreachable!(),
        };

        self.stack.push(converted);
        Ok(())
    }

    /// Dotted calls pass the receiver expression as the first argument. When the
    /// receiver is a module (a builtin module dictionary or a source module
    /// reference) the call is really `module.function(...)` and the receiver is
    /// dropped; when it is a plain object the call is a bound method and the
    /// receiver stays as the first argument the function receives.
    fn prepare_call_args(&self, name: &str, arguments: &[Value]) -> Vec<Value> {
        if !name.contains('.') {
            return arguments.to_vec();
        }
        let receiver_path = name
            .rsplit_once('.')
            .map(|(receiver, _)| receiver)
            .unwrap_or(name);
        if crate::stdlib::is_builtin_module_path(receiver_path) {
            // The parser did not prepend a receiver for builtin module calls;
            // every argument is a real argument.
            return arguments.to_vec();
        }
        // The parser prepended the receiver as the first argument. Drop it when
        // it is a module alias/source reference; otherwise it is a real object
        // and the call is a bound method that receives the object.
        if let Some(receiver) = arguments.first()
            && self.is_module_value(receiver)
        {
            return arguments[1..].to_vec();
        }
        arguments.to_vec()
    }

    fn is_module_value(&self, value: &Value) -> bool {
        match value {
            Value::ModuleReference(_) => true,
            Value::Dictionary(_) => {
                if Self::builtin_module_values()
                    .iter()
                    .any(|module| module == value)
                {
                    return true;
                }
                // Top-level registered module (e.g. a test/demo namespace).
                if self.modules.values().any(|exports| {
                    let dict: Value = Value::Dictionary(
                        exports
                            .iter()
                            .map(|(key, item)| (Value::String(key.clone()), item.clone()))
                            .collect(),
                    );
                    dict == *value
                }) {
                    return true;
                }
                // A function-only namespace dictionary (every entry is a
                // callable or a nested module dictionary). Data-bearing
                // objects such as a process handle dictionary are not shaped
                // this way and remain bound-method receivers.
                Self::is_module_shaped(value)
            }
            _ => false,
        }
    }

    fn is_module_shaped(value: &Value) -> bool {
        let Value::Dictionary(entries) = value else {
            return false;
        };
        entries.iter().all(|(_, item)| {
            matches!(
                item,
                Value::NativeFunction(_) | Value::SourceFunction { .. } | Value::Dictionary(_)
            )
        })
    }

    fn builtin_module_values() -> &'static [Value] {
        static MODULES: std::sync::OnceLock<Vec<Value>> = std::sync::OnceLock::new();
        MODULES.get_or_init(|| {
            let mut values = Vec::new();
            Self::collect_builtin_modules(&crate::stdlib::builtin_modules(), &mut values);
            values
        })
    }

    /// Collects every builtin module dictionary, including nested ones such as
    /// `Windows.Process`, so dotted calls through a sub-module strip their
    /// receiver just like top-level module calls do.
    fn collect_builtin_modules(
        modules: &std::collections::HashMap<String, std::collections::HashMap<String, Value>>,
        out: &mut Vec<Value>,
    ) {
        for exports in modules.values() {
            Self::collect_module_exports(exports, out);
        }
    }

    fn collect_module_exports(
        exports: &std::collections::HashMap<String, Value>,
        out: &mut Vec<Value>,
    ) {
        let entries: Vec<(Value, Value)> = exports
            .iter()
            .map(|(key, value)| (Value::String(key.clone()), value.clone()))
            .collect();
        Self::collect_module_dictionary(&entries, out);
    }

    fn collect_module_dictionary(entries: &[(Value, Value)], out: &mut Vec<Value>) {
        out.push(Value::Dictionary(entries.to_vec()));
        for (_, value) in entries {
            if let Value::Dictionary(nested) = value
                && nested.iter().all(|(_, item)| {
                    matches!(
                        item,
                        Value::NativeFunction(_)
                            | Value::SourceFunction { .. }
                            | Value::Dictionary(_)
                    )
                })
            {
                Self::collect_module_dictionary(nested, out);
            }
        }
    }

    fn current_frame_id(&self) -> Option<usize> {
        if self.call_frames.is_empty() {
            None
        } else {
            Some(self.call_frames.len() - 1)
        }
    }

    fn frame_get(&self, call_frame: Option<usize>, name: &str) -> Option<Value> {
        match call_frame {
            Some(index) => self
                .locals
                .get(index)
                .and_then(|l| l.lock().unwrap().get(name).cloned()),
            None => self.globals.get(name).cloned(),
        }
    }

    fn frame_set(&mut self, call_frame: Option<usize>, name: &str, value: Value) {
        match call_frame {
            Some(index) => {
                if let Some(locals) = self.locals.get_mut(index) {
                    locals.lock().unwrap().insert(name.to_string(), value);
                } else {
                    self.globals.insert(name.to_string(), value);
                }
            }
            None => {
                self.globals.insert(name.to_string(), value);
            }
        }
    }

    fn frame_delete(&mut self, call_frame: Option<usize>, name: &str) {
        match call_frame {
            Some(index) => {
                if let Some(locals) = self.locals.get_mut(index) {
                    locals.lock().unwrap().remove(name);
                }
            }
            None => {
                self.globals.remove(name);
            }
        }
    }

    /// Finds the innermost active exception handler covering `ip` in `frame`.
    ///
    /// A handler is a candidate when it belongs to the current call frame and its
    /// phase is `Normal` (we are inside its try body) or `Catch` (we are inside
    /// one of its catch bodies). Handlers whose `phase` is `Finally` are skipped:
    /// their finally block is already running and must not be re-entered.
    ///
    /// The convergence point (start of the finally block, or the `TryEnd` when
    /// there is no finally) separates catch bodies from the finally block, so a
    /// handler in `Catch` phase only matches while the failing instruction is
    /// still inside a catch body.
    fn find_handler(&self, frame: Option<usize>, ip: usize) -> Option<usize> {
        self.handlers
            .iter()
            .enumerate()
            .rev() // innermost handler first
            .find_map(|(index, handler)| {
                if handler.call_frame != frame {
                    return None;
                }
                let meta = &self.chunk.handlers[handler.index];
                let convergence = meta.finally.unwrap_or_else(|| meta.after.saturating_sub(1));
                match handler.phase {
                    HandlerPhase::Normal => {
                        if handler.try_start <= ip && ip <= handler.try_end {
                            Some(index)
                        } else {
                            None
                        }
                    }
                    HandlerPhase::Catch => {
                        if ip < convergence {
                            Some(index)
                        } else {
                            None
                        }
                    }
                    HandlerPhase::Finally => Some(index),
                }
            })
    }

    /// Removes the handler frame with the given handler index (used by `TryEnd`
    /// and when abandoning a construct whose `TryEnd` will never execute).
    fn remove_handler(&mut self, index: usize) {
        if let Some(position) = self
            .handlers
            .iter()
            .position(|handler| handler.index == index)
        {
            self.handlers.remove(position);
        }
    }

    fn handle_error(&mut self, error: VmError, error_ip: usize) -> Result<(), VmError> {
        let mut error_ip = error_ip;

        loop {
            let frame = self.current_frame_id();

            let handler_index = match self.find_handler(frame, error_ip) {
                Some(index) => index,
                None => {
                    if self.unwind_one_caller() {
                        // The error crossed a function boundary: the ip relevant to
                        // the caller is the call-site instruction that invoked the
                        // callee, which `unwind_one_caller` already restored.
                        error_ip = self.ip;
                        continue;
                    }
                    return Err(error);
                }
            };

            let meta = &self.chunk.handlers[handler_index];
            let error_category = error.category();

            match self.handlers[handler_index].phase {
                HandlerPhase::Normal => {
                    // The error was raised inside the try body. Look for the first
                    // catch clause that matches the error category, then fall back
                    // to running the finally block (if any), then propagate.
                    if let Some(catch_pos) = meta.catches.iter().position(|catch| {
                        catch.category.is_none()
                            || catch.category.as_deref() == Some(error_category)
                    }) {
                        let catch_clause = meta.catches[catch_pos].clone();
                        self.enter_catch(handler_index, &catch_clause, error);
                        return Ok(());
                    }

                    if meta.finally.is_some() {
                        self.begin_finally_redispatch(handler_index, error, error_ip);
                        return Ok(());
                    }

                    // No matching catch and no finally: this construct cannot
                    // handle the error. Drop it and keep searching outward.
                    self.remove_handler(handler_index);
                    continue;
                }

                HandlerPhase::Catch => {
                    // The error was raised inside a catch body. The construct's
                    // finally (if any) must run before the error propagates outward.
                    if meta.finally.is_some() {
                        self.begin_finally_redispatch(handler_index, error, error_ip);
                        return Ok(());
                    }

                    self.remove_handler(handler_index);
                    continue;
                }

                HandlerPhase::Finally => {
                    // The error was raised inside a finally block. Abandon the rest
                    // of this finally and propagate outward.
                    self.remove_handler(handler_index);
                    continue;
                }
            }
        }
    }

    /// Enters the matching catch clause for `handler_index`. The catch variable
    /// (if any) is bound to a useful representation of the error, scoped to the
    /// catch block, and control jumps to the catch body.
    fn enter_catch(
        &mut self,
        handler_index: usize,
        catch_clause: &crate::bytecode::CatchCompiled,
        error: VmError,
    ) {
        let call_frame = self.handlers[handler_index].call_frame;

        if let Some(variable) = &catch_clause.variable {
            let previous = self.frame_get(call_frame, variable);
            self.frame_set(call_frame, variable, Value::String(error.message.clone()));
            self.handlers[handler_index].bound_variable = Some((variable.clone(), previous));
        }

        let stack_base = self.handlers[handler_index].stack_base;
        let locals_len = self.handlers[handler_index].locals_len;
        let loops_len = self.handlers[handler_index].loops_len;
        self.stack.truncate(stack_base);
        if self.locals.len() > locals_len {
            self.locals.truncate(locals_len);
        }
        if self.loops.len() > loops_len {
            self.loops.truncate(loops_len);
        }

        self.handlers[handler_index].phase = HandlerPhase::Catch;
        self.current_error = Some(error.clone());
        self.caught = true;
        self.ip = catch_clause.body;
    }

    /// Starts running the finally block of `handler_index` while an error is
    /// already propagating. Once the finally block finishes (`finish_finally`),
    /// the stored error is redispatched to an enclosing handler.
    fn begin_finally_redispatch(&mut self, handler_index: usize, error: VmError, error_ip: usize) {
        let finally_ip = self.chunk.handlers[handler_index]
            .finally
            .expect("finally required");

        self.handlers[handler_index].phase = HandlerPhase::Finally;
        self.current_error = Some(error.clone());
        self.caught = false;
        self.current_finally_handler = Some(handler_index);
        self.pending_redispatch = Some((error, error_ip));

        // Reset the stack/locals/loops to the state captured at TryBegin, since
        // control is leaving the protected region.
        let handler = &self.handlers[handler_index];
        self.stack.truncate(handler.stack_base);
        if self.locals.len() > handler.locals_len {
            self.locals.truncate(handler.locals_len);
        }
        if self.loops.len() > handler.loops_len {
            self.loops.truncate(handler.loops_len);
        }

        self.ip = finally_ip;
    }

    fn begin_pending_finally(&mut self, action: FinallyAction) -> bool {
        let frame = self.current_frame_id();
        let mut indices: Vec<usize> = self
            .handlers
            .iter()
            .enumerate()
            .filter(|(_, handler)| {
                handler.call_frame == frame && self.chunk.handlers[handler.index].finally.is_some()
            })
            .map(|(index, _)| index)
            .collect();
        if indices.is_empty() {
            return false;
        }
        indices.reverse(); // innermost first
        self.pending_finally = Some(PendingFinally {
            action,
            handlers: indices.clone(),
            next: 0,
            current: indices[0],
        });
        self.current_finally_handler = Some(indices[0]);
        self.ip = self.chunk.handlers[indices[0]]
            .finally
            .expect("finally required");
        true
    }

    fn finish_finally(&mut self) -> Result<(), VmError> {
        // An error was propagating through this finally block: once it finishes,
        // redispatch that error to an enclosing handler.
        if let Some((error, error_ip)) = self.pending_redispatch.take() {
            if let Some(index) = self.current_finally_handler.take() {
                // The construct's `TryEnd` will never execute, so drop the
                // handler frame here to avoid leaking handler state.
                self.remove_handler(index);
            }
            self.caught = false;
            self.current_error = None;
            return self.handle_error(error, error_ip);
        }

        // A return or break was deferred into this finally block: advance through
        // the active finally handlers in order, then perform the pending action.
        if let Some(pending) = self.pending_finally.as_mut() {
            if self.current_finally_handler == Some(pending.current) {
                pending.next += 1;
                if pending.next < pending.handlers.len() {
                    let next = pending.handlers[pending.next];
                    pending.current = next;
                    self.current_finally_handler = Some(next);
                    self.ip = self.chunk.handlers[next].finally.expect("finally required");
                    return Ok(());
                }
                let action = pending.action.clone();
                self.pending_finally = None;
                self.current_finally_handler = None;
                return match action {
                    FinallyAction::Return(values) => self.perform_return(values),
                    FinallyAction::Break(target) => self.perform_break(target),
                };
            }
        }

        // Normal completion of a finally block (try body or catch body completed
        // normally and jumped here). The error, if any, has been handled.
        if self.caught {
            self.current_error = None;
            self.caught = false;
        }
        Ok(())
    }

    fn unwind_one_caller(&mut self) -> bool {
        if self.call_frames.is_empty() {
            return false;
        }
        let callee = self.call_frames.len() - 1;
        let caller = if callee == 0 { None } else { Some(callee - 1) };
        let call_site = self.call_frames[callee].return_ip.saturating_sub(1);
        let caller_stack_base = match caller {
            Some(index) => self.call_frames[index].stack_base,
            None => 0,
        };

        self.call_frames.pop();
        let locals_len = caller.map(|index| index + 1).unwrap_or(0);
        if self.locals.len() > locals_len {
            self.locals.truncate(locals_len);
        }
        self.handlers
            .retain(|handler| handler.call_frame != Some(callee));
        self.stack.truncate(caller_stack_base);
        self.ip = call_site;
        true
    }

    fn perform_return(&mut self, values: Vec<Value>) -> Result<(), VmError> {
        let frame_index = self.call_frames.len().saturating_sub(1);
        let mut frame = self
            .call_frames
            .pop()
            .ok_or_else(|| VmError::new("'return' executed outside a function."))?;

        // Restore the closure environment that was active before this frame.
        let previous_closure_env = frame.closure_env.take();

        // For constructors, return the mutated `self` local rather than the
        // original `constructor_instance` snapshot, so attribute mutations
        // performed by `init` are reflected in the returned instance.
        let constructor_instance = if frame.constructor_instance.is_some() {
            self.locals
                .last()
                .and_then(|locals| locals.lock().unwrap().get("self").cloned())
        } else {
            None
        };

        self.locals
            .pop()
            .ok_or_else(|| VmError::new("Function local scope is missing."))?;
        self.closure_env = previous_closure_env;
        self.stack.truncate(frame.stack_base);
        let value = match constructor_instance {
            Some(instance) => instance,
            None => match frame.constructor_instance {
                Some(instance) => instance,
                None => match values.len() {
                    0 => Value::None,
                    1 => values.into_iter().next().unwrap(),
                    _ => Value::List(values),
                },
            },
        };
        if !frame.ui_callback {
            self.stack.push(value);
        }
        self.loops.truncate(frame.loop_base);
        self.ip = frame.return_ip;
        self.handlers
            .retain(|handler| handler.call_frame != Some(frame_index));
        if frame.ui_callback {
            self.halted = true;
        }
        if self.single_call && self.call_frames.is_empty() {
            self.halted = true;
        }
        Ok(())
    }

    fn perform_break(&mut self, target: usize) -> Result<(), VmError> {
        let loop_base = self.call_frames.last().map_or(0, |frame| frame.loop_base);
        if self.loops.len() <= loop_base {
            return Err(VmError::new("'break' has no active loop in this function."));
        }
        self.loops.pop();
        self.jump(target)
    }

    fn pop(&mut self, operation: &str) -> Result<Value, VmError> {
        self.stack
            .pop()
            .ok_or_else(|| VmError::new(format!("Operand stack underflow during {}.", operation)))
    }

    fn pop_many(&mut self, count: usize, operation: &str) -> Result<Vec<Value>, VmError> {
        if self.stack.len() < count {
            return Err(VmError::new(format!(
                "Operand stack underflow during {}.",
                operation
            )));
        }

        let start = self.stack.len() - count;
        Ok(self.stack.split_off(start))
    }

    fn pop_truthy(&mut self, operation: &str) -> Result<bool, VmError> {
        self.pop(operation)?.to_bool().map_err(VmError::new)
    }

    fn jump(&mut self, target: usize) -> Result<(), VmError> {
        if target >= self.chunk.instruction_count() {
            return Err(VmError::new(format!(
                "Jump target {} is outside the bytecode chunk.",
                target
            )));
        }

        self.ip = target;
        Ok(())
    }

    fn store_variable(&mut self, name: String, value: Value) {
        // If this is a captured closure variable, mutate the shared
        // environment so all closures sharing it see the change.
        if let Some(env) = &self.closure_env {
            let mut env = env.lock().unwrap();
            if let std::collections::hash_map::Entry::Occupied(mut entry) = env.entry(name.clone())
            {
                entry.insert(value);
                return;
            }
        }
        if let Some(locals) = self.locals.last_mut() {
            locals.lock().unwrap().insert(name, value);
        } else {
            // A normal top-level assignment shadows an imported binding,
            // matching the old single-namespace behavior.
            self.imported_names.remove(&name);
            self.globals.insert(name, value);
        }
    }

    fn store_import(&mut self, name: String, value: Value) {
        // Keep imports in the normal global namespace for compatibility with
        // Vm::globals(), but mark them separately so functions can see imports
        // without capturing ordinary global variables.
        self.imported_names.insert(name.clone());
        self.globals.insert(name, value);
    }

    fn lookup_variable(&self, name: &str) -> Option<Value> {
        if let Some(locals) = self.locals.last() {
            let locals = locals.lock().unwrap();
            if let Some(value) = locals.get(name) {
                return Some(value.clone());
            }
        }
        if let Some(env) = &self.closure_env {
            let env = env.lock().unwrap();
            if let Some(value) = env.get(name) {
                return Some(value.clone());
            }
        }
        // Functions can read the top-level variables of the module in which
        // they are defined (the entry module or an imported module). Other
        // modules' variables stay hidden unless accessed through a module
        // reference. Assignments inside a function create or update a local
        // binding instead of mutating the module namespace.
        if let Some(value) = self.globals.get(name) {
            return Some(value.clone());
        }
        None
    }

    fn load_variable(&self, name: &str) -> Result<Value, VmError> {
        self.lookup_variable(name).ok_or_else(|| {
            VmError::new(format!("Undefined variable '{}'.", name))
                .with_category("undefined_variable")
        })
    }

    fn delete_variable(&mut self, name: &str) -> Result<(), VmError> {
        let removed = if let Some(locals) = self.locals.last_mut() {
            locals.lock().unwrap().remove(name).is_some()
        } else if let Some(env) = &self.closure_env {
            env.lock().unwrap().remove(name).is_some()
        } else {
            self.imported_names.remove(name);
            self.globals.remove(name).is_some()
        };

        if removed {
            Ok(())
        } else {
            Err(VmError::new(format!("Undefined variable '{}'.", name)))
        }
    }

    fn current_loop_mut(&mut self) -> Result<&mut LoopEntry, VmError> {
        self.loops
            .last_mut()
            .ok_or_else(|| VmError::new("Loop instruction has no active loop."))
    }

    fn current_regular_loop_mut(&mut self) -> Result<&mut LoopFrame, VmError> {
        match self.current_loop_mut()? {
            LoopEntry::Regular(frame) => Ok(frame),
            LoopEntry::ForIn(_) => Err(VmError::new(
                "Expected a regular loop but found a for-in loop.",
            )),
        }
    }

    /// Creates an iterator from a value. Returns the iterator value.
    fn make_iterator(&self, value: Value) -> Result<Value, VmError> {
        match value {
            Value::List(items) => Ok(Value::ListIterator {
                list: items,
                index: 0,
            }),
            Value::Dictionary(dict) => {
                let keys: Vec<String> = dict
                    .iter()
                    .filter_map(|(k, _)| match k {
                        Value::String(s) => Some(s.clone()),
                        _ => None,
                    })
                    .collect();
                Ok(Value::DictIterator { keys, index: 0 })
            }
            Value::String(s) => Ok(Value::StringIterator {
                chars: s.chars().collect(),
                index: 0,
            }),
            _ => Err(VmError::new(format!(
                "Value of type '{}' is not iterable.",
                value.type_name()
            ))),
        }
    }
}

/// Gets the next item from an iterator. Returns Ok(Some(item)), Ok(None) if exhausted, or Err.
fn iterator_next(iterator: &mut Value) -> Result<Option<Value>, VmError> {
    match iterator {
        Value::ListIterator { list, index } => {
            if *index < list.len() {
                let item = list[*index].clone();
                *index += 1;
                Ok(Some(item))
            } else {
                Ok(None)
            }
        }
        Value::DictIterator { keys, index } => {
            if *index < keys.len() {
                let key = keys[*index].clone();
                *index += 1;
                Ok(Some(Value::String(key)))
            } else {
                Ok(None)
            }
        }
        Value::StringIterator { chars, index } => {
            if *index < chars.len() {
                let ch = chars[*index];
                *index += 1;
                Ok(Some(Value::String(ch.to_string())))
            } else {
                Ok(None)
            }
        }
        Value::RangeIterator { current, end, step } => {
            let step = *step;
            if (step > 0 && *current < *end) || (step < 0 && *current > *end) {
                let item = *current;
                *current = current
                    .checked_add(step)
                    .ok_or_else(|| VmError::new("Range iterator overflow."))?;
                Ok(Some(Value::Int(item)))
            } else {
                Ok(None)
            }
        }
        _ => Err(VmError::new("Invalid iterator type.")),
    }
}

fn dictionary_get_string<'a>(entries: &'a [(Value, Value)], key: &str) -> Option<&'a Value> {
    entries
        .iter()
        .rev()
        .find_map(|(entry_key, value)| match entry_key {
            Value::String(entry_key) if entry_key == key => Some(value),
            _ => None,
        })
}

fn format_print_value(value: &Value) -> String {
    match value {
        Value::List(values) if values.len() > 16 => {
            let first = values[..16]
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            format!("[{}]\n... {} more", first, values.len() - 16)
        }
        _ => value.to_string(),
    }
}

fn read_index_path(collection: &Value, indices: &[Value]) -> Result<Value, VmError> {
    let mut value = collection.clone();

    for index in indices {
        value = read_index(&value, index)?;
    }

    Ok(value)
}

fn write_index_path(
    collection: Value,
    indices: &[Value],
    replacement: Value,
) -> Result<Value, VmError> {
    let Some((index, remainder)) = indices.split_first() else {
        return Err(VmError::new(
            "Index assignment requires at least one index.",
        ));
    };

    if remainder.is_empty() {
        return write_index(collection, index, replacement);
    }

    let child = read_index(&collection, index)?;
    let updated_child = write_index_path(child, remainder, replacement)?;

    write_index(collection, index, updated_child)
}

fn read_index(collection: &Value, index: &Value) -> Result<Value, VmError> {
    match collection {
        Value::List(values) => {
            let position = list_position(index, values.len())?;
            Ok(values[position].clone())
        }

        Value::Dictionary(entries) => entries
            .iter()
            .rev()
            .find(|(key, _)| key == index)
            .map(|(_, value)| value.clone())
            .ok_or_else(|| VmError::new(format!("Dictionary has no key '{}'.", index))),

        value => Err(VmError::new(format!(
            "Cannot index a {} value.",
            value.type_name()
        ))),
    }
}

fn write_index(collection: Value, index: &Value, replacement: Value) -> Result<Value, VmError> {
    match collection {
        Value::List(mut values) => {
            let position = list_position(index, values.len())?;
            values[position] = replacement;
            Ok(Value::List(values))
        }

        Value::Dictionary(entries) => {
            let mut entries = normalize_dictionary(&entries);

            if let Some((_, value)) = entries.iter_mut().find(|(key, _)| key == index) {
                *value = replacement;
            } else {
                entries.push((index.clone(), replacement));
            }

            Ok(Value::Dictionary(entries))
        }

        Value::Instance {
            class_name,
            attributes,
        } => {
            let Value::String(attribute) = index else {
                return Err(VmError::new("Instance attributes must be set by name."));
            };
            attributes
                .lock()
                .unwrap()
                .retain(|(key, _)| key != attribute);
            attributes
                .lock()
                .unwrap()
                .push((attribute.clone(), replacement));
            Ok(Value::Instance {
                class_name,
                attributes,
            })
        }

        value => Err(VmError::new(format!(
            "Cannot assign an index of a {} value.",
            value.type_name()
        ))),
    }
}

fn list_position(index: &Value, length: usize) -> Result<usize, VmError> {
    let Value::Int(index) = index else {
        return Err(VmError::new(format!(
            "List indices must be Int values, received {}.",
            index.type_name()
        )));
    };

    if *index < 0 || *index as u128 >= length as u128 {
        return Err(VmError::new(format!(
            "List index {} is out of range for length {}.",
            index, length
        )));
    }

    Ok(*index as usize)
}

fn repeat_value(value: &Value, iterations: u64) -> Result<bool, VmError> {
    match value {
        Value::Bool(condition) => Ok(*condition),
        Value::Int(count) if *count >= 0 => Ok(iterations < *count as u64),
        Value::Int(_) => Err(VmError::new("Repeat count cannot be negative.")),

        Value::Float(count) => {
            let count = iteration_count(&Value::Float(*count), "Repeat count")?;
            Ok(iterations < count)
        }

        _ => Err(VmError::new(format!(
            "Repeat expression must be a number or Boolean, received {}.",
            value.type_name()
        ))),
    }
}

fn iteration_count(value: &Value, description: &str) -> Result<u64, VmError> {
    match value {
        Value::Int(count) if *count >= 0 => Ok(*count as u64),
        Value::Int(_) => Err(VmError::new(format!("{} cannot be negative.", description))),

        Value::Float(count)
            if count.is_finite()
                && *count >= 0.0
                && *count < 18_446_744_073_709_551_616.0
                && count.fract() == 0.0 =>
        {
            Ok(*count as u64)
        }

        Value::Float(_) => Err(VmError::new(format!(
            "{} must be a non-negative whole number.",
            description
        ))),

        _ => Err(VmError::new(format!(
            "{} must be numeric, received {}.",
            description,
            value.type_name()
        ))),
    }
}

fn numeric_seconds(value: &Value, description: &str) -> Result<f64, VmError> {
    let seconds = match value {
        Value::Int(value) => *value as f64,
        Value::Float(value) => *value,

        _ => {
            return Err(VmError::new(format!(
                "{} must be numeric, received {}.",
                description,
                value.type_name()
            )));
        }
    };

    if !seconds.is_finite() || seconds < 0.0 {
        return Err(VmError::new(format!(
            "{} must be a finite non-negative number of seconds.",
            description
        )));
    }

    Ok(seconds)
}

#[cfg(test)]
mod runtime_tests {
    use super::*;
    use crate::compiler;
    use crate::lexer::Lexer;
    use crate::parser::Parser;

    fn execute_source(source: &str) -> Result<Vm, VmError> {
        let tokens = Lexer::new(source).tokenize().map_err(VmError::new)?;

        let program = Parser::new(tokens).parse().map_err(VmError::new)?;
        let chunk = compiler::compile(&program).map_err(VmError::new)?;

        let mut vm = Vm::new(chunk);
        vm.run()?;

        Ok(vm)
    }

    #[test]
    fn arithmetic_modulo_and_power_operators_work() {
        let vm = execute_source(
            "remainder = 17 % 5\nsquare = 4 ** 2\nchained = 2 ** 3 ** 2\nnegative = -2 ** 2\nfractional = 2 ** -2\nstop",
        )
        .unwrap();

        assert_eq!(vm.globals().get("remainder"), Some(&Value::Int(2)));
        assert_eq!(vm.globals().get("square"), Some(&Value::Int(16)));
        assert_eq!(vm.globals().get("chained"), Some(&Value::Int(512)));
        assert_eq!(vm.globals().get("negative"), Some(&Value::Int(-4)));
        assert_eq!(vm.globals().get("fractional"), Some(&Value::Float(0.25)));
    }

    #[test]
    fn arithmetic_compound_operators_work_for_variables_and_indexes() {
        let vm = execute_source(
            "number = 17\nnumber %= 5\nnumber **= 3\nitems = [17]\nitems[0] %= 5\nitems[0] **= 2\nstop",
        )
        .unwrap();

        assert_eq!(vm.globals().get("number"), Some(&Value::Int(8)));
        assert_eq!(
            vm.globals().get("items"),
            Some(&Value::List(vec![Value::Int(4)]))
        );
    }

    #[test]
    fn modulo_by_zero_returns_a_runtime_error() {
        let error = match execute_source("result = 10 % 0\nstop") {
            Ok(_) => panic!("Expected modulo-by-zero error"),
            Err(error) => error,
        };
        assert!(error.to_string().contains("Modulo by zero"));
    }

    #[test]
    fn imported_modules_are_available_inside_functions() {
        let vm = execute_source(
            "get Math\nfunction calculate():\n    return(Math.sqrt(144))\nanswer = calculate()\nstop",
        )
        .unwrap();

        assert_eq!(vm.globals().get("answer"), Some(&Value::Float(12.0)));
    }

    #[test]
    fn imported_items_are_available_inside_functions() {
        let vm = execute_source(
            "from Math get sqrt\nfunction calculate():\n    return(sqrt(81))\nanswer = calculate()\nstop",
        )
        .unwrap();

        assert_eq!(vm.globals().get("answer"), Some(&Value::Float(9.0)));
    }

    #[test]
    fn imports_are_shared_between_function_calls() {
        let vm = execute_source(
            "function load_math():\n    get Math\n    return(0)\nfunction calculate():\n    return(Math.sqrt(36))\nloaded = load_math()\nanswer = calculate()\nstop",
        )
        .unwrap();

        assert_eq!(vm.globals().get("answer"), Some(&Value::Float(6.0)));
    }

    #[test]
    fn functions_read_their_own_module_variables() {
        let source = "get Math\noutside = 4\nfunction calculate():\n    return(outside)\nanswer = calculate()\nstop";

        let vm = execute_source(source).unwrap();

        assert_eq!(vm.globals().get("answer"), Some(&Value::Int(4)));
    }

    #[test]
    fn function_assignment_creates_a_local_and_does_not_mutate_module_variables() {
        let source = "outside = 1\nfunction overwrite():\n    outside = 7\n    return outside\nresult = overwrite()\nstop";

        let vm = execute_source(source).unwrap();

        assert_eq!(vm.globals().get("result"), Some(&Value::Int(7)));
        assert_eq!(vm.globals().get("outside"), Some(&Value::Int(1)));
    }

    #[test]
    fn lambda_inside_function_shares_captured_locals() {
        // Creating a lambda inside a function used to deadlock the VM; the
        // captured environment is the function's locals, so assignment after
        // creation must be visible to the lambda.
        let source = "function make():\n    x = 0\n    f = lambda ignored: x\n    x = 5\n    return f\ng = make()\nanswer = g(0)\nstop";

        let vm = execute_source(source).unwrap();

        assert_eq!(vm.globals().get("answer"), Some(&Value::Int(5)));
    }

    #[test]
    fn sibling_closures_share_the_same_captured_environment() {
        let source = "function make():\n    x = 0\n    first = lambda ignored: x\n    x = 5\n    second = lambda ignored: x\n    return first, second\na, b = make()\nanswer_a = a(0)\nanswer_b = b(0)\nstop";

        let vm = execute_source(source).unwrap();

        assert_eq!(vm.globals().get("answer_a"), Some(&Value::Int(5)));
        assert_eq!(vm.globals().get("answer_b"), Some(&Value::Int(5)));
    }

    #[test]
    fn nested_lambdas_compile_and_capture_outer_scopes() {
        let source = "function outer(a):\n    return lambda b: lambda c: a + b + c\nh = outer(1)\ninner = h(2)\nanswer = inner(3)\nstop";

        let vm = execute_source(source).unwrap();

        assert_eq!(vm.globals().get("answer"), Some(&Value::Int(6)));
    }

    #[test]
    fn ui_callback_runs_on_the_same_vm_and_applies_live_updates() {
        let source = "get UI\nfunction update(field):\n    get UI\n    UI.set_value(field, \"updated\")\nfield = UI.input(UI.window(\"Test\", 640, 420), \"before\")\nstop";

        let tokens = Lexer::new(source).tokenize().unwrap();
        let program = Parser::new(tokens).parse().unwrap();
        let chunk = compiler::compile(&program).unwrap();

        let mut vm = Vm::new(chunk);
        vm.run().unwrap();

        let field = vm.globals().get("field").unwrap().clone();

        vm.start_ui_callback(UiCallback {
            name: "update".into(),
            arguments: vec![field.clone()],
        })
        .unwrap();

        while !vm.halted {
            let instruction = vm.chunk.get_instruction(vm.ip).unwrap().clone();
            vm.ip += 1;
            vm.execute(instruction).unwrap();
        }

        let updated = vm
            .ui
            .call(&NativeFunction::new("UI", "value"), &[field], |_| None)
            .unwrap();

        assert_eq!(updated, Value::String("updated".into()));

        assert!(
            vm.stack.is_empty(),
            "callback return value must be discarded"
        );
    }

    // ---------------------------------------------------------
    // Exception handling tests
    // ---------------------------------------------------------

    #[test]
    fn try_block_without_error_runs_normally() {
        let vm = execute_source("x = 1\ntry:\n    x = 2\ncatch error:\n    x = 3\nstop").unwrap();
        assert_eq!(vm.globals().get("x"), Some(&Value::Int(2)));
    }

    #[test]
    fn caught_division_by_zero_executes_catch() {
        let vm = execute_source("try:\n    result = 10 / 0\ncatch error:\n    result = -1\nstop")
            .unwrap();
        assert_eq!(vm.globals().get("result"), Some(&Value::Int(-1)));
    }

    #[test]
    fn catch_without_variable_works() {
        let vm = execute_source("flag = 0\ntry:\n    raise \"boom\"\ncatch:\n    flag = 1\nstop")
            .unwrap();
        assert_eq!(vm.globals().get("flag"), Some(&Value::Int(1)));
    }

    #[test]
    fn explicit_raise_is_caught_and_printed() {
        let vm = execute_source(
            "try:\n    raise \"Something went wrong\"\ncatch error:\n    print(error)\nstop",
        )
        .unwrap();
        assert_eq!(vm.output(), &["Something went wrong".to_string()]);
    }

    #[test]
    fn catch_variable_contains_error_message() {
        let vm = execute_source("try:\n    result = 1 / 0\ncatch error:\n    saved = error\nstop")
            .unwrap();
        assert!(
            vm.globals()
                .get("saved")
                .map(|value| value.to_string_value().contains("Division by zero"))
                .unwrap_or(false)
        );
    }

    #[test]
    fn exception_inside_function_is_caught_outside() {
        let vm = execute_source(
            "function inner():\n    raise \"Failure inside inner\"\nfunction outer():\n    inner()\ntry:\n    outer()\ncatch error:\n    saved = error\nstop",
        )
        .unwrap();
        assert_eq!(
            vm.globals().get("saved"),
            Some(&Value::String("Failure inside inner".to_string()))
        );
    }

    #[test]
    fn exception_propagates_through_multiple_calls() {
        let vm = execute_source(
            "function a():\n    b()\nfunction b():\n    c()\nfunction c():\n    raise \"deep\"\ntry:\n    a()\ncatch error:\n    saved = error\nstop",
        )
        .unwrap();
        assert_eq!(
            vm.globals().get("saved"),
            Some(&Value::String("deep".to_string()))
        );
    }

    #[test]
    fn for_in_iterates_lists_and_strings() {
        let vm = execute_source(
            "sum = 0\nfor x in [1, 2, 3]:\n    sum = sum + x\ncount = 0\nfor c in \"ab\":\n    count = count + 1\nstop",
        )
        .unwrap();
        assert_eq!(vm.globals().get("sum"), Some(&Value::Int(6)));
        assert_eq!(vm.globals().get("count"), Some(&Value::Int(2)));
    }

    #[test]
    fn for_in_iterates_dictionary_keys() {
        let vm = execute_source(
            "count = 0\nfor k in {\"a\": 1, \"b\": 2}:\n    count = count + 1\nstop",
        )
        .unwrap();
        assert_eq!(vm.globals().get("count"), Some(&Value::Int(2)));
    }

    #[test]
    fn for_in_break_and_continue() {
        let vm = execute_source(
            "count = 0\nfor x in [1, 2, 3, 4, 5]:\n    if x == 3:\n        break\n    count = count + 1\ncount2 = 0\nfor x in [1, 2, 3]:\n    if x == 2:\n        continue\n    count2 = count2 + 1\nstop",
        )
        .unwrap();
        assert_eq!(vm.globals().get("count"), Some(&Value::Int(2)));
        assert_eq!(vm.globals().get("count2"), Some(&Value::Int(2)));
    }

    #[test]
    fn for_in_empty_collection() {
        let vm = execute_source(
            "count = 0\nfor x in []:\n    count = count + 1\nfor k in {}:\n    count = count + 1\nstop",
        )
        .unwrap();
        assert_eq!(vm.globals().get("count"), Some(&Value::Int(0)));
    }

    #[test]
    fn for_in_non_iterable_raises_error() {
        let vm = execute_source(
            "try:\n    for x in 42:\n        pass\ncatch error:\n    saved = error\nstop",
        )
        .unwrap();
        assert!(vm.globals().get("saved").is_some());
    }

    #[test]
    fn for_in_nested_loops() {
        let vm = execute_source(
            "count = 0\nfor i in [1, 2]:\n    for j in [\"a\", \"b\"]:\n        count = count + 1\nstop",
        )
        .unwrap();
        assert_eq!(vm.globals().get("count"), Some(&Value::Int(4)));
    }

    #[test]
    fn inner_catch_handles_without_propagating_to_outer() {
        let vm = execute_source(
            "flag = 0\ntry:\n    try:\n        raise \"inner\"\n    catch error:\n        flag = 1\ncatch error:\n    flag = 2\nstop",
        )
        .unwrap();
        assert_eq!(vm.globals().get("flag"), Some(&Value::Int(1)));
    }

    #[test]
    fn unhandled_exception_returns_error() {
        let error = match execute_source("raise \"no handler\"\nstop") {
            Ok(_) => panic!("Expected an unhandled exception error"),
            Err(error) => error,
        };
        assert!(error.to_string().contains("no handler"));
    }

    #[test]
    fn finally_runs_after_successful_try() {
        let vm = execute_source(
            "flag = \"\"\ntry:\n    flag = \"try\"\ncatch error:\n    flag = \"catch\"\nfinally:\n    flag = flag + \":finally\"\nstop",
        )
        .unwrap();
        assert_eq!(
            vm.globals().get("flag"),
            Some(&Value::String("try:finally".to_string()))
        );
    }

    #[test]
    fn finally_runs_after_caught_exception() {
        let vm = execute_source(
            "flag = \"\"\ntry:\n    raise \"boom\"\ncatch error:\n    flag = \"catch\"\nfinally:\n    flag = flag + \":finally\"\nstop",
        )
        .unwrap();
        assert_eq!(
            vm.globals().get("flag"),
            Some(&Value::String("catch:finally".to_string()))
        );
    }

    #[test]
    fn finally_runs_before_uncaught_exception_propagates() {
        let vm = execute_source(
            "outer_flag = \"\"\ntry:\n    try:\n        raise \"boom\"\n    finally:\n        outer_flag = \"finally ran\"\ncatch error:\n    inner_flag = error\nstop",
        )
        .unwrap();
        assert_eq!(
            vm.globals().get("outer_flag"),
            Some(&Value::String("finally ran".to_string()))
        );
        assert_eq!(
            vm.globals().get("inner_flag"),
            Some(&Value::String("boom".to_string()))
        );
    }

    #[test]
    fn finally_runs_after_return_in_try() {
        let vm = execute_source(
            "function f():\n    try:\n        return(42)\n    finally:\n        print(\"ran\")\nx = f()\nstop",
        )
        .unwrap();
        assert_eq!(vm.globals().get("x"), Some(&Value::Int(42)));
        assert_eq!(vm.output(), &["ran".to_string()]);
    }

    #[test]
    fn finally_runs_after_return_in_catch() {
        let vm = execute_source(
            "function f():\n    try:\n        raise \"boom\"\n    catch error:\n        return(7)\n    finally:\n        print(\"ran\")\nx = f()\nstop",
        )
        .unwrap();
        assert_eq!(vm.globals().get("x"), Some(&Value::Int(7)));
        assert_eq!(vm.output(), &["ran".to_string()]);
    }

    #[test]
    fn finally_runs_after_exception_inside_catch() {
        let vm = execute_source(
            "outer_flag = \"\"\ntry:\n    try:\n        raise \"first\"\n    catch error:\n        raise \"second\"\n    finally:\n        outer_flag = \"finally ran\"\ncatch error:\n    inner_flag = error\nstop",
        )
        .unwrap();
        assert_eq!(
            vm.globals().get("outer_flag"),
            Some(&Value::String("finally ran".to_string()))
        );
        assert_eq!(
            vm.globals().get("inner_flag"),
            Some(&Value::String("second".to_string()))
        );
    }

    #[test]
    fn nested_finally_blocks_run_in_order() {
        let vm = execute_source(
            "order = \"\"\ntry:\n    try:\n        raise \"err\"\n    finally:\n        order = order + \"inner\"\ncatch error:\n    order = order + \" caught\"\nfinally:\n    order = order + \" outer\"\nstop",
        )
        .unwrap();
        assert_eq!(
            vm.globals().get("order"),
            Some(&Value::String("inner caught outer".to_string()))
        );
    }

    #[test]
    fn finally_that_raises_takes_precedence() {
        let error = match execute_source(
            "try:\n    raise \"original\"\nfinally:\n    raise \"finally error\"\nstop",
        ) {
            Ok(_) => panic!("Expected an error"),
            Err(error) => error,
        };
        assert!(error.to_string().contains("finally error"));
        assert!(!error.to_string().contains("original"));
    }

    #[test]
    fn error_in_finally_after_catch_propagates_without_looping() {
        let error = match execute_source(
            "try:\n    raise \"first\"\ncatch error:\n    x = 0\nfinally:\n    raise \"in finally\"\nstop",
        ) {
            Ok(_) => panic!("Expected an error"),
            Err(error) => error,
        };
        assert!(error.to_string().contains("in finally"));
        assert!(!error.to_string().contains("first"));
    }
}
