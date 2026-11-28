use crate::ast::R;
use crate::{codegen_ir, ir, irvalidate, lower, parser, semantic, verify_ir};
use std::fs;
use std::path::Path;
use std::process::Command;

pub fn run(args: Vec<String>) -> R<()> {
    let _json = args.iter().any(|a| a == "--json");
    let args: Vec<String> = args.into_iter().filter(|a| a != "--json").collect();
    if args.len() != 3 {
        return Err("usage: aiplc [--json] <check|ir|verify|emit|build> <project-dir>".into());
    }
    let dir = Path::new(&args[2]);
    let project = parser::load(dir)?;
    let sigs = semantic::check(&project)?;
    match args[1].as_str() {
        "check" => println!("OK: syntax and semantic checks"),
        "ir" => {
            let ir = lower::lower_project(&project, &sigs)?;
            print!("{}", ir::serialize(&ir));
            irvalidate::validate(&project, &ir)?;
        }
        "verify" => {
            let ir = lower::lower_project(&project, &sigs)?;
            irvalidate::validate(&project, &ir)?;
            if !verify_ir::verify(&ir, &|k| {
                project.funcs.get(k).expect("checked").args.clone()
            })? {
                return Err("not all contracts are PROVEN".into());
            }
        }
        "emit" => {
            let ir = lower::lower_project(&project, &sigs)?;
            irvalidate::validate(&project, &ir)?;
            print!("{}", codegen_ir::generate_ir(&project, &ir));
        }
        "build" => {
            let ir = lower::lower_project(&project, &sigs)?;
            irvalidate::validate(&project, &ir)?;
            if !verify_ir::verify(&ir, &|k| {
                project.funcs.get(k).expect("checked").args.clone()
            })? {
                return Err("not all contracts are PROVEN".into());
            }
            let code = codegen_ir::generate_ir(&project, &ir);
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
                .arg(format!(
                    "--remap-path-prefix={}=aipl_generated.rs",
                    src.display()
                ))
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
