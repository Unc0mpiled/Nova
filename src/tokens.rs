#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenKind {
    // Values
    Integer,
    Float,
    String,
    FString,
    Boolean,
    None,
    Identifier,

    // Keywords
    If,
    Elif,
    Else,
    Loop,
    Repeat,
    Delay,
    For,
    In,
    Function,
    Lambda,
    Class,
    Return,
    Break,
    Continue,
    Stop,
    Get,
    From,

    // Logical operators
    And,
    Or,
    Not,

    // Arithmetic operators
    Plus,
    Minus,
    Multiply,
    Divide,
    Modulo,
    Power,

    // Compound assignment
    PlusEqual,
    MinusEqual,
    MultiplyEqual,
    DivideEqual,
    ModuloEqual,
    PowerEqual,

    // Comparison and assignment
    Equal,
    EqualEqual,
    NotEqual,
    LessThan,
    GreaterThan,
    LessEqual,
    GreaterEqual,

    // Punctuation
    LeftParen,
    RightParen,
    Colon,
    Comma,
    Semicolon,
    Dot,

    // Collections
    LeftBracket,
    RightBracket,
    LeftBrace,
    RightBrace,

    // Code structure
    Newline,
    Indent,
    Dedent,

    // Exceptions
    Try,
    Catch,
    Finally,
    Raise,

    // End of source code
    Eof,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    pub lexeme: String,
    pub line: usize,
    pub column: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceLocation {
    pub line: usize,
    pub column: usize,
}

impl Token {
    pub fn new(kind: TokenKind, lexeme: String, line: usize, column: usize) -> Self {
        Self {
            kind,
            lexeme,
            line,
            column,
        }
    }
}
