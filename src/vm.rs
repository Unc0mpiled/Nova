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
use crate::value::{NativeFunction, Value, normalize_dictionary};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VmError {
    message: String,
    location: Option<SourceLocation>,
}

impl VmError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            location: None,
        }
    }

    fn with_location(mut self, location: Option<SourceLocation>) -> Self {
        if self.location.is_none() {
            self.location = location;
        }
        self
    }

    pub fn location(&self) -> Option<SourceLocation> {
        self.location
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
        Ok(())
    }
}

impl std::error::Error for VmError {}

#[derive(Debug, Clone)]
struct Function {
    parameters: Vec<String>,
    entry_point: usize,
    end_point: usize,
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
}

#[derive(Debug)]
struct LoopFrame {
    iterations: u64,
    max_iterations: Option<u64>,
    delay: Duration,
}

/// Executes Nova bytecode with a value stack, global variables, function
/// frames, and independent loop frames.
pub struct Vm {
    chunk: Chunk,
    ip: usize,
    stack: Vec<Value>,
    globals: HashMap<String, Value>,
    imported_names: HashSet<String>,
    locals: Vec<HashMap<String, Value>>,
    functions: HashMap<String, Function>,
    call_frames: Vec<CallFrame>,
    loops: Vec<LoopFrame>,
    output: Vec<String>,
    modules: HashMap<String, HashMap<String, Value>>,
    ui: UiRuntime,
    halted: bool,
    current_file: Option<PathBuf>,
    project_root: Option<PathBuf>,
    source_cache: Arc<Mutex<HashMap<PathBuf, ModuleState>>>,
    import_chain: Arc<Mutex<Vec<PathBuf>>>,
    single_call: bool,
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

                self.execute(instruction).map_err(|error| {
                    error.with_location(self.chunk.source_location(instruction_ip))
                })?;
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

        let locals = function
            .parameters
            .iter()
            .cloned()
            .zip(callback.arguments)
            .collect();

        self.call_frames.push(CallFrame {
            return_ip: self.ip,
            stack_base,
            loop_base: self.loops.len(),
            end_point: function.end_point,
            ui_callback: true,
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

            Instruction::LoopStart => self.loops.push(LoopFrame {
                iterations: 0,
                max_iterations: None,
                delay: Duration::ZERO,
            }),

            Instruction::LoopSetLimit => {
                let value = self.pop("set loop iteration limit")?;
                let limit = iteration_count(&value, "Loop iteration limit")?;
                self.current_loop_mut()?.max_iterations = Some(limit);
            }

            Instruction::LoopSetDelay => {
                let value = self.pop("set loop delay")?;
                let seconds = numeric_seconds(&value, "loop delay")?;

                let delay = Duration::try_from_secs_f64(seconds)
                    .map_err(|_| VmError::new("Loop delay is too large."))?;

                self.current_loop_mut()?.delay = delay;
            }

            Instruction::LoopLimitCheck(target) => {
                let frame = self
                    .loops
                    .last()
                    .ok_or_else(|| VmError::new("Loop limit check has no active loop."))?;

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
                    .last()
                    .ok_or_else(|| VmError::new("Loop check has no active loop."))?;

                let keep_running = repeat_value(&value, frame.iterations)?;

                if !keep_running {
                    self.loops.pop();
                    self.jump(target)?;
                } else if frame.iterations > 0 && !frame.delay.is_zero() {
                    std::thread::sleep(frame.delay);
                }
            }

            Instruction::LoopEnd(target) => {
                let frame = self.current_loop_mut()?;

                frame.iterations = frame
                    .iterations
                    .checked_add(1)
                    .ok_or_else(|| VmError::new("Loop iteration count overflow."))?;

                self.jump(target)?;
            }

            Instruction::Break(target) => {
                let loop_base = self.call_frames.last().map_or(0, |frame| frame.loop_base);

                if self.loops.len() <= loop_base {
                    return Err(VmError::new("'break' has no active loop in this function."));
                }

                self.loops.pop();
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

            Instruction::CallFunction {
                name,
                argument_count,
            } => self.call_function(&name, argument_count)?,

            Instruction::Return { value_count } => self.return_from_function(value_count)?,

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
                let collection = write_index_path(collection, &indices, value)?;

                self.store_variable(name, collection);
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
                let Some(Value::ModuleReference(key)) = self.lookup_variable(&module).cloned()
                else {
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
            )));
        }
        let mut child =
            Vm::with_source_path_optional(module.chunk.clone(), Some(module.path.clone()));
        child.project_root = self.project_root.clone();
        child.source_cache = self.source_cache.clone();
        child.import_chain = self.import_chain.clone();
        child.globals = module.globals.clone();
        child.imported_names = module.imported_names.clone();
        // Imported functions execute against their own module environment.
        // Ordinary Nova functions keep the language's non-capturing scope rule.
        child.imported_names.extend(module.globals.keys().cloned());
        child.functions = module.functions.clone();
        child.ip = function.entry_point;
        child.single_call = true;
        child.call_frames.push(CallFrame {
            return_ip: function.end_point,
            stack_base: 0,
            loop_base: 0,
            end_point: function.end_point,
            ui_callback: false,
        });
        child
            .locals
            .push(function.parameters.into_iter().zip(arguments).collect());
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

        let result =
            apply_binary(operator, left, right).map_err(|error| VmError::new(error.to_string()))?;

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
        let Some(function) = self.functions.get(name).cloned() else {
            // Dotted calls carry the receiver as the first argument. Strip it
            // when the receiver is a module (builtin module dictionary or a
            // source module reference) so `Module.func(...)` keeps its existing
            // argument list; otherwise keep it so `obj.method()` receives the
            // object as its first argument.
            let arguments = self.pop_many(argument_count, "function call")?;
            let call_args = self.prepare_call_args(name, &arguments);

            if let Some((module_key, function_name)) = self.resolve_source_function(name) {
                return self.call_source_function(&module_key, &function_name, call_args);
            }
            if let Some(native) = self.resolve_native_function(name) {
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

            return self.call_builtin(name, &call_args);
        };

        if function.parameters.len() != argument_count {
            return Err(VmError::new(format!(
                "Function '{}' expects {} arguments but received {}.",
                name,
                function.parameters.len(),
                argument_count
            )));
        }

        let arguments = self.pop_many(argument_count, "function call")?;
        let stack_base = self.stack.len();

        let locals = function.parameters.iter().cloned().zip(arguments).collect();

        self.call_frames.push(CallFrame {
            return_ip: self.ip,
            stack_base,
            loop_base: self.loops.len(),
            end_point: function.end_point,
            ui_callback: false,
        });

        self.locals.push(locals);
        self.ip = function.entry_point;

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
            if let Some(Value::NativeFunction(function)) = dictionary_get_string(exports, path) {
                return Some(function.clone());
            }
            let (segment, rest) = path.split_once('.')?;
            current = dictionary_get_string(exports, segment)?;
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
        let path = PathBuf::from(module_key);
        let cache = self.source_cache.lock().ok()?;
        let Some(ModuleState::Ready(module)) = cache.get(&path) else {
            return None;
        };
        matches!(
            module.exports.get(item_name),
            Some(Value::SourceFunction { .. })
        )
        .then(|| (module_key.clone(), item_name.to_string()))
    }

    fn call_builtin(&mut self, name: &str, arguments: &[Value]) -> Result<(), VmError> {
        if !matches!(name, "int" | "float" | "str" | "bool" | "len") {
            return Err(VmError::new(format!("Undefined function '{}'.", name)));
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

    fn return_from_function(&mut self, value_count: usize) -> Result<(), VmError> {
        let values = self.pop_many(value_count, "return")?;

        let frame = self
            .call_frames
            .pop()
            .ok_or_else(|| VmError::new("'return' executed outside a function."))?;

        self.locals
            .pop()
            .ok_or_else(|| VmError::new("Function local scope is missing."))?;

        self.stack.truncate(frame.stack_base);

        let value = match values.len() {
            0 => Value::None,
            1 => values.into_iter().next().unwrap(),
            _ => Value::List(values),
        };

        if !frame.ui_callback {
            self.stack.push(value);
        }

        self.loops.truncate(frame.loop_base);
        self.ip = frame.return_ip;

        if frame.ui_callback {
            self.halted = true;
        }
        if self.single_call && self.call_frames.is_empty() {
            self.halted = true;
        }

        Ok(())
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
        if let Some(locals) = self.locals.last_mut() {
            locals.insert(name, value);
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

    fn lookup_variable(&self, name: &str) -> Option<&Value> {
        if let Some(locals) = self.locals.last() {
            if let Some(value) = locals.get(name) {
                return Some(value);
            }

            if self.imported_names.contains(name) {
                return self.globals.get(name);
            }

            None
        } else {
            self.globals.get(name)
        }
    }

    fn load_variable(&self, name: &str) -> Result<Value, VmError> {
        self.lookup_variable(name)
            .cloned()
            .ok_or_else(|| VmError::new(format!("Undefined variable '{}'.", name)))
    }

    fn delete_variable(&mut self, name: &str) -> Result<(), VmError> {
        let removed = if let Some(locals) = self.locals.last_mut() {
            locals.remove(name).is_some()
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

    fn current_loop_mut(&mut self) -> Result<&mut LoopFrame, VmError> {
        self.loops
            .last_mut()
            .ok_or_else(|| VmError::new("Loop instruction has no active loop."))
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
    fn imported_modules_do_not_enable_global_variable_capture() {
        let source = "get Math\noutside = 4\nfunction calculate():\n    return(outside)\nanswer = calculate()\nstop";

        let tokens = Lexer::new(source).tokenize().unwrap();
        let program = Parser::new(tokens).parse().unwrap();
        let chunk = compiler::compile(&program).unwrap();

        let mut vm = Vm::new(chunk);
        let error = vm.run().unwrap_err();

        assert!(error.to_string().contains("Undefined variable 'outside'"));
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
}
