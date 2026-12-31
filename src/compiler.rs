use std::collections::{HashMap, HashSet};

use crate::ast::{
    AssignmentOperator, BinaryOperator, Expression, Program, Statement, UnaryOperator,
};
use crate::bytecode::{CatchCompiled, Chunk, IndexCompoundOperator, Instruction, TryHandler};
use crate::value::Value;

#[derive(Debug, Clone)]
struct FunctionMetadata {
    parameters: Vec<(String, Option<Expression>)>,
}

type CompiledMethodInfo = (String, Vec<(String, Option<Expression>)>, usize);
type CompiledClassInfo = (usize, usize, Vec<CompiledMethodInfo>);

#[derive(Default)]
pub struct Compiler {
    chunk: Chunk,
    loop_breaks: Vec<Vec<usize>>,
    loop_continues: Vec<Vec<usize>>,
    function_depth: usize,
    /// Lambda expressions awaiting body compilation after `stop`.
    /// Each entry is (mangled name, parameters, body, define_function position).
    lambdas: Vec<(String, Vec<String>, Box<Expression>, usize)>,
    /// Monotonic counter for lambda names so nested lambdas never collide.
    next_lambda: usize,
    /// Function metadata for default parameter handling during calls.
    function_metadata: HashMap<String, FunctionMetadata>,
}

impl Compiler {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn compile(mut self, program: &Program) -> Result<Chunk, String> {
        if !program
            .statements
            .last()
            .is_some_and(|statement| matches!(statement.unlocated(), Statement::Stop))
            || program
                .statements
                .iter()
                .filter(|statement| matches!(statement.unlocated(), Statement::Stop))
                .count()
                != 1
        {
            return Err("A compiled Nova program must end with one top-level 'stop'.".into());
        }

        // Keep references to function names while validating. The compiler only
        // needs statement/declaration indexes here; cloning function bodies would
        // duplicate potentially large AST subtrees just to compile them later.
        let mut function_names = HashSet::new();
        let mut functions: Vec<(usize, usize)> = Vec::new();

        // Class declarations whose method bodies must be compiled after `stop`.
        // Each entry is (statement_index, define_class_position, method_info)
        // where method_info is (mangled_name, parameters, define_function_position).
        let mut classes: Vec<CompiledClassInfo> = Vec::new();

        for (statement_index, statement) in program.statements.iter().enumerate() {
            match statement.unlocated() {
                Statement::Function {
                    name, parameters, ..
                } => {
                    if !function_names.insert(name.as_str()) {
                        return Err(format!("Function '{}' is defined more than once.", name));
                    }

                    let mut parameter_names = HashSet::new();

                    if parameters
                        .iter()
                        .any(|(parameter, _)| !parameter_names.insert(parameter.as_str()))
                    {
                        return Err(format!("Function '{}' has a duplicate parameter.", name));
                    }

                    // Store function metadata for default parameter handling.
                    self.function_metadata.insert(
                        name.clone(),
                        FunctionMetadata {
                            parameters: parameters.clone(),
                        },
                    );

                    // The declaration is patched after its function body is compiled.
                    // Empty metadata avoids cloning the real name and parameter list twice.
                    let declaration = self.chunk.write(Instruction::DefineFunction {
                        name: String::new(),
                        parameters: Vec::new(),
                        entry_point: 0,
                        end_point: 0,
                    });

                    functions.push((statement_index, declaration));
                }
                Statement::Class {
                    name,
                    methods,
                    attributes,
                } => {
                    if !function_names.insert(name.as_str()) {
                        return Err(format!("Class '{}' is defined more than once.", name));
                    }

                    let mut method_declarations = Vec::new();
                    for method in methods {
                        let mangled = format!("{}.{}", name, method.name);

                        let mut parameter_names = HashSet::new();
                        if method
                            .parameters
                            .iter()
                            .any(|(parameter, _)| !parameter_names.insert(parameter.as_str()))
                        {
                            return Err(format!(
                                "Class '{}' has a duplicate parameter in method '{}'.",
                                name, method.name
                            ));
                        }

                        // Store method metadata for default parameter handling.
                        self.function_metadata.insert(
                            mangled.clone(),
                            FunctionMetadata {
                                parameters: method.parameters.clone(),
                            },
                        );

                        let declaration = self.chunk.write(Instruction::DefineFunction {
                            name: String::new(),
                            parameters: Vec::new(),
                            entry_point: 0,
                            end_point: 0,
                        });

                        method_declarations.push((mangled, method.parameters.clone(), declaration));
                    }

                    let mut compiled_attributes = Vec::new();
                    for attribute in attributes {
                        let value = self.constant_expression_to_value(&attribute.value)?;
                        compiled_attributes.push((attribute.name.clone(), value));
                    }

                    let declaration = self.chunk.write(Instruction::DefineClass {
                        name: name.to_string(),
                        methods: methods
                            .iter()
                            .map(|method| {
                                (method.name.clone(), format!("{}.{}", name, method.name))
                            })
                            .collect(),
                        attributes: compiled_attributes,
                    });

                    self.chunk
                        .write(Instruction::StoreVariable(name.to_string()));

                    classes.push((statement_index, declaration, method_declarations));
                }
                _ => {}
            }
        }

        for statement in &program.statements {
            match statement.unlocated() {
                Statement::Function { .. } | Statement::Class { .. } => {}
                _ => self.compile_statement(statement, true)?,
            }
        }

        for (statement_index, declaration) in functions {
            let (name, parameters, body) = match program.statements[statement_index].unlocated() {
                Statement::Function {
                    name,
                    parameters,
                    body,
                } => (name, parameters, body),
                _ => {
                    return Err("Internal compiler error: saved function index is invalid.".into());
                }
            };

            self.function_depth = 1;
            self.loop_breaks.clear();

            // Generate prologue code for default parameters.
            // For each parameter with a default, emit code to check if it was provided
            // and if not, evaluate the default expression and store it.
            let mut has_defaults = false;
            for (_, default_expr) in parameters.iter() {
                if default_expr.is_some() {
                    has_defaults = true;
                    break;
                }
            }

            let entry_point = self.chunk.instruction_count();

            // Emit prologue for default parameters.
            if has_defaults {
                for (param_name, default_expr) in parameters.iter() {
                    if let Some(default) = default_expr {
                        // Check if the parameter local exists (was provided by caller).
                        self.chunk.write(Instruction::HasLocal(param_name.clone()));
                        // If not exists (false on stack), evaluate default and store.
                        let jump_if_provided = self.chunk.write(Instruction::JumpIfTrue(0));
                        self.compile_expression(default)?;
                        self.chunk
                            .write(Instruction::StoreVariable(param_name.clone()));
                        let after_default = self.chunk.instruction_count();
                        self.chunk
                            .patch(jump_if_provided, Instruction::Jump(after_default))?;
                    }
                }
            }

            for statement in body {
                self.compile_statement(statement, false)?;
            }

            self.chunk.write(Instruction::Return { value_count: 0 });

            let end_point = self.chunk.instruction_count();

            let param_names: Vec<String> = parameters.iter().map(|(n, _)| n.clone()).collect();

            self.chunk.patch(
                declaration,
                Instruction::DefineFunction {
                    name: name.clone(),
                    parameters: param_names,
                    entry_point,
                    end_point,
                },
            )?;

            self.function_depth = 0;
        }

        // Compile class method bodies after `stop`, mirroring top-level functions.
        for (statement_index, _define_class_position, method_declarations) in classes {
            let (_name, methods, _attributes) =
                match program.statements[statement_index].unlocated() {
                    Statement::Class {
                        name,
                        methods,
                        attributes,
                    } => (name, methods, attributes),
                    _ => {
                        return Err("Internal compiler error: saved class index is invalid.".into());
                    }
                };

            for (method, (mangled, parameters, declaration)) in
                methods.iter().zip(method_declarations.iter())
            {
                self.function_depth = 1;
                self.loop_breaks.clear();

                // Generate prologue code for default parameters in class methods.
                let mut has_defaults = false;
                for (_, default_expr) in parameters.iter() {
                    if default_expr.is_some() {
                        has_defaults = true;
                        break;
                    }
                }

                let entry_point = self.chunk.instruction_count();

                // Emit prologue for default parameters.
                if has_defaults {
                    for (param_name, default_expr) in parameters.iter() {
                        if let Some(default) = default_expr {
                            self.chunk.write(Instruction::HasLocal(param_name.clone()));
                            let jump_if_provided = self.chunk.write(Instruction::JumpIfTrue(0));
                            self.compile_expression(default)?;
                            self.chunk
                                .write(Instruction::StoreVariable(param_name.clone()));
                            let after_default = self.chunk.instruction_count();
                            self.chunk
                                .patch(jump_if_provided, Instruction::Jump(after_default))?;
                        }
                    }
                }

                for statement in &method.body {
                    self.compile_statement(statement, false)?;
                }

                self.chunk.write(Instruction::Return { value_count: 0 });

                let end_point = self.chunk.instruction_count();

                let param_names: Vec<String> = parameters.iter().map(|(n, _)| n.clone()).collect();

                self.chunk.patch(
                    *declaration,
                    Instruction::DefineFunction {
                        name: mangled.clone(),
                        parameters: param_names,
                        entry_point,
                        end_point,
                    },
                )?;

                self.function_depth = 0;
            }
        }

        // Compile lambda bodies after `stop`, mirroring top-level functions and
        // class methods. Compiling a lambda body can discover more lambdas
        // (nested lambdas), so drain the work list until it is empty.
        while !self.lambdas.is_empty() {
            let lambdas = std::mem::take(&mut self.lambdas);
            for (mangled, parameters, body, declaration) in lambdas {
                self.function_depth = 1;
                self.loop_breaks.clear();

                let entry_point = self.chunk.instruction_count();

                self.compile_expression(&body)?;

                self.chunk.write(Instruction::Return { value_count: 1 });

                let end_point = self.chunk.instruction_count();

                self.chunk.patch(
                    declaration,
                    Instruction::DefineFunction {
                        name: mangled,
                        parameters,
                        entry_point,
                        end_point,
                    },
                )?;

                self.function_depth = 0;
            }
        }

        Ok(self.chunk)
    }

    fn compile_statement(&mut self, statement: &Statement, top_level: bool) -> Result<(), String> {
        if let Some(location) = statement.location() {
            let previous = self.chunk.current_location();

            self.chunk.set_current_location(Some(location));

            let result = self.compile_statement_inner(statement.unlocated(), top_level);

            self.chunk.set_current_location(previous);

            return result.map_err(|error| {
                if error.contains(" at line ") {
                    error
                } else {
                    format!(
                        "{} at line {}, column {}",
                        error, location.line, location.column
                    )
                }
            });
        }

        self.compile_statement_inner(statement.unlocated(), top_level)
    }

    fn compile_statement_inner(
        &mut self,
        statement: &Statement,
        top_level: bool,
    ) -> Result<(), String> {
        match statement {
            Statement::Located { .. } => {
                return Err("Nested source location wrapper in statement AST.".into());
            }

            Statement::Variable { name, value } => {
                self.compile_expression(value)?;
                self.chunk.write(Instruction::StoreVariable(name.clone()));
            }

            Statement::Assignment {
                name,
                operator,
                value,
            } => {
                if *operator != AssignmentOperator::Assign {
                    self.chunk.write(Instruction::LoadVariable(name.clone()));
                }

                self.compile_expression(value)?;

                if let Some(instruction) = assignment_instruction(*operator) {
                    self.chunk.write(instruction);
                }

                self.chunk.write(Instruction::StoreVariable(name.clone()));
            }

            Statement::IndexAssignment {
                name,
                indices,
                operator,
                value,
            } => {
                for index in indices {
                    self.compile_expression(index)?;
                }

                self.compile_expression(value)?;

                if *operator == AssignmentOperator::Assign {
                    self.chunk.write(Instruction::IndexSet {
                        name: name.clone(),
                        index_count: indices.len(),
                    });
                } else {
                    self.chunk.write(Instruction::IndexCompoundSet {
                        name: name.clone(),
                        index_count: indices.len(),
                        operator: index_compound_operator(*operator)?,
                    });
                }
            }

            Statement::UnpackAssignment { names, value } => {
                self.compile_expression(value)?;

                self.chunk.write(Instruction::Unpack(names.len()));

                for name in names {
                    self.chunk.write(Instruction::StoreVariable(name.clone()));
                }
            }

            Statement::Expression(expression) => {
                self.compile_expression(expression)?;
                self.chunk.write(Instruction::Pop);
            }

            Statement::If {
                condition,
                body,
                elif_branches,
                else_body,
            } => self.compile_if(condition, body, elif_branches, else_body.as_deref())?,

            Statement::Try {
                body,
                catches,
                finally_body,
            } => self.compile_try(body, catches, finally_body.as_deref())?,

            Statement::Raise { value, category } => {
                self.compile_raise(value, category.as_deref())?
            }

            Statement::Class { name, .. } => {
                return Err(format!(
                    "Class '{}' must be declared at the top level.",
                    name
                ));
            }

            Statement::Loop { settings, body } => self.compile_loop(settings, body)?,

            Statement::ForIn {
                variable,
                iterable,
                body,
            } => self.compile_for_in(variable, iterable, body)?,

            Statement::Function { name, .. } => {
                return Err(format!(
                    "Function '{}' must be declared at the top level.",
                    name
                ));
            }

            Statement::Return(values) => {
                if self.function_depth == 0 {
                    return Err("'return' can only be used inside a function.".into());
                }

                let values = values.as_deref().unwrap_or_default();

                for value in values {
                    self.compile_expression(value)?;
                }

                self.chunk.write(Instruction::Return {
                    value_count: values.len(),
                });
            }

            Statement::Break => {
                let Some(breaks) = self.loop_breaks.last_mut() else {
                    return Err("'break' can only be used inside a loop.".into());
                };

                let position = self.chunk.write(Instruction::Break(usize::MAX));

                breaks.push(position);
            }

            Statement::Continue => {
                let Some(continues) = self.loop_continues.last_mut() else {
                    return Err("'continue' can only be used inside a loop.".into());
                };

                let position = self.chunk.write(Instruction::Continue(usize::MAX));

                continues.push(position);
            }

            Statement::Import { module, item } => {
                let instruction = match item {
                    Some(item) => Instruction::ImportItem {
                        module: module.clone(),
                        item: item.clone(),
                    },

                    None => Instruction::ImportModule(module.clone()),
                };

                self.chunk.write(instruction);
            }

            Statement::ImportAlias { module, alias } => {
                self.chunk.write(Instruction::ImportModuleAs {
                    module: module.clone(),
                    alias: alias.clone(),
                });
            }

            Statement::ImportNames { module, items } => {
                self.chunk.write(Instruction::ImportItems {
                    module: module.clone(),
                    items: items.clone(),
                });
            }

            Statement::MemberAssignment {
                object,
                member,
                value,
            } => {
                // Index assignment where the index is the member name: this
                // handles both `obj.attr = value` (instance attributes) and
                // module member assignment.
                let index = self.chunk.add_constant(Value::String(member.clone()));
                self.chunk.write(Instruction::LoadConstant(index));
                self.compile_expression(value)?;
                self.chunk.write(Instruction::IndexSet {
                    name: object.clone(),
                    index_count: 1,
                });
            }

            Statement::Stop => {
                if !top_level || self.function_depth != 0 {
                    return Err("'stop' is only valid as the final top-level statement.".into());
                }

                self.chunk.write(Instruction::Stop);
            }
        }

        Ok(())
    }

    fn compile_if(
        &mut self,
        condition: &Expression,
        body: &[Statement],
        elif_branches: &[(Expression, Vec<Statement>)],
        else_body: Option<&[Statement]>,
    ) -> Result<(), String> {
        let mut end_jumps = Vec::new();

        self.compile_expression(condition)?;

        let mut next_branch = self.chunk.write(Instruction::JumpIfFalse(usize::MAX));

        self.compile_block(body)?;

        end_jumps.push(self.chunk.write(Instruction::Jump(usize::MAX)));

        self.patch_jump(next_branch, self.chunk.instruction_count())?;

        for (condition, body) in elif_branches {
            self.compile_expression(condition)?;

            next_branch = self.chunk.write(Instruction::JumpIfFalse(usize::MAX));

            self.compile_block(body)?;

            end_jumps.push(self.chunk.write(Instruction::Jump(usize::MAX)));

            self.patch_jump(next_branch, self.chunk.instruction_count())?;
        }

        if let Some(body) = else_body {
            self.compile_block(body)?;
        }

        let end = self.chunk.instruction_count();

        for jump in end_jumps {
            self.patch_jump(jump, end)?;
        }

        Ok(())
    }

    fn compile_try(
        &mut self,
        body: &[Statement],
        catches: &[crate::ast::CatchClause],
        finally_body: Option<&[Statement]>,
    ) -> Result<(), String> {
        let handler_index = self.chunk.handlers.len();
        self.chunk.handlers.push(TryHandler::default());

        let try_start = self.chunk.write(Instruction::TryBegin(handler_index));
        self.compile_block(body)?;
        let try_end = self.chunk.instruction_count();
        let normal_jump = self.chunk.write(Instruction::Jump(usize::MAX));

        let mut catch_jumps = Vec::new();
        let mut compiled_catches = Vec::new();
        for clause in catches {
            let body_ip = self.chunk.instruction_count();
            self.compile_block(&clause.body)?;
            compiled_catches.push(CatchCompiled {
                category: clause.category.clone(),
                variable: clause.variable.clone(),
                body: body_ip,
            });
            catch_jumps.push(self.chunk.write(Instruction::Jump(usize::MAX)));
        }

        let convergence = self.chunk.instruction_count();
        if finally_body.is_some() {
            if let Some(finally) = finally_body {
                self.compile_block(finally)?;
            }
            self.chunk.write(Instruction::FinallyEnd);
        }
        self.chunk.write(Instruction::TryEnd(handler_index));
        let after = self.chunk.instruction_count();

        self.chunk
            .patch(normal_jump, Instruction::Jump(convergence))?;
        for jump in catch_jumps {
            self.chunk.patch(jump, Instruction::Jump(convergence))?;
        }

        self.chunk.handlers[handler_index] = TryHandler {
            catches: compiled_catches,
            finally: if finally_body.is_some() {
                Some(convergence)
            } else {
                None
            },
            after,
            try_start,
            try_end,
        };
        Ok(())
    }

    fn compile_raise(&mut self, value: &Expression, category: Option<&str>) -> Result<(), String> {
        self.compile_expression(value)?;
        if let Some(category) = category {
            let index = self.chunk.add_constant(Value::String(category.to_string()));
            self.chunk.write(Instruction::LoadConstant(index));
        } else {
            self.chunk.write(Instruction::LoadNone);
        }
        self.chunk.write(Instruction::Raise);
        Ok(())
    }

    /// Evaluates an expression that must be a compile-time constant, used for
    /// class-level attributes.
    fn constant_expression_to_value(&self, expression: &Expression) -> Result<Value, String> {
        match expression.unlocated() {
            Expression::Integer(value) => Ok(Value::Int(*value)),
            Expression::Float(value) => Ok(Value::Float(*value)),
            Expression::String(value) => Ok(Value::String(value.clone())),
            Expression::Boolean(value) => Ok(Value::Bool(*value)),
            Expression::None => Ok(Value::None),
            _ => Err(
                "Class attribute must be a constant value, received a non-constant expression."
                    .to_string(),
            ),
        }
    }

    fn compile_loop(
        &mut self,
        settings: &crate::ast::LoopSettings,
        body: &[Statement],
    ) -> Result<(), String> {
        self.chunk.write(Instruction::LoopStart);

        if let Some(maximum) = &settings.max_iterations {
            self.compile_expression(maximum)?;
            self.chunk.write(Instruction::LoopSetLimit);
        }

        if let Some(delay) = &settings.delay {
            self.compile_expression(delay)?;
            self.chunk.write(Instruction::LoopSetDelay);
        }

        let condition_start = self.chunk.instruction_count();

        let limit_check = if settings.max_iterations.is_some() {
            Some(self.chunk.write(Instruction::LoopLimitCheck(usize::MAX)))
        } else {
            None
        };

        if let Some(condition) = &settings.condition {
            self.compile_expression(condition)?;
        } else {
            self.emit_constant(Value::Bool(true));
        }

        let check = self.chunk.write(Instruction::LoopCheck(usize::MAX));

        self.loop_breaks.push(Vec::new());
        self.loop_continues.push(Vec::new());

        self.compile_block(body)?;

        let breaks = self.loop_breaks.pop().expect("loop context must exist");
        let continues = self.loop_continues.pop().expect("loop context must exist");

        self.chunk.write(Instruction::LoopEnd(condition_start));

        let end = self.chunk.instruction_count();

        if let Some(limit_check) = limit_check {
            self.patch_jump(limit_check, end)?;
        }

        self.patch_jump(check, end)?;

        for break_instruction in breaks {
            self.patch_break(break_instruction, end)?;
        }

        for continue_instruction in continues {
            self.patch_continue(continue_instruction, condition_start)?;
        }

        Ok(())
    }

    fn compile_for_in(
        &mut self,
        variable: &str,
        iterable: &Expression,
        body: &[Statement],
    ) -> Result<(), String> {
        // Evaluate the iterable expression
        self.compile_expression(iterable)?;

        // Create iterator - ForInStart consumes the iterable and creates an iterator
        self.chunk.write(Instruction::ForInStart);

        let iter_start = self.chunk.instruction_count();

        // ForInIter gets the next item; jumps to end if iterator exhausted
        let iter_check = self.chunk.write(Instruction::ForInIter(usize::MAX));

        // Store the loop variable
        self.chunk
            .write(Instruction::StoreVariable(variable.to_string()));

        self.loop_breaks.push(Vec::new());
        self.loop_continues.push(Vec::new());

        self.compile_block(body)?;

        let breaks = self.loop_breaks.pop().expect("loop context must exist");
        let continues = self.loop_continues.pop().expect("loop context must exist");

        // Jump back to iterator check
        self.chunk.write(Instruction::ForInEnd(iter_start));

        let end = self.chunk.instruction_count();

        // Patch the iterator check to jump to end when exhausted
        self.patch_jump(iter_check, end)?;

        // Patch break/continue
        for break_instruction in breaks {
            self.patch_break(break_instruction, end)?;
        }

        for continue_instruction in continues {
            // Continue jumps to the iterator check (ForInIter)
            self.patch_continue(continue_instruction, iter_start)?;
        }

        Ok(())
    }

    fn compile_block(&mut self, statements: &[Statement]) -> Result<(), String> {
        for statement in statements {
            self.compile_statement(statement, false)?;
        }

        Ok(())
    }

    fn compile_expression(&mut self, expression: &Expression) -> Result<(), String> {
        if let Expression::Located {
            location,
            expression,
        } = expression
        {
            let previous = self.chunk.current_location();

            self.chunk.set_current_location(Some(*location));

            let result = self.compile_expression(expression);

            self.chunk.set_current_location(previous);

            return result;
        }

        self.compile_expression_inner(expression)
    }

    fn compile_expression_inner(&mut self, expression: &Expression) -> Result<(), String> {
        match expression {
            Expression::Located { .. } => {
                return Err("Nested source location wrapper in expression AST.".into());
            }

            Expression::Integer(value) => self.emit_constant(Value::Int(*value)),

            Expression::Float(value) if value.is_finite() => {
                self.emit_constant(Value::Float(*value))
            }

            Expression::Float(_) => return Err("Float literal must be finite.".into()),

            Expression::String(value) => self.emit_constant(Value::String(value.clone())),

            Expression::Boolean(value) => self.emit_constant(Value::Bool(*value)),

            Expression::None => self.emit_constant(Value::None),

            Expression::Identifier(name) => {
                self.chunk.write(Instruction::LoadVariable(name.clone()));
            }

            Expression::Grouped(expression) => self.compile_expression(expression)?,

            Expression::List(elements) => {
                for element in elements {
                    self.compile_expression(element)?;
                }

                self.chunk.write(Instruction::BuildList(elements.len()));
            }

            Expression::Dictionary(entries) => {
                for (key, value) in entries {
                    self.compile_expression(key)?;
                    self.compile_expression(value)?;
                }

                self.chunk
                    .write(Instruction::BuildDictionary(entries.len()));
            }

            Expression::Index { object, index } => {
                self.compile_expression(object)?;
                self.compile_expression(index)?;
                self.chunk.write(Instruction::IndexGet);
            }

            Expression::Member { object, name } => {
                self.compile_expression(object)?;
                self.emit_constant(Value::String(name.clone()));
                self.chunk.write(Instruction::IndexGet);
            }

            Expression::Unary { operator, operand } => {
                self.compile_expression(operand)?;

                self.chunk.write(match operator {
                    UnaryOperator::Negative => Instruction::Negate,
                    UnaryOperator::Not => Instruction::Not,
                });
            }

            Expression::Binary {
                left,
                operator: BinaryOperator::And,
                right,
            } => self.compile_logical(left, right, false)?,

            Expression::Binary {
                left,
                operator: BinaryOperator::Or,
                right,
            } => self.compile_logical(left, right, true)?,

            Expression::Binary {
                left,
                operator,
                right,
            } => {
                self.compile_expression(left)?;
                self.compile_expression(right)?;
                self.chunk.write(binary_instruction(*operator)?);
            }

            Expression::Call { name, arguments } if name == "print" => {
                for argument in arguments {
                    self.compile_expression(argument)?;
                }

                self.chunk.write(Instruction::Print {
                    argument_count: arguments.len(),
                });
            }

            Expression::Call { name, arguments } => {
                // Check if this is a direct call to a known function with default parameters.
                let provided_args = arguments.len();
                let mut args_to_push = provided_args;

                // Clone the default expressions we need to avoid borrow checker issues.
                let mut defaults_to_compile: Vec<Option<Expression>> = Vec::new();
                let mut required_params = 0;

                if let Some(metadata) = self.function_metadata.get(name) {
                    let total_params = metadata.parameters.len();
                    required_params = metadata
                        .parameters
                        .iter()
                        .filter(|(_, d)| d.is_none())
                        .count();

                    if provided_args < required_params {
                        return Err(format!(
                            "Function '{}' requires at least {} arguments but received {}.",
                            name, required_params, provided_args
                        ));
                    }

                    if provided_args < total_params {
                        // Need to evaluate and push default values for missing arguments.
                        // Build a list of expressions to compile for each parameter position.
                        // For positions with explicit arguments, we'll compile those arguments.
                        // For positions without, we'll compile the default expression.
                        for (i, (_, default_expr)) in metadata.parameters.iter().enumerate() {
                            if i < provided_args {
                                // Explicit argument provided - will be compiled later
                                defaults_to_compile.push(None);
                            } else if let Some(default) = default_expr {
                                // No explicit argument, use default
                                defaults_to_compile.push(Some(default.clone()));
                                args_to_push += 1;
                            } else {
                                // No explicit argument and no default - this should be caught by required_params check
                                defaults_to_compile.push(None);
                            }
                        }
                    }
                }

                if provided_args < required_params {
                    return Err(format!(
                        "Function '{}' requires at least {} arguments but received {}.",
                        name, required_params, provided_args
                    ));
                }

                // Compile arguments in parameter order.
                // For each parameter position, compile either the explicit argument or the default.
                let defaults_len = defaults_to_compile.len();
                for (i, default_opt) in defaults_to_compile.into_iter().enumerate() {
                    if let Some(default_expr) = default_opt {
                        // No explicit argument for this position, compile default
                        self.compile_expression(&default_expr)?;
                    } else if i < arguments.len() {
                        // Explicit argument provided for this position
                        self.compile_expression(&arguments[i])?;
                    }
                    // If no default and no explicit argument, this position is skipped
                    // (should not happen due to required_params check)
                }

                // If there are more explicit arguments than parameters (should not happen for direct calls),
                // compile the remaining arguments.
                if arguments.len() > defaults_len {
                    for argument in arguments.iter().skip(defaults_len) {
                        self.compile_expression(argument)?;
                    }
                }

                self.chunk.write(Instruction::CallFunction {
                    name: name.clone(),
                    argument_count: args_to_push,
                });
            }

            Expression::Lambda { parameters, body } => {
                let mangled = format!("__lambda_{}", self.next_lambda);
                self.next_lambda += 1;

                let declaration = self.chunk.write(Instruction::DefineFunction {
                    name: String::new(),
                    parameters: Vec::new(),
                    entry_point: 0,
                    end_point: 0,
                });

                self.lambdas.push((
                    mangled.clone(),
                    parameters.clone(),
                    body.clone(),
                    declaration,
                ));

                self.chunk
                    .write(Instruction::MakeClosure { function: mangled });
            }
        }

        Ok(())
    }

    fn compile_logical(
        &mut self,
        left: &Expression,
        right: &Expression,
        is_or: bool,
    ) -> Result<(), String> {
        self.compile_expression(left)?;

        let branch = if is_or {
            self.chunk.write(Instruction::JumpIfTrue(usize::MAX))
        } else {
            self.chunk.write(Instruction::JumpIfFalse(usize::MAX))
        };

        self.compile_expression(right)?;

        self.chunk.write(Instruction::Not);
        self.chunk.write(Instruction::Not);

        let end_jump = self.chunk.write(Instruction::Jump(usize::MAX));

        self.patch_jump(branch, self.chunk.instruction_count())?;

        self.emit_constant(Value::Bool(is_or));

        self.patch_jump(end_jump, self.chunk.instruction_count())?;

        Ok(())
    }

    fn emit_constant(&mut self, value: Value) {
        let constant = self.chunk.add_constant(value);

        self.chunk.write(Instruction::LoadConstant(constant));
    }

    fn patch_jump(&mut self, position: usize, target: usize) -> Result<(), String> {
        let replacement = match self.chunk.get_instruction(position) {
            Some(Instruction::Jump(_)) => Instruction::Jump(target),

            Some(Instruction::JumpIfFalse(_)) => Instruction::JumpIfFalse(target),

            Some(Instruction::JumpIfTrue(_)) => Instruction::JumpIfTrue(target),

            Some(Instruction::LoopLimitCheck(_)) => Instruction::LoopLimitCheck(target),

            Some(Instruction::LoopCheck(_)) => Instruction::LoopCheck(target),

            Some(Instruction::ForInIter(_)) => Instruction::ForInIter(target),

            Some(instruction) => {
                return Err(format!(
                    "Instruction at {} is not a patchable jump: {:?}.",
                    position, instruction
                ));
            }

            None => return Err(format!("Missing jump instruction at {}.", position)),
        };

        self.chunk.patch(position, replacement)
    }

    fn patch_break(&mut self, position: usize, target: usize) -> Result<(), String> {
        self.chunk.patch(position, Instruction::Break(target))
    }

    fn patch_continue(&mut self, position: usize, target: usize) -> Result<(), String> {
        self.chunk.patch(position, Instruction::Continue(target))
    }
}

pub fn compile(program: &Program) -> Result<Chunk, String> {
    Compiler::new().compile(program)
}

fn assignment_instruction(operator: AssignmentOperator) -> Option<Instruction> {
    match operator {
        AssignmentOperator::Assign => None,
        AssignmentOperator::Add => Some(Instruction::Add),
        AssignmentOperator::Subtract => Some(Instruction::Subtract),
        AssignmentOperator::Multiply => Some(Instruction::Multiply),
        AssignmentOperator::Divide => Some(Instruction::Divide),
        AssignmentOperator::Modulo => Some(Instruction::Modulo),
        AssignmentOperator::Power => Some(Instruction::Power),
    }
}

fn index_compound_operator(operator: AssignmentOperator) -> Result<IndexCompoundOperator, String> {
    match operator {
        AssignmentOperator::Add => Ok(IndexCompoundOperator::Add),
        AssignmentOperator::Subtract => Ok(IndexCompoundOperator::Subtract),
        AssignmentOperator::Multiply => Ok(IndexCompoundOperator::Multiply),
        AssignmentOperator::Divide => Ok(IndexCompoundOperator::Divide),
        AssignmentOperator::Modulo => Ok(IndexCompoundOperator::Modulo),
        AssignmentOperator::Power => Ok(IndexCompoundOperator::Power),
        AssignmentOperator::Assign => Err("Plain assignment has no compound operator.".into()),
    }
}

fn binary_instruction(operator: BinaryOperator) -> Result<Instruction, String> {
    Ok(match operator {
        BinaryOperator::Add => Instruction::Add,
        BinaryOperator::Subtract => Instruction::Subtract,
        BinaryOperator::Multiply => Instruction::Multiply,
        BinaryOperator::Divide => Instruction::Divide,
        BinaryOperator::Modulo => Instruction::Modulo,
        BinaryOperator::Power => Instruction::Power,
        BinaryOperator::Equal => Instruction::Equal,
        BinaryOperator::NotEqual => Instruction::NotEqual,
        BinaryOperator::LessThan => Instruction::LessThan,
        BinaryOperator::GreaterThan => Instruction::GreaterThan,
        BinaryOperator::LessEqual => Instruction::LessThanOrEqual,
        BinaryOperator::GreaterEqual => Instruction::GreaterThanOrEqual,
        BinaryOperator::And | BinaryOperator::Or => {
            return Err("Logical operators must use short-circuit compilation.".into());
        }
    })
}
