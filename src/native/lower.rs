use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::ast::*;
use crate::{lexer::Lexer, parser::Parser};

fn quoted(s: &str) -> String {
    format!("{s:?}")
}

struct Module {
    id: String,
    path: PathBuf,
    program: Program,
}

struct Lower {
    modules: Vec<Module>,
    paths: HashMap<PathBuf, String>,
    imports: Vec<(String, String, String)>,
    lambdas: Vec<(usize, String, Vec<String>, Expression)>,
    next_lambda: usize,
    loop_depth: usize,
    in_function: bool,
    /// Canonical directory of the entry program. Imports must stay inside it,
    /// matching the legacy VM's module containment rule.
    root: PathBuf,
}

fn parse(path: &Path) -> Result<Program, String> {
    let source = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let tokens = Lexer::new(&source)
        .tokenize()
        .map_err(|e| format!("{}: Lexer: {e}", path.display()))?;
    let program = Parser::new(tokens)
        .parse()
        .map_err(|e| format!("{}: Parser: {e}", path.display()))?;
    let stops = program
        .statements
        .iter()
        .filter(|s| matches!(s.unlocated(), Statement::Stop))
        .count();
    if stops != 1
        || !program
            .statements
            .last()
            .is_some_and(|s| matches!(s.unlocated(), Statement::Stop))
    {
        return Err(format!(
            "{}: a program must end with one top-level 'stop'.",
            path.display()
        ));
    }
    Ok(program)
}

fn imports_in(stmts: &[Statement], result: &mut Vec<(String, Vec<String>)>) {
    for stmt in stmts {
        match stmt.unlocated() {
            Statement::Import { module, item } => {
                result.push((module.clone(), item.iter().cloned().collect()))
            }
            Statement::ImportNames { module, items } => result.push((
                module.clone(),
                items.iter().map(|(n, _)| n.clone()).collect(),
            )),
            Statement::ImportAlias { module, .. } => result.push((module.clone(), Vec::new())),
            Statement::If {
                body,
                elif_branches,
                else_body,
                ..
            } => {
                imports_in(body, result);
                for (_, body) in elif_branches {
                    imports_in(body, result);
                }
                if let Some(body) = else_body {
                    imports_in(body, result);
                }
            }
            Statement::Loop { body, .. }
            | Statement::ForIn { body, .. }
            | Statement::Function { body, .. } => imports_in(body, result),
            Statement::Class { methods, .. } => {
                for method in methods {
                    imports_in(&method.body, result);
                }
            }
            Statement::Try {
                body,
                catches,
                finally_body,
            } => {
                imports_in(body, result);
                for catch in catches {
                    imports_in(&catch.body, result);
                }
                if let Some(body) = finally_body {
                    imports_in(body, result);
                }
            }
            _ => {}
        }
    }
}

impl Lower {
    fn load(&mut self, path: &Path) -> Result<String, String> {
        let path = path
            .canonicalize()
            .map_err(|e| format!("{}: {e}", path.display()))?;
        if !path.starts_with(&self.root) {
            return Err(format!(
                "ImportError: {} resolves outside the project directory {}.",
                path.display(),
                self.root.display()
            ));
        }
        if let Some(id) = self.paths.get(&path) {
            return Ok(id.clone());
        }
        let program = parse(&path)?;
        let id = format!("m{}", self.modules.len());
        self.paths.insert(path.clone(), id.clone());
        let mut names = Vec::new();
        imports_in(&program.statements, &mut names);
        self.modules.push(Module {
            id: id.clone(),
            path: path.clone(),
            program,
        });
        for (name, items) in names {
            if matches!(
                name.as_str(),
                "Math"
                    | "Time"
                    | "String"
                    | "Collections"
                    | "Files"
                    | "Directories"
                    | "Paths"
                    | "System"
                    | "JSON"
                    | "Random"
                    | "Logging"
                    | "CSV"
                    | "DateTime"
                    | "Network"
                    | "Crypto"
                    | "HTTP"
                    | "Process"
                    | "Program"
                    | "UI"
            ) {
                continue;
            }
            if crate::stdlib::is_builtin_module_path(&name) {
                return Err(format!(
                    "{}: standard library module '{name}' is not available in native builds.",
                    path.display()
                ));
            }
            let relative = name
                .strip_suffix(".nova")
                .unwrap_or(&name)
                .replace('.', std::path::MAIN_SEPARATOR_STR);
            let base = path.parent().unwrap_or(Path::new(".")).join(relative);
            if base.is_dir() && !items.is_empty() {
                for item in items {
                    let child_name = format!("{name}.{item}");
                    let target = base.join(&item).with_extension("nova");
                    let target_id = self.load(&target).map_err(|e| {
                        format!("ImportError in {} for '{child_name}': {e}", path.display())
                    })?;
                    self.imports.push((id.clone(), child_name, target_id));
                }
                continue;
            }
            let target = base.with_extension("nova");
            let target_id = self
                .load(&target)
                .map_err(|e| format!("ImportError in {} for '{name}': {e}", path.display()))?;
            self.imports.push((id.clone(), name, target_id));
        }
        Ok(id)
    }

    fn expr(&mut self, expr: &Expression, ns: &str) -> Result<String, String> {
        if let Expression::Located {
            location,
            expression,
        } = expr
        {
            let inner = self.expr(expression, ns)?;
            return Ok(format!(
                "rt::located((|| -> rt::R<Value> {{ Ok({inner}) }})(), {}, {}, {})?",
                quoted(ns),
                location.line,
                location.column
            ));
        }
        let text = match expr.unlocated() {
            Expression::Integer(n) => format!("Value::Int({n}i64)"),
            Expression::Float(n) => format!("Value::Float({n:?}f64)"),
            Expression::String(s) => format!("Value::String({}.into())", quoted(s)),
            Expression::Boolean(b) => format!("Value::Bool({b})"),
            Expression::None => "Value::None".into(),
            Expression::Identifier(name) => {
                format!("rt::get(&env, {}, {})?", quoted(ns), quoted(name))
            }
            Expression::Grouped(e) => self.expr(e, ns)?,
            Expression::List(items) => {
                let parts = items
                    .iter()
                    .map(|e| self.expr(e, ns))
                    .collect::<Result<Vec<_>, _>>()?;
                format!("Value::List(vec![{}])", parts.join(","))
            }
            Expression::Dictionary(items) => {
                let parts = items
                    .iter()
                    .map(|(k, v)| Ok(format!("({}, {})", self.expr(k, ns)?, self.expr(v, ns)?)))
                    .collect::<Result<Vec<_>, String>>()?;
                format!(
                    "Value::Dictionary(value::normalize_dictionary(&[{}]))",
                    parts.join(",")
                )
            }
            Expression::Index { object, index } => format!(
                "rt::index({}, {})?",
                self.expr(object, ns)?,
                self.expr(index, ns)?
            ),
            Expression::Member { object, name } => {
                format!("rt::member({}, {})?", self.expr(object, ns)?, quoted(name))
            }
            Expression::Unary { operator, operand } => format!(
                "runtime::apply_unary(ast::UnaryOperator::{operator:?}, {})?",
                self.expr(operand, ns)?
            ),
            Expression::Binary {
                left,
                operator,
                right,
            } => {
                let l = self.expr(left, ns)?;
                let r = self.expr(right, ns)?;
                match operator {
                    BinaryOperator::And => format!(
                        "Value::Bool(if rt::truth(&({l}))? {{ rt::truth(&({r}))? }} else {{ false }})"
                    ),
                    BinaryOperator::Or => format!(
                        "Value::Bool(if rt::truth(&({l}))? {{ true }} else {{ rt::truth(&({r}))? }})"
                    ),
                    _ => format!("rt::binary(ast::BinaryOperator::{operator:?}, {l}, {r})?"),
                }
            }
            Expression::Call { name, arguments } => {
                if let Some((receiver, method)) = name.rsplit_once('.') {
                    if crate::stdlib::is_builtin_module_path(receiver) {
                        if !matches!(
                            receiver,
                            "Math"
                                | "Time"
                                | "String"
                                | "Collections"
                                | "Files"
                                | "Directories"
                                | "Paths"
                                | "System"
                                | "JSON"
                                | "Random"
                                | "Logging"
                                | "CSV"
                                | "DateTime"
                                | "Network"
                                | "Crypto"
                                | "HTTP"
                                | "Process"
                                | "Program"
                                | "UI"
                        ) {
                            return Err(format!(
                                "Standard library module '{receiver}' is not available in native builds."
                            ));
                        }
                        let args = arguments
                            .iter()
                            .map(|e| self.expr(e, ns))
                            .collect::<Result<Vec<_>, _>>()?;
                        format!(
                            "rt::invoke(Value::NativeFunction(value::NativeFunction::new({}, {})), vec![{}])?",
                            quoted(receiver),
                            quoted(method),
                            args.join(",")
                        )
                    } else {
                        let (first, rest) = arguments
                            .split_first()
                            .ok_or_else(|| format!("Missing receiver for '{name}'."))?;
                        let receiver = self.expr(first, ns)?;
                        let args = rest
                            .iter()
                            .map(|e| self.expr(e, ns))
                            .collect::<Result<Vec<_>, _>>()?;
                        format!(
                            "rt::invoke(rt::member({receiver}, {})?, vec![{}])?",
                            quoted(method),
                            args.join(",")
                        )
                    }
                } else {
                    let args = arguments
                        .iter()
                        .map(|e| self.expr(e, ns))
                        .collect::<Result<Vec<_>, _>>()?;
                    if matches!(
                        name.as_str(),
                        "print" | "int" | "float" | "str" | "bool" | "len" | "delay"
                    ) {
                        format!(
                            "rt::call_builtin({}, vec![{}])?",
                            quoted(name),
                            args.join(",")
                        )
                    } else {
                        format!(
                            "rt::invoke(rt::get(&env, {}, {})?, vec![{}])?",
                            quoted(ns),
                            quoted(name),
                            args.join(",")
                        )
                    }
                }
            }
            Expression::Lambda { parameters, body } => {
                let id = self.next_lambda;
                self.next_lambda += 1;
                self.lambdas
                    .push((id, ns.into(), parameters.clone(), *body.clone()));
                let params = parameters
                    .iter()
                    .map(|p| format!("{}.into()", quoted(p)))
                    .collect::<Vec<_>>()
                    .join(",");
                let capture = if self.in_function {
                    "&env"
                } else {
                    "&Env::new()"
                };
                format!("rt::lambda({id}, vec![{params}], {capture})")
            }
            Expression::Located { .. } => unreachable!(),
        };
        Ok(text)
    }

    fn block(&mut self, statements: &[Statement], ns: &str) -> Result<String, String> {
        let mut out = String::new();
        for stmt in statements {
            let line = stmt.location().map(|l| l.line).unwrap_or(0);
            let result = self
                .statement(stmt.unlocated(), ns)
                .map_err(|e| format!("line {line}: {e}"))?;
            out.push_str(&result);
            out.push('\n');
        }
        Ok(out)
    }

    fn statement(&mut self, stmt: &Statement, ns: &str) -> Result<String, String> {
        let n = quoted(ns);
        Ok(match stmt {
            Statement::Variable { name, value } => format!(
                "env.insert({}.into(), {});",
                quoted(name),
                self.expr(value, ns)?
            ),
            Statement::Assignment {
                name,
                operator,
                value,
            } => {
                let rhs = self.expr(value, ns)?;
                let value = if let Some(op) = assignment_op(*operator) {
                    format!(
                        "rt::binary(ast::BinaryOperator::{op}, rt::get(&env, {n}, {})?, {rhs})?",
                        quoted(name)
                    )
                } else {
                    rhs
                };
                format!("env.insert({}.into(), {value});", quoted(name))
            }
            Statement::IndexAssignment {
                name,
                indices,
                operator,
                value,
            } => {
                let keys = indices
                    .iter()
                    .map(|e| self.expr(e, ns))
                    .collect::<Result<Vec<_>, _>>()?;
                let rhs = self.expr(value, ns)?;
                let op = assignment_op(*operator)
                    .map(|o| format!("Some(ast::BinaryOperator::{o})"))
                    .unwrap_or("None".into());
                format!(
                    "{{ let keys = vec![{}]; let value = {rhs}; rt::set_index(&mut env, {n}, {}, keys, {op}, value)?; }}",
                    keys.join(","),
                    quoted(name)
                )
            }
            Statement::MemberAssignment {
                object,
                member,
                value,
            } => {
                format!(
                    "{{ let object = rt::get(&env, {n}, {})?; let value = {}; rt::set_member(object, {}, value)?; }}",
                    quoted(object),
                    self.expr(value, ns)?,
                    quoted(member)
                )
            }
            Statement::UnpackAssignment { names, value } => {
                let value = self.expr(value, ns)?;
                let names = names
                    .iter()
                    .map(|s| quoted(s))
                    .collect::<Vec<_>>()
                    .join(",");
                format!(
                    "{{ let values = rt::iterable({value})?; let names = [{names}]; if values.len() != names.len() {{ return Err(rt::Fault::new(\"Unpack length mismatch.\")); }} for (name, value) in names.into_iter().zip(values) {{ env.insert(name.into(), value); }} }}"
                )
            }
            Statement::Expression(e) => format!("let _ = {};", self.expr(e, ns)?),
            Statement::If {
                condition,
                body,
                elif_branches,
                else_body,
            } => {
                let mut s = format!(
                    "if rt::truth(&({}))? {{ {} }}",
                    self.expr(condition, ns)?,
                    self.block(body, ns)?
                );
                for (c, b) in elif_branches {
                    s.push_str(&format!(
                        " else if rt::truth(&({}))? {{ {} }}",
                        self.expr(c, ns)?,
                        self.block(b, ns)?
                    ));
                }
                if let Some(b) = else_body {
                    s.push_str(&format!(" else {{ {} }}", self.block(b, ns)?));
                }
                s
            }
            Statement::Loop { settings, body } => {
                let max = if let Some(v) = &settings.max_iterations {
                    format!("Some(rt::limit({})?)", self.expr(v, ns)?)
                } else {
                    "None::<usize>".into()
                };
                let delay = if let Some(v) = &settings.delay {
                    format!("Some({})", self.expr(v, ns)?)
                } else {
                    "None".into()
                };
                let condition = if let Some(v) = &settings.condition {
                    format!("rt::repeat({}, count)?", self.expr(v, ns)?)
                } else {
                    "true".into()
                };
                self.loop_depth += 1;
                let body = self.block(body, ns)?;
                self.loop_depth -= 1;
                format!(
                    "{{ let max = {max}; let delay = {delay}; let mut count = 0usize; loop {{ if max.is_some_and(|m| count >= m) || !({condition}) {{ break; }} if count > 0 {{ if let Some(d) = &delay {{ rt::sleep(d)?; }} }} let flow = (|| -> rt::R<Flow> {{ {body} Ok(Flow::Next) }})()?; match flow {{ Flow::Break => break, Flow::Return(v) => return Ok(Flow::Return(v)), _ => {{}} }} count += 1; }} }}"
                )
            }
            Statement::ForIn {
                variable,
                iterable,
                body,
            } => {
                let iterable = self.expr(iterable, ns)?;
                self.loop_depth += 1;
                let body = self.block(body, ns)?;
                self.loop_depth -= 1;
                format!(
                    "for item in rt::iterable({iterable})? {{ env.insert({}.into(), item); let flow = (|| -> rt::R<Flow> {{ {body} Ok(Flow::Next) }})()?; match flow {{ Flow::Break => break, Flow::Return(v) => return Ok(Flow::Return(v)), _ => {{}} }} }}",
                    quoted(variable)
                )
            }
            Statement::Break | Statement::Continue => {
                if self.loop_depth == 0 {
                    return Err("Loop control outside a loop.".into());
                }
                format!(
                    "return Ok(Flow::{});",
                    if matches!(stmt, Statement::Break) {
                        "Break"
                    } else {
                        "Continue"
                    }
                )
            }
            Statement::Return(values) => {
                if !self.in_function {
                    return Err("'return' can only be used inside a function.".into());
                }
                let values = values
                    .as_deref()
                    .unwrap_or_default()
                    .iter()
                    .map(|e| self.expr(e, ns))
                    .collect::<Result<Vec<_>, _>>()?;
                let value = match values.len() {
                    0 => "Value::None".into(),
                    1 => values[0].clone(),
                    _ => format!("Value::List(vec![{}])", values.join(",")),
                };
                format!("return Ok(Flow::Return({value}));")
            }
            Statement::Raise { value, category } => {
                let category = category
                    .as_ref()
                    .map(|s| format!("Some({})", quoted(s)))
                    .unwrap_or("None".into());
                format!(
                    "return Err(rt::Fault::raised({}, {category}));",
                    self.expr(value, ns)?
                )
            }
            Statement::Try {
                body,
                catches,
                finally_body,
            } => {
                let mut s = format!(
                    "{{ let mut result = (|| -> rt::R<Flow> {{ {} Ok(Flow::Next) }})(); let mut handled = false;",
                    self.block(body, ns)?
                );
                for catch in catches {
                    let check = catch
                        .category
                        .as_ref()
                        .map(|c| format!("e.category == {}", quoted(c)))
                        .unwrap_or("true".into());
                    let bind = catch
                        .variable
                        .as_ref()
                        .map(|v| {
                            format!(
                                "env.insert({}.into(), Value::String(e.message.clone()));",
                                quoted(v)
                            )
                        })
                        .unwrap_or_default();
                    let body = self.block(&catch.body, ns)?;
                    s.push_str(&format!(" if !handled {{ if let Err(e) = &result {{ if {check} {{ {bind} handled = true; result = (|| -> rt::R<Flow> {{ {body} Ok(Flow::Next) }})(); }} }} }}"));
                }
                if let Some(body) = finally_body {
                    let body = self.block(body, ns)?;
                    s.push_str(&format!(" let final_result = (|| -> rt::R<Flow> {{ {body} Ok(Flow::Next) }})(); match final_result {{ Ok(Flow::Next) => {{}}, other => result = other }}"));
                }
                s.push_str(" match result? { Flow::Next => (), flow => return Ok(flow) } }");
                s
            }
            Statement::Import { module, item } => {
                let value = if let Some(item) = item {
                    format!(
                        "rt::import_item({n}, {}, {})?",
                        quoted(module),
                        quoted(item)
                    )
                } else {
                    format!("rt::module({n}, {})?", quoted(module))
                };
                let name = item.as_deref().unwrap_or_else(|| {
                    let path = module.strip_suffix(".nova").unwrap_or(module);
                    path.rsplit('.').next().unwrap_or(path)
                });
                format!(
                    "rt::record_import(&mut env, {n}, {}, {value});",
                    quoted(name)
                )
            }
            Statement::ImportAlias { module, alias } => format!(
                "rt::record_import(&mut env, {n}, {}, rt::module({n}, {})?);",
                quoted(alias),
                quoted(module)
            ),
            Statement::ImportNames { module, items } => {
                let mut s = String::from("{");
                let mut bindings = HashSet::new();
                for (item, alias) in items {
                    let binding = alias.as_ref().unwrap_or(item);
                    if !bindings.insert(binding) {
                        return Err(format!("ImportError: duplicate imported name '{binding}'."));
                    }
                    s.push_str(&format!(
                        " rt::record_import(&mut env, {n}, {}, rt::import_item({n}, {}, {})?);",
                        quoted(alias.as_ref().unwrap_or(item)),
                        quoted(module),
                        quoted(item)
                    ));
                }
                s.push('}');
                s
            }
            Statement::Stop => String::new(),
            Statement::Function { name, .. } | Statement::Class { name, .. } => {
                return Err(format!("'{name}' must be declared at the top level."));
            }
            Statement::Located { .. } => unreachable!(),
        })
    }
}

fn assignment_op(op: AssignmentOperator) -> Option<&'static str> {
    Some(match op {
        AssignmentOperator::Assign => return None,
        AssignmentOperator::Add => "Add",
        AssignmentOperator::Subtract => "Subtract",
        AssignmentOperator::Multiply => "Multiply",
        AssignmentOperator::Divide => "Divide",
        AssignmentOperator::Modulo => "Modulo",
        AssignmentOperator::Power => "Power",
    })
}

impl Lower {
    fn function(
        &mut self,
        ns: &str,
        name: &str,
        params: &[(String, Option<Expression>)],
        body: &[Statement],
    ) -> Result<String, String> {
        let required = params
            .iter()
            .rposition(|(_, d)| d.is_none())
            .map_or(0, |i| i + 1);
        let mut seen = HashSet::new();
        if params.iter().any(|(p, _)| !seen.insert(p)) {
            return Err(format!("Duplicate parameter in '{name}'."));
        }
        let mut s = format!(
            "({}, {}) => {{ if args.len() < {required} || args.len() > {} {{ return Err(rt::Fault::new(format!(\"Function '{{}}' expects {} arguments but received {{}}.\", {}, args.len()))); }} let mut env = captured.unwrap_or_default(); let mut args = args.into_iter();",
            quoted(ns),
            quoted(name),
            params.len(),
            params.len(),
            quoted(name)
        );
        for (p, default) in params {
            let default = if let Some(e) = default {
                self.expr(e, ns)?
            } else {
                "return Err(rt::Fault::new(\"Missing argument.\"))".into()
            };
            s.push_str(&format!(" {{ let value = match args.next() {{ Some(v) => v, None => {{ {default} }} }}; rt::bind(&env, {}, value); }}", quoted(p)));
        }
        let previous = self.in_function;
        self.in_function = true;
        let body = self.block(body, ns)?;
        self.in_function = previous;
        s.push_str(&format!(" let flow = (|| -> rt::R<Flow> {{ {body} Ok(Flow::Next) }})(); match flow? {{ Flow::Return(v) => Ok(v), Flow::Next => Ok(Value::None), _ => Err(rt::Fault::new(\"Invalid loop control.\")) }} }},"));
        Ok(s)
    }

    fn emit(&mut self) -> Result<String, String> {
        let mut symbols = String::new();
        let mut dispatch = String::new();
        let mut initializers = String::new();
        let mut classes = String::new();
        let mut methods = String::new();
        for i in 0..self.modules.len() {
            let ns = self.modules[i].id.clone();
            let statements = self.modules[i].program.statements.clone();
            let mut seen = HashSet::new();
            for stmt in &statements {
                match stmt.unlocated() {
                    Statement::Function {
                        name,
                        parameters,
                        body,
                    } => {
                        if !seen.insert(name.clone()) {
                            return Err(format!("Duplicate declaration '{name}'."));
                        }
                        symbols.push_str(&format!("({}, {}) => Some(Value::SourceFunction {{ module: {}.into(), name: {}.into() }}),", quoted(&ns), quoted(name), quoted(&ns), quoted(name)));
                        dispatch.push_str(&self.function(&ns, name, parameters, body)?);
                    }
                    Statement::Class {
                        name,
                        methods: ms,
                        attributes,
                    } => {
                        if !seen.insert(name.clone()) {
                            return Err(format!("Duplicate declaration '{name}'."));
                        }
                        let class = format!("{ns}::{name}");
                        symbols.push_str(&format!(
                            "({}, {}) => Some(Value::ClassReference({}.into())),",
                            quoted(&ns),
                            quoted(name),
                            quoted(&class)
                        ));
                        let mut attrs = Vec::new();
                        for a in attributes {
                            if !matches!(
                                a.value.unlocated(),
                                Expression::Integer(_)
                                    | Expression::Float(_)
                                    | Expression::String(_)
                                    | Expression::Boolean(_)
                                    | Expression::None
                            ) {
                                return Err(format!(
                                    "Class attribute '{}.{}' must be constant.",
                                    name, a.name
                                ));
                            }
                            attrs.push(format!(
                                "({}.into(), {})",
                                quoted(&a.name),
                                self.expr(&a.value, &ns)?
                            ));
                        }
                        classes.push_str(&format!(
                            "{} => Ok(vec![{}]),",
                            quoted(&class),
                            attrs.join(",")
                        ));
                        for m in ms {
                            methods.push_str(&format!(
                                "({}, {}) => true,",
                                quoted(&class),
                                quoted(&m.name)
                            ));
                            dispatch.push_str(&self.function(
                                &ns,
                                &format!("{name}.{}", m.name),
                                &m.parameters,
                                &m.body,
                            )?);
                        }
                    }
                    _ => {}
                }
            }
            let top = statements
                .iter()
                .filter(|s| {
                    !matches!(
                        s.unlocated(),
                        Statement::Function { .. } | Statement::Class { .. }
                    )
                })
                .cloned()
                .collect::<Vec<_>>();
            let body = self
                .block(&top, &ns)
                .map_err(|e| format!("{}: {e}", self.modules[i].path.display()))?;
            initializers.push_str(&format!("{} => {{ let mut env = rt::begin_module({}); let flow = (|| -> rt::R<Flow> {{ {body} Ok(Flow::Next) }})(); match flow? {{ Flow::Next => Ok(env), _ => Err(rt::Fault::new(\"Invalid top-level control flow.\")) }} }},", quoted(&ns), quoted(&ns)));
        }
        let mut index = 0;
        while index < self.lambdas.len() {
            let (id, ns, params, body) = self.lambdas[index].clone();
            let params = params
                .into_iter()
                .map(|p| (p, None::<Expression>))
                .collect::<Vec<_>>();
            let mut s = format!(
                "(\"\", {}) => {{ if args.len() != {} {{ return Err(rt::Fault::new(\"Lambda argument count mismatch.\")); }} let mut env = captured.unwrap_or_default();",
                quoted(&format!("@lambda{id}")),
                params.len()
            );
            for ((p, _), i) in params.iter().zip(0..) {
                s.push_str(&format!(
                    " rt::bind(&env, {}, args[{i}].clone());",
                    quoted(p)
                ));
            }
            // A lambda body is function-like: lambdas nested inside it must
            // capture the enclosing environment, not an empty one.
            let previous_in_function = self.in_function;
            self.in_function = true;
            let body_code = self.expr(&body, &ns);
            self.in_function = previous_in_function;
            s.push_str(&format!(" Ok({}) }},", body_code?));
            dispatch.push_str(&s);
            index += 1;
        }
        let mappings = self
            .imports
            .iter()
            .map(|(ns, name, id)| {
                format!(
                    "({}, {}) => Some({}),",
                    quoted(ns),
                    quoted(name),
                    quoted(id)
                )
            })
            .collect::<String>();
        let mut builtin_members = String::new();
        let builtins = crate::stdlib::builtin_modules();
        for module in [
            "Math",
            "Time",
            "String",
            "Collections",
            "Files",
            "Directories",
            "Paths",
            "System",
            "JSON",
            "Random",
            "Logging",
            "CSV",
            "DateTime",
            "Network",
            "Crypto",
            "HTTP",
            "Process",
            "Program",
            "UI",
        ] {
            if let Some(exports) = builtins.get(module) {
                let mut names = exports.keys().collect::<Vec<_>>();
                names.sort();
                for name in names {
                    let value = match &exports[name] {
                        crate::value::Value::NativeFunction(f) => format!(
                            "Value::NativeFunction(value::NativeFunction::new({}, {}))",
                            quoted(&f.module),
                            quoted(&f.name)
                        ),
                        crate::value::Value::Float(n) => {
                            format!("Value::Float(f64::from_bits({}))", n.to_bits())
                        }
                        crate::value::Value::Int(n) => format!("Value::Int({n}i64)"),
                        crate::value::Value::Bool(b) => format!("Value::Bool({b})"),
                        crate::value::Value::String(s) => {
                            format!("Value::String({}.into())", quoted(s))
                        }
                        _ => continue,
                    };
                    builtin_members.push_str(&format!(
                        "({}, {}) => Some({value}),",
                        quoted(module),
                        quoted(name)
                    ));
                }
            }
        }
        let paths = self
            .modules
            .iter()
            .map(|m| {
                format!(
                    "{} => {},",
                    quoted(&m.id),
                    quoted(&m.path.display().to_string())
                )
            })
            .collect::<String>();
        let mut source = String::from(
            "#![allow(dead_code, unused_imports, unused_variables, unused_mut, unreachable_code)]\n",
        );
        for (name, text) in [
            ("tokens", include_str!("../tokens.rs")),
            ("ast", include_str!("../ast.rs")),
            ("value", include_str!("../value.rs")),
            ("runtime", include_str!("../operations.rs")),
            ("portable", include_str!("../portable.rs")),
            ("portable_ext", include_str!("../portable_ext.rs")),
            ("native_ui", include_str!("ui.rs")),
            ("rt", include_str!("support.rs")),
        ] {
            source.push_str(&format!("mod {name} {{\n{text}\n}}\n"));
        }
        source.push_str(&format!(r#"
use value::Value;
use rt::{{Env, Flow}};
static PROGRAM_ARGS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
fn symbol(ns: &str, name: &str) -> Option<Value> {{ match (ns, name) {{ {symbols} _ => None }} }}
fn builtin_member(ns: &str, name: &str) -> Option<Value> {{ match (ns, name) {{ {builtin_members} _ => None }} }}
fn dispatch(ns: &str, name: &str, args: Vec<Value>, captured: Option<Env>) -> rt::R<Value> {{
    match (ns, name) {{ {dispatch} _ => Err(rt::Fault::new(format!("Unknown function '{{ns}}::{{name}}'."))) }}
}}
fn has_method(class: &str, name: &str) -> bool {{ match (class, name) {{ {methods} _ => false }} }}
fn class_attributes(class: &str) -> rt::R<Vec<(String, Value)>> {{
    match class {{ {classes} _ => Err(rt::Fault::new("Unknown class.")) }}
}}
fn module_id(ns: &str, name: &str) -> Option<&'static str> {{ match (ns, name) {{ {mappings} _ => None }} }}
fn source_path(ns: &str) -> &'static str {{ match ns {{ {paths} _ => "<unknown>" }} }}
fn initialize(ns: &str) -> rt::R<Env> {{
    match ns {{ {initializers} _ => Err(rt::Fault::new("Unknown module.")) }}
}}
fn main() {{
    *PROGRAM_ARGS.lock().unwrap() = std::env::args().skip(1).collect();
    if let Err(error) = initialize("m0") {{
        eprintln!("Nova error: {{}}", error.message);
        if let Some((path, line, column)) = error.location {{ eprintln!("  at {{path}}:{{line}}:{{column}}"); }}
        std::process::exit(1);
    }}
}}
"#));
        Ok(source)
    }
}

/// Lower a source file and its imports to a standalone Rust compilation unit.
pub fn generate(path: &Path) -> Result<String, String> {
    let entry = path
        .canonicalize()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let root = entry
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let mut lower = Lower {
        modules: Vec::new(),
        paths: HashMap::new(),
        imports: Vec::new(),
        lambdas: Vec::new(),
        next_lambda: 0,
        loop_depth: 0,
        in_function: false,
        root,
    };
    lower.load(path)?;
    lower.emit()
}
