use crate::ast::{ident, name, Project, E, F, R, S};
use crate::lexer::lex;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

struct Parser {
    tokens: Vec<String>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> &str {
        self.tokens.get(self.pos).map(String::as_str).unwrap_or("")
    }

    fn take(&mut self) -> String {
        let token = self.peek().to_string();
        self.pos += 1;
        token
    }

    fn eat(&mut self, token: &str) -> bool {
        if self.peek() == token {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn need(&mut self, token: &str) -> R<()> {
        if self.eat(token) {
            Ok(())
        } else {
            Err(format!("expected {token}, got {}", self.peek()))
        }
    }

    fn expr(&mut self, min_prec: u8) -> R<E> {
        let token = self.take();
        let mut lhs = if token == "(" {
            let e = self.expr(0)?;
            self.need(")")?;
            e
        } else if token == "-" {
            E::Bin('-', Box::new(E::Num(0)), Box::new(self.expr(3)?))
        } else if token.parse::<i64>().is_ok() {
            E::Num(token.parse::<i64>().expect("checked literal"))
        } else if token.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            return Err(format!("invalid numeric literal {token}"));
        } else if ident(&token) || token == "result" {
            let mut n = token;
            if self.eat(".") {
                n.push('.');
                n.push_str(&name(&self.take())?);
            }
            if self.eat("(") {
                let mut args = Vec::new();
                if !self.eat(")") {
                    loop {
                        args.push(self.expr(0)?);
                        if self.eat(")") {
                            break;
                        }
                        self.need(",")?;
                    }
                }
                E::Call(n, args)
            } else {
                E::Var(n)
            }
        } else {
            return Err(format!("expected expression, got {token}"));
        };
        loop {
            let (op, prec) = match self.peek() {
                "+" => ('+', 1),
                "-" => ('-', 1),
                "*" => ('*', 2),
                _ => break,
            };
            if prec < min_prec {
                break;
            }
            self.take();
            let rhs = self.expr(prec + 1)?;
            lhs = E::Bin(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }
}

pub fn expr(src: &str) -> R<E> {
    let mut parser = Parser {
        tokens: lex(src)?,
        pos: 0,
    };
    let e = parser.expr(0)?;
    if !parser.peek().is_empty() {
        return Err("trailing expression tokens".into());
    }
    Ok(e)
}

pub fn stmt(src: &str) -> R<S> {
    if let Some(x) = src.strip_prefix("return ") {
        return Ok(S::Ret(expr(x)?));
    }
    if let Some(x) = src.strip_prefix("print(").and_then(|x| x.strip_suffix(')')) {
        return Ok(S::Print(expr(x)?));
    }
    let (lhs, rhs) = src.split_once('=').ok_or("expected statement")?;
    let lhs = lhs.trim();
    let e = expr(rhs)?;
    if let Some(n) = lhs.strip_prefix("int ") {
        Ok(S::Let(name(n.trim())?, e))
    } else {
        Ok(S::Set(name(lhs)?, e))
    }
}

fn lines(src: &str) -> impl Iterator<Item = (usize, &str)> {
    src.lines().enumerate().filter_map(|(i, line)| {
        let line = line.split('#').next().unwrap_or("").trim_end();
        if line.trim().is_empty() {
            None
        } else {
            Some((i + 1, line))
        }
    })
}

fn read(path: &Path) -> R<String> {
    fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
}

fn load_dependencies(dir: &Path, project: &mut Project) -> R<()> {
    let path = dir.join("dependencies.aipl");
    let src = read(&path)?;
    for (i, line) in lines(&src) {
        let result = (|| -> R<()> {
            let d = line
                .strip_prefix("dependency ")
                .ok_or("expected dependency")?;
            if d == "math" {
                project.math = project.modules.clone();
                project.math.insert("core".into());
            } else if let Some(list) = d
                .strip_prefix("math for [")
                .and_then(|x| x.strip_suffix(']'))
            {
                for f in list.split(',') {
                    let m = f
                        .trim()
                        .strip_suffix(".aipl")
                        .ok_or("expected .aipl filename")?;
                    if m != "core" && !project.modules.contains(m) {
                        return Err(format!("unknown dependency target {m}"));
                    }
                    project.math.insert(m.into());
                }
            } else {
                return Err(format!("unsupported dependency: {d}"));
            }
            Ok(())
        })();
        result.map_err(|e| format!("{}:{i}: {e}", path.display()))?;
    }
    Ok(())
}

fn load_source(project: &mut Project, path: &Path) -> R<()> {
    let module = path
        .file_stem()
        .and_then(|x| x.to_str())
        .expect("checked filename");
    let src = read(path)?;
    let mut current: Option<String> = None;
    let mut main_seen = false;
    for (i, line) in lines(&src) {
        let result = (|| -> R<()> {
            if let Some(s) = line.strip_prefix("    ") {
                if s.starts_with(' ') {
                    return Err("unexpected indentation (nested blocks are not supported)".into());
                }
                if module == "core" && main_seen {
                    project.main.push(stmt(s)?);
                } else {
                    let key = current.as_ref().ok_or("statement outside function")?;
                    project
                        .funcs
                        .get_mut(key)
                        .expect("current function")
                        .body
                        .push(stmt(s)?);
                }
                return Ok(());
            }
            if module == "core" {
                if let Some(n) = line.strip_prefix("use ") {
                    if main_seen || !project.modules.contains(n) {
                        return Err("invalid use".into());
                    }
                    project.uses.insert(n.into());
                } else if line == "main:" && !main_seen {
                    main_seen = true;
                } else {
                    return Err("expected use or main:".into());
                }
            } else {
                let header = line
                    .strip_prefix("function ")
                    .and_then(|x| x.strip_suffix("):"))
                    .ok_or("expected function name(args):")?;
                let (n, args) = header.split_once('(').ok_or("expected (")?;
                let key = format!("{module}.{}", name(n)?);
                let args = if args.trim().is_empty() {
                    Vec::new()
                } else {
                    args.split(',')
                        .map(|x| name(x.trim()))
                        .collect::<R<Vec<_>>>()?
                };
                if args.iter().collect::<BTreeSet<_>>().len() != args.len() {
                    return Err("duplicate parameter".into());
                }
                if project
                    .funcs
                    .insert(
                        key.clone(),
                        F {
                            args,
                            body: Vec::new(),
                        },
                    )
                    .is_some()
                {
                    return Err("duplicate function".into());
                }
                current = Some(key);
            }
            Ok(())
        })();
        result.map_err(|e| format!("{}:{i}: {e}", path.display()))?;
    }
    if module == "core" && !main_seen {
        return Err(format!("{}: missing main:", path.display()));
    }
    Ok(())
}

fn load_requirements(dir: &Path, project: &mut Project) -> R<()> {
    let path = dir.join("requirements.aipl");
    let src = read(&path)?;
    for (i, line) in lines(&src) {
        let result = (|| -> R<()> {
            let s = line
                .strip_prefix("require ")
                .ok_or("expected require module.function: result == expression")?;
            let (f, e) = s
                .split_once(": result == ")
                .ok_or("expected : result == ")?;
            if !project.funcs.contains_key(f) {
                return Err(format!("unknown contract target {f}"));
            }
            if project.contracts.insert(f.into(), expr(e)?).is_some() {
                return Err("duplicate contract".into());
            }
            Ok(())
        })();
        result.map_err(|e| format!("{}:{i}: {e}", path.display()))?;
    }
    Ok(())
}

pub fn load(dir: &Path) -> R<Project> {
    let mut project = Project::default();
    let mut paths: Vec<PathBuf> = fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .map(|e| e.map(|x| x.path()).map_err(|e| e.to_string()))
        .collect::<R<_>>()?;
    paths.sort();
    for path in &paths {
        if path.extension().and_then(|x| x.to_str()) != Some("aipl") {
            continue;
        }
        let module = path
            .file_stem()
            .and_then(|x| x.to_str())
            .ok_or("invalid filename")?;
        if !["core", "dependencies", "requirements"].contains(&module) {
            if module == "math" {
                return Err("reserved module math".into());
            }
            project.modules.insert(name(module)?);
        }
    }
    load_dependencies(dir, &mut project)?;
    for path in &paths {
        if path.extension().and_then(|x| x.to_str()) != Some("aipl") {
            continue;
        }
        let module = path.file_stem().and_then(|x| x.to_str()).expect("checked");
        if ["dependencies", "requirements"].contains(&module) {
            continue;
        }
        load_source(&mut project, path)?;
    }
    if !dir.join("core.aipl").is_file() {
        return Err("missing core.aipl".into());
    }
    load_requirements(dir, &mut project)?;
    Ok(project)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn precedence() {
        assert_eq!(
            expr("2 + 3 * 4").unwrap(),
            E::Bin(
                '+',
                Box::new(E::Num(2)),
                Box::new(E::Bin('*', Box::new(E::Num(3)), Box::new(E::Num(4))))
            )
        );
    }

    #[test]
    fn left_associative() {
        assert_eq!(
            expr("1 - 2 - 3").unwrap(),
            E::Bin(
                '-',
                Box::new(E::Bin('-', Box::new(E::Num(1)), Box::new(E::Num(2)))),
                Box::new(E::Num(3))
            )
        );
    }

    #[test]
    fn unary_minus_binds_tighter_than_mul() {
        assert_eq!(
            expr("-a * b").unwrap(),
            E::Bin(
                '*',
                Box::new(E::Bin(
                    '-',
                    Box::new(E::Num(0)),
                    Box::new(E::Var("a".into()))
                )),
                Box::new(E::Var("b".into()))
            )
        );
    }

    #[test]
    fn rejects_out_of_range_literal() {
        assert!(expr("9223372036854775808").is_err());
    }

    #[test]
    fn rejects_trailing_tokens() {
        assert!(expr("1 2").is_err());
    }

    #[test]
    fn rejects_short_assignment() {
        assert!(stmt("x += 1").is_err());
    }
}
