use crate::ast::{
    AssignmentOperator, BinaryOperator, CatchClause, ClassAttribute, ClassMethod, Expression,
    LoopSettings, Program, Statement, UnaryOperator,
};
use crate::lexer::Lexer;
use crate::tokens::{Token, TokenKind};

pub struct Parser {
    tokens: Vec<Token>,
    current: usize,
}

impl Parser {
    pub fn new(tokens: Vec<Token>) -> Self {
        Self { tokens, current: 0 }
    }

    pub fn parse(&mut self) -> Result<Program, String> {
        if self.tokens.is_empty() {
            return Err("Cannot parse an empty token stream.".to_string());
        }
        if self.tokens.last().map(|token| &token.kind) != Some(&TokenKind::Eof)
            || self.tokens[..self.tokens.len() - 1]
                .iter()
                .any(|token| token.kind == TokenKind::Eof)
        {
            return Err("Token stream must end with exactly one EOF token.".into());
        }

        let mut statements = Vec::new();
        let mut found_stop = false;

        self.skip_newlines();

        while !self.is_at_end() {
            if found_stop {
                return self.error("No statements are allowed after 'stop'.");
            }

            let statement = self.parse_statement()?;

            if matches!(statement.unlocated(), Statement::Stop) {
                found_stop = true;
            }

            statements.push(statement);
            self.skip_newlines();
        }

        if !found_stop {
            return self.error("Every Nova program must end with 'stop'.");
        }

        Ok(Program { statements })
    }

    fn parse_statement(&mut self) -> Result<Statement, String> {
        let location = self
            .tokens
            .get(self.current)
            .map(|token| crate::tokens::SourceLocation {
                line: token.line,
                column: token.column,
            });

        let statement = match self.peek_kind() {
            Some(TokenKind::If) => self.parse_if(),
            Some(TokenKind::Loop) => self.parse_loop(),
            Some(TokenKind::For) => self.parse_for_in(),
            Some(TokenKind::Try) => self.parse_try(),
            Some(TokenKind::Raise) => self.parse_raise(),
            Some(TokenKind::Function) => self.parse_function(),
            Some(TokenKind::Class) => self.parse_class(),
            Some(TokenKind::Return) => self.parse_return(),

            Some(TokenKind::Break) => {
                self.advance();
                Ok(Statement::Break)
            }

            Some(TokenKind::Continue) => {
                self.advance();
                Ok(Statement::Continue)
            }

            Some(TokenKind::Stop) => {
                self.advance();
                Ok(Statement::Stop)
            }

            Some(TokenKind::Get) => self.parse_import(),
            Some(TokenKind::From) => self.parse_specific_import(),

            _ => self.parse_assignment_or_expression(),
        }?;

        Ok(match location {
            Some(location) => Statement::Located {
                location,
                statement: Box::new(statement),
            },
            None => statement,
        })
    }

    // ---------------------------------------------------------
    // Variables and assignments
    // ---------------------------------------------------------

    fn parse_assignment_or_expression(&mut self) -> Result<Statement, String> {
        if self.looks_like_unpack_assignment() {
            let mut names = vec![self.consume_identifier("Expected variable name.")?];

            while self.match_token(TokenKind::Comma) {
                names.push(self.consume_identifier("Expected variable name after ','.")?);
            }

            self.consume(TokenKind::Equal, "Expected '=' after variable names.")?;

            let value = self.parse_expression(0)?;

            return Ok(Statement::UnpackAssignment { names, value });
        }

        if self.looks_like_member_assignment() {
            let object = self.advance().lexeme.clone();
            self.advance();
            let member = self.consume_member_name("Expected module member after '.'.")?;
            self.consume(TokenKind::Equal, "Expected '=' after module member.")?;
            let value = self.parse_expression(0)?;
            return Ok(Statement::MemberAssignment {
                object,
                member,
                value,
            });
        }

        if self.looks_like_index_assignment() {
            let name = self.advance().lexeme.clone();
            let mut indices = Vec::new();

            while self.match_token(TokenKind::LeftBracket) {
                indices.push(self.parse_expression(0)?);
                self.consume(TokenKind::RightBracket, "Expected ']' after index.")?;
            }

            let operator = match self.advance().kind {
                TokenKind::Equal => AssignmentOperator::Assign,
                TokenKind::PlusEqual => AssignmentOperator::Add,
                TokenKind::MinusEqual => AssignmentOperator::Subtract,
                TokenKind::MultiplyEqual => AssignmentOperator::Multiply,
                TokenKind::DivideEqual => AssignmentOperator::Divide,
                TokenKind::ModuloEqual => AssignmentOperator::Modulo,
                TokenKind::PowerEqual => AssignmentOperator::Power,
                _ => unreachable!(),
            };

            let value = self.parse_expression(0)?;

            return Ok(Statement::IndexAssignment {
                name,
                indices,
                operator,
                value,
            });
        }

        if self.check(TokenKind::Identifier)
            && matches!(
                self.peek_next_kind(),
                Some(
                    TokenKind::Equal
                        | TokenKind::PlusEqual
                        | TokenKind::MinusEqual
                        | TokenKind::MultiplyEqual
                        | TokenKind::DivideEqual
                        | TokenKind::ModuloEqual
                        | TokenKind::PowerEqual
                )
            )
        {
            let name = self.advance().lexeme.clone();

            let operator = match self.advance().kind {
                TokenKind::Equal => AssignmentOperator::Assign,
                TokenKind::PlusEqual => AssignmentOperator::Add,
                TokenKind::MinusEqual => AssignmentOperator::Subtract,
                TokenKind::MultiplyEqual => AssignmentOperator::Multiply,
                TokenKind::DivideEqual => AssignmentOperator::Divide,
                TokenKind::ModuloEqual => AssignmentOperator::Modulo,
                TokenKind::PowerEqual => AssignmentOperator::Power,
                _ => unreachable!(),
            };

            let value = self.parse_expression(0)?;

            return Ok(Statement::Assignment {
                name,
                operator,
                value,
            });
        }

        let expression = self.parse_expression(0)?;

        Ok(Statement::Expression(expression))
    }

    // ---------------------------------------------------------
    // Conditionals
    // ---------------------------------------------------------

    fn parse_if(&mut self) -> Result<Statement, String> {
        self.consume(TokenKind::If, "Expected 'if'.")?;

        let condition = self.parse_expression(0)?;

        self.consume(TokenKind::Colon, "Expected ':' after condition.")?;

        let body = self.parse_block()?;
        let mut elif_branches = Vec::new();
        let mut else_body = None;

        loop {
            self.skip_newlines();

            if self.match_token(TokenKind::Elif) {
                let condition = self.parse_expression(0)?;

                self.consume(TokenKind::Colon, "Expected ':' after elif condition.")?;

                let body = self.parse_block()?;
                elif_branches.push((condition, body));
            } else if self.match_token(TokenKind::Else) {
                self.consume(TokenKind::Colon, "Expected ':' after else.")?;

                else_body = Some(self.parse_block()?);
                break;
            } else {
                break;
            }
        }

        Ok(Statement::If {
            condition,
            body,
            elif_branches,
            else_body,
        })
    }

    // ---------------------------------------------------------
    // Loops
    // ---------------------------------------------------------

    fn parse_loop(&mut self) -> Result<Statement, String> {
        self.consume(TokenKind::Loop, "Expected 'loop'.")?;

        let settings = if self.match_token(TokenKind::Colon) {
            LoopSettings {
                condition: None,
                max_iterations: None,
                delay: None,
            }
        } else {
            self.consume(TokenKind::Dot, "Expected ':' or '.repeat' after loop.")?;

            self.consume(TokenKind::Repeat, "Expected 'repeat' after 'loop.'.")?;

            let condition = self.parse_expression(0)?;
            let mut max_iterations = None;
            let mut delay = None;

            if self.match_token(TokenKind::Semicolon) {
                max_iterations = Some(self.parse_expression(0)?);

                if self.match_token(TokenKind::Comma) {
                    delay = Some(self.parse_delay()?);
                }
            } else if self.match_token(TokenKind::Comma) {
                if self.check(TokenKind::Delay) {
                    delay = Some(self.parse_delay()?);
                } else {
                    max_iterations = Some(self.parse_expression(0)?);

                    if self.match_token(TokenKind::Comma) {
                        delay = Some(self.parse_delay()?);
                    }
                }
            }

            self.consume(TokenKind::Colon, "Expected ':' after loop settings.")?;

            LoopSettings {
                condition: Some(condition),
                max_iterations,
                delay,
            }
        };

        let body = self.parse_block()?;

        Ok(Statement::Loop { settings, body })
    }

    fn parse_for_in(&mut self) -> Result<Statement, String> {
        self.consume(TokenKind::For, "Expected 'for'.")?;

        let variable = self.consume_identifier("Expected loop variable name.")?;

        self.consume(TokenKind::In, "Expected 'in' after loop variable.")?;

        let iterable = self.parse_expression(0)?;

        self.consume(TokenKind::Colon, "Expected ':' after iterable.")?;

        let body = self.parse_block()?;

        Ok(Statement::ForIn {
            variable,
            iterable,
            body,
        })
    }

    fn parse_delay(&mut self) -> Result<Expression, String> {
        self.consume(TokenKind::Delay, "Expected 'delay'.")?;

        self.consume(TokenKind::LeftParen, "Expected '(' after delay.")?;

        let duration = self.parse_expression(0)?;

        self.consume(TokenKind::RightParen, "Expected ')' after delay duration.")?;

        Ok(duration)
    }

    // ---------------------------------------------------------
    // Functions and returns
    // ---------------------------------------------------------

    fn parse_function(&mut self) -> Result<Statement, String> {
        self.consume(TokenKind::Function, "Expected 'function'.")?;

        let name = self.consume_identifier("Expected function name.")?;

        self.consume(TokenKind::LeftParen, "Expected '(' after function name.")?;

        let mut parameters = Vec::new();

        if !self.check(TokenKind::RightParen) {
            loop {
                let param_name = self.consume_identifier("Expected parameter name.")?;

                let default_value = if self.match_token(TokenKind::Equal) {
                    Some(self.parse_expression(0)?)
                } else {
                    None
                };

                parameters.push((param_name, default_value));

                if !self.match_token(TokenKind::Comma) {
                    break;
                }
            }
        }

        self.consume(TokenKind::RightParen, "Expected ')' after parameters.")?;

        self.consume(TokenKind::Colon, "Expected ':' after function declaration.")?;

        let body = self.parse_block()?;

        Ok(Statement::Function {
            name,
            parameters,
            body,
        })
    }

    fn parse_class(&mut self) -> Result<Statement, String> {
        self.consume(TokenKind::Class, "Expected 'class'.")?;
        let name = self.consume_identifier("Expected class name.")?;
        self.consume(TokenKind::Colon, "Expected ':' after class name.")?;
        let body = self.parse_block()?;

        let mut methods = Vec::new();
        let mut attributes = Vec::new();

        for statement in body {
            match statement.unlocated() {
                Statement::Function {
                    name,
                    parameters,
                    body,
                } => methods.push(ClassMethod {
                    name: name.clone(),
                    parameters: parameters.clone(),
                    body: body.clone(),
                }),
                Statement::Variable { name, value } => {
                    attributes.push(ClassAttribute {
                        name: name.clone(),
                        value: value.clone(),
                    });
                }
                Statement::Assignment {
                    name,
                    operator,
                    value,
                } if *operator == AssignmentOperator::Assign => {
                    attributes.push(ClassAttribute {
                        name: name.clone(),
                        value: value.clone(),
                    });
                }
                other => return Err(format!("Invalid class body member: {:?}", other)),
            }
        }

        Ok(Statement::Class {
            name,
            methods,
            attributes,
        })
    }

    fn parse_return(&mut self) -> Result<Statement, String> {
        self.consume(TokenKind::Return, "Expected 'return'.")?;

        if self.check(TokenKind::Newline)
            || self.check(TokenKind::Dedent)
            || self.check(TokenKind::Eof)
        {
            return Ok(Statement::Return(None));
        }

        let parenthesized = self.match_token(TokenKind::LeftParen);

        if parenthesized && self.match_token(TokenKind::RightParen) {
            return Ok(Statement::Return(None));
        }

        let mut values = vec![self.parse_expression(0)?];

        while self.match_token(TokenKind::Comma) {
            values.push(self.parse_expression(0)?);
        }

        if parenthesized {
            self.consume(TokenKind::RightParen, "Expected ')' after return values.")?;
        }

        Ok(Statement::Return(Some(values)))
    }

    // ---------------------------------------------------------
    // Exception handling
    // ---------------------------------------------------------

    fn parse_try(&mut self) -> Result<Statement, String> {
        self.consume(TokenKind::Try, "Expected 'try'.")?;
        self.consume(TokenKind::Colon, "Expected ':' after 'try'.")?;
        let body = self.parse_block()?;

        let mut catches = Vec::new();
        let mut finally_body = None;

        loop {
            self.skip_newlines();

            if self.match_token(TokenKind::Catch) {
                catches.push(self.parse_catch_clause()?);
            } else if self.match_token(TokenKind::Finally) {
                self.consume(TokenKind::Colon, "Expected ':' after 'finally'.")?;
                finally_body = Some(self.parse_block()?);
                break;
            } else {
                // The try block ended (a new statement or 'stop' follows).
                break;
            }
        }

        if catches.is_empty() && finally_body.is_none() {
            return Err("'try' must have at least one 'catch' or 'finally' block.".into());
        }

        Ok(Statement::Try {
            body,
            catches,
            finally_body,
        })
    }

    fn parse_catch_clause(&mut self) -> Result<CatchClause, String> {
        let mut category = None;
        let mut variable = None;

        if self.check(TokenKind::String) {
            let token = self.advance();
            category = Some(token.lexeme[1..token.lexeme.len() - 1].to_string());

            if self.check_keyword("as") {
                self.advance();
                variable =
                    Some(self.consume_identifier("Expected catch variable name after 'as'.")?);
            }
        } else if self.check(TokenKind::Identifier) {
            variable = Some(self.consume_identifier("Expected catch variable name.")?);
        }

        self.consume(TokenKind::Colon, "Expected ':' after catch clause.")?;
        let body = self.parse_block()?;

        Ok(CatchClause {
            category,
            variable,
            body,
        })
    }

    fn check_keyword(&self, word: &str) -> bool {
        self.check(TokenKind::Identifier)
            && self
                .tokens
                .get(self.current)
                .is_some_and(|token| token.lexeme == word)
    }

    fn parse_raise(&mut self) -> Result<Statement, String> {
        self.consume(TokenKind::Raise, "Expected 'raise'.")?;

        if self.check(TokenKind::Newline)
            || self.check(TokenKind::Dedent)
            || self.check(TokenKind::Eof)
        {
            return Err("'raise' requires an error value or message.".into());
        }

        let value = self.parse_expression(0)?;
        let mut category = None;

        if self.check(TokenKind::Identifier)
            && self
                .tokens
                .get(self.current)
                .is_some_and(|token| token.lexeme == "as")
        {
            self.advance();
            let token = self.consume(
                TokenKind::String,
                "Expected a string category after 'as' in 'raise'.",
            )?;
            category = Some(token.lexeme[1..token.lexeme.len() - 1].to_string());
        }

        Ok(Statement::Raise { value, category })
    }

    // ---------------------------------------------------------
    // Imports
    // ---------------------------------------------------------

    fn parse_import(&mut self) -> Result<Statement, String> {
        self.consume(TokenKind::Get, "Expected 'get'.")?;
        let module = self.consume_module_path("Expected module name after 'get'.")?;
        let alias = if self.check(TokenKind::Identifier)
            && self
                .tokens
                .get(self.current)
                .is_some_and(|t| t.lexeme == "as")
        {
            self.advance();
            Some(self.consume_identifier("Expected alias after 'as'.")?)
        } else {
            None
        };
        if let Some(alias) = alias {
            return Ok(Statement::ImportAlias { module, alias });
        }
        Ok(Statement::Import { module, item: None })
    }

    fn parse_specific_import(&mut self) -> Result<Statement, String> {
        self.consume(TokenKind::From, "Expected 'from'.")?;

        let module = self.consume_module_path("Expected module name after 'from'.")?;
        self.consume(TokenKind::Get, "Expected 'get' after module name.")?;
        let mut items = Vec::new();
        loop {
            let item = self.consume_identifier("Expected item name after 'get'.")?;
            let alias = if self.check(TokenKind::Identifier)
                && self
                    .tokens
                    .get(self.current)
                    .is_some_and(|t| t.lexeme == "as")
            {
                self.advance();
                Some(self.consume_identifier("Expected alias after 'as'.")?)
            } else {
                None
            };
            items.push((item, alias));
            if !self.match_token(TokenKind::Comma) {
                break;
            }
        }
        if items.len() == 1 && items[0].1.is_none() {
            Ok(Statement::Import {
                module,
                item: Some(items.remove(0).0),
            })
        } else {
            Ok(Statement::ImportNames { module, items })
        }
    }

    fn consume_module_path(&mut self, message: &str) -> Result<String, String> {
        let mut path = self.consume_identifier(message)?;
        while self.match_token(TokenKind::Dot) {
            path.push('.');
            path.push_str(&self.consume_identifier("Expected module name after '.'.")?);
        }
        Ok(path)
    }

    // ---------------------------------------------------------
    // Indentation-based blocks
    // ---------------------------------------------------------

    fn parse_block(&mut self) -> Result<Vec<Statement>, String> {
        self.skip_newlines();

        self.consume(TokenKind::Indent, "Expected an indented block.")?;

        let mut statements = Vec::new();

        self.skip_newlines();

        while !self.check(TokenKind::Dedent) && !self.is_at_end() {
            statements.push(self.parse_statement()?);
            self.skip_newlines();
        }

        self.consume(TokenKind::Dedent, "Expected the end of the indented block.")?;

        Ok(statements)
    }

    // ---------------------------------------------------------
    // Expressions and operator precedence
    // ---------------------------------------------------------

    fn parse_expression(&mut self, min_precedence: u8) -> Result<Expression, String> {
        let start_location =
            self.tokens
                .get(self.current)
                .map(|token| crate::tokens::SourceLocation {
                    line: token.line,
                    column: token.column,
                });

        let mut left = self.parse_unary()?;

        while let Some((operator, precedence)) = self.current_binary_operator() {
            if precedence < min_precedence {
                break;
            }

            let operator_location =
                self.tokens
                    .get(self.current)
                    .map(|token| crate::tokens::SourceLocation {
                        line: token.line,
                        column: token.column,
                    });

            self.advance();

            let right_minimum = if matches!(operator, BinaryOperator::Power) {
                precedence
            } else {
                precedence + 1
            };
            let right = self.parse_expression(right_minimum)?;

            let binary = Expression::Binary {
                left: Box::new(left),
                operator,
                right: Box::new(right),
            };

            left = match operator_location {
                Some(location) => Expression::Located {
                    location,
                    expression: Box::new(binary),
                },
                None => binary,
            };
        }

        Ok(match start_location {
            Some(location) => Expression::Located {
                location,
                expression: Box::new(left),
            },
            None => left,
        })
    }

    fn parse_unary(&mut self) -> Result<Expression, String> {
        if self.match_token(TokenKind::Minus) {
            // Exponentiation binds more tightly than unary minus:
            // -2 ** 2 is -(2 ** 2), while 2 ** -2 remains valid.
            let operand = self.parse_expression(6)?;

            return Ok(Expression::Unary {
                operator: UnaryOperator::Negative,
                operand: Box::new(operand),
            });
        }

        if self.match_token(TokenKind::Not) {
            let operand = self.parse_unary()?;

            return Ok(Expression::Unary {
                operator: UnaryOperator::Not,
                operand: Box::new(operand),
            });
        }

        self.parse_postfix()
    }

    fn parse_postfix(&mut self) -> Result<Expression, String> {
        let mut expression = self.parse_primary()?;

        loop {
            if self.match_token(TokenKind::LeftBracket) {
                let index = self.parse_expression(0)?;

                self.consume(TokenKind::RightBracket, "Expected ']' after index.")?;

                expression = Expression::Index {
                    object: Box::new(expression),
                    index: Box::new(index),
                };
            } else if self.match_token(TokenKind::Dot) {
                // `get` is a Nova keyword for imports, but it is also a valid
                // member name after a dot (for example, Collections.get(...)).
                let name = self.consume_member_name("Expected a member name after '.'.")?;
                let receiver = expression.clone();

                expression = Expression::Member {
                    object: Box::new(expression),
                    name,
                };

                if self.match_token(TokenKind::LeftParen) {
                    let call_name = qualified_name(&expression).ok_or_else(|| {
                        "Only named functions can be called through a module.".to_string()
                    })?;
                    let receiver_path = qualified_name(&receiver).ok_or_else(|| {
                        "Only named functions can be called through a module.".to_string()
                    })?;
                    if crate::stdlib::is_builtin_module_path(&receiver_path) {
                        // Builtin module call: no receiver argument.
                        expression = self.finish_call(call_name)?;
                    } else {
                        // Object method call: pass the receiver as the first
                        // argument. The VM strips it only when it turns out to be
                        // a module alias/reference, and keeps it for real objects.
                        expression = self.finish_call_with_receiver(receiver, call_name)?;
                    }
                }
            } else {
                break;
            }
        }

        Ok(expression)
    }

    fn current_binary_operator(&self) -> Option<(BinaryOperator, u8)> {
        match self.peek_kind()? {
            TokenKind::Or => Some((BinaryOperator::Or, 1)),
            TokenKind::And => Some((BinaryOperator::And, 2)),

            TokenKind::EqualEqual => Some((BinaryOperator::Equal, 3)),
            TokenKind::NotEqual => Some((BinaryOperator::NotEqual, 3)),
            TokenKind::LessThan => Some((BinaryOperator::LessThan, 3)),
            TokenKind::GreaterThan => Some((BinaryOperator::GreaterThan, 3)),
            TokenKind::LessEqual => Some((BinaryOperator::LessEqual, 3)),
            TokenKind::GreaterEqual => Some((BinaryOperator::GreaterEqual, 3)),

            TokenKind::Plus => Some((BinaryOperator::Add, 4)),
            TokenKind::Minus => Some((BinaryOperator::Subtract, 4)),

            TokenKind::Multiply => Some((BinaryOperator::Multiply, 5)),
            TokenKind::Divide => Some((BinaryOperator::Divide, 5)),
            TokenKind::Modulo => Some((BinaryOperator::Modulo, 5)),
            TokenKind::Power => Some((BinaryOperator::Power, 6)),

            _ => None,
        }
    }

    fn parse_primary(&mut self) -> Result<Expression, String> {
        let token = self.advance().clone();

        match token.kind {
            TokenKind::Integer => {
                let value = token
                    .lexeme
                    .parse::<i64>()
                    .map_err(|_| format!("Invalid integer at line {}.", token.line))?;

                Ok(Expression::Integer(value))
            }

            TokenKind::Float => {
                let value = token.lexeme.parse::<f64>().map_err(|_| {
                    format!(
                        "Invalid float at line {}, column {}.",
                        token.line, token.column
                    )
                })?;

                if !value.is_finite() {
                    return Err(format!(
                        "Float literal must be finite at line {}, column {}.",
                        token.line, token.column
                    ));
                }

                Ok(Expression::Float(value))
            }

            TokenKind::String => {
                let value = decode_string_literal(&token.lexeme).map_err(|error| {
                    format!("{} At line {}, column {}.", error, token.line, token.column)
                })?;

                Ok(Expression::String(value))
            }

            TokenKind::FString => self.parse_f_string(&token.lexeme, token.line, token.column),

            TokenKind::Boolean => Ok(Expression::Boolean(token.lexeme == "true")),

            TokenKind::None => Ok(Expression::None),

            TokenKind::Identifier => {
                let name = token.lexeme;

                if self.match_token(TokenKind::LeftParen) {
                    self.finish_call(name)
                } else {
                    Ok(Expression::Identifier(name))
                }
            }

            TokenKind::Delay => {
                self.consume(TokenKind::LeftParen, "Expected '(' after delay.")?;

                let argument = self.parse_expression(0)?;

                self.consume(TokenKind::RightParen, "Expected ')' after delay argument.")?;

                Ok(Expression::Call {
                    name: "delay".to_string(),
                    arguments: vec![argument],
                })
            }

            TokenKind::Lambda => {
                let mut parameters = Vec::new();
                loop {
                    let param = self.consume_identifier("Expected lambda parameter.")?;
                    parameters.push(param);
                    if self.match_token(TokenKind::Comma) {
                        continue;
                    }
                    break;
                }
                self.consume(TokenKind::Colon, "Expected ':' after lambda parameters.")?;
                let body = self.parse_expression(0)?;
                Ok(Expression::Lambda {
                    parameters,
                    body: Box::new(body),
                })
            }

            TokenKind::LeftParen => {
                let expression = self.parse_expression(0)?;

                self.consume(TokenKind::RightParen, "Expected ')' after expression.")?;

                Ok(Expression::Grouped(Box::new(expression)))
            }

            TokenKind::LeftBracket => self.parse_list(),

            TokenKind::LeftBrace => self.parse_dictionary(),

            _ => Err(format!(
                "Expected an expression at line {}, column {}.",
                token.line, token.column
            )),
        }
    }

    // ---------------------------------------------------------
    // F-string parsing
    // ---------------------------------------------------------

    fn parse_f_string(
        &self,
        lexeme: &str,
        line: usize,
        column: usize,
    ) -> Result<Expression, String> {
        let characters: Vec<char> = lexeme.chars().collect();

        if characters.len() < 3
            || characters[0] != 'f'
            || !matches!(characters[1], '\'' | '"')
            || characters.last() != Some(&characters[1])
        {
            return Err(format!(
                "Invalid f-string token at line {}, column {}.",
                line, column
            ));
        }

        let content_end = characters.len() - 1;
        let mut index = 2;
        let mut text = String::new();
        let mut parts: Vec<Expression> = Vec::new();

        while index < content_end {
            match characters[index] {
                '\\' => {
                    index += 1;

                    if index >= content_end {
                        return Err(format!(
                            "Unterminated f-string escape at line {}, column {}.",
                            line, column
                        ));
                    }

                    text.push(decode_escape(characters[index]).ok_or_else(|| {
                        format!(
                            "Unsupported f-string escape '\\{}' at line {}, column {}.",
                            characters[index], line, column
                        )
                    })?);

                    index += 1;
                }

                '{' if characters.get(index + 1) == Some(&'{') => {
                    text.push('{');
                    index += 2;
                }

                '{' => {
                    if !text.is_empty() {
                        parts.push(Expression::String(std::mem::take(&mut text)));
                    }

                    let expression_start = index + 1;

                    let expression_end =
                        find_f_string_expression_end(&characters, expression_start, content_end)?;

                    let expression_source: String = characters[expression_start..expression_end]
                        .iter()
                        .collect();

                    if expression_source.trim().is_empty() {
                        return Err(format!(
                            "F-string interpolation cannot be empty at line {}, column {}.",
                            line, column
                        ));
                    }

                    // Whitespace around an interpolation is formatting, not a
                    // code-block indent. Trim it before invoking the normal lexer.
                    let leading_whitespace = expression_source
                        .chars()
                        .take_while(|character| character.is_whitespace())
                        .count();

                    let trimmed_expression = expression_source.trim();

                    let mut tokens =
                        Lexer::new(trimmed_expression).tokenize().map_err(|error| {
                            format!(
                                "Invalid f-string expression at line {}, column {}: {}",
                                line, column, error
                            )
                        })?;

                    // Rebase embedded expression token locations to the original
                    // source so runtime errors point into the f-string.
                    let column_offset = column + expression_start + leading_whitespace - 1;

                    for token in &mut tokens {
                        token.line += line - 1;

                        if token.line == line {
                            token.column += column_offset;
                        }
                    }

                    let mut expression_parser = Parser::new(tokens);

                    let expression = expression_parser.parse_expression(0).map_err(|error| {
                        format!(
                            "Invalid f-string expression at line {}, column {}: {}",
                            line, column, error
                        )
                    })?;

                    if !expression_parser.is_at_end() {
                        return Err(format!(
                            "Unexpected token after f-string expression at line {}, column {}.",
                            line, column
                        ));
                    }

                    // Reuse Nova's normal str() conversion and string addition.
                    // The VM and legacy AST runtime already support both, so
                    // f-strings require no new bytecode instruction.
                    parts.push(Expression::Call {
                        name: "str".to_string(),
                        arguments: vec![expression],
                    });

                    index = expression_end + 1;
                }

                '}' if characters.get(index + 1) == Some(&'}') => {
                    text.push('}');
                    index += 2;
                }

                '}' => {
                    return Err(format!(
                        "Unmatched '}}' in f-string at line {}, column {}.",
                        line, column
                    ));
                }

                character => {
                    text.push(character);
                    index += 1;
                }
            }
        }

        if !text.is_empty() {
            parts.push(Expression::String(text));
        }

        let mut parts = parts.into_iter();

        let Some(mut result) = parts.next() else {
            return Ok(Expression::String(String::new()));
        };

        for part in parts {
            result = Expression::Binary {
                left: Box::new(result),
                operator: BinaryOperator::Add,
                right: Box::new(part),
            };
        }

        Ok(result)
    }

    // ---------------------------------------------------------
    // Function calls
    // ---------------------------------------------------------

    fn finish_call(&mut self, name: String) -> Result<Expression, String> {
        self.finish_call_with_arguments(name, Vec::new())
    }

    /// Builds a call whose first argument is `receiver`, used for dotted method
    /// calls (`receiver.method(...)`). The VM decides whether that leading
    /// receiver is a module (and strips it) or an object (and keeps it).
    fn finish_call_with_receiver(
        &mut self,
        receiver: Expression,
        name: String,
    ) -> Result<Expression, String> {
        self.finish_call_with_arguments(name, vec![receiver])
    }

    fn finish_call_with_arguments(
        &mut self,
        name: String,
        mut arguments: Vec<Expression>,
    ) -> Result<Expression, String> {
        let mut named_arguments = Vec::new();
        let mut saw_named_argument = false;

        if !self.check(TokenKind::RightParen) {
            loop {
                // Named arguments are represented internally as one trailing
                // Dictionary argument. This preserves the existing Call AST and
                // lets native functions opt into named options without changing
                // positional-call behavior.
                if self.check(TokenKind::Identifier)
                    && self.peek_next_kind() == Some(TokenKind::Colon)
                {
                    saw_named_argument = true;
                    let key = self.advance().lexeme.clone();
                    self.consume(TokenKind::Colon, "Expected ':' after named argument.")?;
                    let value = self.parse_expression(0)?;
                    named_arguments.push((Expression::String(key), value));
                } else {
                    if saw_named_argument {
                        return self
                            .error("Positional arguments must come before named arguments.");
                    }
                    arguments.push(self.parse_expression(0)?);
                }

                if !self.match_token(TokenKind::Comma) {
                    break;
                }
            }
        }

        if !named_arguments.is_empty() {
            arguments.push(Expression::Dictionary(named_arguments));
        }

        self.consume(
            TokenKind::RightParen,
            "Expected ')' after function arguments.",
        )?;

        Ok(Expression::Call { name, arguments })
    }

    // ---------------------------------------------------------
    // Lists
    // ---------------------------------------------------------

    fn parse_list(&mut self) -> Result<Expression, String> {
        let mut elements = Vec::new();

        if !self.check(TokenKind::RightBracket) {
            loop {
                elements.push(self.parse_expression(0)?);

                if !self.match_token(TokenKind::Comma) {
                    break;
                }

                if self.check(TokenKind::RightBracket) {
                    break;
                }
            }
        }

        self.consume(TokenKind::RightBracket, "Expected ']' after list elements.")?;

        Ok(Expression::List(elements))
    }

    // ---------------------------------------------------------
    // Dictionaries
    // ---------------------------------------------------------

    fn parse_dictionary(&mut self) -> Result<Expression, String> {
        let mut entries = Vec::new();

        if !self.check(TokenKind::RightBrace) {
            loop {
                let key = self.parse_expression(0)?;

                self.consume(
                    TokenKind::Colon,
                    "Expected ':' between dictionary key and value.",
                )?;

                let value = self.parse_expression(0)?;

                entries.push((key, value));

                if !self.match_token(TokenKind::Comma) {
                    break;
                }

                if self.check(TokenKind::RightBrace) {
                    break;
                }
            }
        }

        self.consume(
            TokenKind::RightBrace,
            "Expected '}' after dictionary entries.",
        )?;

        Ok(Expression::Dictionary(entries))
    }

    // ---------------------------------------------------------
    // Token utilities
    // ---------------------------------------------------------

    fn consume_identifier(&mut self, message: &str) -> Result<String, String> {
        if self.check(TokenKind::Identifier) {
            Ok(self.advance().lexeme.clone())
        } else {
            self.error(message)
        }
    }

    fn consume_member_name(&mut self, message: &str) -> Result<String, String> {
        match self.peek_kind() {
            Some(TokenKind::Identifier | TokenKind::Get) => Ok(self.advance().lexeme.clone()),
            _ => self.error(message),
        }
    }

    fn looks_like_unpack_assignment(&self) -> bool {
        if !self.check(TokenKind::Identifier) {
            return false;
        }

        let mut index = self.current + 1;

        if self.tokens.get(index).map(|token| &token.kind) != Some(&TokenKind::Comma) {
            return false;
        }

        loop {
            index += 1;

            if self.tokens.get(index).map(|token| &token.kind) != Some(&TokenKind::Identifier) {
                return false;
            }

            index += 1;

            match self.tokens.get(index).map(|token| &token.kind) {
                Some(TokenKind::Comma) => {}
                Some(TokenKind::Equal) => return true,
                _ => return false,
            }
        }
    }

    fn looks_like_member_assignment(&self) -> bool {
        self.check(TokenKind::Identifier)
            && self
                .tokens
                .get(self.current + 1)
                .is_some_and(|token| token.kind == TokenKind::Dot)
            && self
                .tokens
                .get(self.current + 2)
                .is_some_and(|token| matches!(token.kind, TokenKind::Identifier | TokenKind::Get))
            && self
                .tokens
                .get(self.current + 3)
                .is_some_and(|token| token.kind == TokenKind::Equal)
    }

    fn looks_like_index_assignment(&self) -> bool {
        if !self.check(TokenKind::Identifier) {
            return false;
        }

        let mut cursor = self.current + 1;

        loop {
            if self.tokens.get(cursor).map(|token| &token.kind) != Some(&TokenKind::LeftBracket) {
                return false;
            }

            let mut closers = vec![TokenKind::RightBracket];
            cursor += 1;

            while let Some(token) = self.tokens.get(cursor) {
                match token.kind {
                    TokenKind::LeftParen => closers.push(TokenKind::RightParen),
                    TokenKind::LeftBracket => closers.push(TokenKind::RightBracket),
                    TokenKind::LeftBrace => closers.push(TokenKind::RightBrace),

                    TokenKind::RightParen | TokenKind::RightBracket | TokenKind::RightBrace => {
                        if closers.last() != Some(&token.kind) {
                            return false;
                        }

                        closers.pop();

                        if closers.is_empty() {
                            cursor += 1;
                            break;
                        }
                    }

                    _ => {}
                }

                cursor += 1;
            }

            match self.tokens.get(cursor).map(|token| &token.kind) {
                Some(
                    TokenKind::Equal
                    | TokenKind::PlusEqual
                    | TokenKind::MinusEqual
                    | TokenKind::MultiplyEqual
                    | TokenKind::DivideEqual
                    | TokenKind::ModuloEqual
                    | TokenKind::PowerEqual,
                ) => return true,

                Some(TokenKind::LeftBracket) => {}

                _ => return false,
            }
        }
    }

    fn consume(&mut self, kind: TokenKind, message: &str) -> Result<&Token, String> {
        if self.check(kind) {
            Ok(self.advance())
        } else {
            self.error(message)
        }
    }

    fn match_token(&mut self, kind: TokenKind) -> bool {
        if self.check(kind) {
            self.advance();
            true
        } else {
            false
        }
    }

    fn check(&self, kind: TokenKind) -> bool {
        self.peek_kind() == Some(kind)
    }

    fn peek_kind(&self) -> Option<TokenKind> {
        self.tokens
            .get(self.current)
            .map(|token| token.kind.clone())
    }

    fn peek_next_kind(&self) -> Option<TokenKind> {
        self.tokens
            .get(self.current + 1)
            .map(|token| token.kind.clone())
    }

    fn advance(&mut self) -> &Token {
        if self.current < self.tokens.len() && !self.is_at_end() {
            self.current += 1;
        }

        let index = self
            .current
            .saturating_sub(1)
            .min(self.tokens.len().saturating_sub(1));

        &self.tokens[index]
    }

    fn is_at_end(&self) -> bool {
        self.peek_kind() == Some(TokenKind::Eof)
    }

    fn skip_newlines(&mut self) {
        while self.match_token(TokenKind::Newline) {}
    }

    fn error<T>(&self, message: &str) -> Result<T, String> {
        if let Some(token) = self.tokens.get(self.current) {
            Err(format!(
                "{} At line {}, column {}.",
                message, token.line, token.column
            ))
        } else {
            Err(message.to_string())
        }
    }
}

// ---------------------------------------------------------
// Shared f-string helpers
// ---------------------------------------------------------

fn decode_escape(character: char) -> Option<char> {
    Some(match character {
        'n' => '\n',
        't' => '\t',
        'r' => '\r',
        '\\' => '\\',
        '"' => '"',
        '\'' => '\'',
        _ => return None,
    })
}

fn find_f_string_expression_end(
    characters: &[char],
    start: usize,
    limit: usize,
) -> Result<usize, String> {
    let mut index = start;
    let mut expected_closers: Vec<char> = Vec::new();
    let mut quote: Option<char> = None;

    while index < limit {
        let character = characters[index];

        if let Some(active_quote) = quote {
            if character == '\\' {
                index += 2;
            } else {
                if character == active_quote {
                    quote = None;
                }

                index += 1;
            }

            continue;
        }

        match character {
            '\'' | '"' => {
                quote = Some(character);
                index += 1;
            }

            '(' => {
                expected_closers.push(')');
                index += 1;
            }

            '[' => {
                expected_closers.push(']');
                index += 1;
            }

            '{' => {
                expected_closers.push('}');
                index += 1;
            }

            ')' | ']' | '}' => {
                if expected_closers.last() == Some(&character) {
                    expected_closers.pop();
                    index += 1;
                } else if character == '}' && expected_closers.is_empty() {
                    return Ok(index);
                } else {
                    return Err(format!(
                        "Mismatched '{}' in f-string expression.",
                        character
                    ));
                }
            }

            '\n' | '\r' => {
                return Err("F-string expressions must stay on one line.".into());
            }

            _ => {
                index += 1;
            }
        }
    }

    if quote.is_some() {
        Err("Unterminated string inside f-string expression.".into())
    } else if !expected_closers.is_empty() {
        Err("Unclosed delimiter inside f-string expression.".into())
    } else {
        Err("Unterminated f-string interpolation; expected '}'.".into())
    }
}

fn qualified_name(expression: &Expression) -> Option<String> {
    match expression {
        Expression::Identifier(name) => Some(name.clone()),

        Expression::Member { object, name } => {
            Some(format!("{}.{}", qualified_name(object)?, name))
        }

        _ => None,
    }
}

fn decode_string_literal(literal: &str) -> Result<String, String> {
    let mut characters = literal.chars();

    let quote = characters
        .next()
        .ok_or_else(|| "Invalid empty string token.".to_string())?;

    if !matches!(quote, '\'' | '"') || characters.next_back() != Some(quote) {
        return Err("Invalid string token delimiters.".into());
    }

    let mut decoded = String::new();
    let mut content = characters.peekable();

    while let Some(character) = content.next() {
        if character != '\\' {
            decoded.push(character);
            continue;
        }

        let escaped = content
            .next()
            .ok_or_else(|| "Unterminated escape sequence.".to_string())?;

        decoded.push(match escaped {
            'n' => '\n',
            't' => '\t',
            'r' => '\r',
            '\\' => '\\',
            '"' => '"',
            '\'' => '\'',
            other => return Err(format!("Unsupported escape sequence '\\{}'.", other)),
        });
    }

    Ok(decoded)
}

// ---------------------------------------------------------
// F-string tests
// ---------------------------------------------------------

#[cfg(all(test, feature = "legacy-vm"))]
mod f_string_tests {
    use crate::compiler;
    use crate::lexer::Lexer;
    use crate::vm::Vm;

    use super::Parser;

    fn run_source(source: &str) -> Result<Vm, String> {
        let tokens = Lexer::new(source).tokenize()?;
        let program = Parser::new(tokens).parse()?;
        let chunk = compiler::compile(&program)?;

        let mut vm = Vm::new(chunk);
        vm.run().map_err(|error| error.to_string())?;

        Ok(vm)
    }

    #[test]
    fn interpolates_variables_and_literal_text() {
        let vm = run_source(
            r#"name = "Nova"
version = 1
message = f"Welcome to { name } version {version}!"
print(message)
stop"#,
        )
        .unwrap();

        assert_eq!(vm.output(), &["Welcome to Nova version 1!".to_string()]);
    }

    #[test]
    fn interpolates_arithmetic_function_calls_and_module_calls() {
        let vm = run_source(
            r#"get Math
function double(value):
    return(value * 2)
message = f"{double(5)} / {Math.sqrt(81)} / {2 + 3}"
print(message)
stop"#,
        )
        .unwrap();

        assert_eq!(vm.output(), &["10 / 9 / 5".to_string()]);
    }

    #[test]
    fn escaped_braces_are_literal_text() {
        let vm = run_source(
            r#"name = "Nova"
message = f"{{name}}: {{{name}}}"
print(message)
stop"#,
        )
        .unwrap();

        assert_eq!(vm.output(), &["{name}: {Nova}".to_string()]);
    }

    #[test]
    fn f_string_without_interpolation_is_a_normal_string() {
        let vm = run_source(
            r#"message = f"Hello world!"
print(message)
stop"#,
        )
        .unwrap();

        assert_eq!(vm.output(), &["Hello world!".to_string()]);
    }

    #[test]
    fn interpolates_dictionary_indexes_and_quoted_strings() {
        let vm = run_source(
            r#"config = {"name": "Nova"}
message = f"Hello {config["name"]}!"
quoted = f"Say {"hello"}"
print(message)
print(quoted)
stop"#,
        )
        .unwrap();

        assert_eq!(
            vm.output(),
            &["Hello Nova!".to_string(), "Say hello".to_string(),]
        );
    }

    #[test]
    fn malformed_f_string_braces_are_rejected() {
        for source in [
            r#"message = f"value: {name"
stop"#,
            r#"message = f"unexpected } brace"
stop"#,
            r#"message = f"empty {} expression"
stop"#,
        ] {
            let tokens = Lexer::new(source).tokenize();

            if let Ok(tokens) = tokens {
                assert!(Parser::new(tokens).parse().is_err())
            }
        }
    }
}

// ---------------------------------------------------------
// Existing multiline dictionary tests
// ---------------------------------------------------------

#[cfg(test)]
mod multiline_dictionary_tests {
    use crate::lexer::Lexer;

    use super::Parser;

    #[test]
    fn parses_nested_multiline_dictionaries_and_lists() {
        let source = r#"
settings = {
    "name": "Nova",
    "build": {
        "enabled": true,
        "features": [
            "compiler",
            "ui",
        ],
    },
}
stop
"#;

        let mut lexer = Lexer::new(source);
        let tokens = lexer.tokenize().expect("source should tokenize");
        let mut parser = Parser::new(tokens);
        let program = parser.parse().expect("multiline dictionary should parse");

        assert_eq!(program.statements.len(), 2);
    }

    #[test]
    fn parses_keyword_named_module_member_calls() {
        let source = r#"
get Collections
config = {"name": "Nova"}
name = Collections.get(config, "name")
stop
"#;

        let tokens = Lexer::new(source)
            .tokenize()
            .expect("source should tokenize");

        let mut parser = Parser::new(tokens);

        let program = parser
            .parse()
            .expect("keyword named module member should parse");

        assert_eq!(program.statements.len(), 4);
    }
}
