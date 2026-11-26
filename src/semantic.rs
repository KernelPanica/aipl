use crate::ast::{BinOp, Project, Target, UnOp, VariantD, E, R, S};
use crate::types::{Infer, Ty};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Выведенные сигнатуры функций: параметры и результат (конкретные типы).
pub type Sigs = BTreeMap<String, (Vec<Ty>, Ty)>;

struct Checker<'a> {
    p: &'a Project,
    infer: Infer,
    sig_vars: BTreeMap<String, (Vec<Ty>, Ty)>,
    deferred: usize,
    final_round: bool,
}

struct Scope {
    vars: Vec<HashMap<String, Ty>>,
    params: HashSet<String>,
}

impl Scope {
    fn new() -> Self {
        Scope {
            vars: vec![HashMap::new()],
            params: HashSet::new(),
        }
    }

    fn lookup(&self, n: &str) -> Option<Ty> {
        self.vars.iter().rev().find_map(|m| m.get(n).cloned())
    }

    fn declare(&mut self, n: &str, t: Ty) -> R<()> {
        let top = self.vars.last_mut().expect("scope");
        if top.contains_key(n) {
            return Err(format!("duplicate variable {n}"));
        }
        top.insert(n.to_string(), t);
        Ok(())
    }

    fn push(&mut self) {
        self.vars.push(HashMap::new());
    }

    fn pop(&mut self) {
        self.vars.pop();
    }
}

fn definitely_returns(stmts: &[S]) -> bool {
    match stmts.last() {
        Some(S::Ret(_)) => true,
        Some(S::If(_, then, otherwise)) => {
            !otherwise.is_empty() && definitely_returns(then) && definitely_returns(otherwise)
        }
        Some(S::Match(_, arms)) => arms.iter().all(|a| definitely_returns(&a.body)),
        _ => false,
    }
}

impl<'a> Checker<'a> {
    fn access_allowed(&self, owner: &str, consumer: &str) -> bool {
        owner == consumer
            || self
                .p
                .deps
                .contains(&(owner.to_string(), consumer.to_string()))
            || (consumer == "core" && self.p.uses.contains(owner))
    }

    fn resolve_type_name(&self, module: &str, n: &str) -> R<String> {
        // Канонизация: "Name" → "module.Name"; "m.Name" — с проверкой доступа.
        if let Some((m, _)) = n.split_once('.') {
            if !self.access_allowed(m, module) {
                return Err(format!("type access denied: {module} -> {m}"));
            }
            if self.p.structs.contains_key(n) || self.p.variants.contains_key(n) {
                return Ok(n.to_string());
            }
            return Err(format!("unknown type {n}"));
        }
        let key = format!("{module}.{n}");
        if self.p.structs.contains_key(&key) || self.p.variants.contains_key(&key) {
            return Ok(key);
        }
        Err(format!("unknown type {n} in module {module}"))
    }

    fn variant_ctor(&self, module: &str, name: &str) -> Option<(String, String, Vec<Ty>)> {
        let (t, c) = name.rsplit_once('.')?;
        let canonical = self.resolve_type_name(module, t).ok()?;
        let decl = self.p.variants.get(&canonical)?;
        let (ctor, payloads) = decl.ctors.iter().find(|(cn, _)| cn == c)?;
        Some((
            canonical,
            ctor.clone(),
            payloads.iter().map(Ty::from_ast).collect(),
        ))
    }

    fn flatten(e: &E) -> Option<String> {
        match e {
            E::Var(n) => Some(n.clone()),
            E::Field(base, f) => Some(format!("{}.{}", Self::flatten(base)?, f)),
            _ => None,
        }
    }

    fn expr(&mut self, e: &E, sc: &mut Scope, module: &str, in_core_main: bool) -> R<Ty> {
        match e {
            E::Num(_) => Ok(Ty::Int),
            E::Bool(_) => Ok(Ty::Bool),
            E::Str(_) => Ok(Ty::Str),
            E::Var(n) => sc.lookup(n).ok_or(format!("unknown variable {n}")),
            E::Un(UnOp::Neg, x) => {
                let t = self.expr(x, sc, module, in_core_main)?;
                self.infer.unify(&t, &Ty::Int)?;
                Ok(Ty::Int)
            }
            E::Un(UnOp::Not, x) => {
                let t = self.expr(x, sc, module, in_core_main)?;
                self.infer.unify(&t, &Ty::Bool)?;
                Ok(Ty::Bool)
            }
            E::Bin(op, a, b) => self.binop(*op, a, b, sc, module, in_core_main),
            E::Call(name, args) => self.call(name, args, sc, module, in_core_main),
            E::Index(base, i) => {
                let bt = self.expr(base, sc, module, in_core_main)?;
                let it = self.expr(i, sc, module, in_core_main)?;
                self.infer.unify(&it, &Ty::Int)?;
                match self.infer.resolve(&bt) {
                    Ty::Str => Ok(Ty::Byte),
                    Ty::Array(t) => Ok((*t).clone()),
                    Ty::Var(_) => {
                        self.defer()?;
                        Ok(self.infer.fresh())
                    }
                    other => Err(format!("indexing requires string or array, got {other}")),
                }
            }
            E::Field(base, f) => {
                // Конструктор варианта без полей: Shape.point (переменная в области
                // видимости имеет приоритет над типом).
                let is_var_base = matches!(base.as_ref(), E::Var(n) if sc.lookup(n).is_some());
                if !is_var_base {
                    if let Some(dotted) = Self::flatten(base) {
                        let qualified = format!("{dotted}.{f}");
                        if let Some((canonical, _, payloads)) =
                            self.variant_ctor(module, &qualified)
                        {
                            if payloads.is_empty() {
                                return Ok(Ty::Named(canonical));
                            }
                        }
                    }
                }
                let bt = self.expr(base, sc, module, in_core_main)?;
                match self.infer.resolve(&bt) {
                    Ty::Named(canonical) => {
                        let decl = self
                            .p
                            .structs
                            .get(&canonical)
                            .ok_or(format!("field access on non-struct {canonical}"))?;
                        decl.fields
                            .iter()
                            .find(|(n, _)| n == f)
                            .map(|(_, t)| Ty::from_ast(t))
                            .ok_or(format!("unknown field {f} of {canonical}"))
                    }
                    Ty::Var(_) => {
                        self.defer()?;
                        Ok(self.infer.fresh())
                    }
                    other => Err(format!("field access requires struct, got {other}")),
                }
            }
            E::ArrayLit(items) => {
                let elem = self.infer.fresh();
                for item in items {
                    let t = self.expr(item, sc, module, in_core_main)?;
                    let e2 = elem.clone();
                    self.infer.unify(&e2, &t)?;
                }
                Ok(Ty::Array(Box::new(elem)))
            }
            E::StructLit(name, fields) => {
                let canonical = self.resolve_type_name(module, name)?;
                let decl = self
                    .p
                    .structs
                    .get(&canonical)
                    .ok_or(format!("unknown struct {canonical}"))?;
                let mut seen = HashSet::new();
                for (fname, value) in fields {
                    let (_, declared) = decl
                        .fields
                        .iter()
                        .find(|(n, _)| n == fname)
                        .ok_or(format!("unknown field {fname} of {canonical}"))?;
                    if !seen.insert(fname) {
                        return Err(format!("duplicate field {fname}"));
                    }
                    let vt = self.expr(value, sc, module, in_core_main)?;
                    let dt = Ty::from_ast(declared);
                    self.infer.unify(&dt, &vt)?;
                }
                for (fname, _) in &decl.fields {
                    if !seen.contains(fname) {
                        return Err(format!("missing field {fname} of {canonical}"));
                    }
                }
                Ok(Ty::Named(canonical))
            }
            E::Some_(x) => {
                let t = self.expr(x, sc, module, in_core_main)?;
                Ok(Ty::Option_(Box::new(t)))
            }
            E::None_ => Ok(Ty::Option_(Box::new(self.infer.fresh()))),
            E::Ok_(x) => {
                let t = self.expr(x, sc, module, in_core_main)?;
                Ok(Ty::Result_(Box::new(t), Box::new(self.infer.fresh())))
            }
            E::Err_(x) => {
                let t = self.expr(x, sc, module, in_core_main)?;
                Ok(Ty::Result_(Box::new(self.infer.fresh()), Box::new(t)))
            }
        }
    }

    fn defer(&mut self) -> R<()> {
        if self.final_round {
            Err("cannot infer type (ambiguous; add a typed local declaration)".into())
        } else {
            self.deferred += 1;
            Ok(())
        }
    }

    fn binop(&mut self, op: BinOp, a: &E, b: &E, sc: &mut Scope, module: &str, io: bool) -> R<Ty> {
        let ta = self.expr(a, sc, module, io)?;
        let tb = self.expr(b, sc, module, io)?;
        match op {
            BinOp::Add => {
                let ra = self.infer.resolve(&ta);
                let rb = self.infer.resolve(&tb);
                if ra == Ty::Str || rb == Ty::Str {
                    self.infer.unify(&ta, &Ty::Str)?;
                    self.infer.unify(&tb, &Ty::Str)?;
                    Ok(Ty::Str)
                } else {
                    self.infer.unify(&ta, &Ty::Int)?;
                    self.infer.unify(&tb, &Ty::Int)?;
                    Ok(Ty::Int)
                }
            }
            BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod => {
                self.infer.unify(&ta, &Ty::Int)?;
                self.infer.unify(&tb, &Ty::Int)?;
                Ok(Ty::Int)
            }
            BinOp::Eq | BinOp::Ne => {
                self.infer.unify(&ta, &tb)?;
                Ok(Ty::Bool)
            }
            BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                let ra = self.infer.resolve(&ta);
                let operand = if ra == Ty::Byte { Ty::Byte } else { Ty::Int };
                self.infer.unify(&ta, &operand)?;
                self.infer.unify(&tb, &operand)?;
                Ok(Ty::Bool)
            }
            BinOp::And | BinOp::Or => {
                self.infer.unify(&ta, &Ty::Bool)?;
                self.infer.unify(&tb, &Ty::Bool)?;
                Ok(Ty::Bool)
            }
        }
    }

    fn call(&mut self, name: &str, args: &[E], sc: &mut Scope, module: &str, io: bool) -> R<Ty> {
        // Конструктор варианта: Shape.circle(...)
        if name.contains('.') {
            if let Some((canonical, _, payloads)) = self.variant_ctor(module, name) {
                if args.len() != payloads.len() {
                    return Err(format!(
                        "wrong constructor argument count: {name} ({} != {})",
                        args.len(),
                        payloads.len()
                    ));
                }
                for (arg, pt) in args.iter().zip(payloads) {
                    let at = self.expr(arg, sc, module, io)?;
                    self.infer.unify(&pt, &at)?;
                }
                return Ok(Ty::Named(canonical));
            }
        }
        let arity = |n: &str, args: &[E], want: usize| -> R<()> {
            if args.len() != want {
                Err(format!(
                    "wrong argument count: {n} ({} != {want})",
                    args.len()
                ))
            } else {
                Ok(())
            }
        };
        match name {
            "len" => {
                arity(name, args, 1)?;
                let t = self.expr(&args[0], sc, module, io)?;
                match self.infer.resolve(&t) {
                    Ty::Str => {}
                    Ty::Array(_) => {}
                    Ty::Var(_) => {
                        self.defer()?;
                        return Ok(self.infer.fresh());
                    }
                    other => return Err(format!("len requires string or array, got {other}")),
                }
                Ok(Ty::Int)
            }
            "char" => {
                arity(name, args, 1)?;
                let t = self.expr(&args[0], sc, module, io)?;
                match self.infer.resolve(&t) {
                    Ty::Byte => {}
                    _ => {
                        self.infer.unify(&t, &Ty::Int)?;
                    }
                }
                Ok(Ty::Str)
            }
            "to_string" => {
                arity(name, args, 1)?;
                let t = self.expr(&args[0], sc, module, io)?;
                match self.infer.resolve(&t) {
                    Ty::Bool | Ty::Byte | Ty::Int | Ty::Str => {}
                    Ty::Var(_) => {
                        self.defer()?;
                        return Ok(self.infer.fresh());
                    }
                    other => {
                        return Err(format!("to_string requires int, bool or byte, got {other}"))
                    }
                }
                Ok(Ty::Str)
            }
            "int" => {
                arity(name, args, 1)?;
                let t = self.expr(&args[0], sc, module, io)?;
                self.infer.unify(&t, &Ty::Byte)?;
                Ok(Ty::Int)
            }
            "byte" => {
                arity(name, args, 1)?;
                let t = self.expr(&args[0], sc, module, io)?;
                self.infer.unify(&t, &Ty::Int)?;
                Ok(Ty::Byte)
            }
            "range" => {
                arity(name, args, 2)?;
                for a in args {
                    let t = self.expr(a, sc, module, io)?;
                    self.infer.unify(&t, &Ty::Int)?;
                }
                Ok(Ty::Array(Box::new(Ty::Int)))
            }
            "exit" => {
                if !io {
                    return Err("io only allowed in core".into());
                }
                arity(name, args, 1)?;
                let t = self.expr(&args[0], sc, module, io)?;
                self.infer.unify(&t, &Ty::Int)?;
                Ok(Ty::Int)
            }
            "read_file" => {
                if !io {
                    return Err("io only allowed in core".into());
                }
                arity(name, args, 1)?;
                let t = self.expr(&args[0], sc, module, io)?;
                self.infer.unify(&t, &Ty::Str)?;
                Ok(Ty::Result_(Box::new(Ty::Str), Box::new(Ty::Str)))
            }
            "args" => {
                if !io {
                    return Err("io only allowed in core".into());
                }
                arity(name, args, 0)?;
                Ok(Ty::Array(Box::new(Ty::Str)))
            }
            "list_dir" => {
                if !io {
                    return Err("io only allowed in core".into());
                }
                arity(name, args, 1)?;
                let t = self.expr(&args[0], sc, module, io)?;
                self.infer.unify(&t, &Ty::Str)?;
                Ok(Ty::Result_(
                    Box::new(Ty::Array(Box::new(Ty::Str))),
                    Box::new(Ty::Str),
                ))
            }
            "run_process" => {
                if !io {
                    return Err("io only allowed in core".into());
                }
                arity(name, args, 3)?;
                let t0 = self.expr(&args[0], sc, module, io)?;
                self.infer.unify(&t0, &Ty::Str)?;
                let t1 = self.expr(&args[1], sc, module, io)?;
                self.infer.unify(&t1, &Ty::Array(Box::new(Ty::Str)))?;
                let t2 = self.expr(&args[2], sc, module, io)?;
                self.infer.unify(&t2, &Ty::Str)?;
                Ok(Ty::Array(Box::new(Ty::Str)))
            }
            "write_file" => {
                if !io {
                    return Err("io only allowed in core".into());
                }
                arity(name, args, 2)?;
                for a in args {
                    let t = self.expr(a, sc, module, io)?;
                    self.infer.unify(&t, &Ty::Str)?;
                }
                Ok(Ty::Result_(Box::new(Ty::Int), Box::new(Ty::Str)))
            }
            "math.abs" => {
                if !self
                    .p
                    .deps
                    .contains(&("math".to_string(), module.to_string()))
                {
                    return Err(format!("math access denied: {module}"));
                }
                arity(name, args, 1)?;
                let t = self.expr(&args[0], sc, module, io)?;
                self.infer.unify(&t, &Ty::Int)?;
                Ok(Ty::Int)
            }
            _ => {
                let key = if name.contains('.') {
                    name.to_string()
                } else {
                    format!("{module}.{name}")
                };
                let (params, ret) = self
                    .sig_vars
                    .get(&key)
                    .cloned()
                    .ok_or(format!("unknown or unavailable function {key}"))?;
                let owner = key.split('.').next().expect("function key has module");
                if !self.access_allowed(owner, module) {
                    return Err(format!("module access denied: {module} -> {owner}"));
                }
                if args.len() != params.len() {
                    return Err(format!(
                        "wrong argument count: {key} ({} != {})",
                        args.len(),
                        params.len()
                    ));
                }
                for (arg, pt) in args.iter().zip(params) {
                    let at = self.expr(arg, sc, module, io)?;
                    self.infer.unify(&pt, &at)?;
                }
                Ok(ret)
            }
        }
    }

    fn body(
        &mut self,
        stmts: &[S],
        sc: &mut Scope,
        module: &str,
        ret: Option<&Ty>,
        loop_depth: usize,
        io: bool,
    ) -> R<()> {
        for (i, s) in stmts.iter().enumerate() {
            if i > 0 && definitely_returns(&stmts[..i]) {
                return Err("unreachable statement".into());
            }
            self.stmt(s, sc, module, ret, loop_depth, io)?;
        }
        Ok(())
    }

    fn stmt(
        &mut self,
        s: &S,
        sc: &mut Scope,
        module: &str,
        ret: Option<&Ty>,
        loop_depth: usize,
        io: bool,
    ) -> R<()> {
        match s {
            S::Let(n, t, e) => {
                let declared = self.canonicalize(t, module)?;
                let vt = self.expr(e, sc, module, io)?;
                self.infer.unify(&declared, &vt)?;
                sc.declare(n, declared)?;
            }
            S::Set(target, e) => match target {
                Target::Var(n) => {
                    if sc.params.contains(n) {
                        return Err(format!("cannot assign to parameter {n}"));
                    }
                    let vt = sc.lookup(n).ok_or(format!("undeclared variable {n}"))?;
                    let et = self.expr(e, sc, module, io)?;
                    self.infer.unify(&vt, &et)?;
                }
                Target::Index(n, i) => {
                    if sc.params.contains(n) {
                        return Err(format!("cannot mutate parameter {n}"));
                    }
                    let bt = sc.lookup(n).ok_or(format!("undeclared variable {n}"))?;
                    let it = self.expr(i, sc, module, io)?;
                    self.infer.unify(&it, &Ty::Int)?;
                    let et = self.expr(e, sc, module, io)?;
                    match self.infer.resolve(&bt) {
                        Ty::Array(elem) => self.infer.unify(&elem, &et)?,
                        Ty::Var(_) => {
                            self.defer()?;
                        }
                        other => {
                            return Err(format!("indexed assignment requires array, got {other}"))
                        }
                    }
                }
                Target::Field(n, f) => {
                    if sc.params.contains(n) {
                        return Err(format!("cannot mutate parameter {n}"));
                    }
                    let bt = sc.lookup(n).ok_or(format!("undeclared variable {n}"))?;
                    match self.infer.resolve(&bt) {
                        Ty::Named(canonical) => {
                            let decl = self
                                .p
                                .structs
                                .get(&canonical)
                                .ok_or(format!("field access on non-struct {canonical}"))?;
                            let (_, declared) = decl
                                .fields
                                .iter()
                                .find(|(name, _)| name == f)
                                .ok_or(format!("unknown field {f} of {canonical}"))?;
                            let et = self.expr(e, sc, module, io)?;
                            let dt = Ty::from_ast(declared);
                            self.infer.unify(&dt, &et)?;
                        }
                        Ty::Var(_) => {
                            self.defer()?;
                        }
                        other => {
                            return Err(format!("field assignment requires struct, got {other}"))
                        }
                    }
                }
            },
            S::Ret(e) => {
                let ret = ret.ok_or("return in main")?;
                let et = self.expr(e, sc, module, io)?;
                self.infer.unify(ret, &et)?;
            }
            S::Print(e) => {
                if !io {
                    return Err("print only allowed in core".into());
                }
                let t = self.expr(e, sc, module, io)?;
                match self.infer.resolve(&t) {
                    Ty::Int | Ty::Str | Ty::Bool | Ty::Byte => {}
                    Ty::Var(_) => {
                        self.defer()?;
                    }
                    other => return Err(format!("cannot print {other}")),
                }
            }
            S::Push(n, e) => {
                if sc.params.contains(n) {
                    return Err(format!("cannot mutate parameter {n}"));
                }
                let bt = sc.lookup(n).ok_or(format!("undeclared variable {n}"))?;
                let et = self.expr(e, sc, module, io)?;
                match self.infer.resolve(&bt) {
                    Ty::Array(elem) => self.infer.unify(&elem, &et)?,
                    Ty::Var(_) => {
                        self.defer()?;
                    }
                    other => return Err(format!("push requires array, got {other}")),
                }
            }
            S::If(c, then, otherwise) => {
                let ct = self.expr(c, sc, module, io)?;
                self.infer.unify(&ct, &Ty::Bool)?;
                sc.push();
                self.body(then, sc, module, ret, loop_depth, io)?;
                sc.pop();
                sc.push();
                self.body(otherwise, sc, module, ret, loop_depth, io)?;
                sc.pop();
            }
            S::While(c, body) => {
                let ct = self.expr(c, sc, module, io)?;
                self.infer.unify(&ct, &Ty::Bool)?;
                sc.push();
                self.body(body, sc, module, ret, loop_depth + 1, io)?;
                sc.pop();
            }
            S::For(n, iter, body) => {
                let it = self.expr(iter, sc, module, io)?;
                match self.infer.resolve(&it) {
                    Ty::Array(elem) => {
                        sc.push();
                        sc.declare(n, (*elem).clone())?;
                        self.body(body, sc, module, ret, loop_depth + 1, io)?;
                        sc.pop();
                    }
                    Ty::Var(_) => {
                        self.defer()?;
                        sc.push();
                        sc.declare(n, self.infer.fresh())?;
                        self.body(body, sc, module, ret, loop_depth + 1, io)?;
                        sc.pop();
                    }
                    other => return Err(format!("for requires array, got {other}")),
                }
            }
            S::Match(scrut, arms) => {
                if matches!(scrut, E::Some_(_) | E::None_ | E::Ok_(_) | E::Err_(_)) {
                    return Err(
                        "match on inline constructor is degenerate; bind it to a variable first"
                            .into(),
                    );
                }
                let st = self.expr(scrut, sc, module, io)?;
                if matches!(self.infer.resolve(&st), Ty::Var(_)) {
                    self.infer_scrutinee_from_ctors(&st, arms, module)?;
                }
                match self.infer.resolve(&st) {
                    Ty::Var(_) => {
                        self.defer()?;
                        // тела веток всё равно проверяем со свежими типами
                        for arm in arms {
                            sc.push();
                            for b in &arm.bindings {
                                if b != "_" {
                                    sc.declare(b, self.infer.fresh())?;
                                }
                            }
                            self.body(&arm.body, sc, module, ret, loop_depth, io)?;
                            sc.pop();
                        }
                    }
                    resolved => {
                        self.match_arms(&resolved, arms, sc, module, ret, loop_depth, io)?;
                    }
                }
            }
            S::Break | S::Continue => {
                if loop_depth == 0 {
                    return Err("break/continue outside loop".into());
                }
            }
        }
        Ok(())
    }

    fn visible_variants(&self, module: &str) -> Vec<(&String, &VariantD)> {
        self.p
            .variants
            .iter()
            .filter(|(k, _)| {
                let owner = k.split('.').next().expect("canonical");
                owner == module || (module == "core" && self.p.uses.contains(owner))
            })
            .collect()
    }

    /// Вывод типа scrutinee по именам конструкторов веток, если он ещё не связан:
    /// some/none → option; ok/error → result; иначе единственный видимый вариант,
    /// содержащий все перечисленные конструкторы. Иначе — остаётся неоднозначность.
    fn infer_scrutinee_from_ctors(
        &mut self,
        st: &Ty,
        arms: &[crate::ast::Arm],
        module: &str,
    ) -> R<()> {
        let names: Vec<&str> = arms
            .iter()
            .filter(|a| a.ctor != "_")
            .map(|a| a.ctor.as_str())
            .collect();
        if names.is_empty() {
            return Ok(());
        }
        if names.iter().all(|n| ["some", "none"].contains(n)) {
            let f = self.infer.fresh();
            return self.infer.unify(st, &Ty::Option_(Box::new(f)));
        }
        if names.iter().all(|n| ["ok", "error"].contains(n)) {
            let (a, e) = (self.infer.fresh(), self.infer.fresh());
            return self.infer.unify(st, &Ty::Result_(Box::new(a), Box::new(e)));
        }
        let mut candidates: Vec<String> = Vec::new();
        'outer: for (key, decl) in self.visible_variants(module) {
            for n in &names {
                if !decl.ctors.iter().any(|(cn, _)| cn == n) {
                    continue 'outer;
                }
            }
            candidates.push(key.clone());
        }
        if candidates.len() == 1 {
            let t = Ty::Named(candidates.remove(0));
            return self.infer.unify(st, &t);
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn match_arms(
        &mut self,
        st: &Ty,
        arms: &[crate::ast::Arm],
        sc: &mut Scope,
        module: &str,
        ret: Option<&Ty>,
        loop_depth: usize,
        io: bool,
    ) -> R<()> {
        let ctors: Vec<(String, Vec<Ty>)> = match st {
            Ty::Named(canonical) => self
                .p
                .variants
                .get(canonical)
                .ok_or(format!("match requires variant, got {canonical}"))?
                .ctors
                .iter()
                .map(|(n, ps)| (n.clone(), ps.iter().map(Ty::from_ast).collect()))
                .collect(),
            Ty::Option_(t) => vec![
                ("some".into(), vec![(**t).clone()]),
                ("none".into(), vec![]),
            ],
            Ty::Result_(a, e) => vec![
                ("ok".into(), vec![(**a).clone()]),
                ("error".into(), vec![(**e).clone()]),
            ],
            other => return Err(format!("match requires variant, got {other}")),
        };
        let mut covered: HashSet<&str> = HashSet::new();
        let mut wildcard_seen = false;
        for (idx, arm) in arms.iter().enumerate() {
            if wildcard_seen {
                return Err("unreachable branch after _".into());
            }
            if arm.ctor == "_" {
                if idx + 1 != arms.len() {
                    return Err("_ must be the last branch".into());
                }
                if !arm.bindings.is_empty() {
                    return Err("_ takes no bindings".into());
                }
                wildcard_seen = true;
                sc.push();
                self.body(&arm.body, sc, module, ret, loop_depth, io)?;
                sc.pop();
                continue;
            }
            let (_, payloads) = ctors
                .iter()
                .find(|(n, _)| n == &arm.ctor)
                .ok_or(format!("unknown constructor {}", arm.ctor))?;
            if !covered.insert(arm.ctor.as_str()) {
                return Err(format!("duplicate branch {}", arm.ctor));
            }
            if arm.bindings.len() != payloads.len() {
                return Err(format!(
                    "constructor {} expects {} bindings, got {}",
                    arm.ctor,
                    payloads.len(),
                    arm.bindings.len()
                ));
            }
            sc.push();
            for (b, pt) in arm.bindings.iter().zip(payloads.iter()) {
                if b != "_" {
                    sc.declare(b, pt.clone())?;
                }
            }
            self.body(&arm.body, sc, module, ret, loop_depth, io)?;
            sc.pop();
        }
        if !wildcard_seen && covered.len() != ctors.len() {
            let missing: Vec<&String> = ctors
                .iter()
                .map(|(n, _)| n)
                .filter(|n| !covered.contains(n.as_str()))
                .collect();
            return Err(format!(
                "non-exhaustive match: missing {}",
                missing
                    .iter()
                    .map(|s| s.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        Ok(())
    }

    fn canonicalize(&mut self, t: &crate::ast::T, module: &str) -> R<Ty> {
        Ok(match t {
            crate::ast::T::Int => Ty::Int,
            crate::ast::T::Bool => Ty::Bool,
            crate::ast::T::Str => Ty::Str,
            crate::ast::T::Byte => Ty::Byte,
            crate::ast::T::Array(x) => Ty::Array(Box::new(self.canonicalize(x, module)?)),
            crate::ast::T::Named(n) => Ty::Named(self.resolve_type_name(module, n)?),
            crate::ast::T::Option_(x) => Ty::Option_(Box::new(self.canonicalize(x, module)?)),
            crate::ast::T::Result_(a, e) => Ty::Result_(
                Box::new(self.canonicalize(a, module)?),
                Box::new(self.canonicalize(e, module)?),
            ),
        })
    }
}

// Проверка рекурсии типов: цикл обязан проходить через array.
fn check_type_recursion(p: &Project) -> R<()> {
    let mut edges: BTreeMap<String, Vec<(String, bool)>> = BTreeMap::new();
    for (key, d) in &p.structs {
        for (_, t) in &d.fields {
            collect_named(key, t, false, &mut edges);
        }
    }
    for (key, d) in &p.variants {
        for (_, payloads) in &d.ctors {
            for t in payloads {
                collect_named(key, t, false, &mut edges);
            }
        }
    }
    fn collect_named(
        owner: &str,
        t: &crate::ast::T,
        through_array: bool,
        edges: &mut BTreeMap<String, Vec<(String, bool)>>,
    ) {
        match t {
            crate::ast::T::Named(n) => {
                edges
                    .entry(owner.to_string())
                    .or_default()
                    .push((n.clone(), through_array));
            }
            crate::ast::T::Array(x) => collect_named(owner, x, true, edges),
            crate::ast::T::Option_(x) => collect_named(owner, x, through_array, edges),
            crate::ast::T::Result_(a, e) => {
                collect_named(owner, a, through_array, edges);
                collect_named(owner, e, through_array, edges);
            }
            _ => {}
        }
    }
    // DFS по рёбрам без array-индирекции.
    let mut visiting: HashSet<String> = HashSet::new();
    let mut done: HashSet<String> = HashSet::new();
    fn dfs(
        n: &str,
        edges: &BTreeMap<String, Vec<(String, bool)>>,
        visiting: &mut HashSet<String>,
        done: &mut HashSet<String>,
    ) -> R<()> {
        if done.contains(n) {
            return Ok(());
        }
        if !visiting.insert(n.to_string()) {
            return Err(format!(
                "recursive type {n} requires array indirection in the cycle"
            ));
        }
        if let Some(out) = edges.get(n) {
            for (m, through_array) in out {
                if !through_array {
                    dfs(m, edges, visiting, done)?;
                }
            }
        }
        visiting.remove(n);
        done.insert(n.to_string());
        Ok(())
    }
    for key in p.structs.keys().chain(p.variants.keys()) {
        dfs(key, &edges, &mut visiting, &mut done)?;
    }
    Ok(())
}

fn check_contract(e: &E, args: &[String]) -> R<()> {
    match e {
        E::Num(_) => Ok(()),
        E::Var(n) => {
            if args.iter().any(|a| a == n) {
                Ok(())
            } else {
                Err(format!("unknown parameter {n}"))
            }
        }
        E::Un(UnOp::Neg, x) => check_contract(x, args),
        E::Bin(op, a, b) => {
            if !matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul) {
                return Err("contract outside proof fragment (operator)".into());
            }
            check_contract(a, args)?;
            check_contract(b, args)
        }
        _ => Err("contract outside proof fragment".into()),
    }
}

pub fn check(p: &Project) -> R<Sigs> {
    check_type_recursion(p)?;
    // Дубликаты имён типов внутри модуля (struct X и variant X).
    let mut type_names: HashSet<&str> = HashSet::new();
    for key in p.structs.keys().chain(p.variants.keys()) {
        if !type_names.insert(key) {
            return Err(format!("duplicate type name {key}"));
        }
    }
    let mut sig_vars: BTreeMap<String, (Vec<Ty>, Ty)> = BTreeMap::new();
    let mut infer = Infer::default();
    for (key, f) in &p.funcs {
        let params = f.args.iter().map(|_| infer.fresh()).collect();
        let ret = infer.fresh();
        sig_vars.insert(key.clone(), (params, ret));
    }
    for (key, f) in &p.funcs {
        if !definitely_returns(&f.body) {
            return Err(format!("{key}: missing return"));
        }
    }
    for round in 0..16 {
        let final_round = round == 15;
        let mut chk = Checker {
            p,
            infer,
            sig_vars: sig_vars.clone(),
            deferred: 0,
            final_round,
        };
        for (key, f) in &p.funcs {
            let module = key.split('.').next().expect("function key has module");
            let (params, ret) = chk.sig_vars.get(key).cloned().expect("sig");
            let mut sc = Scope::new();
            for (name, t) in f.args.iter().zip(params.iter()) {
                sc.declare(name, t.clone())?;
                sc.params.insert(name.clone());
            }
            chk.body(&f.body, &mut sc, module, Some(&ret), 0, false)
                .map_err(|e| format!("{key}: {e}"))?;
        }
        {
            let mut sc = Scope::new();
            chk.body(&p.main, &mut sc, "core", None, 0, true)
                .map_err(|e| format!("core: {e}"))?;
        }
        if chk.deferred == 0 {
            // Конвергентно: извлекаем сигнатуры.
            let mut out = Sigs::new();
            for (key, (params, ret)) in &chk.sig_vars {
                let mut cp = Vec::new();
                for t in params {
                    let r = chk.infer.resolve(t);
                    if matches!(r, Ty::Var(_)) {
                        return Err(format!("{key}: cannot infer parameter types"));
                    }
                    cp.push(r);
                }
                let r = chk.infer.resolve(ret);
                if matches!(r, Ty::Var(_)) {
                    return Err(format!("{key}: cannot infer return type"));
                }
                out.insert(key.clone(), (cp, r));
            }
            for (target, expected) in &p.contracts {
                let f = p
                    .funcs
                    .get(target)
                    .expect("contract target checked at load");
                check_contract(expected, &f.args).map_err(|e| format!("contract {target}: {e}"))?;
            }
            return Ok(out);
        }
        infer = chk.infer;
        sig_vars = chk.sig_vars;
    }
    Err("cannot infer types (too many indirection rounds)".into())
}
