#![forbid(unsafe_code)]

pub mod ast;
pub mod cli;
pub mod codegen_ir;
pub mod ir;
pub mod irvalidate;
pub mod lexer;
pub mod lower;
pub mod parser;
pub mod semantic;
pub mod types;
pub mod verify;
