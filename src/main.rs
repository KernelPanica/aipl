#![forbid(unsafe_code)]

mod ast;
mod codegen;
mod lexer;
mod parser;
mod semantic;
mod types;
mod verify;

use crate::ast::R;
use std::env;
use std::fs;
use std::path::Path;
use std::process::Command;

fn run() -> R<()> {
    let args: Vec<String> = env::args().collect();
    if args.len() != 3 {
        return Err("usage: aiplc <check|verify|emit|build> <project-dir>".into());
    }
    let dir = Path::new(&args[2]);
    let project = parser::load(dir)?;
    let sigs = semantic::check(&project)?;
    match args[1].as_str() {
        "check" => println!("OK: syntax and semantic checks"),
        "verify" => {
            if !verify::verify(&project)? {
                return Err("not all contracts are PROVEN".into());
            }
        }
        "emit" => print!("{}", codegen::generate(&project, &sigs)?),
        "build" => {
            if !verify::verify(&project)? {
                return Err("not all contracts are PROVEN".into());
            }
            let code = codegen::generate(&project, &sigs)?;
            let target = dir.join("build");
            fs::create_dir_all(&target).map_err(|e| e.to_string())?;
            let src = target.join("generated.rs");
            fs::write(&src, code).map_err(|e| e.to_string())?;
            let exe = target.join(if cfg!(windows) { "app.exe" } else { "app" });
            let status = Command::new("rustc")
                .arg("--edition=2021")
                .arg("--crate-name")
                .arg("aipl_app")
                .arg("-O")
                .arg(&src)
                .arg("-o")
                .arg(&exe)
                .status()
                .map_err(|e| format!("rustc: {e}"))?;
            if !status.success() {
                return Err("native compilation failed".into());
            }
            println!("Built {}", exe.display());
        }
        other => return Err(format!("unknown command {other}")),
    }
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("AIPL_ERROR: {e}");
        std::process::exit(1);
    }
}
