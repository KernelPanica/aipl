use crate::ast::{Project, E, R, S};
use std::collections::BTreeSet;

pub fn check(p: &Project) -> R<()> {
    for (key, f) in &p.funcs {
        let module = key.split('.').next().expect("function key has module");
        check_body(&f.body, &f.args, p, module, false)?;
    }
    check_body(&p.main, &[], p, "core", true)?;
    for (target, expected) in &p.contracts {
        let f = p
            .funcs
            .get(target)
            .expect("contract target checked at load");
        check_contract(expected, &f.args).map_err(|e| format!("contract {target}: {e}"))?;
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
        E::Bin(_, a, b) => {
            check_contract(a, args)?;
            check_contract(b, args)
        }
        E::Call(_, _) => Err("calls are not allowed in contracts".into()),
    }
}

fn check_body(stmts: &[S], args: &[String], p: &Project, module: &str, main: bool) -> R<()> {
    let mut vars: BTreeSet<String> = args.iter().cloned().collect();
    let mut returned = false;
    for s in stmts {
        if returned {
            return Err("unreachable statement".into());
        }
        match s {
            S::Let(n, e) => {
                check_expr(e, &vars, p, module)?;
                if !vars.insert(n.clone()) {
                    return Err(format!("duplicate variable {n}"));
                }
            }
            S::Set(n, e) => {
                if !vars.contains(n) {
                    return Err(format!("undeclared variable {n}"));
                }
                check_expr(e, &vars, p, module)?;
            }
            S::Ret(e) => {
                if main {
                    return Err("return in main".into());
                }
                check_expr(e, &vars, p, module)?;
                returned = true;
            }
            S::Print(e) => {
                if !main {
                    return Err("print only allowed in core".into());
                }
                check_expr(e, &vars, p, module)?;
            }
        }
    }
    if !main && !returned {
        return Err("missing return".into());
    }
    Ok(())
}

fn check_expr(e: &E, vars: &BTreeSet<String>, p: &Project, module: &str) -> R<()> {
    match e {
        E::Num(_) => Ok(()),
        E::Var(n) => {
            if vars.contains(n) {
                Ok(())
            } else {
                Err(format!("unknown variable {n}"))
            }
        }
        E::Bin(_, a, b) => {
            check_expr(a, vars, p, module)?;
            check_expr(b, vars, p, module)
        }
        E::Call(n, args) => {
            let key = if n.contains('.') {
                n.clone()
            } else {
                format!("{module}.{n}")
            };
            for a in args {
                check_expr(a, vars, p, module)?;
            }
            if key == "math.abs" {
                if !p.math.contains(module) {
                    return Err(format!("math access denied: {module}"));
                }
                if args.len() != 1 {
                    return Err("wrong argument count: math.abs".into());
                }
                return Ok(());
            }
            let target = p
                .funcs
                .get(&key)
                .ok_or(format!("unknown or unavailable function {key}"))?;
            let owner = key.split('.').next().expect("function key has module");
            if owner != module && (module != "core" || !p.uses.contains(owner)) {
                return Err(format!("module access denied: {module} -> {owner}"));
            }
            if args.len() != target.args.len() {
                return Err(format!("wrong argument count: {key}"));
            }
            Ok(())
        }
    }
}
