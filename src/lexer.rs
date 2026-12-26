#[derive(Debug, Clone, PartialEq)]
pub enum Tok {
    Ident(String),
    Int(i64),
    Num(f64),
    Str(String),
    // punctuation / operators
    LParen, RParen, LBracket, RBracket, LBrace, RBrace, Comma, Colon, ColonColon, Eq, Arrow,
    EqEq, NotEq, Lt, Le, Gt, Ge, Plus, Minus, Star, Slash, Percent, Bang, AndAnd, OrOr,
    Question, Pipe,
    Newline,
    Eof,
}

pub fn tokenize(src: &str) -> Result<Vec<Tok>, String> {
    let b: Vec<char> = src.chars().collect();
    let mut i = 0;
    let mut line: usize = 1;
    let mut col: usize = 1;
    let mut out = Vec::new();
    while i < b.len() {
        let c = b[i];
        match c {
            ' ' | '\t' | '\r' => { i += 1; col += 1; }
            '\n' => { out.push(Tok::Newline); i += 1; line += 1; col = 1; }
            '#' => { while i < b.len() && b[i] != '\n' { i += 1; } }
            '"' => {
                i += 1;
                let mut s = String::new();
                let mut closed = false;
                while i < b.len() {
                    let ch = b[i];
                    if ch == '\\' {
                        i += 1;
                        if i >= b.len() { return Err(format!("line {line}: unterminated escape")); }
                        let e = b[i];
                        s.push(match e { 'n' => '\n', 't' => '\t', 'r' => '\r', '"' => '"', '\\' => '\\', o => o });
                        i += 1;
                    } else if ch == '"' { i += 1; closed = true; break; }
                    else { s.push(ch); i += 1; }
                }
                if !closed { return Err(format!("line {line}: unterminated string")); }
                out.push(Tok::Str(s));
            }
            '0'..='9' => {
                let st = i;
                while i < b.len() && (b[i].is_ascii_digit() || b[i] == '.') { i += 1; }
                let mut has_exp = false;
                if i < b.len() && (b[i] == 'e' || b[i] == 'E') {
                    let mut j = i + 1;
                    if j < b.len() && (b[j] == '+' || b[j] == '-') { j += 1; }
                    if j < b.len() && b[j].is_ascii_digit() {
                        while j < b.len() && b[j].is_ascii_digit() { j += 1; }
                        i = j;
                        has_exp = true;
                    }
                }
                let t: String = b[st..i].iter().collect();
                if !t.contains('.') && !has_exp {
                    if let Ok(v) = t.parse::<i64>() { out.push(Tok::Int(v)); continue; }
                }
                out.push(Tok::Num(t.parse::<f64>().map_err(|_| format!("line {line}: bad number: {t}"))?));
            }
            'a'..='z' | 'A'..='Z' | '_' => {
                let st = i;
                while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == '_') { i += 1; }
                let word: String = b[st..i].iter().collect();
                match word.as_str() {
                    "and" => out.push(Tok::AndAnd),
                    "or" => out.push(Tok::OrOr),
                    "not" => out.push(Tok::Bang),
                    _ => out.push(Tok::Ident(word)),
                }
            }
            '(' => { out.push(Tok::LParen); i += 1; }
            ')' => { out.push(Tok::RParen); i += 1; }
            '[' => { out.push(Tok::LBracket); i += 1; }
            ']' => { out.push(Tok::RBracket); i += 1; }
            '{' => { out.push(Tok::LBrace); i += 1; }
            '}' => { out.push(Tok::RBrace); i += 1; }
            ',' => { out.push(Tok::Comma); i += 1; }
            ':' => {
                if i + 1 < b.len() && b[i + 1] == ':' { out.push(Tok::ColonColon); i += 2; }
                else { out.push(Tok::Colon); i += 1; }
            }
            '?' => { out.push(Tok::Question); i += 1; }
            '|' => {
                if i + 1 < b.len() && b[i + 1] == '|' { out.push(Tok::OrOr); i += 2; }
                else { out.push(Tok::Pipe); i += 1; }
            }
            '&' if i + 1 < b.len() && b[i + 1] == '&' => { out.push(Tok::AndAnd); i += 2; }
            '=' => {
                if i + 1 < b.len() && b[i + 1] == '=' { out.push(Tok::EqEq); i += 2; }
                else if i + 1 < b.len() && b[i + 1] == '>' { out.push(Tok::Arrow); i += 2; }
                else { out.push(Tok::Eq); i += 1; }
            }
            '!' => {
                if i + 1 < b.len() && b[i + 1] == '=' { out.push(Tok::NotEq); i += 2; }
                else { out.push(Tok::Bang); i += 1; }
            }
            '<' => {
                if i + 1 < b.len() && b[i + 1] == '=' { out.push(Tok::Le); i += 2; }
                else { out.push(Tok::Lt); i += 1; }
            }
            '>' => {
                if i + 1 < b.len() && b[i + 1] == '=' { out.push(Tok::Ge); i += 2; }
                else { out.push(Tok::Gt); i += 1; }
            }
            '+' => { out.push(Tok::Plus); i += 1; }
            '-' => { out.push(Tok::Minus); i += 1; }
            '*' => { out.push(Tok::Star); i += 1; }
            '/' => { out.push(Tok::Slash); i += 1; }
            '%' => { out.push(Tok::Percent); i += 1; }
            other => return Err(format!("line {line} col {col}: unexpected character: {other:?}")),
        }
    }
    out.push(Tok::Eof);
    Ok(out)
}
