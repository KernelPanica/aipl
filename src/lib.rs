#![forbid(unsafe_code)]

pub mod ast;
pub mod cli;
pub mod codegen_ir;
pub mod diag;
pub mod ir;
pub mod ireval;
pub mod irvalidate;
pub mod lexer;
pub mod lower;
pub mod parser;
pub mod semantic;
pub mod types;
pub mod verify_ir;
