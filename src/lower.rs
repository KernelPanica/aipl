use crate::ast::{BinOp, Project, Target, UnOp, E, R, S};
use crate::ir::*;
use crate::semantic::Sigs;
use crate::types::Ty;
use std::collections::{BTreeMap, BTreeSet};

struct LoopCtx {
    header: BlockId,
    exit: BlockId,
    continues: Vec<(BlockId, BTreeMap<String, ValueId>)>,
    breaks: Vec<(BlockId, BTreeMap<String, ValueId>)>,
}

pub struct Lowerer<'a> {
    p: &'a Project,
    sigs: &'a Sigs,
    blocks: Vec<IrBlock>,
    next_value: ValueId,
    vars: BTreeMap<String, ValueId>,
    vtys: BTreeMap<String, Ty>,
    value_types: BTreeMap<ValueId, Ty>,
    cur: Option<BlockId>,
    loops: Vec<LoopCtx>,
    ret_ty: Ty,
}

impl<'a> Lowerer<'a> {
    pub fn new(p: &'a Project, sigs: &'a Sigs) -> Self {
        Lowerer {
            p,
            sigs,
            blocks: Vec::new(),
            next_value: 0,
            vars: BTreeMap::new(),
            vtys: BTreeMap::new(),
            value_types: BTreeMap::new(),
            cur: None,
            loops: Vec::new(),
            ret_ty: Ty::Int,
        }
    }

    fn fresh(&mut self, ty: Ty) -> ValueId {
        let v = self.next_value;
        self.next_value += 1;
        self.value_types.insert(v, ty);
        v
    }

    fn new_block(&mut self) -> BlockId {
        let id = self.blocks.len() as BlockId;
        self.blocks.push(IrBlock {
            phis: Vec::new(),
            instrs: Vec::new(),
            term: IrTerm::Trap("unterminated block".into()),
        });
        id
    }

    fn emit(&mut self, i: IrInstr) {
        let b = self.cur.expect("emit into live block");
        self.blocks[b as usize].instrs.push(i);
    }

    fn emit_dst(&mut self, i: IrInstr, ty: Ty) -> ValueId {
        let v = self.fresh(ty);
        let mut i = i;
        match &mut i {
            IrInstr::Const { dst, .. }
            | IrInstr::Bin { dst, .. }
            | IrInstr::Un { dst, .. }
            | IrInstr::Call { dst, .. }
            | IrInstr::Len { dst, .. }
            | IrInstr::ArrayLit { dst, .. }
            | IrInstr::StructLit { dst, .. }
            | IrInstr::VariantLit { dst, .. }
            | IrInstr::Index { dst, .. }
            | IrInstr::Field { dst, .. }
            | IrInstr::IndexSet { dst, .. }
            | IrInstr::FieldSet { dst, .. }
            | IrInstr::PushVal { dst, .. }
            | IrInstr::Extract { dst, .. } => *dst = v,
            IrInstr::Print { .. } => unreachable!(),
        }
        self.emit(i);
        v
    }

    fn seal(&mut self, t: IrTerm) {
        let b = self.cur.expect("seal live block");
        self.blocks[b as usize].term = t;
        self.cur = None;
    }

    fn jump_to(&mut self, target: BlockId) {
        self.seal(IrTerm::Jump(target));
    }

    // ---------- типы выражений ----------

    fn ty(&self, e: &E, module: &str) -> Ty {
        match e {
            E::Num(_) => Ty::Int,
            E::Bool(_) => Ty::Bool,
            E::Str(_) => Ty::Str,
            E::Var(n) => self.vtys.get(n).expect("checked var").clone(),
            E::Un(UnOp::Neg, _) => Ty::Int,
            E::Un(UnOp::Not, _) => Ty::Bool,
            E::Bin(op, a, _) => match op {
                BinOp::Add => {
                    if self.ty(a, module) == Ty::Str {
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
                "exit" => Ty::Int,
                "read_file" => Ty::Result_(Box::new(Ty::Str), Box::new(Ty::Str)),
                "write_file" => Ty::Result_(Box::new(Ty::Int), Box::new(Ty::Str)),
                "args" => Ty::Array(Box::new(Ty::Str)),
                "list_dir" => {
                    Ty::Result_(Box::new(Ty::Array(Box::new(Ty::Str))), Box::new(Ty::Str))
                }
                "run_process" => Ty::Array(Box::new(Ty::Str)),
                "math.abs" => Ty::Int,
                _ => {
                    if name.contains('.') {
                        if let Some((canonical, _, _)) = self.variant_ctor(module, name) {
                            return Ty::Named(canonical);
                        }
                    }
                    let key = if self.sigs.contains_key(name) {
                        name.clone()
                    } else {
                        format!("{module}.{name}")
                    };
                    self.sigs[&key].1.clone()
                }
            },
            E::Index(base, _) => match self.ty(base, module) {
                Ty::Str => Ty::Byte,
                Ty::Array(t) => (*t).clone(),
                _ => unreachable!("checked index"),
            },
            E::Field(base, f) => {
                let base_is_var = matches!(base.as_ref(), E::Var(n) if self.vars.contains_key(n));
                if !base_is_var {
                    if let Some(dotted) = flatten(e) {
                        if let Some((canonical, _, payloads)) = self.variant_ctor(module, &dotted) {
                            if payloads.is_empty() {
                                return Ty::Named(canonical);
                            }
                        }
                    }
                }
                match self.ty(base, module) {
                    Ty::Named(canonical) => {
                        if let Some(decl) = self.p.structs.get(&canonical) {
                            if let Some((_, t)) = decl.fields.iter().find(|(n, _)| n == f) {
                                return Ty::from_ast(t);
                            }
                        }
                        Ty::Named(canonical)
                    }
                    _ => unreachable!("checked field"),
                }
            }
            E::ArrayLit(items) => Ty::Array(Box::new(
                items
                    .first()
                    .map(|i| self.ty(i, module))
                    .expect("empty literal handled at let"),
            )),
            E::StructLit(name, _) => Ty::Named(canon(name, module)),
            E::Some_(x) => Ty::Option_(Box::new(self.ty(x, module))),
            E::None_ => unreachable!("none needs context"),
            E::Ok_(x) => Ty::Result_(Box::new(self.ty(x, module)), Box::new(Ty::Str)),
            E::Err_(x) => Ty::Result_(Box::new(Ty::Int), Box::new(self.ty(x, module))),
        }
    }

    fn variant_ctor(&self, module: &str, name: &str) -> Option<(String, String, Vec<Ty>)> {
        let (t, c) = name.rsplit_once('.')?;
        let canonical = canon(t, module);
        let decl = self.p.variants.get(&canonical)?;
        let (ctor, payloads) = decl.ctors.iter().find(|(cn, _)| cn == c)?;
        Some((
            canonical,
            ctor.clone(),
            payloads.iter().map(Ty::from_ast).collect(),
        ))
    }

    // ---------- выражения ----------

    fn expr(&mut self, e: &E, module: &str) -> R<ValueId> {
        match e {
            E::Num(n) => Ok(self.emit_dst(
                IrInstr::Const {
                    dst: 0,
                    ty: Ty::Int,
                    val: IrConst::Int(*n),
                },
                Ty::Int,
            )),
            E::Bool(b) => Ok(self.emit_dst(
                IrInstr::Const {
                    dst: 0,
                    ty: Ty::Bool,
                    val: IrConst::Bool(*b),
                },
                Ty::Bool,
            )),
            E::Str(s) => Ok(self.emit_dst(
                IrInstr::Const {
                    dst: 0,
                    ty: Ty::Str,
                    val: IrConst::Str(s.clone()),
                },
                Ty::Str,
            )),
            E::Var(n) => Ok(*self.vars.get(n).ok_or(format!("unknown variable {n}"))?),
            E::Un(op, x) => {
                let a = self.expr(x, module)?;
                let ty = match op {
                    UnOp::Neg => Ty::Int,
                    UnOp::Not => Ty::Bool,
                };
                Ok(self.emit_dst(IrInstr::Un { dst: 0, op: *op, a }, ty))
            }
            E::Bin(op, a, b) => self.bin(*op, a, b, module),
            E::Call(name, args) => self.call(name, args, module),
            E::Index(base, idx) => {
                let bv = self.expr(base, module)?;
                let iv = self.expr(idx, module)?;
                let result_ty = self.ty(e, module);
                self.bounds_check(bv, iv)?;
                Ok(self.emit_dst(
                    IrInstr::Index {
                        dst: 0,
                        base: bv,
                        idx: iv,
                    },
                    result_ty,
                ))
            }
            E::Field(base, f) => {
                // конструктор варианта без полей
                let base_is_var = matches!(base.as_ref(), E::Var(n) if self.vars.contains_key(n));
                if !base_is_var {
                    if let Some(dotted) = flatten(base) {
                        let qualified = format!("{dotted}.{f}");
                        if let Some((canonical, _, payloads)) =
                            self.variant_ctor(module, &qualified)
                        {
                            if payloads.is_empty() {
                                return Ok(self.emit_dst(
                                    IrInstr::VariantLit {
                                        dst: 0,
                                        ty: canonical.clone(),
                                        ctor: f.clone(),
                                        args: vec![],
                                    },
                                    Ty::Named(canonical),
                                ));
                            }
                        }
                    }
                }
                let bv = self.expr(base, module)?;
                let ty = self.ty(e, module);
                Ok(self.emit_dst(
                    IrInstr::Field {
                        dst: 0,
                        base: bv,
                        name: f.clone(),
                    },
                    ty,
                ))
            }
            E::ArrayLit(items) => {
                let elem = match items.first() {
                    Some(first) => self.ty(first, module),
                    None => return Err("empty array literal needs typed context".into()),
                };
                let mut vs = Vec::new();
                for i in items {
                    vs.push(self.expr(i, module)?);
                }
                Ok(self.emit_dst(
                    IrInstr::ArrayLit {
                        dst: 0,
                        elem: elem.clone(),
                        items: vs,
                    },
                    Ty::Array(Box::new(elem)),
                ))
            }
            E::StructLit(name, fields) => {
                let canonical = canon(name, module);
                let mut fs = Vec::new();
                for (n, v) in fields {
                    let fty = self
                        .p
                        .structs
                        .get(&canonical)
                        .and_then(|d| d.fields.iter().find(|(fname, _)| fname == n))
                        .map(|(_, t)| Ty::from_ast(t));
                    match fty {
                        Some(t) => fs.push((n.clone(), self.expr_hint(v, module, &t)?)),
                        None => fs.push((n.clone(), self.expr(v, module)?)),
                    }
                }
                Ok(self.emit_dst(
                    IrInstr::StructLit {
                        dst: 0,
                        ty: canonical.clone(),
                        fields: fs,
                    },
                    Ty::Named(canonical),
                ))
            }
            E::Some_(x) => {
                let v = self.expr(x, module)?;
                let ty = self.ty(e, module);
                Ok(self.emit_dst(
                    IrInstr::VariantLit {
                        dst: 0,
                        ty: "option".into(),
                        ctor: "some".into(),
                        args: vec![v],
                    },
                    ty,
                ))
            }
            E::None_ => {
                // тип выводится из контекста объявления; см. let_hint
                Err("none requires typed context".into())
            }
            E::Ok_(x) => {
                let v = self.expr(x, module)?;
                let ty = self.ty(e, module);
                Ok(self.emit_dst(
                    IrInstr::VariantLit {
                        dst: 0,
                        ty: "result".into(),
                        ctor: "ok".into(),
                        args: vec![v],
                    },
                    ty,
                ))
            }
            E::Err_(x) => {
                let v = self.expr(x, module)?;
                let ty = self.ty(e, module);
                Ok(self.emit_dst(
                    IrInstr::VariantLit {
                        dst: 0,
                        ty: "result".into(),
                        ctor: "error".into(),
                        args: vec![v],
                    },
                    ty,
                ))
            }
        }
    }

    /// Выражение с подсказкой ожидаемого типа (для `none` и пустого литерала).
    fn expr_hint(&mut self, e: &E, module: &str, hint: &Ty) -> R<ValueId> {
        match e {
            E::None_ => Ok(self.emit_dst(
                IrInstr::VariantLit {
                    dst: 0,
                    ty: "option".into(),
                    ctor: "none".into(),
                    args: vec![],
                },
                hint.clone(),
            )),
            E::ArrayLit(items) => {
                let elem = match hint {
                    Ty::Array(x) => (**x).clone(),
                    _ => return Err("array literal requires array type".into()),
                };
                let values = items
                    .iter()
                    .map(|item| self.expr_hint(item, module, &elem))
                    .collect::<R<Vec<_>>>()?;
                Ok(self.emit_dst(
                    IrInstr::ArrayLit {
                        dst: 0,
                        elem: elem.clone(),
                        items: values,
                    },
                    hint.clone(),
                ))
            }
            E::Ok_(x) => {
                let v = self.expr(x, module)?;
                Ok(self.emit_dst(
                    IrInstr::VariantLit {
                        dst: 0,
                        ty: "result".into(),
                        ctor: "ok".into(),
                        args: vec![v],
                    },
                    hint.clone(),
                ))
            }
            E::Err_(x) => {
                let v = self.expr(x, module)?;
                Ok(self.emit_dst(
                    IrInstr::VariantLit {
                        dst: 0,
                        ty: "result".into(),
                        ctor: "error".into(),
                        args: vec![v],
                    },
                    hint.clone(),
                ))
            }
            _ => self.expr(e, module),
        }
    }

    fn bin(&mut self, op: BinOp, a: &E, b: &E, module: &str) -> R<ValueId> {
        let av = self.expr(a, module)?;
        // ленивость and/or: правая часть вычисляется только в своей ветке
        if matches!(op, BinOp::And | BinOp::Or) {
            return self.lazy(op, av, b, module);
        }
        let bv = self.expr(b, module)?;
        if matches!(op, BinOp::Div | BinOp::Mod) {
            let zero = self.emit_dst(
                IrInstr::Const {
                    dst: 0,
                    ty: Ty::Int,
                    val: IrConst::Int(0),
                },
                Ty::Int,
            );
            let is_zero = self.emit_dst(
                IrInstr::Bin {
                    dst: 0,
                    op: BinOp::Eq,
                    a: bv,
                    b: zero,
                },
                Ty::Bool,
            );
            let trap_b = self.new_block();
            let ok_b = self.new_block();
            self.seal(IrTerm::Branch {
                cond: is_zero,
                then_b: trap_b,
                else_b: ok_b,
            });
            self.cur = Some(trap_b);
            self.seal(IrTerm::Trap(if op == BinOp::Div {
                "division by zero".into()
            } else {
                "remainder by zero".into()
            }));
            self.cur = Some(ok_b);
        }
        let ty = match op {
            BinOp::Add => {
                if self.value_types[&av] == Ty::Str {
                    Ty::Str
                } else {
                    Ty::Int
                }
            }
            BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod => Ty::Int,
            _ => Ty::Bool,
        };
        Ok(self.emit_dst(
            IrInstr::Bin {
                dst: 0,
                op,
                a: av,
                b: bv,
            },
            ty,
        ))
    }

    /// Ленивые and/or: результат вычисляется ветвлением.
    fn lazy(&mut self, op: BinOp, av: ValueId, b: &E, module: &str) -> R<ValueId> {
        let ty = Ty::Bool;
        let eval_b = self.new_block();
        let done = self.new_block();
        let short = self.new_block();
        match op {
            BinOp::And => self.seal(IrTerm::Branch {
                cond: av,
                then_b: eval_b,
                else_b: short,
            }),
            BinOp::Or => self.seal(IrTerm::Branch {
                cond: av,
                then_b: short,
                else_b: eval_b,
            }),
            _ => unreachable!(),
        }
        self.cur = Some(eval_b);
        let bv = self.expr(b, module)?;
        let from_eval = self.cur.expect("eval_b live");
        self.jump_to(done);
        self.cur = Some(short);
        let from_short = self.cur.expect("short live");
        self.jump_to(done);
        self.cur = Some(done);
        let dst = self.fresh(ty.clone());
        self.blocks[done as usize].phis.push(IrPhi {
            dst,
            ty,
            incoming: vec![(from_eval, bv), (from_short, av)],
        });
        Ok(dst)
    }

    fn bounds_check(&mut self, base: ValueId, idx: ValueId) -> R<()> {
        let len = self.emit_dst(IrInstr::Len { dst: 0, arg: base }, Ty::Int);
        let zero = self.emit_dst(
            IrInstr::Const {
                dst: 0,
                ty: Ty::Int,
                val: IrConst::Int(0),
            },
            Ty::Int,
        );
        let neg = self.emit_dst(
            IrInstr::Bin {
                dst: 0,
                op: BinOp::Lt,
                a: idx,
                b: zero,
            },
            Ty::Bool,
        );
        let over = self.emit_dst(
            IrInstr::Bin {
                dst: 0,
                op: BinOp::Ge,
                a: idx,
                b: len,
            },
            Ty::Bool,
        );
        let bad = self.emit_dst(
            IrInstr::Bin {
                dst: 0,
                op: BinOp::Or,
                a: neg,
                b: over,
            },
            Ty::Bool,
        );
        let trap_b = self.new_block();
        let ok_b = self.new_block();
        self.seal(IrTerm::Branch {
            cond: bad,
            then_b: trap_b,
            else_b: ok_b,
        });
        self.cur = Some(trap_b);
        self.seal(IrTerm::Trap("index out of bounds".into()));
        self.cur = Some(ok_b);
        Ok(())
    }

    fn call(&mut self, name: &str, args: &[E], module: &str) -> R<ValueId> {
        // конструктор варианта
        if name.contains('.') {
            if let Some((canonical, ctor, payloads)) = self.variant_ctor(module, name) {
                let mut vs = Vec::new();
                for (a, pt) in args.iter().zip(payloads.iter()) {
                    vs.push(self.expr_hint(a, module, pt)?);
                }
                let ty = Ty::Named(canonical.clone());
                return Ok(self.emit_dst(
                    IrInstr::VariantLit {
                        dst: 0,
                        ty: canonical,
                        ctor,
                        args: vs,
                    },
                    ty,
                ));
            }
        }
        if name == "len" {
            let a = self.expr(&args[0], module)?;
            return Ok(self.emit_dst(IrInstr::Len { dst: 0, arg: a }, Ty::Int));
        }
        // ожидаемые типы аргументов — для подсказок пустым литералам и none
        let expected: Vec<Option<Ty>> = match name {
            "read_file" | "list_dir" => vec![Some(Ty::Str)],
            "write_file" => vec![Some(Ty::Str), Some(Ty::Str)],
            "run_process" => vec![
                Some(Ty::Str),
                Some(Ty::Array(Box::new(Ty::Str))),
                Some(Ty::Str),
            ],
            "range" => vec![Some(Ty::Int), Some(Ty::Int)],
            "exit" => vec![Some(Ty::Int)],
            "byte" => vec![Some(Ty::Int)],
            "int" => vec![Some(Ty::Byte)],
            "math.abs" => vec![Some(Ty::Int)],
            "char" | "to_string" | "args" => args.iter().map(|_| None).collect(),
            _ => {
                let key = if self.sigs.contains_key(name) {
                    name.to_string()
                } else {
                    format!("{module}.{name}")
                };
                let (params, _) = &self.sigs[&key];
                params.iter().map(|t| Some(t.clone())).collect()
            }
        };
        let mut vs = Vec::new();
        for (a, hint) in args.iter().zip(expected.iter()) {
            match hint {
                Some(t) => vs.push(self.expr_hint(a, module, &t.clone())?),
                None => vs.push(self.expr(a, module)?),
            }
        }
        let (func, ty) = match name {
            "char" => ("char", Ty::Str),
            "to_string" => ("to_string", Ty::Str),
            "int" => ("int", Ty::Int),
            "byte" => ("byte", Ty::Byte),
            "range" => ("range", Ty::Array(Box::new(Ty::Int))),
            "read_file" => (
                "read_file",
                Ty::Result_(Box::new(Ty::Str), Box::new(Ty::Str)),
            ),
            "exit" => ("exit", Ty::Int),
            "write_file" => (
                "write_file",
                Ty::Result_(Box::new(Ty::Int), Box::new(Ty::Str)),
            ),
            "args" => ("args", Ty::Array(Box::new(Ty::Str))),
            "list_dir" => (
                "list_dir",
                Ty::Result_(Box::new(Ty::Array(Box::new(Ty::Str))), Box::new(Ty::Str)),
            ),
            "run_process" => ("run_process", Ty::Array(Box::new(Ty::Str))),
            "math.abs" => ("math.abs", Ty::Int),
            _ => {
                let key = if self.sigs.contains_key(name) {
                    name.to_string()
                } else {
                    format!("{module}.{name}")
                };
                let ret = self.sigs[&key].1.clone();
                return Ok(self.emit_dst(
                    IrInstr::Call {
                        dst: 0,
                        ty: ret.clone(),
                        func: key,
                        args: vs,
                    },
                    ret,
                ));
            }
        };
        Ok(self.emit_dst(
            IrInstr::Call {
                dst: 0,
                ty: ty.clone(),
                func: func.into(),
                args: vs,
            },
            ty,
        ))
    }

    // ---------- операторы ----------

    fn stmts(&mut self, stmts: &[S], module: &str) -> R<()> {
        // A declaration shadows a binding only for this lexical block.
        // Assignments to names that were not declared here must survive.
        let mut shadows = Vec::new();
        let loop_sides: Vec<_> = self
            .loops
            .iter()
            .map(|ctx| (ctx.breaks.len(), ctx.continues.len()))
            .collect();
        for s in stmts {
            if self.cur.is_none() {
                return Err("unreachable statement in ir lowering".into());
            }
            if let S::Let(name, _, _) = s {
                shadows.push((
                    name.clone(),
                    self.vars.get(name).copied(),
                    self.vtys.get(name).cloned(),
                ));
            }
            self.stmt(s, module)?;
        }
        for (name, value, ty) in shadows {
            for (ctx, (breaks, continues)) in self.loops.iter_mut().zip(&loop_sides) {
                for (_, vars) in ctx
                    .breaks
                    .iter_mut()
                    .skip(*breaks)
                    .chain(ctx.continues.iter_mut().skip(*continues))
                {
                    match value {
                        Some(value) => {
                            vars.insert(name.clone(), value);
                        }
                        None => {
                            vars.remove(&name);
                        }
                    }
                }
            }
            match value {
                Some(value) => {
                    self.vars.insert(name.clone(), value);
                }
                None => {
                    self.vars.remove(&name);
                }
            }
            match ty {
                Some(ty) => {
                    self.vtys.insert(name, ty);
                }
                None => {
                    self.vtys.remove(&name);
                }
            }
        }
        Ok(())
    }

    fn stmt(&mut self, s: &S, module: &str) -> R<()> {
        match s {
            S::Let(n, t, e) => {
                let declared = canon_ty(t, module);
                let v = self.expr_hint(e, module, &declared)?;
                self.vars.insert(n.clone(), v);
                self.vtys.insert(n.clone(), declared);
            }
            S::Set(Target::Var(n), e) => {
                let ty = self.vtys.get(n).expect("checked set").clone();
                let v = self.expr_hint(e, module, &ty)?;
                self.vars.insert(n.clone(), v);
            }
            S::Set(Target::Index(n, i), e) => {
                let base = self.vars[n];
                let iv = self.expr(i, module)?;
                self.bounds_check(base, iv)?;
                let elem = match self.vtys.get(n).expect("checked") {
                    Ty::Array(x) => (**x).clone(),
                    _ => unreachable!("checked index set"),
                };
                let val = self.expr_hint(e, module, &elem)?;
                let dst = self.emit_dst(
                    IrInstr::IndexSet {
                        dst: 0,
                        base,
                        idx: iv,
                        val,
                    },
                    self.vtys[n].clone(),
                );
                self.vars.insert(n.clone(), dst);
            }
            S::Set(Target::Field(n, f), e) => {
                let base = self.vars[n];
                let bty = self.vtys[n].clone();
                let fty = match &bty {
                    Ty::Named(c) => {
                        let decl = self.p.structs.get(c).expect("checked");
                        Ty::from_ast(
                            &decl
                                .fields
                                .iter()
                                .find(|(name, _)| name == f)
                                .expect("checked")
                                .1,
                        )
                    }
                    _ => unreachable!("checked field set"),
                };
                let val = self.expr_hint(e, module, &fty)?;
                let dst = self.emit_dst(
                    IrInstr::FieldSet {
                        dst: 0,
                        base,
                        name: f.clone(),
                        val,
                    },
                    bty,
                );
                self.vars.insert(n.clone(), dst);
            }
            S::Ret(e) => {
                let hint = self.ret_ty.clone();
                let v = self.expr_hint(e, module, &hint)?;
                self.seal(IrTerm::Return(v));
            }
            S::Print(e) => {
                let v = self.expr(e, module)?;
                self.emit(IrInstr::Print { arg: v });
            }
            S::Push(n, e) => {
                let base = self.vars[n];
                let elem = match self.vtys.get(n).expect("checked") {
                    Ty::Array(x) => (**x).clone(),
                    _ => unreachable!("checked push"),
                };
                let val = self.expr_hint(e, module, &elem)?;
                let dst =
                    self.emit_dst(IrInstr::PushVal { dst: 0, base, val }, self.vtys[n].clone());
                self.vars.insert(n.clone(), dst);
            }
            S::If(c, then, otherwise) => {
                let cond = self.expr(c, module)?;
                let then_b = self.new_block();
                let else_b = self.new_block();
                self.seal(IrTerm::Branch {
                    cond,
                    then_b,
                    else_b,
                });
                let before = self.vars.clone();
                self.cur = Some(then_b);
                self.stmts(then, module)?;
                let then_alive = self.cur.is_some();
                let then_vars = self.vars.clone();
                let then_from = self.cur;
                self.vars = before.clone();
                self.cur = Some(else_b);
                self.stmts(otherwise, module)?;
                let else_alive = self.cur.is_some();
                let else_vars = self.vars.clone();
                let else_from = self.cur;
                match (then_alive, else_alive) {
                    (false, false) => {
                        self.cur = None;
                    }
                    (true, false) => {
                        let from = then_from.expect("alive");
                        let join = self.new_block();
                        self.cur = Some(from);
                        self.jump_to(join);
                        self.cur = Some(join);
                        self.vars = then_vars;
                    }
                    (false, true) => {
                        let from = else_from.expect("alive");
                        let join = self.new_block();
                        self.cur = Some(from);
                        self.jump_to(join);
                        self.cur = Some(join);
                        self.vars = else_vars;
                    }
                    (true, true) => {
                        let join = self.new_block();
                        let (tf, ef) = (then_from.expect("alive"), else_from.expect("alive"));
                        self.cur = Some(tf);
                        self.jump_to(join);
                        self.cur = Some(ef);
                        self.jump_to(join);
                        self.cur = Some(join);
                        self.merge_vars(&before, &[(tf, &then_vars), (ef, &else_vars)]);
                    }
                }
            }
            S::While(c, body) => {
                self.while_loop(c, body, module)?;
            }
            S::For(n, iter, body) => {
                self.for_loop(n, iter, body, module)?;
            }
            S::Match(scrut, arms) => {
                self.match_stmt(scrut, arms, module)?;
            }
            S::Break => {
                let exit = self.loops.last().expect("checked break").exit;
                let from = self.cur.expect("alive");
                let snapshot = self.vars.clone();
                self.loops
                    .last_mut()
                    .expect("x")
                    .breaks
                    .push((from, snapshot));
                self.jump_to(exit);
            }
            S::Continue => {
                let target = self.loops.last().expect("checked continue").header;
                let from = self.cur.expect("alive");
                let snapshot = self.vars.clone();
                self.loops
                    .last_mut()
                    .expect("x")
                    .continues
                    .push((from, snapshot));
                self.jump_to(target);
            }
        }
        Ok(())
    }

    /// Phi-слияние версий переменных на объединении путей.
    fn merge_vars(
        &mut self,
        before: &BTreeMap<String, ValueId>,
        sides: &[(BlockId, &BTreeMap<String, ValueId>)],
    ) {
        let join = self.cur.expect("join live");
        let mut merged = BTreeMap::new();
        for name in before.keys() {
            let first = sides[0].1[name];
            if sides.iter().all(|(_, m)| m[name] == first) {
                merged.insert(name.clone(), first);
                continue;
            }
            let ty = self.vtys[name].clone();
            let dst = self.fresh(ty.clone());
            self.blocks[join as usize].phis.push(IrPhi {
                dst,
                ty,
                incoming: sides.iter().map(|(b, m)| (*b, m[name])).collect(),
            });
            merged.insert(name.clone(), dst);
        }
        self.vars = merged;
    }

    fn collect_outer_assigned(&self, stmts: &[S], out: &mut BTreeSet<String>) {
        for s in stmts {
            match s {
                S::Set(Target::Var(n), _) if self.vars.contains_key(n) => {
                    out.insert(n.clone());
                }
                S::Set(Target::Index(n, _), _) | S::Set(Target::Field(n, _), _)
                    if self.vars.contains_key(n) =>
                {
                    out.insert(n.clone());
                }
                S::Push(n, _) if self.vars.contains_key(n) => {
                    out.insert(n.clone());
                }
                S::If(_, t, e) => {
                    self.collect_outer_assigned(t, out);
                    self.collect_outer_assigned(e, out);
                }
                S::While(_, b) | S::For(_, _, b) => self.collect_outer_assigned(b, out),
                S::Match(_, arms) => {
                    for a in arms {
                        self.collect_outer_assigned(&a.body, out);
                    }
                }
                _ => {}
            }
        }
    }

    fn while_loop(&mut self, c: &E, body: &[S], module: &str) -> R<()> {
        let mut assigned = BTreeSet::new();
        self.collect_outer_assigned(body, &mut assigned);
        let pre = self.cur.expect("preheader live");
        let header = self.new_block();
        let body_b = self.new_block();
        let exit = self.new_block();
        self.jump_to(header);
        // phi в заголовке для изменяемых внешних переменных
        let mut header_phis: Vec<(String, ValueId)> = Vec::new();
        for name in &assigned {
            let prev = self.vars[name];
            let ty = self.vtys[name].clone();
            let dst = self.fresh(ty.clone());
            self.blocks[header as usize].phis.push(IrPhi {
                dst,
                ty,
                incoming: vec![(pre, prev)],
            });
            self.vars.insert(name.clone(), dst);
            header_phis.push((name.clone(), dst));
        }
        self.cur = Some(header);
        let cond = self.expr(c, module)?;
        // условие могло создать дополнительные блоки (ленивые and/or,
        // проверки деления) — ветвление идёт из фактического текущего блока
        let branch_from = self.cur.expect("header live");
        self.seal(IrTerm::Branch {
            cond,
            then_b: body_b,
            else_b: exit,
        });
        let header_vars = self.vars.clone();
        self.loops.push(LoopCtx {
            header,
            exit,
            continues: Vec::new(),
            breaks: Vec::new(),
        });
        self.cur = Some(body_b);
        self.stmts(body, module)?;
        let body_vars = self.vars.clone();
        let latch = self.cur;
        let ctx = self.loops.pop().expect("loop ctx");
        // обратное ребро
        if let Some(latch) = latch {
            self.cur = Some(latch);
            self.jump_to(header);
            for (i, (name, _)) in header_phis.iter().enumerate() {
                let v = body_vars[name];
                self.blocks[header as usize].phis[i]
                    .incoming
                    .push((latch, v));
            }
        }
        for (cont, snapshot) in &ctx.continues {
            for (i, (name, _)) in header_phis.iter().enumerate() {
                let v = snapshot[name];
                self.blocks[header as usize].phis[i]
                    .incoming
                    .push((*cont, v));
            }
        }
        // выход: слияние нулевого прохода и break-ов
        self.cur = Some(exit);
        if ctx.breaks.is_empty() {
            self.vars = header_vars;
        } else {
            let mut sides: Vec<(BlockId, &BTreeMap<String, ValueId>)> =
                vec![(branch_from, &header_vars)];
            for (b, snap) in ctx.breaks.iter() {
                sides.push((*b, snap));
            }
            let before: BTreeMap<String, ValueId> =
                header_vars.iter().map(|(k, v)| (k.clone(), *v)).collect();
            // учесть переменные, появившиеся в break-снимках (не должно быть новых)
            self.merge_loop_exit(&before, &sides);
        }
        Ok(())
    }

    fn merge_loop_exit(
        &mut self,
        before: &BTreeMap<String, ValueId>,
        sides: &[(BlockId, &BTreeMap<String, ValueId>)],
    ) {
        let join = self.cur.expect("exit live");
        let mut merged = BTreeMap::new();
        for name in before.keys() {
            let first = sides[0].1[name];
            if sides.iter().all(|(_, m)| m[name] == first) {
                merged.insert(name.clone(), first);
                continue;
            }
            let ty = self.vtys[name].clone();
            let dst = self.fresh(ty.clone());
            self.blocks[join as usize].phis.push(IrPhi {
                dst,
                ty,
                incoming: sides.iter().map(|(b, m)| (*b, m[name])).collect(),
            });
            merged.insert(name.clone(), dst);
        }
        self.vars = merged;
    }

    fn for_loop(&mut self, n: &str, iter: &E, body: &[S], module: &str) -> R<()> {
        let arr = self.expr(iter, module)?;
        let elem = match self.ty(iter, module) {
            Ty::Array(t) => (*t).clone(),
            _ => unreachable!("checked for"),
        };
        let len = self.emit_dst(IrInstr::Len { dst: 0, arg: arr }, Ty::Int);
        let zero = self.emit_dst(
            IrInstr::Const {
                dst: 0,
                ty: Ty::Int,
                val: IrConst::Int(0),
            },
            Ty::Int,
        );
        let mut assigned = BTreeSet::new();
        self.collect_outer_assigned(body, &mut assigned);
        let pre = self.cur.expect("preheader live");
        let header = self.new_block();
        let body_b = self.new_block();
        let exit = self.new_block();
        self.jump_to(header);
        // phi индекса и внешних переменных
        let i_phi = self.fresh(Ty::Int);
        self.blocks[header as usize].phis.push(IrPhi {
            dst: i_phi,
            ty: Ty::Int,
            incoming: vec![(pre, zero)],
        });
        let mut header_phis: Vec<(String, ValueId)> = Vec::new();
        for name in &assigned {
            let prev = self.vars[name];
            let ty = self.vtys[name].clone();
            let dst = self.fresh(ty.clone());
            self.blocks[header as usize].phis.push(IrPhi {
                dst,
                ty,
                incoming: vec![(pre, prev)],
            });
            self.vars.insert(name.clone(), dst);
            header_phis.push((name.clone(), dst));
        }
        self.cur = Some(header);
        let cond = self.emit_dst(
            IrInstr::Bin {
                dst: 0,
                op: BinOp::Lt,
                a: i_phi,
                b: len,
            },
            Ty::Bool,
        );
        self.seal(IrTerm::Branch {
            cond,
            then_b: body_b,
            else_b: exit,
        });
        let header_vars = self.vars.clone();
        self.loops.push(LoopCtx {
            header,
            exit,
            continues: Vec::new(),
            breaks: Vec::new(),
        });
        self.cur = Some(body_b);
        // переменная цикла
        let old_binder_type = self.vtys.get(n).cloned();
        let xv = self.emit_dst(
            IrInstr::Index {
                dst: 0,
                base: arr,
                idx: i_phi,
            },
            elem.clone(),
        );
        self.vars.insert(n.to_string(), xv);
        self.vtys.insert(n.to_string(), elem);
        self.stmts(body, module)?;
        restore_binding(&mut self.vars, &header_vars, n);
        match old_binder_type {
            Some(ty) => {
                self.vtys.insert(n.to_string(), ty);
            }
            None => {
                self.vtys.remove(n);
            }
        }
        let body_vars = self.vars.clone();
        let latch = self.cur;
        let mut ctx = self.loops.pop().expect("loop ctx");
        for (_, vars) in ctx.breaks.iter_mut().chain(ctx.continues.iter_mut()) {
            restore_binding(vars, &header_vars, n);
        }
        // инкремент и обратное ребро
        if let Some(latch) = latch {
            let incr = self.new_block();
            self.cur = Some(latch);
            self.jump_to(incr);
            self.cur = Some(incr);
            let one = self.emit_dst(
                IrInstr::Const {
                    dst: 0,
                    ty: Ty::Int,
                    val: IrConst::Int(1),
                },
                Ty::Int,
            );
            let next_i = self.emit_dst(
                IrInstr::Bin {
                    dst: 0,
                    op: BinOp::Add,
                    a: i_phi,
                    b: one,
                },
                Ty::Int,
            );
            self.jump_to(header);
            self.blocks[header as usize].phis[0]
                .incoming
                .push((incr, next_i));
            for (i, (name, _)) in header_phis.iter().enumerate() {
                let v = body_vars[name];
                self.blocks[header as usize].phis[i + 1]
                    .incoming
                    .push((incr, v));
            }
        }
        // continue: инкремент вычисляется в блоке continue перед переходом на header
        for (cont, snapshot) in &ctx.continues {
            self.cur = Some(*cont);
            let one = self.emit_dst(
                IrInstr::Const {
                    dst: 0,
                    ty: Ty::Int,
                    val: IrConst::Int(1),
                },
                Ty::Int,
            );
            let next_i = self.emit_dst(
                IrInstr::Bin {
                    dst: 0,
                    op: BinOp::Add,
                    a: i_phi,
                    b: one,
                },
                Ty::Int,
            );
            // блок уже завершён Jump(header); инструкции добавляются перед терминатором
            self.blocks[header as usize].phis[0]
                .incoming
                .push((*cont, next_i));
            for (i, (name, _)) in header_phis.iter().enumerate() {
                let v = snapshot[name];
                self.blocks[header as usize].phis[i + 1]
                    .incoming
                    .push((*cont, v));
            }
        }
        self.cur = Some(exit);
        if ctx.breaks.is_empty() {
            self.vars = header_vars;
        } else {
            let mut sides: Vec<(BlockId, &BTreeMap<String, ValueId>)> =
                vec![(header, &header_vars)];
            for (b, snap) in ctx.breaks.iter() {
                sides.push((*b, snap));
            }
            let before: BTreeMap<String, ValueId> =
                header_vars.iter().map(|(k, v)| (k.clone(), *v)).collect();
            self.merge_loop_exit(&before, &sides);
        }
        Ok(())
    }

    fn match_stmt(&mut self, scrut: &E, arms: &[crate::ast::Arm], module: &str) -> R<()> {
        let sv = self.expr(scrut, module)?;
        let st = self.ty(scrut, module);
        let before = self.vars.clone();
        let before_types = self.vtys.clone();
        let mut term_arms: Vec<(String, BlockId)> = Vec::new();
        let mut default_b: Option<BlockId> = None;
        let mut arm_blocks: Vec<(BlockId, crate::ast::Arm)> = Vec::new();
        for arm in arms {
            let b = self.new_block();
            if arm.ctor == "_" {
                default_b = Some(b);
            } else {
                term_arms.push((arm.ctor.clone(), b));
            }
            arm_blocks.push((b, arm.clone()));
        }
        self.seal(IrTerm::Match {
            scrut: sv,
            arms: term_arms,
            default: default_b,
        });
        let mut alive_sides: Vec<(BlockId, BTreeMap<String, ValueId>)> = Vec::new();
        for (b, arm) in arm_blocks {
            self.cur = Some(b);
            self.vars = before.clone();
            self.vtys = before_types.clone();
            let loop_sides: Vec<_> = self
                .loops
                .iter()
                .map(|ctx| (ctx.breaks.len(), ctx.continues.len()))
                .collect();
            if arm.ctor != "_" {
                let payloads = self.ctor_payloads(&st, &arm.ctor);
                for (i, bind) in arm.bindings.iter().enumerate() {
                    if bind == "_" {
                        continue;
                    }
                    let ty = payloads[i].clone();
                    let v = self.emit_dst(
                        IrInstr::Extract {
                            dst: 0,
                            scrut: sv,
                            ctor: arm.ctor.clone(),
                            idx: i,
                        },
                        ty.clone(),
                    );
                    self.vars.insert(bind.clone(), v);
                    self.vtys.insert(bind.clone(), ty);
                }
            }
            self.stmts(&arm.body, module)?;
            for bind in &arm.bindings {
                restore_binding(&mut self.vars, &before, bind);
                for (ctx, (breaks, continues)) in self.loops.iter_mut().zip(&loop_sides) {
                    for (_, vars) in ctx
                        .breaks
                        .iter_mut()
                        .skip(*breaks)
                        .chain(ctx.continues.iter_mut().skip(*continues))
                    {
                        restore_binding(vars, &before, bind);
                    }
                }
            }
            self.vtys = before_types.clone();
            if let Some(from) = self.cur {
                alive_sides.push((from, self.vars.clone()));
            }
        }
        match alive_sides.len() {
            0 => {
                self.cur = None;
            }
            1 => {
                let (from, vars) = alive_sides.pop().expect("one");
                let join = self.new_block();
                self.cur = Some(from);
                self.jump_to(join);
                self.cur = Some(join);
                self.vars = vars;
            }
            _ => {
                let join = self.new_block();
                let refs: Vec<(BlockId, &BTreeMap<String, ValueId>)> =
                    alive_sides.iter().map(|(b, m)| (*b, m)).collect();
                for (b, _) in &refs {
                    self.cur = Some(*b);
                    self.jump_to(join);
                }
                self.cur = Some(join);
                self.merge_vars(&before, &refs);
            }
        }
        Ok(())
    }

    fn ctor_payloads(&self, st: &Ty, ctor: &str) -> Vec<Ty> {
        match st {
            Ty::Named(c) => self.p.variants[c]
                .ctors
                .iter()
                .find(|(n, _)| n == ctor)
                .expect("checked ctor")
                .1
                .iter()
                .map(Ty::from_ast)
                .collect(),
            Ty::Option_(t) => vec![(**t).clone()],
            Ty::Result_(a, e) => {
                if ctor == "ok" {
                    vec![(**a).clone()]
                } else {
                    vec![(**e).clone()]
                }
            }
            _ => vec![],
        }
    }
}

fn canon(name: &str, module: &str) -> String {
    if name.contains('.') {
        name.to_string()
    } else {
        format!("{module}.{name}")
    }
}

fn restore_binding(
    vars: &mut BTreeMap<String, ValueId>,
    before: &BTreeMap<String, ValueId>,
    name: &str,
) {
    match before.get(name) {
        Some(value) => {
            vars.insert(name.to_string(), *value);
        }
        None => {
            vars.remove(name);
        }
    }
}

fn canon_ty(t: &crate::ast::T, module: &str) -> Ty {
    match t {
        crate::ast::T::Int => Ty::Int,
        crate::ast::T::Bool => Ty::Bool,
        crate::ast::T::Str => Ty::Str,
        crate::ast::T::Byte => Ty::Byte,
        crate::ast::T::Array(x) => Ty::Array(Box::new(canon_ty(x, module))),
        crate::ast::T::Named(n) => Ty::Named(canon(n, module)),
        crate::ast::T::Option_(x) => Ty::Option_(Box::new(canon_ty(x, module))),
        crate::ast::T::Result_(a, e) => {
            Ty::Result_(Box::new(canon_ty(a, module)), Box::new(canon_ty(e, module)))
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

pub fn lower_project(p: &Project, sigs: &Sigs) -> R<IrProject> {
    let mut ir = IrProject {
        funcs: BTreeMap::new(),
        contracts: p.contracts.clone(),
    };
    for (key, f) in &p.funcs {
        let module = key.split('.').next().expect("module");
        let (params, ret) = &sigs[key];
        let mut l = Lowerer::new(p, sigs);
        l.ret_ty = ret.clone();
        let entry = l.new_block();
        l.cur = Some(entry);
        let mut param_values = Vec::new();
        for (i, name) in f.args.iter().enumerate() {
            let v = l.fresh(params[i].clone());
            l.vars.insert(name.clone(), v);
            l.vtys.insert(name.clone(), params[i].clone());
            param_values.push(v);
        }
        l.stmts(&f.body, module)?;
        if l.cur.is_some() {
            return Err(format!("{key}: function does not return on all paths"));
        }
        ir.funcs.insert(
            key.clone(),
            IrFunc {
                params: f
                    .args
                    .iter()
                    .enumerate()
                    .map(|(i, n)| (n.clone(), params[i].clone()))
                    .collect(),
                param_values,
                ret: ret.clone(),
                effect: Effect::Pure,
                blocks: l.blocks,
                value_types: l.value_types,
            },
        );
    }
    // main
    {
        let mut l = Lowerer::new(p, sigs);
        let entry = l.new_block();
        l.cur = Some(entry);
        l.stmts(&p.main, "core")?;
        if let Some(b) = l.cur {
            let zero = l.emit_dst(
                IrInstr::Const {
                    dst: 0,
                    ty: Ty::Int,
                    val: IrConst::Int(0),
                },
                Ty::Int,
            );
            l.cur = Some(b);
            l.seal(IrTerm::Return(zero));
        }
        ir.funcs.insert(
            "core.main".into(),
            IrFunc {
                params: vec![],
                param_values: vec![],
                ret: Ty::Int,
                effect: Effect::Io,
                blocks: l.blocks,
                value_types: l.value_types,
            },
        );
    }
    Ok(ir)
}
