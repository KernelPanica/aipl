use crate::ast::R;

pub fn lex(src: &str) -> R<Vec<String>> {
    let mut tokens = Vec::new();
    let mut chars = src.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_whitespace() {
            continue;
        }
        if c.is_ascii_alphanumeric() || c == '_' {
            let mut token = c.to_string();
            while matches!(chars.peek(), Some(x) if x.is_ascii_alphanumeric() || *x == '_') {
                token.push(chars.next().expect("peeked character"));
            }
            tokens.push(token);
        } else if "+-*(),.".contains(c) {
            tokens.push(c.to_string());
        } else {
            return Err(format!("invalid expression character {c}"));
        }
    }
    Ok(tokens)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokenizes_expression() {
        assert_eq!(
            lex("a + 12 * (b - c)").unwrap(),
            ["a", "+", "12", "*", "(", "b", "-", "c", ")"]
        );
    }

    #[test]
    fn rejects_invalid_character() {
        assert!(lex("a / b").is_err());
    }
}
