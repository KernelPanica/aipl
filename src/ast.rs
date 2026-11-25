use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

pub type R<T> = Result<T, String>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum T {
    Int,
    Bool,
    Str,
    Byte,
    Array(Box<T>),
    /// Имя struct/variant; каноническая форма — `module.Name`.
    Named(String),
    Option_(Box<T>),
    Result_(Box<T>, Box<T>),
}

impl fmt::Display for T {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            T::Int => write!(f, "int"),
            T::Bool => write!(f, "bool"),
            T::Str => write!(f, "string"),
            T::Byte => write!(f, "byte"),
            T::Array(t) => write!(f, "array<{t}>"),
            T::Named(n) => write!(f, "{n}"),
            T::Option_(t) => write!(f, "option<{t}>"),
            T::Result_(a, e) => write!(f, "result<{a}, {e}>"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnOp {
    Neg,
    Not,
}

#[derive(Clone, Debug, PartialEq)]
pub enum E {
    Num(i64),
    Bool(bool),
    Str(String),
    Var(String),
    Bin(BinOp, Box<E>, Box<E>),
    Un(UnOp, Box<E>),
    /// `name` или `module.name`; встроенные — `math.abs` и интринсики.
    Call(String, Vec<E>),
    Index(Box<E>, Box<E>),
    Field(Box<E>, String),
    ArrayLit(Vec<E>),
    /// Имя типа (возможно квалифицированное) и поля в порядке объявления.
    StructLit(String, Vec<(String, E)>),
    Some_(Box<E>),
    None_,
    Ok_(Box<E>),
    Err_(Box<E>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Var(String),
    Index(String, E),
    Field(String, String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Arm {
    /// Имя конструктора или `_` для универсальной ветки.
    pub ctor: String,
    pub bindings: Vec<String>,
    pub body: Vec<S>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum S {
    Let(String, T, E),
    Set(Target, E),
    Ret(E),
    Print(E),
    Push(String, E),
    If(E, Vec<S>, Vec<S>),
    While(E, Vec<S>),
    For(String, E, Vec<S>),
    Match(E, Vec<Arm>),
    Break,
    Continue,
}

#[derive(Clone, Debug)]
pub struct F {
    pub args: Vec<String>,
    pub body: Vec<S>,
}

#[derive(Clone, Debug)]
pub struct StructD {
    pub fields: Vec<(String, T)>,
}

#[derive(Clone, Debug)]
pub struct VariantD {
    pub ctors: Vec<(String, Vec<T>)>,
}

#[derive(Debug, Default)]
pub struct Project {
    pub funcs: BTreeMap<String, F>,
    /// Ключ: `module.Name`.
    pub structs: BTreeMap<String, StructD>,
    pub variants: BTreeMap<String, VariantD>,
    pub main: Vec<S>,
    pub contracts: BTreeMap<String, E>,
    pub modules: BTreeSet<String>,
    /// Межмодульные зависимости: (зависимость, потребитель).
    /// "math" — встроенная библиотека; остальные — модули проекта.
    pub deps: BTreeSet<(String, String)>,
    pub uses: BTreeSet<String>,
}

pub fn ident(s: &str) -> bool {
    let mut chars = s.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && s != "result"
}

pub fn name(s: &str) -> R<String> {
    if ident(s) {
        Ok(s.to_string())
    } else {
        Err(format!("invalid identifier: {s}"))
    }
}
