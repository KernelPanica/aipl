use crate::ast::{R, T};
use std::collections::HashMap;
use std::fmt;

/// Тип с переменными вывода.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ty {
    Int,
    Bool,
    Str,
    Byte,
    Array(Box<Ty>),
    Named(String),
    Option_(Box<Ty>),
    Result_(Box<Ty>, Box<Ty>),
    Var(u32),
}

impl fmt::Display for Ty {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Ty::Int => write!(f, "int"),
            Ty::Bool => write!(f, "bool"),
            Ty::Str => write!(f, "string"),
            Ty::Byte => write!(f, "byte"),
            Ty::Array(t) => write!(f, "array<{t}>"),
            Ty::Named(n) => write!(f, "{n}"),
            Ty::Option_(t) => write!(f, "option<{t}>"),
            Ty::Result_(a, e) => write!(f, "result<{a}, {e}>"),
            Ty::Var(v) => write!(f, "?{v}"),
        }
    }
}

impl Ty {
    pub fn is_scalar(&self) -> bool {
        matches!(self, Ty::Int | Ty::Bool | Ty::Byte)
    }

    pub fn from_ast(t: &T) -> Ty {
        match t {
            T::Int => Ty::Int,
            T::Bool => Ty::Bool,
            T::Str => Ty::Str,
            T::Byte => Ty::Byte,
            T::Array(x) => Ty::Array(Box::new(Ty::from_ast(x))),
            T::Named(n) => Ty::Named(n.clone()),
            T::Option_(x) => Ty::Option_(Box::new(Ty::from_ast(x))),
            T::Result_(a, e) => Ty::Result_(Box::new(Ty::from_ast(a)), Box::new(Ty::from_ast(e))),
        }
    }
}

#[derive(Default)]
pub struct Infer {
    next: u32,
    subst: HashMap<u32, Ty>,
}

impl Infer {
    pub fn fresh(&mut self) -> Ty {
        let v = self.next;
        self.next += 1;
        Ty::Var(v)
    }

    pub fn resolve(&self, t: &Ty) -> Ty {
        match t {
            Ty::Var(v) => match self.subst.get(v) {
                Some(bound) => self.resolve(&bound.clone()),
                None => t.clone(),
            },
            Ty::Array(x) => Ty::Array(Box::new(self.resolve(x))),
            Ty::Option_(x) => Ty::Option_(Box::new(self.resolve(x))),
            Ty::Result_(a, e) => Ty::Result_(Box::new(self.resolve(a)), Box::new(self.resolve(e))),
            other => other.clone(),
        }
    }

    fn occurs(&self, v: u32, t: &Ty) -> bool {
        match self.resolve(t) {
            Ty::Var(x) => x == v,
            Ty::Array(x) | Ty::Option_(x) => self.occurs(v, &x),
            Ty::Result_(a, e) => self.occurs(v, &a) || self.occurs(v, &e),
            _ => false,
        }
    }

    fn bind(&mut self, v: u32, t: Ty) -> R<()> {
        if self.occurs(v, &t) {
            return Err(format!("recursive type ?{v} = {t}"));
        }
        self.subst.insert(v, t);
        Ok(())
    }

    pub fn unify(&mut self, a: &Ty, b: &Ty) -> R<()> {
        let a = self.resolve(a);
        let b = self.resolve(b);
        match (&a, &b) {
            (Ty::Var(v), t) | (t, Ty::Var(v)) => {
                // унификация переменной с самой собой — no-op, а не рекурсия типа
                if let Ty::Var(w) = t {
                    if w == v {
                        return Ok(());
                    }
                }
                self.bind(*v, t.clone())
            }
            (Ty::Int, Ty::Int)
            | (Ty::Bool, Ty::Bool)
            | (Ty::Str, Ty::Str)
            | (Ty::Byte, Ty::Byte) => Ok(()),
            (Ty::Named(x), Ty::Named(y)) if x == y => Ok(()),
            (Ty::Array(x), Ty::Array(y)) | (Ty::Option_(x), Ty::Option_(y)) => {
                let (x, y) = (x.clone(), y.clone());
                self.unify(&x, &y)
            }
            (Ty::Result_(a1, e1), Ty::Result_(a2, e2)) => {
                let (a1, e1, a2, e2) = (a1.clone(), e1.clone(), a2.clone(), e2.clone());
                self.unify(&a1, &a2)?;
                self.unify(&e1, &e2)
            }
            _ => Err(format!("type mismatch: {a} vs {b}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unify_var_with_itself_is_noop() {
        let mut inf = Infer::default();
        let v = inf.fresh();
        assert!(inf.unify(&v, &v).is_ok());
    }

    #[test]
    fn unify_var_with_container_of_itself_is_rejected() {
        let mut inf = Infer::default();
        let v = inf.fresh();
        let c = Ty::Array(Box::new(v.clone()));
        assert!(inf.unify(&v, &c).is_err());
    }
}
