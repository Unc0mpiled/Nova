use nova::lexer::Lexer;

fn main() {
    let path = std::env::args().nth(1).unwrap();
    let src = std::fs::read_to_string(&path).unwrap();
    for token in Lexer::new(&src).tokenize().unwrap() {
        println!("{:?} {:?}", token.kind, token.lexeme);
    }
}