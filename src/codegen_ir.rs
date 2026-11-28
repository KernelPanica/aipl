use crate::ast::{BinOp, Project, UnOp};
use crate::ir::*;
use crate::types::Ty;

const PRELUDE: &str = r#"#![forbid(unsafe_code)]
#![allow(unused_mut, dead_code, unused_variables, unused_parens, non_camel_case_types)]
fn aipl_trap(msg: &str) -> ! {
    eprintln!("AIPL_RUNTIME_ERROR: {msg}");
    std::process::exit(3);
}
fn aipl_read<T>(v: &Option<T>) -> &T {
    match v {
        Some(x) => x,
        None => aipl_trap("ir value unset"),
    }
}
fn aipl_read_file(path: &str) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| e.to_string())
}
fn aipl_write_file(path: &str, content: &str) -> Result<i64, String> {
    std::fs::write(path, content).map(|_| 0).map_err(|e| e.to_string())
}
fn aipl_args() -> std::rc::Rc<Vec<String>> {
    std::rc::Rc::new(std::env::args().collect())
}
fn aipl_list_dir(path: &str) -> Result<std::rc::Rc<Vec<String>>, String> {
    let mut entries = Vec::new();
    for e in std::fs::read_dir(path).map_err(|e| e.to_string())? {
        let e = e.map_err(|e| e.to_string())?;
        entries.push(e.file_name().to_string_lossy().into_owned());
    }
    entries.sort();
    Ok(std::rc::Rc::new(entries))
}
fn aipl_run_process(program: &str, args: &[String], stdin_text: &str) -> std::rc::Rc<Vec<String>> {
    use std::io::Write;
    let child = std::process::Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => return std::rc::Rc::new(vec!["-1".into(), String::new(), e.to_string()]),
    };
    if let Some(mut pipe) = child.stdin.take() {
        let _ = pipe.write_all(stdin_text.as_bytes());
    }
    match child.wait_with_output() {
        Ok(o) => std::rc::Rc::new(vec![
            o.status.code().unwrap_or(-1).to_string(),
            String::from_utf8_lossy(&o.stdout).into_owned(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
        ]),
        Err(e) => std::rc::Rc::new(vec!["-1".into(), String::new(), e.to_string()]),
    }
}
"#;

fn fn_name(key: &str) -> String {
    let (module, f) = key.split_once('.').expect("function key has module");
    format!("f_{}_{}_{}", module.len(), module, f)
}

fn ty_name(canonical: &str) -> String {
    let (module, n) = canonical.split_once('.').expect("canonical type");
    format!("T_{}_{}_{}", module.len(), module, n)
}

/// Имена конструкторов, совпадающие с ключевыми словами Rust, экранируются.
fn ctor_name(name: &str) -> String {
    const RUST_KEYWORDS: &[&str] = &[
        "as", "break", "const", "continue", "crate", "else", "enum", "extern", "false", "fn",
        "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref",
        "return", "self", "Self", "static", "struct", "super", "trait", "true", "type", "unsafe",
        "use", "where", "while", "async", "await", "dyn", "abstract", "become", "box", "do",
        "final", "macro", "override", "priv", "typeof", "unsized", "virtual", "yield", "try",
    ];
    if RUST_KEYWORDS.contains(&name) {
        format!("_{name}")
    } else {
        name.to_string()
    }
}

fn rust_ty(t: &Ty) -> String {
    match t {
        Ty::Int => "i64".into(),
        Ty::Bool => "bool".into(),
        Ty::Str => "String".into(),
        Ty::Byte => "u8".into(),
        Ty::Array(x) => format!("std::rc::Rc<Vec<{}>>", rust_ty(x)),
        Ty::Named(n) => ty_name(n),
        Ty::Option_(x) => format!("Option<{}>", rust_ty(x)),
        Ty::Result_(a, e) => format!("Result<{}, {}>", rust_ty(a), rust_ty(e)),
        Ty::Var(_) => unreachable!("concrete types after inference"),
    }
}

fn var(v: ValueId) -> String {
    format!("v{v}")
}

fn binop(op: BinOp, x: String, y: String, str_add: bool) -> String {
    match op {
        BinOp::Add => {
            if str_add {
                format!("format!(\"{{}}{{}}\", {x}, {y})")
            } else {
                format!("({x}).wrapping_add({y})")
            }
        }
        BinOp::Sub => format!("({x}).wrapping_sub({y})"),
        BinOp::Mul => format!("({x}).wrapping_mul({y})"),
        BinOp::Div => format!("({x}).wrapping_div({y})"),
        BinOp::Mod => format!("({x}).wrapping_rem({y})"),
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

struct FnGen<'a> {
    f: &'a IrFunc,
    ir: &'a IrProject,
    p: &'a Project,
}

impl<'a> FnGen<'a> {
    // Immutable composite parameters already belong to the caller. SSA reads
    // borrow them directly; operations that require ownership clone explicitly.
    fn borrowed_param(&self, v: ValueId) -> Option<&str> {
        self.f
            .param_values
            .iter()
            .position(|id| *id == v)
            .and_then(|i| (!self.f.params[i].1.is_scalar()).then_some(self.f.params[i].0.as_str()))
    }

    fn borrow(&self, v: ValueId) -> String {
        match self.borrowed_param(v) {
            Some(name) => format!("a_{name}"),
            None => format!("aipl_read(&{})", var(v)),
        }
    }

    fn read(&self, v: ValueId) -> String {
        format!("(*{}).clone()", self.borrow(v))
    }

    fn instr(&self, i: &IrInstr) -> String {
        match i {
            IrInstr::Const { dst, val, .. } => {
                let v = match val {
                    IrConst::Int(n) => format!("{n}i64"),
                    IrConst::Bool(b) => format!("{b}"),
                    IrConst::Str(s) => format!("String::from({s:?})"),
                    IrConst::Byte(b) => format!("{b}u8"),
                };
                format!("{} = Some({v});", var(*dst))
            }
            IrInstr::Bin { dst, op, a, b } => {
                let str_add = *op == BinOp::Add && self.f.value_types[a] == Ty::Str;
                format!(
                    "{} = Some({});",
                    var(*dst),
                    binop(
                        *op,
                        if str_add || matches!(op, BinOp::Eq | BinOp::Ne) {
                            self.borrow(*a)
                        } else {
                            self.read(*a)
                        },
                        if str_add || matches!(op, BinOp::Eq | BinOp::Ne) {
                            self.borrow(*b)
                        } else {
                            self.read(*b)
                        },
                        str_add
                    )
                )
            }
            IrInstr::Un { dst, op, a } => {
                let code = match op {
                    UnOp::Neg => format!("({}).wrapping_neg()", self.read(*a)),
                    UnOp::Not => format!("!({})", self.read(*a)),
                };
                format!("{} = Some({code});", var(*dst))
            }
            IrInstr::Call {
                dst, func, args, ..
            } => {
                let rendered: Vec<String> = match func.as_str() {
                    "to_string" | "read_file" | "write_file" | "list_dir" | "run_process" => {
                        args.iter().map(|a| self.borrow(*a)).collect()
                    }
                    "char" | "int" | "byte" | "math.abs" | "range" | "args" | "exit" => {
                        args.iter().map(|a| self.read(*a)).collect()
                    }
                    _ => {
                        let target = self.ir.funcs.get(func).expect("validated call");
                        args.iter()
                            .enumerate()
                            .map(|(i, a)| {
                                if !target.params[i].1.is_scalar() {
                                    self.borrow(*a)
                                } else {
                                    self.read(*a)
                                }
                            })
                            .collect()
                    }
                };
                let code = match func.as_str() {
                    "char" => format!("String::from(({} as u8) as char)", rendered[0]),
                    "to_string" => format!("format!(\"{{}}\", {})", rendered[0]),
                    "int" => format!("({}) as i64", rendered[0]),
                    "byte" => format!("({}) as u8", rendered[0]),
                    "range" => format!(
                        "{{ let mut v: Vec<i64> = Vec::new(); let mut i: i64 = {}; while i < {} {{ v.push(i); i = i.wrapping_add(1); }} std::rc::Rc::new(v) }}",
                        rendered[0], rendered[1]
                    ),
                    "read_file" => format!("aipl_read_file({})", rendered[0]),
                    "write_file" => format!("aipl_write_file({}, {})", rendered[0], rendered[1]),
                    "math.abs" => format!("({}).wrapping_abs()", rendered[0]),
                    "args" => "aipl_args()".to_string(),
                    "exit" => format!("std::process::exit({} as i32)", rendered[0]),
                    "list_dir" => format!("aipl_list_dir({})", rendered[0]),
                    "run_process" => format!(
                        "aipl_run_process({}, {}, {})",
                        rendered[0], rendered[1], rendered[2]
                    ),
                    _ => format!("{}({})", fn_name(func), rendered.join(", ")),
                };
                format!("{} = Some({code});", var(*dst))
            }
            IrInstr::Len { dst, arg } => {
                format!(
                    "{} = Some(({}).len() as i64);",
                    var(*dst),
                    self.borrow(*arg)
                )
            }
            IrInstr::ArrayLit { dst, items, .. } => {
                let inner = items
                    .iter()
                    .map(|i| self.read(*i))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("{} = Some(std::rc::Rc::new(vec![{inner}]));", var(*dst))
            }
            IrInstr::StructLit { dst, ty, fields } => {
                let inner = fields
                    .iter()
                    .map(|(n, v)| format!("{n}: {}", self.read(*v)))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("{} = Some({} {{ {inner} }});", var(*dst), ty_name(ty))
            }
            IrInstr::VariantLit {
                dst,
                ty,
                ctor,
                args,
            } => {
                let inner = args
                    .iter()
                    .map(|a| self.read(*a))
                    .collect::<Vec<_>>()
                    .join(", ");
                let code = match ty.as_str() {
                    "option" => {
                        if ctor == "some" {
                            format!("Some({inner})")
                        } else {
                            "None".into()
                        }
                    }
                    "result" => {
                        if ctor == "ok" {
                            format!("Ok({inner})")
                        } else {
                            format!("Err({inner})")
                        }
                    }
                    _ => {
                        if args.is_empty() {
                            format!("{}::{}", ty_name(ty), ctor_name(ctor))
                        } else {
                            format!("{}::{}({inner})", ty_name(ty), ctor_name(ctor))
                        }
                    }
                };
                format!("{} = Some({code});", var(*dst))
            }
            IrInstr::Index { dst, base, idx } => {
                let code = match &self.f.value_types[base] {
                    Ty::Str => format!(
                        "({}).as_bytes()[({}) as usize]",
                        self.borrow(*base),
                        self.read(*idx)
                    ),
                    Ty::Array(_) => format!(
                        "({})[({}) as usize].clone()",
                        self.borrow(*base),
                        self.read(*idx)
                    ),
                    _ => unreachable!("validated index"),
                };
                format!("{} = Some({code});", var(*dst))
            }
            IrInstr::Field { dst, base, name } => {
                let ty = &self.f.value_types[dst];
                let code = if ty.is_scalar() {
                    format!("({}).{name}", self.borrow(*base))
                } else {
                    format!("({}).{name}.clone()", self.borrow(*base))
                };
                format!("{} = Some({code});", var(*dst))
            }
            IrInstr::IndexSet {
                dst,
                base,
                idx,
                val,
            } => {
                format!(
                    "{} = Some({{ let mut tmp = {}; std::rc::Rc::make_mut(&mut tmp)[({}) as usize] = {}; tmp }});",
                    var(*dst),
                    self.read(*base),
                    self.read(*idx),
                    self.read(*val)
                )
            }
            IrInstr::FieldSet {
                dst,
                base,
                name,
                val,
            } => {
                format!(
                    "{} = Some({{ let mut tmp = {}; tmp.{name} = {}; tmp }});",
                    var(*dst),
                    self.read(*base),
                    self.read(*val)
                )
            }
            IrInstr::PushVal { dst, base, val } => {
                format!(
                    "{} = Some({{ let mut tmp = {}; std::rc::Rc::make_mut(&mut tmp).push({}); tmp }});",
                    var(*dst),
                    self.read(*base),
                    self.read(*val)
                )
            }
            IrInstr::Extract {
                dst,
                scrut,
                ctor,
                idx,
            } => {
                let st = &self.f.value_types[scrut];
                let pattern = |binds: &str| match st {
                    Ty::Named(c) => format!("{}::{}({binds})", ty_name(c), ctor_name(ctor)),
                    Ty::Option_(_) => {
                        if ctor == "some" {
                            format!("Some({binds})")
                        } else {
                            "None".into()
                        }
                    }
                    Ty::Result_(_, _) => {
                        if ctor == "ok" {
                            format!("Ok({binds})")
                        } else {
                            format!("Err({binds})")
                        }
                    }
                    _ => unreachable!("validated extract"),
                };
                let arity = match st {
                    Ty::Named(c) => self.p.variants[c]
                        .ctors
                        .iter()
                        .find(|(n, _)| n == ctor)
                        .expect("validated ctor")
                        .1
                        .len(),
                    _ => 1,
                };
                let binds: Vec<String> = (0..arity).map(|i| format!("__e{i}")).collect();
                let binds_s = binds.join(", ");
                let sel = format!("__e{idx}");
                format!(
                    "{} = Some(match {} {{ {} => (*{sel}).clone(), _ => aipl_trap(\"ir extract mismatch\") }});",
                    var(*dst),
                    self.borrow(*scrut),
                    pattern(&binds_s)
                )
            }
            IrInstr::Print { arg } => format!("println!(\"{{}}\", {});", self.borrow(*arg)),
        }
    }

    fn phi_moves(&self, from: BlockId, to: BlockId) -> String {
        let mut out = String::new();
        let block = &self.f.blocks[to as usize];
        if block.phis.is_empty() {
            return out;
        }
        let mut temps = Vec::new();
        for (i, phi) in block.phis.iter().enumerate() {
            let (_, v) = phi
                .incoming
                .iter()
                .find(|(b, _)| *b == from)
                .expect("validated phi incoming");
            temps.push(format!("let __pm{i} = {};", self.read(*v)));
        }
        for (i, phi) in block.phis.iter().enumerate() {
            temps.push(format!("{} = Some(__pm{i});", var(phi.dst)));
        }
        out += &temps.join(" ");
        out
    }

    fn term(&self, bid: BlockId, t: &IrTerm) -> String {
        match t {
            IrTerm::Jump(to) => {
                let moves = self.phi_moves(bid, *to);
                format!("{moves} pc = {to};")
            }
            IrTerm::Branch {
                cond,
                then_b,
                else_b,
            } => {
                let tm = self.phi_moves(bid, *then_b);
                let em = self.phi_moves(bid, *else_b);
                format!(
                    "if {} {{ {tm} pc = {then_b}; }} else {{ {em} pc = {else_b}; }}",
                    self.read(*cond)
                )
            }
            IrTerm::Match {
                scrut,
                arms,
                default,
            } => {
                let st = &self.f.value_types[scrut];
                let mut out = format!("match {} {{", self.borrow(*scrut));
                for (ctor, to) in arms {
                    let binds = self.ctor_binds(st, ctor);
                    let moves = self.phi_moves(bid, *to);
                    out += &format!("{binds} => {{ {moves} pc = {to}; }} ");
                }
                if let Some(d) = default {
                    let moves = self.phi_moves(bid, *d);
                    out += &format!("_ => {{ {moves} pc = {d}; }} ");
                }
                out += "}";
                out
            }
            IrTerm::Return(v) => format!("return {};", self.read(*v)),
            IrTerm::Trap(msg) => format!("aipl_trap({msg:?});"),
        }
    }

    fn ctor_binds(&self, st: &Ty, ctor: &str) -> String {
        match st {
            Ty::Named(c) => {
                let arity = self.p.variants[c]
                    .ctors
                    .iter()
                    .find(|(n, _)| n == ctor)
                    .expect("validated ctor")
                    .1
                    .len();
                if arity == 0 {
                    format!("{}::{}", ty_name(c), ctor_name(ctor))
                } else {
                    format!("{}::{}(..)", ty_name(c), ctor_name(ctor))
                }
            }
            Ty::Option_(_) => {
                if ctor == "some" {
                    "Some(_)".into()
                } else {
                    "None".into()
                }
            }
            Ty::Result_(_, _) => {
                if ctor == "ok" {
                    "Ok(_)".into()
                } else {
                    "Err(_)".into()
                }
            }
            _ => unreachable!("validated match"),
        }
    }
}

pub fn generate_ir(p: &Project, ir: &IrProject) -> String {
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
                    ctor_name(n)
                } else {
                    let ps = payloads
                        .iter()
                        .map(|t| rust_ty(&Ty::from_ast(t)))
                        .collect::<Vec<_>>()
                        .join(", ");
                    format!("{}({ps})", ctor_name(n))
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        out += &format!(
            "#[derive(Clone, Debug, PartialEq)]\npub enum {} {{ {ctors} }}\n",
            ty_name(key)
        );
    }
    for (key, f) in &ir.funcs {
        out += &gen_fn(key, f, ir, p);
    }
    out += "fn main() {\n";
    out += &format!(
        "    let __r = {}();\n    if __r != 0 {{ std::process::exit(__r as i32); }}\n",
        fn_name("core.main")
    );
    out += "}\n";
    out
}

fn gen_fn(key: &str, f: &IrFunc, ir: &IrProject, p: &Project) -> String {
    let g = FnGen { f, ir, p };
    let args = f
        .params
        .iter()
        .map(|(n, t)| {
            if t.is_scalar() {
                format!("a_{n}: {}", rust_ty(t))
            } else {
                format!("a_{n}: &{}", rust_ty(t))
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    let mut out = format!("fn {}({args}) -> {} {{\n", fn_name(key), rust_ty(&f.ret));
    // объявления SSA-значений
    for (v, t) in &f.value_types {
        if g.borrowed_param(*v).is_some() {
            continue;
        }
        out += &format!("let mut {}: Option<{}> = None;\n", var(*v), rust_ty(t));
    }
    for (i, pv) in f.param_values.iter().enumerate() {
        let (_, t) = &f.params[i];
        if !t.is_scalar() {
            continue;
        }
        let init = format!("a_{}", f.params[i].0);
        out += &format!("{} = Some({init});\n", var(*pv));
    }
    out += "let mut pc: usize = 0;\nloop {\n    match pc {\n";
    for (bid, block) in f.blocks.iter().enumerate() {
        out += &format!("        {bid} => {{\n");
        for instr in &block.instrs {
            out += &format!("            {}\n", g.instr(instr));
        }
        out += &format!("            {}\n", g.term(bid as BlockId, &block.term));
        out += "        }\n";
    }
    out += "        _ => aipl_trap(\"invalid pc\"),\n    }\n}\n}\n";
    out
}
