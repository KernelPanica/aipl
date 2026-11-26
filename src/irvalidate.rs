use crate::ast::{BinOp, Project, UnOp, R};
use crate::ir::*;
use crate::types::Ty;
use std::collections::{BTreeSet, HashMap, HashSet};

/// Валидатор IR: SSA-единственность определений, доминирование,
/// типовая согласованность, корректность переходов и phi, достижимость,
/// покрытие match, эффекты.
pub fn validate(src: &Project, ir: &IrProject) -> R<()> {
    for (name, f) in &ir.funcs {
        validate_func(src, ir, name, f).map_err(|e| format!("ir {name}: {e}"))?;
    }
    Ok(())
}

fn predecessors(f: &IrFunc) -> Vec<Vec<usize>> {
    let mut preds = vec![Vec::new(); f.blocks.len()];
    for (i, b) in f.blocks.iter().enumerate() {
        for t in b.term.targets() {
            preds[t as usize].push(i);
        }
    }
    preds
}

fn reachable(f: &IrFunc) -> BTreeSet<usize> {
    let mut seen = BTreeSet::new();
    let mut stack = vec![0usize];
    while let Some(b) = stack.pop() {
        if seen.insert(b) {
            for t in f.blocks[b].term.targets() {
                stack.push(t as usize);
            }
        }
    }
    seen
}

/// Итеративное вычисление доминаторов (для достижимых блоков).
fn dominators(f: &IrFunc, reach: &BTreeSet<usize>) -> Vec<BTreeSet<usize>> {
    let n = f.blocks.len();
    let preds = predecessors(f);
    let mut dom: Vec<BTreeSet<usize>> = (0..n)
        .map(|i| {
            if i == 0 {
                [0].into_iter().collect()
            } else {
                reach.clone()
            }
        })
        .collect();
    let mut changed = true;
    while changed {
        changed = false;
        for b in reach.iter().copied().filter(|b| *b != 0) {
            let mut new: BTreeSet<usize> = reach.clone();
            for p in &preds[b] {
                if reach.contains(p) {
                    new = new.intersection(&dom[*p]).copied().collect();
                }
            }
            new.insert(b);
            if new != dom[b] {
                dom[b] = new.clone();
                changed = true;
            }
        }
    }
    dom
}

fn validate_func(src: &Project, ir: &IrProject, name: &str, f: &IrFunc) -> R<()> {
    let n = f.blocks.len();
    if n == 0 {
        return Err("no blocks".into());
    }
    // 1. единственность определений
    let mut defs: HashMap<ValueId, (usize, Ty)> = HashMap::new();
    for (i, pv) in f.param_values.iter().enumerate() {
        if defs.insert(*pv, (0, f.params[i].1.clone())).is_some() {
            return Err(format!("value %{pv} defined twice"));
        }
    }
    for (b, block) in f.blocks.iter().enumerate() {
        for phi in &block.phis {
            if defs.insert(phi.dst, (b, phi.ty.clone())).is_some() {
                return Err(format!("value %{} defined twice", phi.dst));
            }
        }
        for instr in &block.instrs {
            if let Some(d) = instr.dst() {
                let ty = instr_type(src, ir, f, instr, &defs)?;
                if defs.insert(d, (b, ty)).is_some() {
                    return Err(format!("value %{d} defined twice"));
                }
            }
        }
    }
    // согласованность value_types с defs (для пониженного IR)
    for (v, (b, ty)) in &defs {
        let _ = (b, ty);
        if !f.value_types.contains_key(v) {
            return Err(format!("value %{v} missing from value_types"));
        }
    }
    // 2. достижимость и доминирование
    let reach = reachable(f);
    if reach.len() != n {
        let dead: Vec<usize> = (0..n).filter(|b| !reach.contains(b)).collect();
        return Err(format!("unreachable blocks: {dead:?}"));
    }
    let preds = predecessors(f);
    let dom = dominators(f, &reach);
    let dominates = |a: usize, b: usize| dom[b].contains(&a);
    // 3. использования определены и доминируются
    let def_block = |v: ValueId| -> R<usize> {
        defs.get(&v)
            .map(|(b, _)| *b)
            .ok_or(format!("use of undefined value %{v}"))
    };
    for (b, block) in f.blocks.iter().enumerate() {
        // phi: каждый достижимый предшественник покрыт ровно одним incoming
        let reachable_preds: Vec<usize> = preds[b]
            .iter()
            .copied()
            .filter(|p| reach.contains(p))
            .collect();
        for phi in &block.phis {
            let mut covered: HashSet<usize> = HashSet::new();
            for (pb, v) in &phi.incoming {
                let pbu = *pb as usize;
                if !reachable_preds.contains(&pbu) {
                    return Err(format!("bb{b}: phi incoming from non-predecessor bb{pb}"));
                }
                if !covered.insert(pbu) {
                    return Err(format!("bb{b}: duplicate phi incoming from bb{pb}"));
                }
                let db = def_block(*v)?;
                if db != pbu && !dominates(db, pbu) {
                    return Err(format!("bb{b}: phi input %{v} does not dominate bb{pb}"));
                }
                let vt = &defs[v].1;
                if *vt != phi.ty {
                    return Err(format!("bb{b}: phi type mismatch for %{v}"));
                }
            }
            if covered != reachable_preds.iter().copied().collect::<HashSet<_>>() {
                return Err(format!("bb{b}: phi does not cover all predecessors"));
            }
        }
        for instr in &block.instrs {
            for u in instr.uses() {
                let db = def_block(u)?;
                if db != b && !dominates(db, b) {
                    return Err(format!("bb{b}: use of %{u} not dominated by def (bb{db})"));
                }
                if db == b {
                    // порядок внутри блока: определение-инструкция раньше использования;
                    // определение-phi предшествует инструкциям блока по построению
                    if let Some(pos_def) = block.instrs.iter().position(|i| i.dst() == Some(u)) {
                        let pos_use = block
                            .instrs
                            .iter()
                            .position(|i| std::ptr::eq(i, instr))
                            .expect("use in block");
                        if pos_def >= pos_use {
                            return Err(format!("bb{b}: use of %{u} before def"));
                        }
                    }
                }
            }
        }
        // терминаторы
        match &block.term {
            IrTerm::Jump(t) => {
                if *t as usize >= n {
                    return Err(format!("bb{b}: jump to invalid block"));
                }
            }
            IrTerm::Branch {
                cond,
                then_b,
                else_b,
            } => {
                let db = def_block(*cond)?;
                if db != b && !dominates(db, b) {
                    return Err(format!("bb{b}: branch condition not dominated"));
                }
                if defs[cond].1 != Ty::Bool {
                    return Err(format!("bb{b}: branch condition is not bool"));
                }
                for t in [then_b, else_b] {
                    if *t as usize >= n {
                        return Err(format!("bb{b}: branch to invalid block"));
                    }
                }
            }
            IrTerm::Match {
                scrut,
                arms,
                default,
            } => {
                let db = def_block(*scrut)?;
                if db != b && !dominates(db, b) {
                    return Err(format!("bb{b}: match scrutinee not dominated"));
                }
                validate_match_coverage(src, &defs[scrut].1, arms, *default, n, b)?;
                for (_, t) in arms {
                    if *t as usize >= n {
                        return Err(format!("bb{b}: match to invalid block"));
                    }
                }
                if let Some(d) = default {
                    if *d as usize >= n {
                        return Err(format!("bb{b}: match to invalid block"));
                    }
                }
            }
            IrTerm::Return(v) => {
                let db = def_block(*v)?;
                if db != b && !dominates(db, b) {
                    return Err(format!("bb{b}: return value not dominated"));
                }
                if defs[v].1 != f.ret {
                    return Err(format!(
                        "bb{b}: return type mismatch ({} vs {})",
                        defs[v].1, f.ret
                    ));
                }
            }
            IrTerm::Trap(_) => {}
        }
        // 4. эффекты
        if f.effect == Effect::Pure {
            for instr in &block.instrs {
                match instr {
                    IrInstr::Print { .. } => return Err("io instruction in pure function".into()),
                    IrInstr::Call { func, .. } => {
                        if ["read_file", "write_file"].contains(&func.as_str()) {
                            return Err("io call in pure function".into());
                        }
                        if let Some(target) = ir.funcs.get(func) {
                            if target.effect == Effect::Io {
                                return Err("pure function calls io function".into());
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    // 5. main присутствует и имеет эффект io
    if name == "core.main" && f.effect != Effect::Io {
        return Err("main must have io effect".into());
    }
    Ok(())
}

fn validate_match_coverage(
    src: &Project,
    st: &Ty,
    arms: &[(String, BlockId)],
    default: Option<BlockId>,
    nblocks: usize,
    b: usize,
) -> R<()> {
    let _ = nblocks;
    let ctors: Vec<String> = match st {
        Ty::Named(c) => src
            .variants
            .get(c)
            .ok_or(format!("bb{b}: match on non-variant {c}"))?
            .ctors
            .iter()
            .map(|(n, _)| n.clone())
            .collect(),
        Ty::Option_(_) => vec!["some".into(), "none".into()],
        Ty::Result_(_, _) => vec!["ok".into(), "error".into()],
        other => return Err(format!("bb{b}: match on non-variant {other}")),
    };
    let mut seen: HashSet<&str> = HashSet::new();
    for (ctor, _) in arms {
        if !ctors.contains(ctor) {
            return Err(format!("bb{b}: unknown match constructor {ctor}"));
        }
        if !seen.insert(ctor.as_str()) {
            return Err(format!("bb{b}: duplicate match arm {ctor}"));
        }
    }
    if default.is_none() && seen.len() != ctors.len() {
        return Err(format!("bb{b}: non-exhaustive match"));
    }
    Ok(())
}

/// Тип результата инструкции с проверкой операндов.
fn instr_type(
    src: &Project,
    _ir: &IrProject,
    f: &IrFunc,
    instr: &IrInstr,
    defs: &HashMap<ValueId, (usize, Ty)>,
) -> R<Ty> {
    let ty_of = |v: &ValueId| -> R<Ty> {
        defs.get(v)
            .map(|x| x.1.clone())
            .ok_or(format!("use of undefined value %{v}"))
    };
    Ok(match instr {
        IrInstr::Const { ty, .. } => ty.clone(),
        IrInstr::Bin { op, a, b, .. } => {
            let (ta, tb) = (ty_of(a)?, ty_of(b)?);
            match op {
                BinOp::Add => {
                    if ta == Ty::Str {
                        if tb != Ty::Str {
                            return Err("add: string + non-string".into());
                        }
                        Ty::Str
                    } else {
                        if ta != Ty::Int || tb != Ty::Int {
                            return Err("add: int required".into());
                        }
                        Ty::Int
                    }
                }
                BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod => {
                    if ta != Ty::Int || tb != Ty::Int {
                        return Err("arithmetic on non-int".into());
                    }
                    Ty::Int
                }
                BinOp::Eq | BinOp::Ne => {
                    if ta != tb {
                        return Err("comparison of different types".into());
                    }
                    Ty::Bool
                }
                BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                    if !matches!(ta, Ty::Int | Ty::Byte) || ta != tb {
                        return Err("ordering on invalid types".into());
                    }
                    Ty::Bool
                }
                BinOp::And | BinOp::Or => {
                    if ta != Ty::Bool || tb != Ty::Bool {
                        return Err("logic on non-bool".into());
                    }
                    Ty::Bool
                }
            }
        }
        IrInstr::Un { op, a, .. } => match op {
            UnOp::Neg => {
                if ty_of(a)? != Ty::Int {
                    return Err("neg on non-int".into());
                }
                Ty::Int
            }
            UnOp::Not => {
                if ty_of(a)? != Ty::Bool {
                    return Err("not on non-bool".into());
                }
                Ty::Bool
            }
        },
        IrInstr::Call { ty, func, args, .. } => {
            match func.as_str() {
                "char" | "to_string" | "int" | "byte" | "math.abs" | "exit" => {
                    if args.len() != 1 {
                        return Err(format!("{func}: wrong arity"));
                    }
                }
                "range" | "write_file" => {
                    if args.len() != 2 {
                        return Err(format!("{func}: wrong arity"));
                    }
                }
                "read_file" => {
                    if args.len() != 1 {
                        return Err("read_file: wrong arity".into());
                    }
                }
                "args" => {
                    if !args.is_empty() {
                        return Err("args: wrong arity".into());
                    }
                }
                "list_dir" => {
                    if args.len() != 1 {
                        return Err("list_dir: wrong arity".into());
                    }
                }
                "run_process" => {
                    if args.len() != 3 {
                        return Err("run_process: wrong arity".into());
                    }
                }
                _ => {
                    let target = _ir
                        .funcs
                        .get(func)
                        .ok_or(format!("call to unknown function {func}"))?;
                    if args.len() != target.params.len() {
                        return Err(format!("{func}: wrong arity"));
                    }
                    for (arg, (_, pt)) in args.iter().zip(target.params.iter()) {
                        if ty_of(arg)? != *pt {
                            return Err(format!("{func}: argument type mismatch"));
                        }
                    }
                }
            }
            ty.clone()
        }
        IrInstr::Len { arg, .. } => {
            if !matches!(ty_of(arg)?, Ty::Str | Ty::Array(_)) {
                return Err("len on invalid type".into());
            }
            Ty::Int
        }
        IrInstr::ArrayLit { elem, items, .. } => {
            for i in items {
                if ty_of(i)? != *elem {
                    return Err("array literal element type mismatch".into());
                }
            }
            Ty::Array(Box::new(elem.clone()))
        }
        IrInstr::StructLit { ty, fields, .. } => {
            let decl = src
                .structs
                .get(ty)
                .ok_or(format!("struct literal of unknown type {ty}"))?;
            if fields.len() != decl.fields.len() {
                return Err("struct literal field count mismatch".into());
            }
            for (name, v) in fields {
                let (_, dt) = decl
                    .fields
                    .iter()
                    .find(|(n, _)| n == name)
                    .ok_or(format!("unknown field {name}"))?;
                if ty_of(v)? != Ty::from_ast(dt) {
                    return Err(format!("struct field {name} type mismatch"));
                }
            }
            Ty::Named(ty.clone())
        }
        IrInstr::VariantLit {
            dst,
            ty,
            ctor,
            args,
            ..
        } => match ty.as_str() {
            "option" | "result" => {
                let recorded = f
                    .value_types
                    .get(dst)
                    .ok_or("builtin variant literal missing recorded type")?;
                match (ty.as_str(), ctor.as_str(), recorded) {
                    ("option", "some", Ty::Option_(t)) => {
                        if args.len() != 1 || ty_of(&args[0])? != *t.as_ref() {
                            return Err("option some payload mismatch".into());
                        }
                    }
                    ("option", "none", Ty::Option_(_)) => {
                        if !args.is_empty() {
                            return Err("option none arity".into());
                        }
                    }
                    ("result", "ok", Ty::Result_(a, _)) => {
                        if args.len() != 1 || ty_of(&args[0])? != *a.as_ref() {
                            return Err("result ok payload mismatch".into());
                        }
                    }
                    ("result", "error", Ty::Result_(_, e)) => {
                        if args.len() != 1 || ty_of(&args[0])? != *e.as_ref() {
                            return Err("result error payload mismatch".into());
                        }
                    }
                    _ => return Err("unknown builtin variant constructor".into()),
                }
                recorded.clone()
            }
            _ => {
                let decl = src
                    .variants
                    .get(ty)
                    .ok_or(format!("variant literal of unknown type {ty}"))?;
                let (_, payloads) = decl
                    .ctors
                    .iter()
                    .find(|(n, _)| n == ctor)
                    .ok_or(format!("unknown constructor {ctor}"))?;
                if args.len() != payloads.len() {
                    return Err("variant constructor arity".into());
                }
                for (v, pt) in args.iter().zip(payloads) {
                    if ty_of(v)? != Ty::from_ast(pt) {
                        return Err("variant payload type mismatch".into());
                    }
                }
                Ty::Named(ty.clone())
            }
        },
        IrInstr::Index { base, idx, .. } => {
            if ty_of(idx)? != Ty::Int {
                return Err("index must be int".into());
            }
            match ty_of(base)? {
                Ty::Str => Ty::Byte,
                Ty::Array(t) => (*t).clone(),
                _ => return Err("index on invalid type".into()),
            }
        }
        IrInstr::Field { base, name, .. } => {
            let c = match ty_of(base)? {
                Ty::Named(c) => c.clone(),
                _ => return Err("field access on non-struct".into()),
            };
            let decl = src
                .structs
                .get(&c)
                .ok_or(format!("field access on non-struct {c}"))?;
            let (_, dt) = decl
                .fields
                .iter()
                .find(|(n, _)| n == name)
                .ok_or(format!("unknown field {name}"))?;
            Ty::from_ast(dt)
        }
        IrInstr::IndexSet { base, idx, val, .. } => {
            if ty_of(idx)? != Ty::Int {
                return Err("indexset index must be int".into());
            }
            match ty_of(base)? {
                Ty::Array(t) => {
                    if ty_of(val)? != *t.as_ref() {
                        return Err("indexset value type mismatch".into());
                    }
                    Ty::Array(t.clone())
                }
                _ => return Err("indexset on non-array".into()),
            }
        }
        IrInstr::FieldSet {
            base, name, val, ..
        } => {
            let c = match ty_of(base)? {
                Ty::Named(c) => c.clone(),
                _ => return Err("fieldset on non-struct".into()),
            };
            let decl = src
                .structs
                .get(&c)
                .ok_or(format!("fieldset on non-struct {c}"))?;
            let (_, dt) = decl
                .fields
                .iter()
                .find(|(n, _)| n == name)
                .ok_or(format!("unknown field {name}"))?;
            if ty_of(val)? != Ty::from_ast(dt) {
                return Err("fieldset value type mismatch".into());
            }
            Ty::Named(c)
        }
        IrInstr::PushVal { base, val, .. } => match ty_of(base)? {
            Ty::Array(t) => {
                if ty_of(val)? != *t.as_ref() {
                    return Err("push value type mismatch".into());
                }
                Ty::Array(t.clone())
            }
            _ => return Err("push on non-array".into()),
        },
        IrInstr::Extract {
            scrut, ctor, idx, ..
        } => {
            let payloads: Vec<Ty> = match ty_of(scrut)? {
                Ty::Named(c) => src
                    .variants
                    .get(&c)
                    .ok_or("extract from non-variant")?
                    .ctors
                    .iter()
                    .find(|(n, _)| n == ctor)
                    .ok_or(format!("unknown constructor {ctor}"))?
                    .1
                    .iter()
                    .map(Ty::from_ast)
                    .collect(),
                Ty::Option_(t) => vec![(*t).clone()],
                Ty::Result_(a, e) => {
                    if ctor == "ok" {
                        vec![(*a).clone()]
                    } else {
                        vec![(*e).clone()]
                    }
                }
                _ => return Err("extract from non-variant".into()),
            };
            match payloads.get(*idx) {
                Some(t) => t.clone(),
                None => return Err("extract index out of range".into()),
            }
        }
        IrInstr::Print { arg } => {
            if !matches!(ty_of(arg)?, Ty::Int | Ty::Str | Ty::Bool | Ty::Byte) {
                return Err("print of unsupported type".into());
            }
            // print не определяет значение
            Ty::Int
        }
    })
}
