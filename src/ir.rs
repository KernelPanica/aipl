use crate::ast::{BinOp, UnOp, E};
use crate::types::Ty;
use std::collections::BTreeMap;

pub const IR_VERSION: u32 = 1;

pub type ValueId = u32;
pub type BlockId = u32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Pure,
    Io,
}

impl std::fmt::Display for Effect {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Effect::Pure => write!(f, "pure"),
            Effect::Io => write!(f, "io"),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum IrConst {
    Int(i64),
    Bool(bool),
    Str(String),
    Byte(u8),
}

#[derive(Clone, Debug, PartialEq)]
pub enum IrInstr {
    Const {
        dst: ValueId,
        ty: Ty,
        val: IrConst,
    },
    Bin {
        dst: ValueId,
        op: BinOp,
        a: ValueId,
        b: ValueId,
    },
    Un {
        dst: ValueId,
        op: UnOp,
        a: ValueId,
    },
    /// Прямой вызов функции проекта (ключ module.name) или встроенной
    /// (math.abs, char, to_string, int, byte, range, read_file, write_file).
    Call {
        dst: ValueId,
        ty: Ty,
        func: String,
        args: Vec<ValueId>,
    },
    Len {
        dst: ValueId,
        arg: ValueId,
    },
    ArrayLit {
        dst: ValueId,
        elem: Ty,
        items: Vec<ValueId>,
    },
    StructLit {
        dst: ValueId,
        ty: String,
        fields: Vec<(String, ValueId)>,
    },
    VariantLit {
        dst: ValueId,
        ty: String,
        ctor: String,
        args: Vec<ValueId>,
    },
    Index {
        dst: ValueId,
        base: ValueId,
        idx: ValueId,
    },
    Field {
        dst: ValueId,
        base: ValueId,
        name: String,
    },
    /// Функциональные обновления композитов (новые SSA-версии).
    IndexSet {
        dst: ValueId,
        base: ValueId,
        idx: ValueId,
        val: ValueId,
    },
    FieldSet {
        dst: ValueId,
        base: ValueId,
        name: String,
        val: ValueId,
    },
    PushVal {
        dst: ValueId,
        base: ValueId,
        val: ValueId,
    },
    /// Извлечение поля конструктора варианта в ветке match.
    Extract {
        dst: ValueId,
        scrut: ValueId,
        ctor: String,
        idx: usize,
    },
    Print {
        arg: ValueId,
    },
}

impl IrInstr {
    pub fn dst(&self) -> Option<ValueId> {
        match self {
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
            | IrInstr::Extract { dst, .. } => Some(*dst),
            IrInstr::Print { .. } => None,
        }
    }

    pub fn uses(&self) -> Vec<ValueId> {
        match self {
            IrInstr::Const { .. } => vec![],
            IrInstr::Bin { a, b, .. } => vec![*a, *b],
            IrInstr::Un { a, .. } => vec![*a],
            IrInstr::Call { args, .. } => args.clone(),
            IrInstr::Len { arg, .. } => vec![*arg],
            IrInstr::ArrayLit { items, .. } => items.clone(),
            IrInstr::StructLit { fields, .. } => fields.iter().map(|(_, v)| *v).collect(),
            IrInstr::VariantLit { args, .. } => args.clone(),
            IrInstr::Index { base, idx, .. } => vec![*base, *idx],
            IrInstr::Field { base, .. } => vec![*base],
            IrInstr::IndexSet { base, idx, val, .. } => vec![*base, *idx, *val],
            IrInstr::FieldSet { base, val, .. } => vec![*base, *val],
            IrInstr::PushVal { base, val, .. } => vec![*base, *val],
            IrInstr::Extract { scrut, .. } => vec![*scrut],
            IrInstr::Print { arg } => vec![*arg],
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct IrPhi {
    pub dst: ValueId,
    pub ty: Ty,
    pub incoming: Vec<(BlockId, ValueId)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum IrTerm {
    Jump(BlockId),
    Branch {
        cond: ValueId,
        then_b: BlockId,
        else_b: BlockId,
    },
    Match {
        scrut: ValueId,
        arms: Vec<(String, BlockId)>,
        default: Option<BlockId>,
    },
    Return(ValueId),
    Trap(String),
}

impl IrTerm {
    pub fn targets(&self) -> Vec<BlockId> {
        match self {
            IrTerm::Jump(b) => vec![*b],
            IrTerm::Branch { then_b, else_b, .. } => vec![*then_b, *else_b],
            IrTerm::Match { arms, default, .. } => arms
                .iter()
                .map(|(_, b)| *b)
                .chain(default.iter().copied())
                .collect(),
            IrTerm::Return(_) | IrTerm::Trap(_) => vec![],
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct IrBlock {
    pub phis: Vec<IrPhi>,
    pub instrs: Vec<IrInstr>,
    pub term: IrTerm,
}

#[derive(Clone, Debug, PartialEq)]
pub struct IrFunc {
    pub params: Vec<(String, Ty)>,
    /// SSA-значения параметров (первые ValueId).
    pub param_values: Vec<ValueId>,
    pub ret: Ty,
    pub effect: Effect,
    pub blocks: Vec<IrBlock>,
    /// Отображение ValueId → тип (все определённые значения).
    pub value_types: BTreeMap<ValueId, Ty>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct IrProject {
    pub funcs: BTreeMap<String, IrFunc>,
    pub contracts: BTreeMap<String, E>,
}

// ---------- сериализация (детерминированная) ----------

fn ty_s(t: &Ty) -> String {
    match t {
        Ty::Int => "int".into(),
        Ty::Bool => "bool".into(),
        Ty::Str => "string".into(),
        Ty::Byte => "byte".into(),
        Ty::Array(x) => format!("array<{}>", ty_s(x)),
        Ty::Named(n) => n.clone(),
        Ty::Option_(x) => format!("option<{}>", ty_s(x)),
        Ty::Result_(a, e) => format!("result<{}, {}>", ty_s(a), ty_s(e)),
        Ty::Var(v) => format!("?{v}"),
    }
}

fn binop_s(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "add",
        BinOp::Sub => "sub",
        BinOp::Mul => "mul",
        BinOp::Div => "div",
        BinOp::Mod => "mod",
        BinOp::Eq => "eq",
        BinOp::Ne => "ne",
        BinOp::Lt => "lt",
        BinOp::Le => "le",
        BinOp::Gt => "gt",
        BinOp::Ge => "ge",
        BinOp::And => "and",
        BinOp::Or => "or",
    }
}

fn unop_s(op: UnOp) -> &'static str {
    match op {
        UnOp::Neg => "neg",
        UnOp::Not => "not",
    }
}

fn const_s(val: &IrConst) -> String {
    match val {
        IrConst::Int(n) => format!("int {n}"),
        IrConst::Bool(b) => format!("bool {b}"),
        IrConst::Str(s) => format!("string {}", string_literal(s)),
        IrConst::Byte(b) => format!("byte {b}"),
    }
}

/// ASCII canonical spelling, independent of the host's Unicode display.
fn string_literal(s: &str) -> String {
    let mut out = String::from("\"");
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            '\0' => out.push_str("\\0"),
            ' '..='~' => out.push(ch),
            other => out.push_str(&format!("\\u{{{:x}}}", other as u32)),
        }
    }
    out.push('"');
    out
}

fn vs(v: ValueId) -> String {
    format!("%{v}")
}

fn instr_s(i: &IrInstr) -> String {
    match i {
        IrInstr::Const { dst, ty, val } => {
            format!("{} = const {} ; {}", vs(*dst), const_s(val), ty_s(ty))
        }
        IrInstr::Bin { dst, op, a, b } => {
            format!("{} = bin {} {} {}", vs(*dst), binop_s(*op), vs(*a), vs(*b))
        }
        IrInstr::Un { dst, op, a } => format!("{} = un {} {}", vs(*dst), unop_s(*op), vs(*a)),
        IrInstr::Call {
            dst,
            ty,
            func,
            args,
        } => format!(
            "{} = call {}({}) ; {}",
            vs(*dst),
            func,
            args.iter().map(|a| vs(*a)).collect::<Vec<_>>().join(", "),
            ty_s(ty)
        ),
        IrInstr::Len { dst, arg } => format!("{} = len {}", vs(*dst), vs(*arg)),
        IrInstr::ArrayLit { dst, elem, items } => format!(
            "{} = array<{}> [{}]",
            vs(*dst),
            ty_s(elem),
            items.iter().map(|a| vs(*a)).collect::<Vec<_>>().join(", ")
        ),
        IrInstr::StructLit { dst, ty, fields } => format!(
            "{} = struct {} {{ {} }}",
            vs(*dst),
            ty,
            fields
                .iter()
                .map(|(n, v)| format!("{n}: {}", vs(*v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        IrInstr::VariantLit {
            dst,
            ty,
            ctor,
            args,
        } => format!(
            "{} = variant {}::{}({})",
            vs(*dst),
            ty,
            ctor,
            args.iter().map(|a| vs(*a)).collect::<Vec<_>>().join(", ")
        ),
        IrInstr::Index { dst, base, idx } => {
            format!("{} = index {} {}", vs(*dst), vs(*base), vs(*idx))
        }
        IrInstr::Field { dst, base, name } => {
            format!("{} = field {} .{}", vs(*dst), vs(*base), name)
        }
        IrInstr::IndexSet {
            dst,
            base,
            idx,
            val,
        } => format!(
            "{} = indexset {} {} {}",
            vs(*dst),
            vs(*base),
            vs(*idx),
            vs(*val)
        ),
        IrInstr::FieldSet {
            dst,
            base,
            name,
            val,
        } => {
            format!(
                "{} = fieldset {} .{} {}",
                vs(*dst),
                vs(*base),
                name,
                vs(*val)
            )
        }
        IrInstr::PushVal { dst, base, val } => {
            format!("{} = pushval {} {}", vs(*dst), vs(*base), vs(*val))
        }
        IrInstr::Extract {
            dst,
            scrut,
            ctor,
            idx,
        } => {
            format!("{} = extract {} ::{} #{}", vs(*dst), vs(*scrut), ctor, idx)
        }
        IrInstr::Print { arg } => format!("print {}", vs(*arg)),
    }
}

fn term_s(t: &IrTerm) -> String {
    match t {
        IrTerm::Jump(b) => format!("jump bb{b}"),
        IrTerm::Branch {
            cond,
            then_b,
            else_b,
        } => {
            format!("branch {} bb{then_b} bb{else_b}", vs(*cond))
        }
        IrTerm::Match {
            scrut,
            arms,
            default,
        } => {
            let arms_s = arms
                .iter()
                .map(|(c, b)| format!("{c}: bb{b}"))
                .collect::<Vec<_>>()
                .join(", ");
            match default {
                Some(d) => format!("match {} {{ {arms_s}, _: bb{d} }}", vs(*scrut)),
                None => format!("match {} {{ {arms_s} }}", vs(*scrut)),
            }
        }
        IrTerm::Return(v) => format!("return {}", vs(*v)),
        IrTerm::Trap(msg) => format!("trap {msg:?}"),
    }
}

pub fn serialize(p: &IrProject) -> String {
    let mut out = format!("aipl-ir {IR_VERSION}\n");
    for (name, f) in &p.funcs {
        let params = f
            .params
            .iter()
            .map(|(n, t)| format!("{n}: {}", ty_s(t)))
            .collect::<Vec<_>>()
            .join(", ");
        out += &format!(
            "fn {name}({params}) -> {} effect {}\n",
            ty_s(&f.ret),
            f.effect
        );
        for (bid, b) in f.blocks.iter().enumerate() {
            out += &format!("bb{bid}:\n");
            for phi in &b.phis {
                let inc = phi
                    .incoming
                    .iter()
                    .map(|(b, v)| format!("bb{b}: {}", vs(*v)))
                    .collect::<Vec<_>>()
                    .join(", ");
                out += &format!("  {} = phi {} [ {} ]\n", vs(phi.dst), ty_s(&phi.ty), inc);
            }
            for i in &b.instrs {
                out += &format!("  {}\n", instr_s(i));
            }
            out += &format!("  {}\n", term_s(&b.term));
        }
    }
    for name in p.contracts.keys() {
        out += &format!("contract {name}\n");
    }
    out
}

/// Чтение версии IR-текста. Иная версия отклоняется.
pub fn read_version(text: &str) -> Result<u32, String> {
    let first = text.lines().next().ok_or("empty ir text")?;
    let v = first
        .strip_prefix("aipl-ir ")
        .ok_or("missing ir version header")?
        .parse::<u32>()
        .map_err(|_| "invalid ir version")?;
    if v != IR_VERSION {
        return Err(format!(
            "unsupported ir version {v} (expected {IR_VERSION})"
        ));
    }
    Ok(v)
}
