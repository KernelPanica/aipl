use crate::ast::{BinOp, UnOp, E};
use crate::ir::*;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Proven,
    Violated(String),
    Unknown(&'static str),
}

fn subst_params(e: &E, params: &[String]) -> Result<E, &'static str> {
    match e {
        E::Num(_) | E::Bool(_) | E::Str(_) => Ok(e.clone()),
        E::Var(n) => {
            if params.contains(n) {
                Ok(e.clone())
            } else {
                Err("unknown symbolic variable")
            }
        }
        E::Un(UnOp::Neg, x) => Ok(E::Un(UnOp::Neg, Box::new(subst_params(x, params)?))),
        E::Bin(op, a, b) => {
            if !matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul) {
                return Err("operator outside the proof fragment");
            }
            Ok(E::Bin(
                *op,
                Box::new(subst_params(a, params)?),
                Box::new(subst_params(b, params)?),
            ))
        }
        _ => Err("construct outside the proof fragment"),
    }
}

fn eval(e: &E, vars: &BTreeMap<String, i64>) -> Option<i64> {
    match e {
        E::Num(n) => Some(*n),
        E::Var(n) => vars.get(n).copied(),
        E::Un(UnOp::Neg, x) => Some(eval(x, vars)?.wrapping_neg()),
        E::Bin(op, a, b) => {
            let (x, y) = (eval(a, vars)?, eval(b, vars)?);
            match op {
                BinOp::Add => Some(x.wrapping_add(y)),
                BinOp::Sub => Some(x.wrapping_sub(y)),
                BinOp::Mul => Some(x.wrapping_mul(y)),
                _ => None,
            }
        }
        _ => None,
    }
}

const POOL: [i64; 9] = [
    0,
    1,
    -1,
    2,
    -2,
    i64::MAX,
    i64::MIN,
    i64::MAX - 1,
    i64::MIN + 1,
];

fn input_tuples(n: usize) -> Vec<Vec<i64>> {
    if n == 0 {
        return vec![Vec::new()];
    }
    if n <= 2 {
        let mut out = Vec::new();
        let mut idx = vec![0usize; n];
        loop {
            out.push(idx.iter().map(|&i| POOL[i]).collect());
            let mut k = n;
            loop {
                if k == 0 {
                    return out;
                }
                k -= 1;
                idx[k] += 1;
                if idx[k] < POOL.len() {
                    break;
                }
                idx[k] = 0;
            }
        }
    }
    let mut state: u64 = 0x2545_F491_4F6C_DD1D;
    let mut next = move || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        state as i64
    };
    (0..64).map(|_| (0..n).map(|_| next()).collect()).collect()
}

const MAX_STEPS: usize = 10000;

/// Исход одного пути символического исполнения.
enum PathOut {
    /// Пути возвращают выражения (по одному на завершающийся return-путь).
    Returns(Vec<E>),
    /// Путь завершается ловушкой (не возвращает).
    Traps,
    /// Путь выходит за фрагмент доказательства.
    Unknown(&'static str),
}

struct Exec<'a> {
    f: &'a IrFunc,
    steps: usize,
    on_path: BTreeSet<usize>,
}

impl<'a> Exec<'a> {
    fn run(&mut self, mut pc: usize, mut env: BTreeMap<ValueId, Option<E>>) -> PathOut {
        let mut from: Option<usize> = None;
        loop {
            self.steps += 1;
            if self.steps > MAX_STEPS {
                return PathOut::Unknown("step limit in proof");
            }
            if !self.on_path.insert(pc) {
                return PathOut::Unknown("loop in proof");
            }
            let block = &self.f.blocks[pc];
            if let Some(pred) = from {
                for phi in &block.phis {
                    let Some((_, v)) = phi.incoming.iter().find(|(b, _)| *b as usize == pred)
                    else {
                        return PathOut::Unknown("phi outside the proof fragment");
                    };
                    let e = env.get(v).cloned().flatten();
                    env.insert(phi.dst, e);
                }
            }
            for instr in &block.instrs {
                match instr {
                    IrInstr::Const { dst, val, .. } => {
                        let e = match val {
                            IrConst::Int(n) => Some(E::Num(*n)),
                            _ => None,
                        };
                        env.insert(*dst, e);
                    }
                    IrInstr::Bin { dst, op, a, b } => {
                        let e = match (env.get(a), env.get(b)) {
                            (Some(Some(x)), Some(Some(y)))
                                if matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul) =>
                            {
                                Some(E::Bin(*op, Box::new(x.clone()), Box::new(y.clone())))
                            }
                            _ => None,
                        };
                        env.insert(*dst, e);
                    }
                    IrInstr::Un { dst, op, a } => {
                        let e = match env.get(a) {
                            Some(Some(x)) if *op == UnOp::Neg => {
                                Some(E::Un(UnOp::Neg, Box::new(x.clone())))
                            }
                            _ => None,
                        };
                        env.insert(*dst, e);
                    }
                    IrInstr::Print { .. } => return PathOut::Unknown("effect in proof"),
                    _ => {
                        // непрозрачное значение: блокирует доказательство,
                        // только если доходит до return
                        if let Some(dst) = instr.dst() {
                            env.insert(dst, None);
                        }
                    }
                }
            }
            match &block.term {
                IrTerm::Jump(t) => {
                    from = Some(pc);
                    pc = *t as usize;
                }
                IrTerm::Branch { then_b, else_b, .. } => {
                    // расщепление: обе ветки должны выполняться независимо
                    self.on_path.insert(pc);
                    let mut left = Exec {
                        f: self.f,
                        steps: self.steps,
                        on_path: self.on_path.clone(),
                    };
                    let out_left = left.run(*then_b as usize, env.clone());
                    let mut right = Exec {
                        f: self.f,
                        steps: left.steps,
                        on_path: self.on_path.clone(),
                    };
                    let out_right = right.run(*else_b as usize, env);
                    self.steps = right.steps.max(left.steps);
                    return self.merge(out_left, out_right);
                }
                IrTerm::Match { .. } => {
                    return PathOut::Unknown("match outside the proof fragment")
                }
                IrTerm::Return(v) => {
                    return match env.get(v) {
                        Some(Some(e)) => PathOut::Returns(vec![e.clone()]),
                        _ => PathOut::Unknown("return outside the proof fragment"),
                    };
                }
                IrTerm::Trap(_) => return PathOut::Traps,
            }
        }
    }

    fn merge(&self, a: PathOut, b: PathOut) -> PathOut {
        match (a, b) {
            (PathOut::Unknown(w), _) | (_, PathOut::Unknown(w)) => PathOut::Unknown(w),
            (PathOut::Returns(mut x), PathOut::Returns(y)) => {
                x.extend(y);
                PathOut::Returns(x)
            }
            (PathOut::Returns(x), PathOut::Traps) | (PathOut::Traps, PathOut::Returns(x)) => {
                PathOut::Returns(x)
            }
            (PathOut::Traps, PathOut::Traps) => PathOut::Traps,
        }
    }
}

/// Вердикт по одному контракту поверх IR-функции.
pub fn verdict_ir(f: &IrFunc, params: &[String], expected: &E) -> Verdict {
    let expected = match subst_params(expected, params) {
        Ok(e) => e,
        Err(why) => return Verdict::Unknown(why),
    };
    // параметры — символические переменные
    let mut env: BTreeMap<ValueId, Option<E>> = BTreeMap::new();
    for (i, pv) in f.param_values.iter().enumerate() {
        env.insert(*pv, Some(E::Var(params[i].clone())));
    }
    let mut exec = Exec {
        f,
        steps: 0,
        on_path: BTreeSet::new(),
    };
    let out = exec.run(0, env);
    judge(f, params, &expected, out)
}

fn judge(f: &IrFunc, params: &[String], expected: &E, out: PathOut) -> Verdict {
    match out {
        PathOut::Unknown(w) => Verdict::Unknown(w),
        PathOut::Traps => Verdict::Unknown("all paths trap in proof"),
        PathOut::Returns(actuals) => {
            let mut unknown = false;
            for actual in &actuals {
                if actual == expected {
                    continue;
                }
                for tuple in input_tuples(params.len()) {
                    let point: BTreeMap<String, i64> =
                        params.iter().cloned().zip(tuple.iter().copied()).collect();
                    // A symbolic return can belong to an infeasible branch for
                    // this tuple. Replay the function before claiming a witness.
                    if let (Some(a), Some(b)) = (concrete_return(f, &tuple), eval(expected, &point))
                    {
                        if a != b {
                            let witness = params
                                .iter()
                                .map(|n| format!("{n} = {}", point[n]))
                                .collect::<Vec<_>>()
                                .join(", ");
                            return Verdict::Violated(format!("{witness}: {a} != {b}"));
                        }
                    }
                }
                unknown = true;
            }
            if unknown {
                Verdict::Unknown("structurally different, no counterexample")
            } else {
                Verdict::Proven
            }
        }
    }
}

/// Conservative witness replay. Unsupported values remain opaque; only an
/// actual integer return on the chosen control-flow path can refute a contract.
fn concrete_return(f: &IrFunc, tuple: &[i64]) -> Option<i64> {
    if f.params.iter().any(|(_, ty)| *ty != crate::types::Ty::Int) {
        return None;
    }
    let mut env: BTreeMap<ValueId, Option<IrConst>> = f
        .param_values
        .iter()
        .copied()
        .zip(tuple.iter().map(|n| Some(IrConst::Int(*n))))
        .collect();
    let mut pc = 0usize;
    let mut from = None;
    for _ in 0..MAX_STEPS {
        let block = f.blocks.get(pc)?;
        if let Some(pred) = from {
            let incoming: Vec<_> = block
                .phis
                .iter()
                .map(|phi| {
                    let (_, v) = phi.incoming.iter().find(|(b, _)| *b == pred)?;
                    Some((phi.dst, env.get(v)?.clone()))
                })
                .collect::<Option<_>>()?;
            env.extend(incoming);
        }
        for instr in &block.instrs {
            let value = match instr {
                IrInstr::Const { val, .. } => Some(val.clone()),
                IrInstr::Bin { op, a, b, .. } => {
                    concrete_bin(*op, env.get(a)?.as_ref()?, env.get(b)?.as_ref()?)
                }
                IrInstr::Un { op, a, .. } => match (op, env.get(a)?.as_ref()?) {
                    (UnOp::Neg, IrConst::Int(n)) => Some(IrConst::Int(n.wrapping_neg())),
                    (UnOp::Not, IrConst::Bool(b)) => Some(IrConst::Bool(!b)),
                    _ => None,
                },
                _ => None,
            };
            if let Some(dst) = instr.dst() {
                env.insert(dst, value);
            }
        }
        from = Some(pc as BlockId);
        pc = match &block.term {
            IrTerm::Jump(target) => *target as usize,
            IrTerm::Branch {
                cond,
                then_b,
                else_b,
            } => match env.get(cond)?.as_ref()? {
                IrConst::Bool(true) => *then_b as usize,
                IrConst::Bool(false) => *else_b as usize,
                _ => return None,
            },
            IrTerm::Return(v) => match env.get(v)?.as_ref()? {
                IrConst::Int(n) => return Some(*n),
                _ => return None,
            },
            IrTerm::Match { .. } | IrTerm::Trap(_) => return None,
        };
    }
    None
}

fn concrete_bin(op: BinOp, a: &IrConst, b: &IrConst) -> Option<IrConst> {
    match (a, b) {
        (IrConst::Int(x), IrConst::Int(y)) => Some(match op {
            BinOp::Add => IrConst::Int(x.wrapping_add(*y)),
            BinOp::Sub => IrConst::Int(x.wrapping_sub(*y)),
            BinOp::Mul => IrConst::Int(x.wrapping_mul(*y)),
            BinOp::Eq => IrConst::Bool(x == y),
            BinOp::Ne => IrConst::Bool(x != y),
            BinOp::Lt => IrConst::Bool(x < y),
            BinOp::Le => IrConst::Bool(x <= y),
            BinOp::Gt => IrConst::Bool(x > y),
            BinOp::Ge => IrConst::Bool(x >= y),
            _ => return None,
        }),
        (IrConst::Bool(x), IrConst::Bool(y)) => Some(IrConst::Bool(match op {
            BinOp::Eq => x == y,
            BinOp::Ne => x != y,
            BinOp::And => *x && *y,
            BinOp::Or => *x || *y,
            _ => return None,
        })),
        _ => None,
    }
}

/// Верификация всех контрактов проекта поверх IR.
pub fn verify(ir: &IrProject, params_of: &dyn Fn(&str) -> Vec<String>) -> crate::ast::R<bool> {
    let mut all_proven = true;
    for (key, expected) in &ir.contracts {
        let f = ir.funcs.get(key).expect("contract target checked");
        let params = params_of(key);
        match verdict_ir(f, &params, expected) {
            Verdict::Proven => println!("PROVEN: {key}"),
            Verdict::Violated(w) => {
                all_proven = false;
                println!("VIOLATED: {key} (counterexample: {w})");
            }
            Verdict::Unknown(why) => {
                all_proven = false;
                println!("UNKNOWN: {key} ({why})");
            }
        }
    }
    println!(
        "{} contract(s); {} function(s) without contracts",
        ir.contracts.len(),
        ir.funcs.len() - 1 - ir.contracts.len()
    );
    Ok(all_proven)
}
