use std::collections::{BTreeMap, BTreeSet};

pub type R<T> = Result<T, String>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum E {
    Num(i64),
    Var(String),
    Bin(char, Box<E>, Box<E>),
    Call(String, Vec<E>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum S {
    Let(String, E),
    Set(String, E),
    Ret(E),
    Print(E),
}

#[derive(Clone, Debug)]
pub struct F {
    pub args: Vec<String>,
    pub body: Vec<S>,
}

#[derive(Debug, Default)]
pub struct Project {
    pub funcs: BTreeMap<String, F>,
    pub main: Vec<S>,
    pub contracts: BTreeMap<String, E>,
    pub modules: BTreeSet<String>,
    pub math: BTreeSet<String>,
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
