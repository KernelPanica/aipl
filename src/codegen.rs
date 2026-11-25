use crate::ast::{BinOp, E, Project, R, S, T, Target, UnOp};
use crate::semantic::Sigs;
use crate::types::Ty;
use std::collections::{HashMap, HashSet};

const PRELUDE: &str = r#"#![forbid(unsafe_code)]
#![allow(unused_mut, dead_code, unused_variables, unused_parens, non_camel_case_types)]
fn aipl_trap(msg: &str) -> ! {
    eprintln!("AIPL_RUNTIME_ERROR: {msg}");
    std::process::exit(3);
}
fn aipl_div(a: i64, b: i64) -> i64 {
    if b == 0 {
        aipl_trap("division by zero");
    }
    a.wrapping_div(b)
}
fn aipl_mod(a: i64, b: i64) -> i64 {
    if b == 0 {
        aipl_trap("remainder by zero");
    }
    a.wrapping_rem(b)
}
fn aipl_index_vec<T: Clone>(v: &[T], i: i64) -> T {
    if i < 0 || i as usize >= v.len() {
        aipl_trap("index out of bounds");
    }
    v[i as usize].clone()
}
fn aipl_index_str(s: &str, i: i64) -> u8 {
    if i < 0 || i as usize >= s.len() {
        aipl_trap("index out of bounds");
    }
    s.as_bytes()[i as usize]
}
fn aipl_read_file(path: &str) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| e.to_string())
}
fn aipl_write_file(path: &str, content: &str) -> Result<i64, String> {
    std::fs::write(path, content).map(|_| 0).map_err(|e| e.to_string())
}
"#;

fn rust_name(s: &str) -> String {
    format!("a_{s}")
}

fn fn_name(key: &str) -> String {
    let (module, f) = key.split_once('.').expect("function key has module");
    format!("f_{}_{}_{}", module.len(), module, f)
}

fn ty_name(canonical: &str) -> String {
    let (module, n) = canonical.split_once('.').expect("canonical type");
    format!("T_{}_{}_{}", module.len(), module, n)
}

fn rust_ty(t: &Ty) -> String {
    match t {
        Ty::Int => "i64".into(),
        Ty::Bool => "bool".into(),
        Ty::Str => "String".into(),
        Ty::Byte => "u8".into(),
        Ty::Array(x) => format!("Vec<{}>", rust_ty(x)),
        Ty::Named(n) => ty_name(n),
        Ty::Option_(x) => format!("Option<{}>", rust_ty(x)),
        Ty::Result_(a, e) => format!("Result<{}, {}>", rust_ty(a), rust_ty(e)),
        Ty::Var(_) => unreachable!("concrete types after inference"),
    }
}

/// Канонизация имени типа из AST в контексте модуля (правила уже проверены семантикой).
fn canon_named(name: &str, module: &str) -> String {
    if name.contains('.') {
        name.to_string()
    } else {
        format!("{module}.{name}")
    }
}

fn canon_ty(t: &T, module: &str) -> Ty {
    match t {
        T::Int => Ty::Int,
        T::Bool => Ty::Bool,
        T::Str => Ty::Str,
        T::Byte => Ty::Byte,
        T::Array(x) => Ty::Array(Box::new(canon_ty(x, module))),
        T::Named(n) => Ty::Named(canon_named(n, module)),
        T::Option_(x) => Ty::Option_(Box::new(canon_ty(x, module))),
        T::Result_(a, e) => Ty::Result_(Box::new(canon_ty(a, module)), Box::new(canon_ty(e, module))),
    }
}

struct Scope {
    vars: HashMap<String, Ty>,
    params: HashSet<String>,
}

pub struct Gen<'a> {
    p: &'a Project,
    sigs: &'a Sigs,
}

impl<'a> Gen<'a> {
    pub fn new(p: &'a Project, sigs: &'a Sigs) -> Self {
        Gen { p, sigs }
    }

    fn variant_ctor(&self, module: &str, name: &str) -> Option<(String, String, Vec<Ty>)> {
        let (t, c) = name.rsplit_once('.')?;
        let canonical = canon_named(t, module);
        let decl = self.p.variants.get(&canonical)?;
        let (ctor, payloads) = decl.ctors.iter().find(|(cn, _)| cn == c)?;
        Some((
            canonical,
            ctor.clone(),
            payloads.iter().map(|t| Ty::from_ast(t)).collect(),
        ))
    }

    fn fn_key(&self, module: &str, name: &str) -> String {
        if self.sigs.contains_key(name) {
            return name.to_string();
        }
        let key = format!("{module}.{name}");
        if self.sigs.contains_key(&key) {
            return key;
        }
        // вызов из core: calc.add
        self.sigs
            .keys()
            .find(|k| k.ends_with(&format!(".{name}")) && name.contains('.'))
            .cloned()
            .unwrap_or_else(|| panic!("checked call {name}"))
    }

    fn ty(&self, e: &E, sc: &Scope, module: &str) -> Ty {
        match e {
            E::Num(_) => Ty::Int,
            E::Bool(_) => Ty::Bool,
            E::Str(_) => Ty::Str,
            E::Var(n) => sc.vars.get(n).expect("checked variable").clone(),
            E::Un(UnOp::Neg, _) => Ty::Int,
            E::Un(UnOp::Not, _) => Ty::Bool,
            E::Bin(op, a, _) => match op {
                BinOp::Add => {
                    if self.ty(a, sc, module) == Ty::Str {
                        Ty::Str
                    } else {
                        Ty::Int
                    }
                }
                BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod => Ty::Int,
                _ => Ty::Bool,
            },
            E::Call(name, _) => match name.as_str() {
                "len" | "int" => Ty::Int,
                "char" | "to_string" => Ty::Str,
                "byte" => Ty::Byte,
                "range" => Ty::Array(Box::new(Ty::Int)),
                "read_file" => Ty::Result_(Box::new(Ty::Str), Box::new(Ty::Str)),
                "write_file" => Ty::Result_(Box::new(Ty::Int), Box::new(Ty::Str)),
                "math.abs" => Ty::Int,
                _ => {
                    if name.contains('.') {
                        if let Some((canonical, _, _)) = self.variant_ctor(module, name) {
                            return Ty::Named(canonical);
                        }
                    }
                    self.sigs[&self.fn_key(module, name)].1.clone()
                }
            },
            E::Index(base, _) => match self.ty(base, sc, module) {
                Ty::Str => Ty::Byte,
                Ty::Array(t) => (*t).clone(),
                _ => unreachable!("checked index"),
            },
            E::Field(base, f) => {
                if let Ty::Named(canonical) = self.ty(base, sc, module) {
                    if let Some(decl) = self.p.structs.get(&canonical) {
                        return Ty::from_ast(
                            &decl
                                .fields
                                .iter()
                                .find(|(n, _)| n == f)
                                .expect("checked field")
                                .1,
                        );
                    }
                    // конструктор варианта без полей (Shape.point)
                    return Ty::Named(canonical);
                }
                unreachable!("checked field access")
            }
            E::ArrayLit(items) => Ty::Array(Box::new(
                items
                    .first()
                    .map(|i| self.ty(i, sc, module))
                    .expect("nonempty literal after check"),
            )),
            E::StructLit(name, _) => Ty::Named(canon_named(name, module)),
            E::Some_(_) | E::None_ | E::Ok_(_) | E::Err_(_) => {
                unreachable!("inline constructor in type-requiring position (rejected)")
            }
        }
    }

    fn emit(&self, e: &E, sc: &Scope, module: &str) -> String {
        match e {
            E::Num(n) => format!("{n}i64"),
            E::Bool(b) => format!("{b}"),
            E::Str(s) => format!("String::from({s:?})"),
            E::Var(n) => {
                let t = sc.vars.get(n).expect("checked");
                let code = rust_name(n);
                if t.is_scalar() {
                    code
                } else if sc.params.contains(n) {
                    format!("(*{code}).clone()")
                } else {
                    format!("{code}.clone()")
                }
            }
            E::Un(UnOp::Neg, x) => format!("({}).wrapping_neg()", self.emit(x, sc, module)),
            E::Un(UnOp::Not, x) => format!("!({})", self.emit(x, sc, module)),
            E::Bin(op, a, b) => {
                let x = self.emit(a, sc, module);
                let y = self.emit(b, sc, module);
                match op {
                    BinOp::Add => {
                        if self.ty(a, sc, module) == Ty::Str {
                            format!("format!(\"{{}}{{}}\", {x}, {y})")
                        } else {
                            format!("({x}).wrapping_add({y})")
                        }
                    }
                    BinOp::Sub => format!("({x}).wrapping_sub({y})"),
                    BinOp::Mul => format!("({x}).wrapping_mul({y})"),
                    BinOp::Div => format!("aipl_div({x}, {y})"),
                    BinOp::Mod => format!("aipl_mod({x}, {y})"),
                    BinOp::Eq => format!("({x}) == ({y})"),
                    BinOp::Ne => format!("({x}) != ({y})"),
                    BinOp::Lt => format!("({x}) < ({y})"),
                    BinOp::Le => format!("({x}) <= ({y})"),
                    BinOp::Gt => format!("({x}) > ({y})"),
                    BinOp::Ge => format!("({x}) >= ({y})"),
                    BinOp::And => format!("({x}) && ({y})"),
                    BinOp::Or => format!("({x}) || ({y})"),
                }
            }
            E::Call(name, args) => self.emit_call(name, args, sc, module),
            E::Index(base, i) => {
                let b = self.emit(base, sc, module);
                let idx = self.emit(i, sc, module);
                match self.ty(base, sc, module) {
                    Ty::Str => format!("aipl_index_str(&{b}, {idx})"),
                    Ty::Array(_) => format!("aipl_index_vec(&{b}, {idx})"),
                    _ => unreachable!("checked index"),
                }
            }
            E::Field(base, f) => {
                // конструктор без полей: Shape.point / m.Shape.point
                let base_is_var = matches!(base.as_ref(), E::Var(n) if sc.vars.contains_key(n));
                if !base_is_var {
                    if let Some(dotted) = flatten(base) {
                        let qualified = format!("{dotted}.{f}");
                        if let Some((canonical, _, payloads)) = self.variant_ctor(module, &qualified)
                        {
                            if payloads.is_empty() {
                                return format!("{}::{f}", ty_name(&canonical));
                            }
                        }
                    }
                }
                let b = self.emit(base, sc, module);
                if self.ty(e, sc, module).is_scalar() {
                    format!("({b}).{f}")
                } else {
                    format!("({b}).{f}.clone()")
                }
            }
            E::ArrayLit(items) => {
                let inner = items
                    .iter()
                    .map(|i| self.emit(i, sc, module))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("vec![{inner}]")
            }
            E::StructLit(name, fields) => {
                let inner = fields
                    .iter()
                    .map(|(f, v)| format!("{f}: {}", self.emit(v, sc, module)))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!(
                    "{} {{ {inner} }}",
                    ty_name(&canon_named(name, module))
                )
            }
            E::Some_(x) => format!("Some({})", self.emit(x, sc, module)),
            E::None_ => "None".into(),
            E::Ok_(x) => format!("Ok({})", self.emit(x, sc, module)),
            E::Err_(x) => format!("Err({})", self.emit(x, sc, module)),
        }
    }

    fn emit_call(&self, name: &str, args: &[E], sc: &Scope, module: &str) -> String {
        let arg = |i: usize| self.emit(&args[i], sc, module);
        match name {
            "len" => format!("({}).len() as i64", arg(0)),
            "char" => format!("String::from(({} as u8) as char)", arg(0)),
            "to_string" => format!("format!(\"{{}}\", {})", arg(0)),
            "int" => format!("({}) as i64", arg(0)),
            "byte" => format!("({}) as u8", arg(0)),
            "range" => {
                let (a, b) = (arg(0), arg(1));
                format!(
                    "{{ let mut v: Vec<i64> = Vec::new(); let mut i: i64 = {a}; while i < {b} {{ v.push(i); i = i.wrapping_add(1); }} v }}"
                )
            }
            "read_file" => format!("aipl_read_file(&{})", arg(0)),
            "write_file" => format!("aipl_write_file(&{}, &{})", arg(0), arg(1)),
            "math.abs" => format!("({}).wrapping_abs()", arg(0)),
            _ => {
                if name.contains('.') {
                    if let Some((canonical, ctor, _)) = self.variant_ctor(module, name) {
                        let inner = args
                            .iter()
                            .map(|a| self.emit(a, sc, module))
                            .collect::<Vec<_>>()
                            .join(", ");
                        return format!("{}::{ctor}({inner})", ty_name(&canonical));
                    }
                }
                let key = self.fn_key(module, name);
                let (params, _) = &self.sigs[&key];
                let rendered = args
                    .iter()
                    .enumerate()
                    .map(|(i, a)| {
                        if params[i].is_scalar() {
                            self.emit(a, sc, module)
                        } else {
                            match a {
                                // параметр-композит уже является ссылкой
                                E::Var(n)
                                    if sc.params.contains(n)
                                        && !sc
                                            .vars
                                            .get(n)
                                            .expect("checked")
                                            .is_scalar() =>
                                {
                                    rust_name(n)
                                }
                                _ => format!("&{}", self.emit(a, sc, module)),
                            }
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("{}({rendered})", fn_name(&key))
            }
        }
    }

    fn stmts(&self, stmts: &[S], sc: &mut Scope, module: &str, out: &mut String) {
        for s in stmts {
            self.stmt(s, sc, module, out);
        }
    }

    fn stmt(&self, s: &S, sc: &mut Scope, module: &str, out: &mut String) {
        match s {
            S::Let(n, t, e) => {
                let code = self.emit(e, sc, module);
                let ty = canon_ty(t, module);
                sc.vars.insert(n.clone(), ty.clone());
                *out += &format!("let mut {}: {} = {code};\n", rust_name(n), rust_ty(&ty));
            }
            S::Set(target, e) => {
                let code = self.emit(e, sc, module);
                match target {
                    Target::Var(n) => *out += &format!("{} = {code};\n", rust_name(n)),
                    Target::Index(n, i) => {
                        let idx = self.emit(i, sc, module);
                        let arr = rust_name(n);
                        *out += &format!(
                            "{{ let __i: i64 = {idx}; if __i < 0 || __i as usize >= {arr}.len() {{ aipl_trap(\"index out of bounds\"); }} {arr}[__i as usize] = {code}; }}\n"
                        );
                    }
                    Target::Field(n, f) => *out += &format!("{}.{f} = {code};\n", rust_name(n)),
                }
            }
            S::Ret(e) => *out += &format!("return {};\n", self.emit(e, sc, module)),
            S::Print(e) => *out += &format!("println!(\"{{}}\", {});\n", self.emit(e, sc, module)),
            S::Push(n, e) => {
                let code = self.emit(e, sc, module);
                *out += &format!("{}.push({code});\n", rust_name(n));
            }
            S::If(c, then, otherwise) => {
                let cond = self.emit(c, sc, module);
                *out += &format!("if {cond} {{\n");
                let saved = sc.vars.clone();
                self.stmts(then, sc, module, out);
                sc.vars = saved.clone();
                *out += "} else {\n";
                self.stmts(otherwise, sc, module, out);
                sc.vars = saved;
                *out += "}\n";
            }
            S::While(c, body) => {
                let cond = self.emit(c, sc, module);
                *out += &format!("while {cond} {{\n");
                let saved = sc.vars.clone();
                self.stmts(body, sc, module, out);
                sc.vars = saved;
                *out += "}\n";
            }
            S::For(n, iter, body) => {
                let code = self.emit(iter, sc, module);
                let elem = match self.ty(iter, sc, module) {
                    Ty::Array(t) => (*t).clone(),
                    _ => unreachable!("checked for"),
                };
                *out += &format!("for {} in {code}.into_iter() {{\n", rust_name(n));
                let saved = sc.vars.clone();
                sc.vars.insert(n.clone(), elem);
                self.stmts(body, sc, module, out);
                sc.vars = saved;
                *out += "}\n";
            }
            S::Match(scrut, arms) => {
                let code = self.emit(scrut, sc, module);
                let st = self.ty(scrut, sc, module);
                *out += &format!("match {code} {{\n");
                for arm in arms {
                    let pattern = if arm.ctor == "_" {
                        "_".into()
                    } else {
                        let binds = arm
                            .bindings
                            .iter()
                            .map(|b| {
                                if b == "_" {
                                    "_".into()
                                } else {
                                    rust_name(b)
                                }
                            })
                            .collect::<Vec<_>>()
                            .join(", ");
                        match &st {
                            Ty::Named(canonical) => {
                                if arm.bindings.is_empty() {
                                    format!("{}::{}", ty_name(canonical), arm.ctor)
                                } else {
                                    format!("{}::{}({binds})", ty_name(canonical), arm.ctor)
                                }
                            }
                            Ty::Option_(_) => {
                                if arm.ctor == "some" {
                                    format!("Some({binds})")
                                } else {
                                    "None".into()
                                }
                            }
                            Ty::Result_(_, _) => format!(
                                "{}({binds})",
                                if arm.ctor == "ok" { "Ok" } else { "Err" }
                            ),
                            _ => unreachable!("checked match"),
                        }
                    };
                    *out += &format!("{pattern} => {{\n");
                    let saved = sc.vars.clone();
                    if arm.ctor != "_" {
                        let payloads: Vec<Ty> = match &st {
                            Ty::Named(canonical) => self.p.variants[canonical]
                                .ctors
                                .iter()
                                .find(|(n, _)| n == &arm.ctor)
                                .expect("checked ctor")
                                .1
                                .iter()
                                .map(|t| Ty::from_ast(t))
                                .collect(),
                            Ty::Option_(t) => vec![(**t).clone()],
                            Ty::Result_(a, e) => {
                                if arm.ctor == "ok" {
                                    vec![(**a).clone()]
                                } else {
                                    vec![(**e).clone()]
                                }
                            }
                            _ => vec![],
                        };
                        for (b, pt) in arm.bindings.iter().zip(payloads) {
                            if b != "_" {
                                sc.vars.insert(b.clone(), pt);
                            }
                        }
                    }
                    self.stmts(&arm.body, sc, module, out);
                    sc.vars = saved;
                    *out += "}\n";
                }
                *out += "}\n";
            }
            S::Break => *out += "break;\n",
            S::Continue => *out += "continue;\n",
        }
    }
}

fn flatten(e: &E) -> Option<String> {
    match e {
        E::Var(n) => Some(n.clone()),
        E::Field(base, f) => Some(format!("{}.{}", flatten(base)?, f)),
        _ => None,
    }
}

pub fn generate(p: &Project, sigs: &Sigs) -> R<String> {
    let g = Gen::new(p, sigs);
    let mut out = String::from(PRELUDE);
    for (key, d) in &p.structs {
        let fields = d
            .fields
            .iter()
            .map(|(n, t)| format!("pub {n}: {}", rust_ty(&Ty::from_ast(t))))
            .collect::<Vec<_>>()
            .join(", ");
        out += &format!(
            "#[derive(Clone, Debug, PartialEq)]\npub struct {} {{ {fields} }}\n",
            ty_name(key)
        );
    }
    for (key, d) in &p.variants {
        let ctors = d
            .ctors
            .iter()
            .map(|(n, payloads)| {
                if payloads.is_empty() {
                    n.clone()
                } else {
                    let ps = payloads
                        .iter()
                        .map(|t| rust_ty(&Ty::from_ast(t)))
                        .collect::<Vec<_>>()
                        .join(", ");
                    format!("{n}({ps})")
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        out += &format!(
            "#[derive(Clone, Debug, PartialEq)]\npub enum {} {{ {ctors} }}\n",
            ty_name(key)
        );
    }
    for (key, f) in &p.funcs {
        let module = key.split('.').next().expect("module");
        let (params, ret) = &sigs[key];
        let args = f
            .args
            .iter()
            .enumerate()
            .map(|(i, n)| {
                if params[i].is_scalar() {
                    format!("mut {}: {}", rust_name(n), rust_ty(&params[i]))
                } else {
                    format!("{}: &{}", rust_name(n), rust_ty(&params[i]))
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        let mut sc = Scope {
            vars: f
                .args
                .iter()
                .enumerate()
                .map(|(i, n)| (n.clone(), params[i].clone()))
                .collect(),
            params: f.args.iter().cloned().collect(),
        };
        let mut body = String::new();
        g.stmts(&f.body, &mut sc, module, &mut body);
        out += &format!(
            "fn {}({args}) -> {} {{\n{body}\n}}\n",
            fn_name(key),
            rust_ty(ret)
        );
    }
    let mut sc = Scope {
        vars: HashMap::new(),
        params: HashSet::new(),
    };
    let mut body = String::new();
    g.stmts(&p.main, &mut sc, "core", &mut body);
    out += &format!("fn main() {{\n{body}\n}}\n");
    Ok(out)
}
