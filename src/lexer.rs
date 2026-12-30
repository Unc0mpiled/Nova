use crate::tokens::{Token, TokenKind};

pub struct Lexer {
    source: Vec<char>,
    current: usize,
    line: usize,
    column: usize,
    indent_stack: Vec<usize>,
    delimiters: Vec<TokenKind>,
    tokens: Vec<Token>,
}

impl Lexer {
    pub fn new(source: &str) -> Self {
        Self {
            source: source.chars().collect(),
            current: 0,
            line: 1,
            column: 1,
            indent_stack: vec![0],
            delimiters: Vec::new(),
            tokens: Vec::new(),
        }
    }

    pub fn tokenize(&mut self) -> Result<Vec<Token>, String> {
        while !self.is_at_end() {
            if self.column == 1 {
                if self.delimiters.is_empty() {
                    self.handle_indentation()?;
                } else {
                    self.skip_continuation_indentation()?;
                }

                if self.is_at_end() {
                    break;
                }

                if self.peek() == Some('\n') {
                    self.advance();
                    continue;
                }

                if self.peek() == Some('#') {
                    self.skip_comment();

                    if self.peek() == Some('\n') {
                        self.advance();
                    }

                    continue;
                }
            }

            match self.peek() {
                Some(' ') => {
                    self.advance();
                }

                Some('\t') => {
                    return Err(format!(
                        "Unexpected tab at line {}, column {}.",
                        self.line, self.column
                    ));
                }

                Some('\n') => {
                    let line = self.line;
                    let column = self.column;

                    self.advance();

                    if self.delimiters.is_empty() {
                        self.tokens.push(Token::new(
                            TokenKind::Newline,
                            "\n".to_string(),
                            line,
                            column,
                        ));
                    }
                }

                Some('\r') if self.peek_next() == Some('\n') => {
                    let line = self.line;
                    let column = self.column;

                    self.advance();
                    self.advance();

                    if self.delimiters.is_empty() {
                        self.tokens.push(Token::new(
                            TokenKind::Newline,
                            "\r\n".to_string(),
                            line,
                            column,
                        ));
                    }
                }

                Some('#') => {
                    self.skip_comment();
                }

                // An f immediately followed by a quote starts an f-string.
                Some('f') if matches!(self.peek_next(), Some('"' | '\'')) => {
                    self.read_f_string()?;
                }

                Some('"') | Some('\'') => {
                    self.read_string()?;
                }

                Some(c) if c.is_ascii_digit() => {
                    self.read_number();
                }

                Some(c) if c.is_alphabetic() || c == '_' => {
                    self.read_identifier();
                }

                Some('+') => {
                    self.read_operator(TokenKind::Plus, Some(('=', TokenKind::PlusEqual)));
                }

                Some('-') => {
                    self.read_operator(TokenKind::Minus, Some(('=', TokenKind::MinusEqual)));
                }

                Some('*') => {
                    let start = self.current;
                    let line = self.line;
                    let column = self.column;
                    self.advance();
                    let kind = if self.peek() == Some('*') {
                        self.advance();
                        if self.peek() == Some('=') {
                            self.advance();
                            TokenKind::PowerEqual
                        } else {
                            TokenKind::Power
                        }
                    } else if self.peek() == Some('=') {
                        self.advance();
                        TokenKind::MultiplyEqual
                    } else {
                        TokenKind::Multiply
                    };
                    self.add_token_from(kind, start, line, column);
                }

                Some('/') => {
                    self.read_operator(TokenKind::Divide, Some(('=', TokenKind::DivideEqual)));
                }

                Some('%') => {
                    self.read_operator(TokenKind::Modulo, Some(('=', TokenKind::ModuloEqual)));
                }

                Some('=') => {
                    self.read_operator(TokenKind::Equal, Some(('=', TokenKind::EqualEqual)));
                }

                Some('!') => {
                    self.advance();

                    if self.peek() == Some('=') {
                        self.advance();
                        self.add_token_from(
                            TokenKind::NotEqual,
                            self.current - 2,
                            self.line,
                            self.column - 2,
                        );
                    } else {
                        return Err(format!(
                            "Unexpected '!' at line {}, column {}.",
                            self.line,
                            self.column - 1
                        ));
                    }
                }

                Some('<') => {
                    self.read_operator(TokenKind::LessThan, Some(('=', TokenKind::LessEqual)));
                }

                Some('>') => {
                    self.read_operator(
                        TokenKind::GreaterThan,
                        Some(('=', TokenKind::GreaterEqual)),
                    );
                }

                Some('(') => self.single_char(TokenKind::LeftParen),
                Some(')') => self.single_char(TokenKind::RightParen),
                Some(':') => self.single_char(TokenKind::Colon),
                Some(',') => self.single_char(TokenKind::Comma),
                Some(';') => self.single_char(TokenKind::Semicolon),
                Some('.') => self.single_char(TokenKind::Dot),
                Some('[') => self.single_char(TokenKind::LeftBracket),
                Some(']') => self.single_char(TokenKind::RightBracket),
                Some('{') => self.single_char(TokenKind::LeftBrace),
                Some('}') => self.single_char(TokenKind::RightBrace),

                Some(c) => {
                    return Err(format!(
                        "Unexpected character '{}' at line {}, column {}.",
                        c, self.line, self.column
                    ));
                }

                None => break,
            }
        }

        while self.indent_stack.len() > 1 {
            self.indent_stack.pop();
            self.add_token_at(TokenKind::Dedent, self.line, self.column);
        }

        self.add_token_at(TokenKind::Eof, self.line, self.column);

        Ok(self.tokens.clone())
    }

    fn skip_continuation_indentation(&mut self) -> Result<(), String> {
        while self.peek() == Some(' ') {
            self.advance();
        }

        if self.peek() == Some('\t') {
            return Err(format!(
                "Tabs are not allowed for indentation at line {}.",
                self.line
            ));
        }

        Ok(())
    }

    fn handle_indentation(&mut self) -> Result<(), String> {
        let start_column = self.column;
        let mut indentation = 0;

        while self.peek() == Some(' ') {
            indentation += 1;
            self.advance();
        }

        if self.peek() == Some('\t') {
            return Err(format!(
                "Tabs are not allowed for indentation at line {}.",
                self.line
            ));
        }

        if matches!(self.peek(), Some('\n' | '\r') | None | Some('#')) {
            return Ok(());
        }

        let current_indent = *self.indent_stack.last().unwrap();

        if indentation > current_indent {
            let difference = indentation - current_indent;

            if difference > 4 {
                return Err(format!(
                    "Indentation increased by more than 4 spaces at line {}.",
                    self.line
                ));
            }

            self.indent_stack.push(indentation);

            self.add_token_at(TokenKind::Indent, self.line, start_column);
        } else if indentation < current_indent {
            while indentation < *self.indent_stack.last().unwrap() {
                self.indent_stack.pop();

                self.add_token_at(TokenKind::Dedent, self.line, start_column);
            }

            if indentation != *self.indent_stack.last().unwrap() {
                return Err(format!("Inconsistent indentation at line {}.", self.line));
            }
        }

        Ok(())
    }

    fn read_number(&mut self) {
        let start = self.current;
        let start_line = self.line;
        let start_column = self.column;

        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.advance();
        }

        let mut kind = TokenKind::Integer;

        if self.peek() == Some('.') && self.peek_next().is_some_and(|c| c.is_ascii_digit()) {
            kind = TokenKind::Float;
            self.advance();

            while self.peek().is_some_and(|c| c.is_ascii_digit()) {
                self.advance();
            }
        }

        self.add_token_from(kind, start, start_line, start_column);
    }

    fn read_f_string(&mut self) -> Result<(), String> {
        let start = self.current;
        let start_line = self.line;
        let start_column = self.column;

        self.advance();

        let quote = self.peek().ok_or_else(|| {
            format!(
                "Unterminated f-string at line {}, column {}.",
                start_line, start_column
            )
        })?;

        self.advance();

        while let Some(character) = self.peek() {
            if character == quote {
                self.advance();
                self.add_token_from(TokenKind::FString, start, start_line, start_column);
                return Ok(());
            }

            if character == '\\' {
                let escape_line = self.line;
                let escape_column = self.column;

                self.advance();

                match self.peek() {
                    Some('n' | 't' | 'r' | '\\' | '"' | '\'') => {
                        self.advance();
                    }

                    Some(escaped) => {
                        return Err(format!(
                            "Unsupported f-string escape sequence '\\{}' at line {}, column {}.",
                            escaped, escape_line, escape_column
                        ));
                    }

                    None => {
                        return Err(format!(
                            "Unterminated f-string escape sequence at line {}, column {}.",
                            escape_line, escape_column
                        ));
                    }
                }

                continue;
            }

            if character == '\n' || character == '\r' {
                return Err(format!(
                    "F-strings cannot contain literal newlines at line {}, column {}.",
                    start_line, start_column
                ));
            }

            if character == '{' {
                if self.peek_next() == Some('{') {
                    self.advance();
                    self.advance();
                    continue;
                }

                self.advance();
                self.scan_f_string_expression(start_line, start_column)?;

                if self.peek() != Some('}') {
                    return Err(format!(
                        "Unterminated f-string interpolation at line {}, column {}.",
                        start_line, start_column
                    ));
                }

                self.advance();
                continue;
            }

            if character == '}' {
                if self.peek_next() == Some('}') {
                    self.advance();
                    self.advance();
                    continue;
                }

                return Err(format!(
                    "Unmatched '}}' in f-string at line {}, column {}.",
                    self.line, self.column
                ));
            }

            self.advance();
        }

        Err(format!(
            "Unterminated f-string at line {}, column {}.",
            start_line, start_column
        ))
    }

    fn scan_f_string_expression(
        &mut self,
        string_line: usize,
        string_column: usize,
    ) -> Result<(), String> {
        let mut expected_closers: Vec<char> = Vec::new();
        let mut quote: Option<char> = None;

        while let Some(character) = self.peek() {
            if character == '\n' || character == '\r' {
                return Err(format!(
                    "F-string expressions must stay on one line (f-string at line {}, column {}).",
                    string_line, string_column
                ));
            }

            if let Some(active_quote) = quote {
                if character == '\\' {
                    self.advance();

                    if self.peek().is_none() {
                        return Err(format!(
                            "Unterminated string in f-string expression at line {}, column {}.",
                            self.line, self.column
                        ));
                    }

                    self.advance();
                } else {
                    self.advance();

                    if character == active_quote {
                        quote = None;
                    }
                }

                continue;
            }

            match character {
                '\'' | '"' => {
                    quote = Some(character);
                    self.advance();
                }

                '(' => {
                    expected_closers.push(')');
                    self.advance();
                }

                '[' => {
                    expected_closers.push(']');
                    self.advance();
                }

                '{' => {
                    expected_closers.push('}');
                    self.advance();
                }

                ')' | ']' | '}' => {
                    if expected_closers.last() == Some(&character) {
                        expected_closers.pop();
                        self.advance();
                    } else if character == '}' && expected_closers.is_empty() {
                        return Ok(());
                    } else {
                        return Err(format!(
                            "Mismatched '{}' in f-string expression at line {}, column {}.",
                            character, self.line, self.column
                        ));
                    }
                }

                _ => {
                    self.advance();
                }
            }
        }

        Err(format!(
            "Unterminated f-string interpolation at line {}, column {}.",
            string_line, string_column
        ))
    }

    fn read_string(&mut self) -> Result<(), String> {
        let quote = self.peek().unwrap();
        let start = self.current;
        let start_line = self.line;
        let start_column = self.column;

        self.advance();

        while let Some(c) = self.peek() {
            if c == quote {
                self.advance();

                self.add_token_from(TokenKind::String, start, start_line, start_column);

                return Ok(());
            }

            if c == '\n' {
                return Err(format!(
                    "Unterminated string at line {}, column {}.",
                    start_line, start_column
                ));
            }

            if c == '\\' {
                let escape_line = self.line;
                let escape_column = self.column;
                self.advance();

                match self.peek() {
                    Some('n' | 't' | 'r' | '\\' | '"' | '\'') => {
                        self.advance();
                    }

                    Some(escaped) => {
                        return Err(format!(
                            "Unsupported escape sequence '\\{}' at line {}, column {}.",
                            escaped, escape_line, escape_column
                        ));
                    }

                    None => {
                        return Err(format!(
                            "Unterminated escape sequence at line {}, column {}.",
                            escape_line, escape_column
                        ));
                    }
                }

                continue;
            }

            self.advance();
        }

        Err(format!(
            "Unterminated string at line {}, column {}.",
            start_line, start_column
        ))
    }

    fn read_identifier(&mut self) {
        let start = self.current;
        let start_line = self.line;
        let start_column = self.column;

        while self.peek().is_some_and(|c| c.is_alphanumeric() || c == '_') {
            self.advance();
        }

        let text: String = self.source[start..self.current].iter().collect();

        let kind = match text.as_str() {
            "true" | "false" => TokenKind::Boolean,

            "none" => TokenKind::None,

            "if" => TokenKind::If,
            "elif" => TokenKind::Elif,
            "else" => TokenKind::Else,

            "loop" => TokenKind::Loop,
            "repeat" => TokenKind::Repeat,
            "delay" => TokenKind::Delay,

            "for" => TokenKind::For,
            "in" => TokenKind::In,

            "function" => TokenKind::Function,
            "lambda" => TokenKind::Lambda,
            "class" => TokenKind::Class,
            "return" => TokenKind::Return,
            "break" => TokenKind::Break,
            "continue" => TokenKind::Continue,
            "stop" => TokenKind::Stop,

            "try" => TokenKind::Try,
            "catch" => TokenKind::Catch,
            "finally" => TokenKind::Finally,
            "raise" => TokenKind::Raise,

            "get" => TokenKind::Get,
            "from" => TokenKind::From,

            "and" => TokenKind::And,
            "or" => TokenKind::Or,
            "not" => TokenKind::Not,

            _ => TokenKind::Identifier,
        };

        self.add_token_from(kind, start, start_line, start_column);
    }

    fn read_operator(&mut self, normal_kind: TokenKind, compound: Option<(char, TokenKind)>) {
        let start = self.current;
        let start_line = self.line;
        let start_column = self.column;

        self.advance();

        let kind = if let Some((expected, compound_kind)) = compound {
            if self.peek() == Some(expected) {
                self.advance();
                compound_kind
            } else {
                normal_kind
            }
        } else {
            normal_kind
        };

        self.add_token_from(kind, start, start_line, start_column);
    }

    fn single_char(&mut self, kind: TokenKind) {
        let start = self.current;
        let line = self.line;
        let column = self.column;

        self.advance();

        match kind {
            TokenKind::LeftParen => self.delimiters.push(TokenKind::RightParen),
            TokenKind::LeftBracket => self.delimiters.push(TokenKind::RightBracket),
            TokenKind::LeftBrace => self.delimiters.push(TokenKind::RightBrace),

            TokenKind::RightParen | TokenKind::RightBracket | TokenKind::RightBrace
                if self.delimiters.last() == Some(&kind) =>
            {
                self.delimiters.pop();
            }

            _ => {}
        }

        self.add_token_from(kind, start, line, column);
    }

    fn skip_comment(&mut self) {
        while !self.is_at_end() && self.peek() != Some('\n') {
            self.advance();
        }
    }

    fn add_token_from(&mut self, kind: TokenKind, start: usize, line: usize, column: usize) {
        let lexeme: String = self.source[start..self.current].iter().collect();

        self.tokens.push(Token::new(kind, lexeme, line, column));
    }

    fn add_token_at(&mut self, kind: TokenKind, line: usize, column: usize) {
        self.tokens
            .push(Token::new(kind, String::new(), line, column));
    }

    fn advance(&mut self) -> Option<char> {
        let c = self.peek()?;

        self.current += 1;

        if c == '\n' {
            self.line += 1;
            self.column = 1;
        } else {
            self.column += 1;
        }

        Some(c)
    }

    fn peek(&self) -> Option<char> {
        self.source.get(self.current).copied()
    }

    fn peek_next(&self) -> Option<char> {
        self.source.get(self.current + 1).copied()
    }

    fn is_at_end(&self) -> bool {
        self.current >= self.source.len()
    }
}
