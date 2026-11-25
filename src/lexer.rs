use crate::ast::R;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tok {
    Ident(String),
    Int(i64),
    Str(String),
    Sym(&'static str),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spanned {
    pub tok: Tok,
    pub line: usize,
    pub col: usize,
}

#[derive(Clone, Debug)]
pub struct Line {
    pub indent: usize,
    pub num: usize,
    pub toks: Vec<Spanned>,
}

const KEYWORDS: &[&str] = &[
    "function",
    "struct",
    "variant",
    "use",
    "main",
    "return",
    "print",
    "if",
    "else",
    "while",
    "for",
    "in",
    "match",
    "break",
    "continue",
    "push",
    "true",
    "false",
    "and",
    "or",
    "not",
    "some",
    "none",
    "ok",
    "error",
    "int",
    "bool",
    "string",
    "byte",
    "array",
    "option",
    "result",
    "dependency",
    "require",
    "math",
];

pub fn is_keyword(s: &str) -> bool {
    KEYWORDS.contains(&s)
}

const TWO_CHAR: &[&str] = &["==", "!=", "<=", ">="];

fn one_char(c: char) -> Option<&'static str> {
    Some(match c {
        '+' => "+",
        '-' => "-",
        '*' => "*",
        '/' => "/",
        '%' => "%",
        '<' => "<",
        '>' => ">",
        '=' => "=",
        '(' => "(",
        ')' => ")",
        '[' => "[",
        ']' => "]",
        '{' => "{",
        '}' => "}",
        ',' => ",",
        ':' => ":",
        '.' => ".",
        _ => return None,
    })
}

struct Cursor<'a> {
    chars: std::str::Chars<'a>,
    line: usize,
    col: usize,
    peeked: Option<Option<char>>,
}

impl<'a> Cursor<'a> {
    fn new(src: &'a str) -> Self {
        Cursor {
            chars: src.chars(),
            line: 1,
            col: 1,
            peeked: None,
        }
    }

    fn peek(&mut self) -> Option<char> {
        if self.peeked.is_none() {
            self.peeked = Some(self.chars.next());
        }
        self.peeked.expect("peeked once")
    }

    fn next(&mut self) -> Option<char> {
        let c = if let Some(p) = self.peeked.take() {
            p
        } else {
            self.chars.next()
        };
        if let Some(c) = c {
            if c == '\n' {
                self.line += 1;
                self.col = 1;
            } else {
                self.col += 1;
            }
        }
        c
    }
}

fn lex_string(cur: &mut Cursor, line: usize, col: usize) -> R<Spanned> {
    let mut out = String::new();
    loop {
        match cur.next() {
            None => return Err(format!("{line}:{col}: unterminated string literal")),
            Some('"') => {
                return Ok(Spanned {
                    tok: Tok::Str(out),
                    line,
                    col,
                })
            }
            Some('\\') => match cur.next() {
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                other => {
                    return Err(format!(
                        "{}:{}: invalid escape sequence \\{}",
                        cur.line,
                        cur.col,
                        other.map(|c| c.to_string()).unwrap_or_default()
                    ))
                }
            },
            Some('\n') => return Err(format!("{line}:{col}: unterminated string literal")),
            Some(c) => out.push(c),
        }
    }
}

pub fn lex_lines(src: &str) -> R<Vec<Line>> {
    let mut lines = Vec::new();
    let mut cur = Cursor::new(src);
    loop {
        // Пропустить концы строк и пустые строки.
        while matches!(cur.peek(), Some('\n')) {
            cur.next();
        }
        if cur.peek().is_none() {
            return Ok(lines);
        }
        let num = cur.line;
        let mut indent = 0usize;
        while matches!(cur.peek(), Some(' ')) {
            cur.next();
            indent += 1;
        }
        if matches!(cur.peek(), Some('\t')) {
            return Err(format!(
                "{}:{}: tab indentation is not allowed",
                cur.line, cur.col
            ));
        }
        if matches!(cur.peek(), Some('\n') | None) {
            continue;
        }
        if !indent.is_multiple_of(4) {
            return Err(format!(
                "{num}:1: indentation must be a multiple of 4 spaces"
            ));
        }
        let mut toks = Vec::new();
        loop {
            match cur.peek() {
                None | Some('\n') => break,
                Some(' ') => {
                    cur.next();
                }
                Some('\t') => {
                    return Err(format!(
                        "{}:{}: tab is not allowed in source",
                        cur.line, cur.col
                    ))
                }
                Some('#') => {
                    while !matches!(cur.peek(), None | Some('\n')) {
                        cur.next();
                    }
                }
                Some('"') => {
                    let (line, col) = (cur.line, cur.col);
                    cur.next();
                    toks.push(lex_string(&mut cur, line, col)?);
                }
                Some(c) if c.is_ascii_alphabetic() || c == '_' => {
                    let (line, col) = (cur.line, cur.col);
                    let mut s = String::new();
                    while matches!(cur.peek(), Some(c) if c.is_ascii_alphanumeric() || c == '_') {
                        s.push(cur.next().expect("peeked"));
                    }
                    toks.push(Spanned {
                        tok: Tok::Ident(s),
                        line,
                        col,
                    });
                }
                Some(c) if c.is_ascii_digit() => {
                    let (line, col) = (cur.line, cur.col);
                    let mut s = String::new();
                    while matches!(cur.peek(), Some(c) if c.is_ascii_digit()) {
                        s.push(cur.next().expect("peeked"));
                    }
                    if matches!(cur.peek(), Some(c) if c.is_ascii_alphanumeric() || c == '_') {
                        return Err(format!("{line}:{col}: invalid numeric literal {s}…"));
                    }
                    let n: i64 = s
                        .parse()
                        .map_err(|_| format!("{line}:{col}: invalid numeric literal {s}"))?;
                    toks.push(Spanned {
                        tok: Tok::Int(n),
                        line,
                        col,
                    });
                }
                Some(_) => {
                    let (line, col) = (cur.line, cur.col);
                    let c = cur.next().expect("symbol");
                    let pair = match cur.peek() {
                        Some(b) => [c, b].iter().collect::<String>(),
                        None => String::new(),
                    };
                    let sym = if TWO_CHAR.contains(&pair.as_str()) {
                        cur.next();
                        match pair.as_str() {
                            "==" => "==",
                            "!=" => "!=",
                            "<=" => "<=",
                            ">=" => ">=",
                            _ => unreachable!("checked"),
                        }
                    } else {
                        match one_char(c) {
                            Some(s) => s,
                            None => return Err(format!("{line}:{col}: invalid character {c}")),
                        }
                    };
                    toks.push(Spanned {
                        tok: Tok::Sym(sym),
                        line,
                        col,
                    });
                }
            }
        }
        if !toks.is_empty() {
            lines.push(Line { indent, num, toks });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn toks(line: &Line) -> Vec<Tok> {
        line.toks.iter().map(|t| t.tok.clone()).collect()
    }

    #[test]
    fn lexes_simple_program() {
        let src = "main:\n    int x = 1 # comment\n    print(x)\n";
        let lines = lex_lines(src).unwrap();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].indent, 0);
        assert_eq!(lines[1].indent, 4);
        assert_eq!(
            toks(&lines[1]),
            vec![
                Tok::Ident("int".into()),
                Tok::Ident("x".into()),
                Tok::Sym("="),
                Tok::Int(1)
            ]
        );
    }

    #[test]
    fn string_with_hash_and_spaces() {
        let src = "main:\n    print(\"a # b c\")\n";
        let lines = lex_lines(src).unwrap();
        assert_eq!(
            toks(&lines[1]),
            vec![
                Tok::Ident("print".into()),
                Tok::Sym("("),
                Tok::Str("a # b c".into()),
                Tok::Sym(")")
            ]
        );
    }

    #[test]
    fn string_escapes() {
        let src = "main:\n    print(\"a\\n\\t\\\"b\\\\\")\n";
        let lines = lex_lines(src).unwrap();
        assert_eq!(
            toks(&lines[1]),
            vec![
                Tok::Ident("print".into()),
                Tok::Sym("("),
                Tok::Str("a\n\t\"b\\".into()),
                Tok::Sym(")")
            ]
        );
    }

    #[test]
    fn rejects_unterminated_string() {
        assert!(lex_lines("main:\n    print(\"abc)\n").is_err());
    }

    #[test]
    fn rejects_tab_indentation() {
        assert!(lex_lines("main:\n\tprint(1)\n").is_err());
    }

    #[test]
    fn rejects_odd_indentation() {
        assert!(lex_lines("main:\n  print(1)\n").is_err());
    }

    #[test]
    fn rejects_out_of_range_literal() {
        assert!(lex_lines("main:\n    print(9223372036854775808)\n").is_err());
    }

    #[test]
    fn two_char_symbols() {
        let src = "main:\n    if a == b:\n        print(1)\n";
        let lines = lex_lines(src).unwrap();
        assert!(toks(&lines[1]).contains(&Tok::Sym("==")));
    }
}
