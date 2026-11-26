use crate::ast::{name, Arm, BinOp, Project, StructD, Target, UnOp, VariantD, E, F, R, S, T};
use crate::lexer::{is_keyword, lex_lines, Line, Spanned, Tok};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

// ---------- выражения ----------

struct Ex<'a> {
    toks: &'a [Spanned],
    pos: usize,
}

impl<'a> Ex<'a> {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos).map(|t| &t.tok)
    }

    fn at(&self, sym: &str) -> bool {
        matches!(self.peek(), Some(Tok::Sym(s)) if *s == sym)
    }

    fn at_ident(&self, s: &str) -> bool {
        matches!(self.peek(), Some(Tok::Ident(i)) if i == s)
    }

    fn take(&mut self) -> R<Tok> {
        let t = self
            .toks
            .get(self.pos)
            .ok_or("unexpected end of line")?
            .tok
            .clone();
        self.pos += 1;
        Ok(t)
    }

    fn eat(&mut self, sym: &str) -> bool {
        if self.at(sym) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn need(&mut self, sym: &str) -> R<()> {
        if self.eat(sym) {
            Ok(())
        } else {
            Err(format!("expected {sym}, got {}", self.show()))
        }
    }

    fn show(&self) -> String {
        match self.peek() {
            Some(Tok::Ident(i)) => i.clone(),
            Some(Tok::Int(n)) => n.to_string(),
            Some(Tok::Str(s)) => format!("\"{s}\""),
            Some(Tok::Sym(s)) => s.to_string(),
            None => "end of line".into(),
        }
    }

    fn ident(&mut self) -> R<String> {
        match self.take()? {
            Tok::Ident(i) => Ok(i),
            other => Err(format!("expected identifier, got {other:?}")),
        }
    }

    fn expr(&mut self, min_prec: u8) -> R<E> {
        let mut lhs = self.unary()?;
        loop {
            let (op, prec) = match self.peek() {
                Some(Tok::Ident(i)) if i == "or" => (BinOp::Or, 1),
                Some(Tok::Ident(i)) if i == "and" => (BinOp::And, 2),
                Some(Tok::Sym("==")) => (BinOp::Eq, 3),
                Some(Tok::Sym("!=")) => (BinOp::Ne, 3),
                Some(Tok::Sym("<")) => (BinOp::Lt, 4),
                Some(Tok::Sym("<=")) => (BinOp::Le, 4),
                Some(Tok::Sym(">")) => (BinOp::Gt, 4),
                Some(Tok::Sym(">=")) => (BinOp::Ge, 4),
                Some(Tok::Sym("+")) => (BinOp::Add, 5),
                Some(Tok::Sym("-")) => (BinOp::Sub, 5),
                Some(Tok::Sym("*")) => (BinOp::Mul, 6),
                Some(Tok::Sym("/")) => (BinOp::Div, 6),
                Some(Tok::Sym("%")) => (BinOp::Mod, 6),
                _ => break,
            };
            if prec < min_prec {
                break;
            }
            self.pos += 1;
            let rhs = self.expr(prec + 1)?;
            lhs = E::Bin(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn unary(&mut self) -> R<E> {
        if self.at("-") {
            self.pos += 1;
            return Ok(E::Un(UnOp::Neg, Box::new(self.unary()?)));
        }
        if self.at_ident("not") {
            self.pos += 1;
            return Ok(E::Un(UnOp::Not, Box::new(self.unary()?)));
        }
        self.postfix()
    }

    fn postfix(&mut self) -> R<E> {
        let mut e = self.primary()?;
        loop {
            if self.eat("[") {
                let i = self.expr(0)?;
                self.need("]")?;
                e = E::Index(Box::new(e), Box::new(i));
            } else if self.at(".") {
                // Квалифицированный вызов module.fn(...) / math.abs(...) и
                // квалифицированный конструктор module.Type.ctor(...).
                if let E::Var(base) = &e {
                    if matches!(self.toks.get(self.pos + 1), Some(t) if matches!(&t.tok, Tok::Ident(_)))
                        && matches!(self.toks.get(self.pos + 2), Some(t) if t.tok == Tok::Sym("("))
                    {
                        self.pos += 1;
                        let member = self.ident()?;
                        let name = format!("{base}.{member}");
                        let args = self.call_args()?;
                        e = E::Call(name, args);
                        continue;
                    }
                }
                if let E::Field(b, tname) = &e {
                    if let E::Var(m) = b.as_ref() {
                        if matches!(self.toks.get(self.pos + 1), Some(t) if matches!(&t.tok, Tok::Ident(_)))
                            && matches!(self.toks.get(self.pos + 2), Some(t) if t.tok == Tok::Sym("("))
                        {
                            self.pos += 1;
                            let member = self.ident()?;
                            let name = format!("{m}.{tname}.{member}");
                            let args = self.call_args()?;
                            e = E::Call(name, args);
                            continue;
                        }
                    }
                }
                self.pos += 1;
                let field = self.ident()?;
                e = E::Field(Box::new(e), field);
            } else if self.at("(") {
                let args = self.call_args()?;
                e = match e {
                    E::Var(n) => E::Call(n, args),
                    _ => return Err("only named functions are callable".into()),
                };
            } else {
                break;
            }
        }
        Ok(e)
    }

    fn call_args(&mut self) -> R<Vec<E>> {
        self.need("(")?;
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
        Ok(args)
    }

    fn primary(&mut self) -> R<E> {
        match self.take()? {
            Tok::Int(n) => Ok(E::Num(n)),
            Tok::Str(s) => Ok(E::Str(s)),
            Tok::Sym("(") => {
                let e = self.expr(0)?;
                self.need(")")?;
                Ok(e)
            }
            Tok::Sym("[") => {
                let mut items = Vec::new();
                if !self.eat("]") {
                    loop {
                        items.push(self.expr(0)?);
                        if self.eat("]") {
                            break;
                        }
                        self.need(",")?;
                    }
                }
                Ok(E::ArrayLit(items))
            }
            Tok::Ident(i) => match i.as_str() {
                "true" => Ok(E::Bool(true)),
                "false" => Ok(E::Bool(false)),
                "none" => Ok(E::None_),
                "some" => Ok(E::Some_(Box::new(self.wrap_call()?))),
                "ok" => Ok(E::Ok_(Box::new(self.wrap_call()?))),
                "error" => Ok(E::Err_(Box::new(self.wrap_call()?))),
                _ => {
                    // StructLit: Name { ... } или module.Name { ... }
                    let mut qualified = i;
                    if self.at(".")
                        && matches!(self.toks.get(self.pos + 1), Some(t) if matches!(&t.tok, Tok::Ident(_)))
                        && matches!(self.toks.get(self.pos + 2), Some(t) if t.tok == Tok::Sym("{"))
                    {
                        self.pos += 1;
                        qualified = format!("{qualified}.{}", self.ident()?);
                    }
                    if self.at("{") {
                        self.pos += 1;
                        let mut fields = Vec::new();
                        if !self.eat("}") {
                            loop {
                                let f = self.ident()?;
                                self.need(":")?;
                                let v = self.expr(0)?;
                                fields.push((f, v));
                                if self.eat("}") {
                                    break;
                                }
                                self.need(",")?;
                            }
                        }
                        Ok(E::StructLit(qualified, fields))
                    } else {
                        Ok(E::Var(qualified))
                    }
                }
            },
            other => Err(format!("expected expression, got {other:?}")),
        }
    }

    fn wrap_call(&mut self) -> R<E> {
        self.need("(")?;
        let e = self.expr(0)?;
        self.need(")")?;
        Ok(e)
    }

    fn finish(&self) -> R<()> {
        if self.pos == self.toks.len() {
            Ok(())
        } else {
            Err(format!("trailing tokens: {}", self.show()))
        }
    }
}

pub fn expr_of(toks: &[Spanned]) -> R<E> {
    let mut ex = Ex { toks, pos: 0 };
    let e = ex.expr(0)?;
    ex.finish()?;
    Ok(e)
}

// ---------- типы ----------

/// Спекулятивный разбор типа с начала строки. Возвращает тип и число токенов.
fn parse_type(toks: &[Spanned]) -> Option<(T, usize)> {
    let first = match toks.first().map(|t| &t.tok) {
        Some(Tok::Ident(i)) => i.as_str(),
        _ => return None,
    };
    let sym = |toks: &[Spanned], i: usize, s: &str| matches!(toks.get(i).map(|t| &t.tok), Some(Tok::Sym(x)) if *x == s);
    match first {
        "int" => Some((T::Int, 1)),
        "bool" => Some((T::Bool, 1)),
        "string" => Some((T::Str, 1)),
        "byte" => Some((T::Byte, 1)),
        "array" | "option" => {
            if !sym(toks, 1, "<") {
                return None;
            }
            let (inner, used) = parse_type(&toks[2..])?;
            if !sym(toks, 2 + used, ">") {
                return None;
            }
            let t = if first == "array" {
                T::Array(Box::new(inner))
            } else {
                T::Option_(Box::new(inner))
            };
            Some((t, 3 + used))
        }
        "result" => {
            if !sym(toks, 1, "<") {
                return None;
            }
            let (a, ua) = parse_type(&toks[2..])?;
            if !sym(toks, 2 + ua, ",") {
                return None;
            }
            let (b, ub) = parse_type(&toks[3 + ua..])?;
            if !sym(toks, 3 + ua + ub, ">") {
                return None;
            }
            Some((T::Result_(Box::new(a), Box::new(b)), 4 + ua + ub))
        }
        _ => {
            // Имя типа, возможно квалифицированное: Name или module.Name.
            if is_keyword(first) {
                return None;
            }
            if sym(toks, 1, ".") {
                if let Some(Tok::Ident(second)) = toks.get(2).map(|t| &t.tok) {
                    if !is_keyword(second) {
                        return Some((T::Named(format!("{first}.{second}")), 3));
                    }
                }
                None
            } else {
                Some((T::Named(first.to_string()), 1))
            }
        }
    }
}

fn type_of(toks: &[Spanned]) -> R<T> {
    match parse_type(toks) {
        Some((t, used)) if used == toks.len() => Ok(t),
        _ => Err("expected type".into()),
    }
}

// ---------- операторы и блоки ----------

pub fn stmt_of(line: &Line) -> R<S> {
    let toks = &line.toks;
    let first = match toks.first().map(|t| &t.tok) {
        Some(Tok::Ident(i)) => i.clone(),
        _ => return Err("expected statement".into()),
    };
    match first.as_str() {
        "return" => return Ok(S::Ret(expr_of(&toks[1..])?)),
        "print" => {
            let mut ex = Ex {
                toks: &toks[1..],
                pos: 0,
            };
            ex.need("(")?;
            let e = ex.expr(0)?;
            ex.need(")")?;
            ex.finish()?;
            return Ok(S::Print(e));
        }
        "exit" => {
            // exit(code) — оператор завершения процесса (через print-обёртку;
            // выражение дивергирует, печать не выполняется)
            let mut ex = Ex {
                toks: &toks[1..],
                pos: 0,
            };
            ex.need("(")?;
            let e = ex.expr(0)?;
            ex.need(")")?;
            ex.finish()?;
            return Ok(S::Print(E::Call("exit".into(), vec![e])));
        }
        "break" if toks.len() == 1 => return Ok(S::Break),
        "continue" if toks.len() == 1 => return Ok(S::Continue),
        "push" => {
            let mut ex = Ex {
                toks: &toks[1..],
                pos: 0,
            };
            ex.need("(")?;
            let target = ex.ident()?;
            ex.need(",")?;
            let e = ex.expr(0)?;
            ex.need(")")?;
            ex.finish()?;
            return Ok(S::Push(target, e));
        }
        _ => {}
    }
    // Типизированное объявление: <type> <name> = <expr>
    if let Some((t, used)) = parse_type(toks) {
        if let (Some(a), Some(b)) = (toks.get(used), toks.get(used + 1)) {
            if let (Tok::Ident(var), Tok::Sym("=")) = (&a.tok, &b.tok) {
                if !is_keyword(var) {
                    let e = expr_of(&toks[used + 2..])?;
                    return Ok(S::Let(var.clone(), t, e));
                }
            }
        }
    }
    // Присваивания: x = e | x[i] = e | x.f = e
    if !is_keyword(&first) && toks.len() >= 3 {
        if let Tok::Sym("=") = toks[1].tok {
            let e = expr_of(&toks[2..])?;
            return Ok(S::Set(Target::Var(first), e));
        }
        if toks[1].tok == Tok::Sym("[") {
            let close = toks[1..]
                .iter()
                .position(|t| t.tok == Tok::Sym("]"))
                .map(|p| p + 1)
                .ok_or("expected ]")?;
            if toks.get(close + 1).map(|t| &t.tok) == Some(&Tok::Sym("=")) {
                let idx = expr_of(&toks[2..close])?;
                let e = expr_of(&toks[close + 2..])?;
                return Ok(S::Set(Target::Index(first, idx), e));
            }
        }
        if toks[1].tok == Tok::Sym(".") && toks.len() >= 4 {
            if let Tok::Ident(field) = &toks[2].tok {
                if toks[3].tok == Tok::Sym("=") {
                    let e = expr_of(&toks[4..])?;
                    return Ok(S::Set(Target::Field(first, field.clone()), e));
                }
            }
        }
    }
    Err("expected statement".into())
}

struct P<'a> {
    lines: &'a [Line],
    pos: usize,
    file: &'a str,
}

impl<'a> P<'a> {
    fn err<T>(&self, line: usize, msg: impl std::fmt::Display) -> R<T> {
        Err(format!("{}:{line}: {msg}", self.file))
    }

    fn block(&mut self, indent: usize) -> R<Vec<S>> {
        let mut out = Vec::new();
        while self.pos < self.lines.len() && self.lines[self.pos].indent == indent {
            let line = &self.lines[self.pos];
            let num = line.num;
            let toks_len = line.toks.len();
            let s = self.stmt(indent)?;
            let _ = (num, toks_len);
            out.push(s);
        }
        Ok(out)
    }

    fn stmt(&mut self, indent: usize) -> R<S> {
        let line = self.lines[self.pos].clone();
        let num = line.num;
        let first = match line.toks.first().map(|t| &t.tok) {
            Some(Tok::Ident(i)) => i.clone(),
            _ => return self.err(num, "expected statement"),
        };
        match first.as_str() {
            "if" => {
                self.need_colon(&line, 1..)?;
                let cond = expr_of(&line.toks[1..line.toks.len() - 1])?;
                self.pos += 1;
                let then = self.nested(indent, num)?;
                let mut otherwise = Vec::new();
                if self.pos < self.lines.len() && self.lines[self.pos].indent == indent {
                    let l = &self.lines[self.pos];
                    if l.toks.len() == 2
                        && l.toks[0].tok == Tok::Ident("else".into())
                        && l.toks[1].tok == Tok::Sym(":")
                    {
                        self.pos += 1;
                        otherwise = self.nested(indent, l.num)?;
                    }
                }
                Ok(S::If(cond, then, otherwise))
            }
            "while" => {
                self.need_colon(&line, 1..)?;
                let cond = expr_of(&line.toks[1..line.toks.len() - 1])?;
                self.pos += 1;
                let body = self.nested(indent, num)?;
                Ok(S::While(cond, body))
            }
            "for" => {
                self.need_colon(&line, 1..)?;
                if line.toks.len() < 4 {
                    return self.err(num, "expected for name in expression:");
                }
                let var = match &line.toks[1].tok {
                    Tok::Ident(i) if !is_keyword(i) => i.clone(),
                    _ => return self.err(num, "expected loop variable"),
                };
                if line.toks[2].tok != Tok::Ident("in".into()) {
                    return self.err(num, "expected in");
                }
                let iter = expr_of(&line.toks[3..line.toks.len() - 1])?;
                self.pos += 1;
                let body = self.nested(indent, num)?;
                Ok(S::For(var, iter, body))
            }
            "match" => {
                self.need_colon(&line, 1..)?;
                let scrut = expr_of(&line.toks[1..line.toks.len() - 1])?;
                self.pos += 1;
                let mut arms = Vec::new();
                while self.pos < self.lines.len() && self.lines[self.pos].indent == indent + 4 {
                    let l = self.lines[self.pos].clone();
                    let n = l.toks.len();
                    if l.toks[n - 1].tok != Tok::Sym(":") {
                        return self.err(l.num, "expected constructor pattern:");
                    }
                    let (ctor, bindings) = self.arm_pattern(&l)?;
                    self.pos += 1;
                    let body = self.nested(indent + 4, l.num)?;
                    arms.push(Arm {
                        ctor,
                        bindings,
                        body,
                    });
                }
                if arms.is_empty() {
                    return self.err(num, "match must have at least one branch");
                }
                Ok(S::Match(scrut, arms))
            }
            _ => {
                let s = stmt_of(&line).map_err(|e| format!("{}:{num}: {e}", self.file))?;
                self.pos += 1;
                Ok(s)
            }
        }
    }

    fn arm_pattern(&self, l: &Line) -> R<(String, Vec<String>)> {
        let toks = &l.toks[..l.toks.len() - 1];
        let ctor_name = |c: &str| !is_keyword(c) || ["some", "none", "ok", "error"].contains(&c);
        match toks.first().map(|t| &t.tok) {
            Some(Tok::Ident(c)) if c == "_" && toks.len() == 1 => Ok(("_".into(), Vec::new())),
            Some(Tok::Ident(c)) if ctor_name(c) => {
                let mut bindings = Vec::new();
                let mut i = 1;
                if i < toks.len() {
                    if toks[i].tok != Tok::Sym("(") || toks[toks.len() - 1].tok != Tok::Sym(")") {
                        return self.err(l.num, "expected constructor(name, ...)");
                    }
                    i += 1;
                    loop {
                        match toks.get(i).map(|t| &t.tok) {
                            Some(Tok::Ident(b)) if !is_keyword(b) || b == "_" => {
                                bindings.push(b.clone());
                                i += 1;
                            }
                            Some(Tok::Sym(")")) if bindings.is_empty() => break,
                            _ => return self.err(l.num, "expected binding name"),
                        }
                        match toks.get(i).map(|t| &t.tok) {
                            Some(Tok::Sym(",")) => i += 1,
                            Some(Tok::Sym(")")) => break,
                            _ => return self.err(l.num, "expected , or )"),
                        }
                    }
                }
                Ok((c.clone(), bindings))
            }
            _ => self.err(l.num, "expected constructor pattern"),
        }
    }

    fn need_colon(&self, line: &Line, from: std::ops::RangeFrom<usize>) -> R<()> {
        let start = from.start;
        if line.toks.len() < start + 1 || line.toks[line.toks.len() - 1].tok != Tok::Sym(":") {
            return self.err(line.num, "expected trailing :");
        }
        Ok(())
    }

    fn nested(&mut self, indent: usize, num: usize) -> R<Vec<S>> {
        if self.pos >= self.lines.len() || self.lines[self.pos].indent != indent + 4 {
            return self.err(num, "expected indented block");
        }
        self.block(indent + 4)
    }
}

// ---------- верхний уровень ----------

fn parse_struct(p: &mut P, module: &str, line: &Line) -> R<(String, StructD)> {
    let num = line.num;
    if line.toks.len() != 3 || line.toks[2].tok != Tok::Sym(":") {
        return p.err(num, "expected struct Name:");
    }
    let sname = match &line.toks[1].tok {
        Tok::Ident(i) if !is_keyword(i) => name(i)?,
        _ => return p.err(num, "expected struct name"),
    };
    p.pos += 1;
    let mut fields = Vec::new();
    while p.pos < p.lines.len() && p.lines[p.pos].indent == 4 {
        let l = &p.lines[p.pos];
        if l.toks.len() < 3 || l.toks[1].tok != Tok::Sym(":") {
            return p.err(l.num, "expected field: type");
        }
        let fname = match &l.toks[0].tok {
            Tok::Ident(i) if !is_keyword(i) => name(i)?,
            _ => return p.err(l.num, "expected field name"),
        };
        let t = type_of(&l.toks[2..]).map_err(|e| format!("{}:{}: {e}", p.file, l.num))?;
        fields.push((fname, t));
        p.pos += 1;
    }
    if fields.is_empty() {
        return p.err(num, "struct must have at least one field");
    }
    let _ = module;
    Ok((sname, StructD { fields }))
}

fn parse_variant(p: &mut P, line: &Line) -> R<(String, VariantD)> {
    let num = line.num;
    if line.toks.len() != 3 || line.toks[2].tok != Tok::Sym(":") {
        return p.err(num, "expected variant Name:");
    }
    let vname = match &line.toks[1].tok {
        Tok::Ident(i) if !is_keyword(i) => name(i)?,
        _ => return p.err(num, "expected variant name"),
    };
    p.pos += 1;
    let mut ctors = Vec::new();
    while p.pos < p.lines.len() && p.lines[p.pos].indent == 4 {
        let l = &p.lines[p.pos];
        let cname = match l.toks.first().map(|t| &t.tok) {
            Some(Tok::Ident(i)) if !is_keyword(i) => name(i)?,
            _ => return p.err(l.num, "expected constructor name"),
        };
        let mut payloads = Vec::new();
        if l.toks.len() > 1 {
            if l.toks[1].tok != Tok::Sym("(") || l.toks[l.toks.len() - 1].tok != Tok::Sym(")") {
                return p.err(
                    l.num,
                    "expected constructor(name: type, ...) or bare constructor",
                );
            }
            let inner = &l.toks[2..l.toks.len() - 1];
            let mut start = 0;
            let mut depth = 0;
            for (i, t) in inner.iter().enumerate() {
                match &t.tok {
                    Tok::Sym("<") => depth += 1,
                    Tok::Sym(">") => depth -= 1,
                    Tok::Sym(",") if depth == 0 => {
                        payloads.push(
                            type_of(&inner[start..i])
                                .map_err(|e| format!("{}:{}: {e}", p.file, l.num))?,
                        );
                        start = i + 1;
                    }
                    _ => {}
                }
            }
            payloads
                .push(type_of(&inner[start..]).map_err(|e| format!("{}:{}: {e}", p.file, l.num))?);
        }
        ctors.push((cname, payloads));
        p.pos += 1;
    }
    if ctors.is_empty() {
        return p.err(num, "variant must have at least one constructor");
    }
    Ok((vname, VariantD { ctors }))
}

fn parse_function(p: &mut P, module: &str, line: &Line) -> R<(String, F)> {
    let num = line.num;
    if line.toks.len() < 4 || line.toks[line.toks.len() - 1].tok != Tok::Sym(":") {
        return p.err(num, "expected function name(args):");
    }
    let fname = match &line.toks[1].tok {
        Tok::Ident(i) if !is_keyword(i) => name(i)?,
        _ => return p.err(num, "expected function name"),
    };
    if line.toks[2].tok != Tok::Sym("(") || line.toks[line.toks.len() - 2].tok != Tok::Sym(")") {
        return p.err(num, "expected function name(args):");
    }
    let mut args = Vec::new();
    for t in &line.toks[3..line.toks.len() - 2] {
        match &t.tok {
            Tok::Ident(i) if !is_keyword(i) => args.push(name(i)?),
            Tok::Sym(",") => {}
            _ => return p.err(num, "expected parameter name or ,"),
        }
    }
    if args.iter().collect::<BTreeSet<_>>().len() != args.len() {
        return p.err(num, "duplicate parameter");
    }
    p.pos += 1;
    let body = p.nested(0, num)?;
    let key = format!("{module}.{fname}");
    Ok((key, F { args, body }))
}

fn parse_module(project: &mut Project, path: &Path, module: &str, lines: &[Line]) -> R<()> {
    let mut p = P {
        lines,
        pos: 0,
        file: &path.display().to_string(),
    };
    while p.pos < lines.len() {
        let line = lines[p.pos].clone();
        if line.indent != 0 {
            return p.err(line.num, "top-level statements must have no indentation");
        }
        match line.toks.first().map(|t| &t.tok) {
            Some(Tok::Ident(i)) if i == "struct" => {
                let (n, d) = parse_struct(&mut p, module, &line)?;
                let key = format!("{module}.{n}");
                if project.structs.insert(key, d).is_some() {
                    return p.err(line.num, "duplicate struct");
                }
            }
            Some(Tok::Ident(i)) if i == "variant" => {
                let (n, d) = parse_variant(&mut p, &line)?;
                let key = format!("{module}.{n}");
                if project.variants.insert(key, d).is_some() {
                    return p.err(line.num, "duplicate variant");
                }
            }
            Some(Tok::Ident(i)) if i == "function" => {
                let (key, f) = parse_function(&mut p, module, &line)?;
                if project.funcs.insert(key, f).is_some() {
                    return p.err(line.num, "duplicate function");
                }
            }
            _ => return p.err(line.num, "expected struct, variant or function"),
        }
    }
    Ok(())
}

fn parse_core(project: &mut Project, path: &Path, lines: &[Line]) -> R<()> {
    let mut p = P {
        lines,
        pos: 0,
        file: &path.display().to_string(),
    };
    let mut main_seen = false;
    while p.pos < lines.len() {
        let line = lines[p.pos].clone();
        if line.indent != 0 {
            return p.err(line.num, "top-level statements must have no indentation");
        }
        match line.toks.first().map(|t| &t.tok) {
            Some(Tok::Ident(i)) if i == "use" && !main_seen => {
                if line.toks.len() != 2 {
                    return p.err(line.num, "expected use module");
                }
                let m = match &line.toks[1].tok {
                    Tok::Ident(m) => m.clone(),
                    _ => return p.err(line.num, "expected module name"),
                };
                if !project.modules.contains(&m) {
                    return p.err(line.num, format!("unknown module {m}"));
                }
                project.uses.insert(m);
                p.pos += 1;
            }
            Some(Tok::Ident(i)) if i == "main" && !main_seen => {
                if line.toks.len() != 2 || line.toks[1].tok != Tok::Sym(":") {
                    return p.err(line.num, "expected main:");
                }
                main_seen = true;
                p.pos += 1;
                project.main = p.nested(0, line.num)?;
            }
            _ => return p.err(line.num, "expected use or main:"),
        }
    }
    if !main_seen {
        return Err(format!("{}: missing main:", path.display()));
    }
    Ok(())
}

// ---------- манифесты ----------

fn parse_dependencies(dir: &Path, project: &mut Project) -> R<()> {
    let path = dir.join("dependencies.aipl");
    let src = read(&path)?;
    for line in lex_lines(&src)? {
        let err = |m: &str| format!("{}:{}: {m}", path.display(), line.num);
        let toks = &line.toks;
        if toks.len() < 2 || toks[0].tok != Tok::Ident("dependency".into()) {
            return Err(err("expected dependency"));
        }
        let name = match &toks[1].tok {
            Tok::Ident(i) => i.clone(),
            _ => return Err(err("expected dependency name")),
        };
        if name != "math" && !project.modules.contains(&name) {
            return Err(err(&format!("unsupported dependency: {name}")));
        }
        let mut consumers: Vec<String> = Vec::new();
        if toks.len() == 2 {
            // доступ всем модулям и ядру
            consumers = project.modules.iter().cloned().collect();
            consumers.push("core".into());
        } else if toks.len() >= 4
            && toks[2].tok == Tok::Ident("for".into())
            && toks[3].tok == Tok::Sym("[")
            && toks[toks.len() - 1].tok == Tok::Sym("]")
        {
            let mut i = 4;
            while i < toks.len() - 1 {
                let m = match (
                    &toks[i].tok,
                    toks.get(i + 1).map(|t| &t.tok),
                    toks.get(i + 2).map(|t| &t.tok),
                ) {
                    (Tok::Ident(a), Some(Tok::Sym(".")), Some(Tok::Ident(b))) if b == "aipl" => {
                        a.clone()
                    }
                    _ => return Err(err("expected .aipl filename")),
                };
                if m != "core" && !project.modules.contains(&m) {
                    return Err(err(&format!("unknown dependency target {m}")));
                }
                consumers.push(m);
                i += 3;
                if i < toks.len() - 1 {
                    if toks[i].tok != Tok::Sym(",") {
                        return Err(err("expected , between filenames"));
                    }
                    i += 1;
                }
            }
        } else {
            let d = toks[2..]
                .iter()
                .map(|t| match &t.tok {
                    Tok::Ident(i) => i.clone(),
                    Tok::Sym(s) => s.to_string(),
                    other => format!("{other:?}"),
                })
                .collect::<Vec<_>>()
                .join(" ");
            return Err(err(&format!("unsupported dependency: {name} {d}")));
        }
        for consumer in consumers {
            if consumer == name {
                if toks.len() > 2 {
                    return Err(err(&format!("self dependency: {name}")));
                }
                // голая зависимость: самогрант бессмысленен и пропускается
                continue;
            }
            project.deps.insert((name.clone(), consumer));
        }
    }
    Ok(())
}

fn parse_requirements(dir: &Path, project: &mut Project) -> R<()> {
    let path = dir.join("requirements.aipl");
    let src = read(&path)?;
    for line in lex_lines(&src)? {
        let err = |m: &str| format!("{}:{}: {m}", path.display(), line.num);
        let toks = &line.toks;
        if toks.len() < 6 || toks[0].tok != Tok::Ident("require".into()) {
            return Err(err(
                "expected require module.function: result == expression",
            ));
        }
        let target = match (
            &toks[1].tok,
            toks.get(2).map(|t| &t.tok),
            toks.get(3).map(|t| &t.tok),
        ) {
            (Tok::Ident(m), Some(Tok::Sym(".")), Some(Tok::Ident(f))) => format!("{m}.{f}"),
            _ => {
                return Err(err(
                    "expected require module.function: result == expression",
                ))
            }
        };
        if toks[4].tok != Tok::Sym(":")
            || toks[5].tok != Tok::Ident("result".into())
            || toks.get(6).map(|t| &t.tok) != Some(&Tok::Sym("=="))
        {
            return Err(err("expected : result =="));
        }
        if !project.funcs.contains_key(&target) {
            return Err(err(&format!("unknown contract target {target}")));
        }
        let e = expr_of(&toks[7..]).map_err(|e| err(&e))?;
        if project.contracts.insert(target, e).is_some() {
            return Err(err("duplicate contract"));
        }
    }
    Ok(())
}

// ---------- канонизация типов в объявлениях ----------

fn canonicalize_decl_types(p: &mut Project) -> R<()> {
    let keys: BTreeSet<String> = p.structs.keys().chain(p.variants.keys()).cloned().collect();
    let deps = p.deps.clone();
    fn fix(
        t: &mut T,
        module: &str,
        keys: &BTreeSet<String>,
        deps: &BTreeSet<(String, String)>,
    ) -> R<()> {
        match t {
            T::Named(n) => {
                let (target_module, _) = n.split_once('.').unwrap_or((module, ""));
                if target_module != module
                    && !deps.contains(&(target_module.to_string(), module.to_string()))
                {
                    return Err(format!("type access denied: {module} -> {target_module}"));
                }
                if !n.contains('.') {
                    *n = format!("{module}.{n}");
                }
                if !keys.contains(n.as_str()) {
                    return Err(format!("unknown type {n} in module {module}"));
                }
                Ok(())
            }
            T::Array(x) | T::Option_(x) => fix(x, module, keys, deps),
            T::Result_(a, e) => {
                fix(a, module, keys, deps)?;
                fix(e, module, keys, deps)
            }
            _ => Ok(()),
        }
    }
    let mut items: Vec<(String, Vec<&mut T>)> = Vec::new();
    for (key, d) in p.structs.iter_mut() {
        let module = key.split('.').next().expect("canonical").to_string();
        for (_, t) in d.fields.iter_mut() {
            items.push((module.clone(), vec![t]));
        }
    }
    for (key, d) in p.variants.iter_mut() {
        let module = key.split('.').next().expect("canonical").to_string();
        for (_, payloads) in d.ctors.iter_mut() {
            for t in payloads.iter_mut() {
                items.push((module.clone(), vec![t]));
            }
        }
    }
    for (module, ts) in items {
        for t in ts {
            fix(t, &module, &keys, &deps)?;
        }
    }
    Ok(())
}

// ---------- загрузка ----------

fn read(path: &Path) -> R<String> {
    fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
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
    parse_dependencies(dir, &mut project)?;
    for path in &paths {
        if path.extension().and_then(|x| x.to_str()) != Some("aipl") {
            continue;
        }
        let module = path.file_stem().and_then(|x| x.to_str()).expect("checked");
        if ["dependencies", "requirements"].contains(&module) {
            continue;
        }
        let lines = lex_lines(&read(path)?)?;
        if module == "core" {
            parse_core(&mut project, path, &lines)?;
        } else {
            parse_module(&mut project, path, module, &lines)?;
        }
    }
    if !dir.join("core.aipl").is_file() {
        return Err("missing core.aipl".into());
    }
    canonicalize_decl_types(&mut project)?;
    parse_requirements(dir, &mut project)?;
    Ok(project)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer::lex_lines;

    fn stmt(src: &str) -> R<S> {
        let lines = lex_lines(src)?;
        stmt_of(&lines[0])
    }

    #[test]
    fn typed_let() {
        assert_eq!(
            stmt("int x = 1").unwrap(),
            S::Let("x".into(), T::Int, E::Num(1))
        );
        assert_eq!(
            stmt("array<int> a = [1, 2]").unwrap(),
            S::Let(
                "a".into(),
                T::Array(Box::new(T::Int)),
                E::ArrayLit(vec![E::Num(1), E::Num(2)])
            )
        );
    }

    #[test]
    fn string_and_bool() {
        assert_eq!(
            stmt("string s = \"hi # there\"").unwrap(),
            S::Let("s".into(), T::Str, E::Str("hi # there".into()))
        );
        assert_eq!(
            stmt("bool b = true and not false").unwrap(),
            S::Let(
                "b".into(),
                T::Bool,
                E::Bin(
                    BinOp::And,
                    Box::new(E::Bool(true)),
                    Box::new(E::Un(UnOp::Not, Box::new(E::Bool(false))))
                )
            )
        );
    }

    #[test]
    fn assignments() {
        assert!(matches!(stmt("x = 1").unwrap(), S::Set(Target::Var(_), _)));
        assert!(matches!(
            stmt("a[i + 1] = 0").unwrap(),
            S::Set(Target::Index(..), _)
        ));
        assert!(matches!(
            stmt("t.kind = 2").unwrap(),
            S::Set(Target::Field(..), _)
        ));
    }

    #[test]
    fn rejects_short_assignment() {
        assert!(stmt("x += 1").is_err());
    }

    #[test]
    fn qualified_call() {
        match stmt("int y = calc.add(1, 2)").unwrap() {
            S::Let(_, _, E::Call(n, args)) => {
                assert_eq!(n, "calc.add");
                assert_eq!(args.len(), 2);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn struct_and_variant_literals() {
        match stmt("Token t = Token { kind: 1, text: \"a\" }").unwrap() {
            S::Let(_, T::Named(n), E::StructLit(sn, fields)) => {
                assert_eq!(n, "Token");
                assert_eq!(sn, "Token");
                assert_eq!(fields.len(), 2);
            }
            other => panic!("{other:?}"),
        }
        match stmt("Shape s = Shape.circle(3)").unwrap() {
            S::Let(_, _, E::Call(n, _)) => assert_eq!(n, "Shape.circle"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn option_result_constructors() {
        match stmt("option<int> x = some(1)").unwrap() {
            S::Let(_, T::Option_(_), E::Some_(_)) => {}
            other => panic!("{other:?}"),
        }
        match stmt("result<int, string> r = error(\"bad\")").unwrap() {
            S::Let(_, T::Result_(_, _), E::Err_(_)) => {}
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn precedence_with_new_ops() {
        // 1 + 2 * 3 == 7 and 4 < 5 → Bin(And, Bin(Eq, Bin(Add,1,Bin(Mul,2,3)), 7), Bin(Lt,4,5))
        let e = expr_of(&lex_lines("1 + 2 * 3 == 7 and 4 < 5").unwrap()[0].toks).unwrap();
        match e {
            E::Bin(BinOp::And, _, _) => {}
            other => panic!("{other:?}"),
        }
    }
}
