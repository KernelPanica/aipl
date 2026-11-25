use crate::ast::{Project, E, R, S};

fn rust_name(s: &str) -> String {
    format!("a_{s}")
}

fn fn_name(key: &str) -> String {
    let (module, f) = key.split_once('.').expect("function key has module");
    format!("f_{}_{}_{}", module.len(), module, f)
}

fn emit(e: &E, module: &str) -> String {
    match e {
        E::Num(n) => format!("{n}i64"),
        E::Var(n) => rust_name(n),
        E::Bin(op, a, b) => {
            let method = match op {
                '+' => "wrapping_add",
                '-' => "wrapping_sub",
                '*' => "wrapping_mul",
                _ => unreachable!("parser only produces + - *"),
            };
            format!("({}).{method}({})", emit(a, module), emit(b, module))
        }
        E::Call(n, args) => {
            let key = if n.contains('.') {
                n.clone()
            } else {
                format!("{module}.{n}")
            };
            let rendered = args
                .iter()
                .map(|a| emit(a, module))
                .collect::<Vec<_>>()
                .join(", ");
            if key == "math.abs" {
                format!("({rendered}).wrapping_abs()")
            } else {
                format!("{}({rendered})", fn_name(&key))
            }
        }
    }
}

fn body(stmts: &[S], module: &str, main: bool) -> R<String> {
    let mut out = String::new();
    for s in stmts {
        match s {
            S::Let(n, e) => {
                out += &format!("let mut {}: i64 = {};\n", rust_name(n), emit(e, module))
            }
            S::Set(n, e) => out += &format!("{} = {};\n", rust_name(n), emit(e, module)),
            S::Ret(e) => {
                if main {
                    return Err("return in main".into());
                }
                out += &format!("return {};\n", emit(e, module));
            }
            S::Print(e) => out += &format!("println!(\"{{}}\", {});\n", emit(e, module)),
        }
    }
    Ok(out)
}

pub fn generate(p: &Project) -> R<String> {
    let mut out = String::from(
        "#![forbid(unsafe_code)]\n#![allow(unused_mut, dead_code, unused_variables)]\n",
    );
    for (key, f) in &p.funcs {
        let module = key.split('.').next().expect("function key has module");
        let args = f
            .args
            .iter()
            .map(|n| format!("mut {}: i64", rust_name(n)))
            .collect::<Vec<_>>()
            .join(", ");
        out += &format!(
            "fn {}({args}) -> i64 {{\n{}\n}}\n",
            fn_name(key),
            body(&f.body, module, false)?
        );
    }
    out += &format!("fn main() {{\n{}\n}}\n", body(&p.main, "core", true)?);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser;
    use std::path::Path;

    #[test]
    fn demo_generates_wrapping_ops() {
        let p = parser::load(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("examples/demo")
                .as_path(),
        )
        .expect("demo loads");
        crate::semantic::check(&p).expect("demo checks");
        let code = generate(&p).expect("demo generates");
        assert!(code.contains("#![forbid(unsafe_code)]"));
        assert!(code.contains("wrapping_add"));
        assert!(code.contains("wrapping_abs"));
    }
}
