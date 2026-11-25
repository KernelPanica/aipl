use crate::ast::{BinOp, Project, UnOp, E, F, R, S};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Proven,
    Violated(String),
    Unknown(&'static str),
}

fn subst(e: &E, vars: &BTreeMap<String, E>) -> Result<E, &'static str> {
    match e {
        E::Num(_) | E::Bool(_) | E::Str(_) => Ok(e.clone()),
        E::Var(n) => vars.get(n).cloned().ok_or("unknown symbolic variable"),
        E::Un(UnOp::Neg, x) => Ok(E::Un(UnOp::Neg, Box::new(subst(x, vars)?))),
        E::Bin(op, a, b) => {
            if !matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul) {
                return Err("operator outside the proof fragment");
            }
            Ok(E::Bin(
                *op,
                Box::new(subst(a, vars)?),
                Box::new(subst(b, vars)?),
            ))
        }
        _ => Err("construct outside the proof fragment"),
    }
}

fn eval(e: &E, vars: &BTreeMap<String, i64>) -> R<i64> {
    match e {
        E::Num(n) => Ok(*n),
        E::Var(n) => vars.get(n).copied().ok_or(format!("unknown variable {n}")),
        E::Un(UnOp::Neg, x) => Ok(eval(x, vars)?.wrapping_neg()),
        E::Bin(op, a, b) => {
            let (x, y) = (eval(a, vars)?, eval(b, vars)?);
            match op {
                BinOp::Add => Ok(x.wrapping_add(y)),
                BinOp::Sub => Ok(x.wrapping_sub(y)),
                BinOp::Mul => Ok(x.wrapping_mul(y)),
                _ => Err("operator outside evaluation".into()),
            }
        }
        _ => Err("construct outside evaluation".into()),
    }
}

fn symbolic_return(f: &F) -> Result<E, &'static str> {
    let mut vars: BTreeMap<String, E> = f
        .args
        .iter()
        .map(|n| (n.clone(), E::Var(n.clone())))
        .collect();
    for s in &f.body {
        match s {
            S::Let(n, _, e) | S::Set(crate::ast::Target::Var(n), e) => {
                let v = subst(e, &vars)?;
                vars.insert(n.clone(), v);
            }
            S::Ret(e) => return subst(e, &vars),
            S::Print(_) => return Err("effect in proof"),
            _ => return Err("control flow outside the proof fragment"),
        }
    }
    Err("missing return")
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

pub fn verdict(f: &F, expected: &E) -> Verdict {
    let initial: BTreeMap<String, E> = f
        .args
        .iter()
        .map(|n| (n.clone(), E::Var(n.clone())))
        .collect();
    let actual = match symbolic_return(f) {
        Ok(e) => e,
        Err(why) => return Verdict::Unknown(why),
    };
    let expected = match subst(expected, &initial) {
        Ok(e) => e,
        Err(why) => return Verdict::Unknown(why),
    };
    if actual == expected {
        return Verdict::Proven;
    }
    for tuple in input_tuples(f.args.len()) {
        let point: BTreeMap<String, i64> = f.args.iter().cloned().zip(tuple).collect();
        if let (Ok(a), Ok(b)) = (eval(&actual, &point), eval(&expected, &point)) {
            if a != b {
                let witness = f
                    .args
                    .iter()
                    .map(|n| format!("{n} = {}", point[n]))
                    .collect::<Vec<_>>()
                    .join(", ");
                return Verdict::Violated(format!("{witness}: {a} != {b}"));
            }
        }
    }
    Verdict::Unknown("structurally different, no counterexample")
}

pub fn verify(p: &Project) -> R<bool> {
    let mut all_proven = true;
    for (key, expected) in &p.contracts {
        let f = p.funcs.get(key).expect("contract target checked at load");
        match verdict(f, expected) {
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
        p.contracts.len(),
        p.funcs.len() - p.contracts.len()
    );
    Ok(all_proven)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::T;

    fn func(args: &[&str], body: Vec<S>) -> F {
        F {
            args: args.iter().map(|s| s.to_string()).collect(),
            body,
        }
    }

    fn add_fn() -> F {
        func(
            &["a", "b"],
            vec![
                S::Let("value".into(), T::Int, E::Var("a".into())),
                S::Set(
                    crate::ast::Target::Var("value".into()),
                    E::Bin(
                        BinOp::Add,
                        Box::new(E::Var("value".into())),
                        Box::new(E::Var("b".into())),
                    ),
                ),
                S::Ret(E::Var("value".into())),
            ],
        )
    }

    fn add_expr() -> E {
        E::Bin(
            BinOp::Add,
            Box::new(E::Var("a".into())),
            Box::new(E::Var("b".into())),
        )
    }

    #[test]
    fn proven_structural_equality() {
        assert_eq!(verdict(&add_fn(), &add_expr()), Verdict::Proven);
    }

    #[test]
    fn violated_with_counterexample() {
        let expected = E::Bin(
            BinOp::Sub,
            Box::new(E::Var("a".into())),
            Box::new(E::Var("b".into())),
        );
        match verdict(&add_fn(), &expected) {
            Verdict::Violated(w) => assert!(w.contains("!="), "witness: {w}"),
            other => panic!("expected Violated, got {other:?}"),
        }
    }

    #[test]
    fn unknown_commuted_contract_is_not_violated() {
        let expected = E::Bin(
            BinOp::Add,
            Box::new(E::Var("b".into())),
            Box::new(E::Var("a".into())),
        );
        assert_eq!(
            verdict(&add_fn(), &expected),
            Verdict::Unknown("structurally different, no counterexample")
        );
    }

    #[test]
    fn unknown_calls_outside_fragment() {
        let f = func(
            &["a"],
            vec![S::Ret(E::Call("math.abs".into(), vec![E::Var("a".into())]))],
        );
        assert_eq!(
            verdict(&f, &E::Var("a".into())),
            Verdict::Unknown("construct outside the proof fragment")
        );
    }

    #[test]
    fn unknown_control_flow() {
        let f = func(
            &["a"],
            vec![S::If(
                E::Bool(true),
                vec![S::Ret(E::Var("a".into()))],
                vec![S::Ret(E::Num(0))],
            )],
        );
        assert_eq!(
            verdict(&f, &E::Var("a".into())),
            Verdict::Unknown("control flow outside the proof fragment")
        );
    }
}
