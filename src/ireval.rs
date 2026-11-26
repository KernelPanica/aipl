use crate::ast::{BinOp, Project, UnOp};
use crate::ir::*;
use std::collections::HashMap;
use std::path::Path;

#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Int(i64),
    Bool(bool),
    Str(String),
    Byte(u8),
    Arr(Vec<Val>),
    Struct(String, Vec<(String, Val)>),
    Variant(String, String, Vec<Val>),
}

impl Val {
    fn display(&self) -> String {
        match self {
            Val::Int(n) => n.to_string(),
            Val::Bool(b) => b.to_string(),
            Val::Str(s) => s.clone(),
            Val::Byte(b) => b.to_string(),
            other => format!("{other:?}"),
        }
    }
}

pub type Trap = String;

pub struct Outcome {
    pub stdout: Vec<String>,
    pub result: Result<i64, Trap>,
}

struct Frame {
    env: HashMap<ValueId, Val>,
}

struct Interp<'a> {
    #[allow(dead_code)]
    src: &'a Project,
    ir: &'a IrProject,
    cwd: &'a Path,
    stdout: Vec<String>,
}

impl<'a> Interp<'a> {
    fn run_fn(&mut self, name: &str, args: Vec<Val>) -> Result<Val, Trap> {
        let f = self
            .ir
            .funcs
            .get(name)
            .ok_or(format!("unknown function {name}"))?;
        let mut frame = Frame {
            env: HashMap::new(),
        };
        for (i, pv) in f.param_values.iter().enumerate() {
            frame.env.insert(*pv, args[i].clone());
        }
        let mut pc: usize = 0;
        let mut from: Option<usize> = None;
        loop {
            let block = &f.blocks[pc];
            // phi-перемещения на ребре входа
            if let Some(pred) = from {
                for phi in &block.phis {
                    let (_, v) = phi
                        .incoming
                        .iter()
                        .find(|(b, _)| *b as usize == pred)
                        .ok_or("phi incoming missing")?;
                    let val = frame
                        .env
                        .get(v)
                        .cloned()
                        .ok_or("phi input unset".to_string())?;
                    frame.env.insert(phi.dst, val);
                }
            }
            for instr in &block.instrs {
                self.exec(f, &mut frame, instr)?;
            }
            match &block.term {
                IrTerm::Jump(t) => {
                    from = Some(pc);
                    pc = *t as usize;
                }
                IrTerm::Branch {
                    cond,
                    then_b,
                    else_b,
                } => {
                    let c = self.get(&frame, *cond)?;
                    from = Some(pc);
                    pc = if c == Val::Bool(true) {
                        *then_b as usize
                    } else {
                        *else_b as usize
                    };
                }
                IrTerm::Match {
                    scrut,
                    arms,
                    default,
                } => {
                    let s = self.get(&frame, *scrut)?;
                    let ctor = match &s {
                        Val::Variant(_, c, _) => c.clone(),
                        other => return Err(format!("match on non-variant {other:?}")),
                    };
                    let target = arms
                        .iter()
                        .find(|(c, _)| c == &ctor)
                        .map(|(_, b)| *b)
                        .or(*default)
                        .ok_or("match arm missing")?;
                    from = Some(pc);
                    pc = target as usize;
                }
                IrTerm::Return(v) => return self.get(&frame, *v),
                IrTerm::Trap(msg) => return Err(msg.clone()),
            }
        }
    }

    fn get(&self, frame: &Frame, v: ValueId) -> Result<Val, Trap> {
        frame
            .env
            .get(&v)
            .cloned()
            .ok_or("ir value unset".to_string())
    }

    fn exec(&mut self, f: &IrFunc, frame: &mut Frame, i: &IrInstr) -> Result<(), Trap> {
        match i {
            IrInstr::Const { dst, val, .. } => {
                let v = match val {
                    IrConst::Int(n) => Val::Int(*n),
                    IrConst::Bool(b) => Val::Bool(*b),
                    IrConst::Str(s) => Val::Str(s.clone()),
                    IrConst::Byte(b) => Val::Byte(*b),
                };
                frame.env.insert(*dst, v);
            }
            IrInstr::Bin { dst, op, a, b } => {
                let (x, y) = (self.get(frame, *a)?, self.get(frame, *b)?);
                let v = self.bin(*op, x, y)?;
                frame.env.insert(*dst, v);
            }
            IrInstr::Un { dst, op, a } => {
                let x = self.get(frame, *a)?;
                let v = match (op, x) {
                    (UnOp::Neg, Val::Int(n)) => Val::Int(n.wrapping_neg()),
                    (UnOp::Not, Val::Bool(b)) => Val::Bool(!b),
                    other => return Err(format!("bad unary {other:?}")),
                };
                frame.env.insert(*dst, v);
            }
            IrInstr::Call {
                dst, func, args, ..
            } => {
                let mut vals = Vec::new();
                for a in args {
                    vals.push(self.get(frame, *a)?);
                }
                let v = self.call(f, func, vals)?;
                frame.env.insert(*dst, v);
            }
            IrInstr::Len { dst, arg } => {
                let a = self.get(frame, *arg)?;
                let n = match &a {
                    Val::Str(s) => s.len(),
                    Val::Arr(v) => v.len(),
                    other => return Err(format!("len on {other:?}")),
                };
                frame.env.insert(*dst, Val::Int(n as i64));
            }
            IrInstr::ArrayLit { dst, items, .. } => {
                let mut vals = Vec::new();
                for i in items {
                    vals.push(self.get(frame, *i)?);
                }
                frame.env.insert(*dst, Val::Arr(vals));
            }
            IrInstr::StructLit { dst, ty, fields } => {
                let mut fs = Vec::new();
                for (n, v) in fields {
                    fs.push((n.clone(), self.get(frame, *v)?));
                }
                frame.env.insert(*dst, Val::Struct(ty.clone(), fs));
            }
            IrInstr::VariantLit {
                dst,
                ty,
                ctor,
                args,
            } => {
                let mut vals = Vec::new();
                for a in args {
                    vals.push(self.get(frame, *a)?);
                }
                frame
                    .env
                    .insert(*dst, Val::Variant(ty.clone(), ctor.clone(), vals));
            }
            IrInstr::Index { dst, base, idx } => {
                let b = self.get(frame, *base)?;
                let i = self.get(frame, *idx)?;
                let i = match i {
                    Val::Int(n) => n,
                    other => return Err(format!("index not int {other:?}")),
                };
                let v = match &b {
                    Val::Str(s) => {
                        if i < 0 || i as usize >= s.len() {
                            return Err("index out of bounds".into());
                        }
                        Val::Byte(s.as_bytes()[i as usize])
                    }
                    Val::Arr(v) => {
                        if i < 0 || i as usize >= v.len() {
                            return Err("index out of bounds".into());
                        }
                        v[i as usize].clone()
                    }
                    other => return Err(format!("index on {other:?}")),
                };
                frame.env.insert(*dst, v);
            }
            IrInstr::Field { dst, base, name } => {
                let b = self.get(frame, *base)?;
                match &b {
                    Val::Struct(_, fields) => {
                        let (_, v) = fields
                            .iter()
                            .find(|(n, _)| n == name)
                            .ok_or(format!("unknown field {name}"))?;
                        frame.env.insert(*dst, v.clone());
                    }
                    other => return Err(format!("field on {other:?}")),
                }
            }
            IrInstr::IndexSet {
                dst,
                base,
                idx,
                val,
            } => {
                let mut b = self.get(frame, *base)?;
                let i = self.get(frame, *idx)?;
                let val = self.get(frame, *val)?;
                let i = match i {
                    Val::Int(n) => n,
                    other => return Err(format!("index not int {other:?}")),
                };
                match &mut b {
                    Val::Arr(v) => {
                        if i < 0 || i as usize >= v.len() {
                            return Err("index out of bounds".into());
                        }
                        v[i as usize] = val;
                    }
                    other => return Err(format!("indexset on {other:?}")),
                }
                frame.env.insert(*dst, b);
            }
            IrInstr::FieldSet {
                dst,
                base,
                name,
                val,
            } => {
                let mut b = self.get(frame, *base)?;
                let val = self.get(frame, *val)?;
                match &mut b {
                    Val::Struct(_, fields) => {
                        let (_, slot) = fields
                            .iter_mut()
                            .find(|(n, _)| n == name)
                            .ok_or(format!("unknown field {name}"))?;
                        *slot = val;
                    }
                    other => return Err(format!("fieldset on {other:?}")),
                }
                frame.env.insert(*dst, b);
            }
            IrInstr::PushVal { dst, base, val } => {
                let mut b = self.get(frame, *base)?;
                let val = self.get(frame, *val)?;
                match &mut b {
                    Val::Arr(v) => v.push(val),
                    other => return Err(format!("push on {other:?}")),
                }
                frame.env.insert(*dst, b);
            }
            IrInstr::Extract {
                dst,
                scrut,
                ctor,
                idx,
            } => {
                let s = self.get(frame, *scrut)?;
                match &s {
                    Val::Variant(_, c, vals) => {
                        if c != ctor {
                            return Err("ir extract mismatch".into());
                        }
                        frame
                            .env
                            .insert(*dst, vals.get(*idx).cloned().ok_or("extract index")?);
                    }
                    other => return Err(format!("extract on {other:?}")),
                }
            }
            IrInstr::Print { arg } => {
                let v = self.get(frame, *arg)?;
                self.stdout.push(v.display());
            }
        }
        Ok(())
    }

    fn bin(&self, op: BinOp, x: Val, y: Val) -> Result<Val, Trap> {
        Ok(match (op, &x, &y) {
            (BinOp::Add, Val::Int(a), Val::Int(b)) => Val::Int(a.wrapping_add(*b)),
            (BinOp::Add, Val::Str(a), Val::Str(b)) => Val::Str(format!("{a}{b}")),
            (BinOp::Sub, Val::Int(a), Val::Int(b)) => Val::Int(a.wrapping_sub(*b)),
            (BinOp::Mul, Val::Int(a), Val::Int(b)) => Val::Int(a.wrapping_mul(*b)),
            (BinOp::Div, Val::Int(a), Val::Int(b)) => {
                if *b == 0 {
                    return Err("division by zero".into());
                }
                Val::Int(a.wrapping_div(*b))
            }
            (BinOp::Mod, Val::Int(a), Val::Int(b)) => {
                if *b == 0 {
                    return Err("remainder by zero".into());
                }
                Val::Int(a.wrapping_rem(*b))
            }
            (BinOp::Eq, a, b) => Val::Bool(a == b),
            (BinOp::Ne, a, b) => Val::Bool(a != b),
            (BinOp::Lt, Val::Int(a), Val::Int(b)) => Val::Bool(a < b),
            (BinOp::Le, Val::Int(a), Val::Int(b)) => Val::Bool(a <= b),
            (BinOp::Gt, Val::Int(a), Val::Int(b)) => Val::Bool(a > b),
            (BinOp::Ge, Val::Int(a), Val::Int(b)) => Val::Bool(a >= b),
            (BinOp::Lt, Val::Byte(a), Val::Byte(b)) => Val::Bool(a < b),
            (BinOp::Le, Val::Byte(a), Val::Byte(b)) => Val::Bool(a <= b),
            (BinOp::Gt, Val::Byte(a), Val::Byte(b)) => Val::Bool(a > b),
            (BinOp::Ge, Val::Byte(a), Val::Byte(b)) => Val::Bool(a >= b),
            (BinOp::And, Val::Bool(a), Val::Bool(b)) => Val::Bool(*a && *b),
            (BinOp::Or, Val::Bool(a), Val::Bool(b)) => Val::Bool(*a || *b),
            _ => return Err(format!("bad operands {op:?} {x:?} {y:?}")),
        })
    }

    fn call(&mut self, _f: &IrFunc, func: &str, args: Vec<Val>) -> Result<Val, Trap> {
        match func {
            "char" => {
                let n = match &args[0] {
                    Val::Int(n) => *n as u8,
                    Val::Byte(b) => *b,
                    other => return Err(format!("char on {other:?}")),
                };
                Ok(Val::Str((n as char).to_string()))
            }
            "to_string" => Ok(Val::Str(args[0].display())),
            "int" => match &args[0] {
                Val::Byte(b) => Ok(Val::Int(*b as i64)),
                other => Err(format!("int on {other:?}")),
            },
            "byte" => match &args[0] {
                Val::Int(n) => Ok(Val::Byte(*n as u8)),
                other => Err(format!("byte on {other:?}")),
            },
            "range" => {
                let (a, b) = match (&args[0], &args[1]) {
                    (Val::Int(a), Val::Int(b)) => (*a, *b),
                    other => return Err(format!("range on {other:?}")),
                };
                let mut v = Vec::new();
                let mut i = a;
                while i < b {
                    v.push(Val::Int(i));
                    i = i.wrapping_add(1);
                }
                Ok(Val::Arr(v))
            }
            "read_file" => {
                let path = match &args[0] {
                    Val::Str(s) => s.clone(),
                    other => return Err(format!("read_file on {other:?}")),
                };
                match std::fs::read_to_string(self.cwd.join(&path)) {
                    Ok(content) => Ok(Val::Variant(
                        "result".into(),
                        "ok".into(),
                        vec![Val::Str(content)],
                    )),
                    Err(e) => Ok(Val::Variant(
                        "result".into(),
                        "error".into(),
                        vec![Val::Str(e.to_string())],
                    )),
                }
            }
            "write_file" => {
                let (path, content) = match (&args[0], &args[1]) {
                    (Val::Str(p), Val::Str(c)) => (p.clone(), c.clone()),
                    other => return Err(format!("write_file on {other:?}")),
                };
                match std::fs::write(self.cwd.join(&path), content) {
                    Ok(_) => Ok(Val::Variant(
                        "result".into(),
                        "ok".into(),
                        vec![Val::Int(0)],
                    )),
                    Err(e) => Ok(Val::Variant(
                        "result".into(),
                        "error".into(),
                        vec![Val::Str(e.to_string())],
                    )),
                }
            }
            "math.abs" => match &args[0] {
                Val::Int(n) => Ok(Val::Int(n.wrapping_abs())),
                other => Err(format!("abs on {other:?}")),
            },
            "exit" => match &args[0] {
                Val::Int(n) => Err(format!("__aipl_exit__:{n}")),
                other => Err(format!("exit on {other:?}")),
            },
            "args" => Ok(Val::Arr(std::env::args().map(Val::Str).collect())),
            "list_dir" => {
                let path = match &args[0] {
                    Val::Str(s) => s.clone(),
                    other => return Err(format!("list_dir on {other:?}")),
                };
                let mut entries = Vec::new();
                match std::fs::read_dir(self.cwd.join(&path)) {
                    Ok(rd) => {
                        for e in rd {
                            let e = e.map_err(|e| e.to_string())?;
                            entries.push(Val::Str(e.file_name().to_string_lossy().into_owned()));
                        }
                        entries.sort_by_key(|a| a.display());
                        Ok(Val::Variant(
                            "result".into(),
                            "ok".into(),
                            vec![Val::Arr(entries)],
                        ))
                    }
                    Err(e) => Ok(Val::Variant(
                        "result".into(),
                        "error".into(),
                        vec![Val::Str(e.to_string())],
                    )),
                }
            }
            "run_process" => {
                use std::io::Write;
                let program = match &args[0] {
                    Val::Str(s) => s.clone(),
                    other => return Err(format!("run_process on {other:?}")),
                };
                let proc_args: Vec<String> = match &args[1] {
                    Val::Arr(v) => v
                        .iter()
                        .map(|x| match x {
                            Val::Str(s) => s.clone(),
                            other => format!("{other:?}"),
                        })
                        .collect(),
                    other => return Err(format!("run_process args on {other:?}")),
                };
                let stdin_text = match &args[2] {
                    Val::Str(s) => s.clone(),
                    other => return Err(format!("run_process stdin on {other:?}")),
                };
                let child = std::process::Command::new(&program)
                    .args(&proc_args)
                    .current_dir(self.cwd)
                    .stdin(std::process::Stdio::piped())
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::piped())
                    .spawn();
                let mut child = match child {
                    Ok(c) => c,
                    Err(e) => {
                        return Ok(Val::Arr(vec![
                            Val::Str("-1".into()),
                            Val::Str(String::new()),
                            Val::Str(e.to_string()),
                        ]))
                    }
                };
                if let Some(mut pipe) = child.stdin.take() {
                    let _ = pipe.write_all(stdin_text.as_bytes());
                }
                match child.wait_with_output() {
                    Ok(o) => Ok(Val::Arr(vec![
                        Val::Str(o.status.code().unwrap_or(-1).to_string()),
                        Val::Str(String::from_utf8_lossy(&o.stdout).into_owned()),
                        Val::Str(String::from_utf8_lossy(&o.stderr).into_owned()),
                    ])),
                    Err(e) => Ok(Val::Arr(vec![
                        Val::Str("-1".into()),
                        Val::Str(String::new()),
                        Val::Str(e.to_string()),
                    ])),
                }
            }
            _ => self.run_fn(func, args),
        }
    }
}

/// Исполнить core.main проекта через IR. Возвращает stdout и результат
/// (код возврата main или ловушка).
pub fn run_main(src: &Project, ir: &IrProject, cwd: &Path) -> Outcome {
    let mut interp = Interp {
        src,
        ir,
        cwd,
        stdout: Vec::new(),
    };
    let result = match interp.run_fn("core.main", vec![]) {
        Ok(Val::Int(n)) => Ok(n),
        Ok(other) => Err(format!("main returned {other:?}")),
        Err(trap) => match trap.strip_prefix("__aipl_exit__:") {
            Some(code) => Ok(code.parse::<i64>().unwrap_or(1)),
            None => Err(trap),
        },
    };
    Outcome {
        stdout: interp.stdout,
        result,
    }
}
