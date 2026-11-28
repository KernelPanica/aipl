use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn project(files: &[(&str, &str)]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "aiplc-ir-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create fixture dir");
    for (name, content) in files {
        fs::write(dir.join(name), content).expect("write fixture file");
    }
    dir
}

fn run(dir: &Path, cmd: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_aiplc"))
        .arg(cmd)
        .arg(dir)
        .output()
        .expect("run aiplc")
}

fn ir_of(dir: &Path) -> String {
    let out = run(dir, "ir");
    assert!(
        out.status.success(),
        "ir failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn app(core: &str) -> PathBuf {
    project(&[
        ("core.aipl", core),
        ("dependencies.aipl", ""),
        ("requirements.aipl", ""),
    ])
}

#[test]
fn ir_deterministic_across_runs() {
    let dir = app(
        "main:\n    int total = 0\n    for i in range(0, 4):\n        total = total + i\n    print(total)\n",
    );
    let a = ir_of(&dir);
    let b = ir_of(&dir);
    assert_eq!(a, b, "ir emission must be deterministic");
}

#[test]
fn ir_multiple_phi_values_are_deterministic_across_processes() {
    let dir = app(
        "main:\n    int x = 0\n    int y = 1\n    int z = 2\n    if true:\n        x = 3\n        y = 4\n        z = 5\n    while x < 7:\n        x = x + 1\n        y = y + 2\n        z = z + 3\n    print(x + y + z)\n",
    );
    let expected = ir_of(&dir);
    for _ in 0..12 {
        assert_eq!(expected, ir_of(&dir), "phi numbering must be stable");
    }
    fs::remove_dir_all(dir).expect("remove fixture");
}

#[test]
fn ir_version_header_and_check() {
    let dir = app("main:\n    print(1)\n");
    let text = ir_of(&dir);
    assert!(text.starts_with("aipl-ir 1\n"));
}

#[test]
fn ir_array_of_qualified_unit_constructors() {
    let dir = project(&[
        ("kinds.aipl", "variant Kind:\n    first\n    second\n"),
        ("core.aipl", "use kinds\nmain:\n    array<kinds.Kind> values = [kinds.Kind.first, kinds.Kind.second]\n    print(len(values))\n"),
        ("dependencies.aipl", ""),
        ("requirements.aipl", ""),
    ]);
    let text = ir_of(&dir);
    assert!(text.contains("array<kinds.Kind>"), "{text}");
    let out = run(&dir, "build");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let app = Command::new(dir.join("build/app"))
        .output()
        .expect("run app");
    assert!(app.status.success());
    assert_eq!(app.stdout, b"2\n");
    fs::remove_dir_all(dir).expect("remove fixture");
}

#[test]
fn ir_lowers_if_join_phi() {
    let dir = app(
        "main:\n    int x = 0\n    if true:\n        x = 1\n    else:\n        x = 2\n    print(x)\n",
    );
    let text = ir_of(&dir);
    assert!(text.contains("phi int"), "{text}");
    assert!(text.contains("branch"), "{text}");
}

#[test]
fn ir_lowers_while_header_phi_and_backedge() {
    let dir = app("main:\n    int i = 0\n    while i < 3:\n        i = i + 1\n    print(i)\n");
    let text = ir_of(&dir);
    let phi_lines: Vec<&str> = text.lines().filter(|l| l.contains("phi int")).collect();
    assert_eq!(phi_lines.len(), 1, "{text}");
    assert!(
        phi_lines[0].contains("bb0") && phi_lines[0].contains("bb"),
        "{text}"
    );
}

#[test]
fn ir_lowers_for_as_indexed_loop() {
    let dir = app("main:\n    for x in [1, 2]:\n        print(x)\n");
    let text = ir_of(&dir);
    assert!(text.contains("len"), "{text}");
    assert!(text.contains("index"), "{text}");
    assert!(text.contains("phi"), "{text}");
}

#[test]
fn ir_lowers_div_with_trap() {
    let dir = app("main:\n    int a = 10\n    int b = 2\n    print(a / b)\n");
    let text = ir_of(&dir);
    assert!(text.contains("trap \"division by zero\""), "{text}");
}

#[test]
fn ir_lowers_index_with_bounds_check() {
    let dir = app("main:\n    array<int> a = [1]\n    print(a[0])\n");
    let text = ir_of(&dir);
    assert!(text.contains("trap \"index out of bounds\""), "{text}");
}

#[test]
fn ir_lowers_lazy_logic_with_phi() {
    let dir = app("main:\n    bool b = true and false\n    print(b)\n");
    let text = ir_of(&dir);
    assert!(text.contains("phi bool"), "{text}");
}

#[test]
fn ir_match_uses_match_term_and_extract() {
    let dir = app(
        "main:\n    option<int> x = some(1)\n    match x:\n        some(v):\n            print(v)\n        none:\n            print(0)\n",
    );
    let text = ir_of(&dir);
    assert!(text.contains("match %"), "{text}");
    assert!(text.contains("extract"), "{text}");
}

#[test]
fn ir_records_effects() {
    let dir = project(&[
        ("calc.aipl", "function f():\n    return 1\n"),
        ("core.aipl", "use calc\nmain:\n    print(calc.f())\n"),
        ("dependencies.aipl", ""),
        ("requirements.aipl", ""),
    ]);
    let text = ir_of(&dir);
    assert!(text.contains("fn calc.f() -> int effect pure"), "{text}");
    assert!(text.contains("effect io"), "{text}");
}

// ---------- негативные тесты валидатора (ручная сборка IR) ----------

mod unit {
    use aiplc::ast::Project;
    use aiplc::ir::*;
    use aiplc::irvalidate::validate;
    use aiplc::types::Ty;
    use std::collections::BTreeMap;

    fn const_int(dst: ValueId, n: i64) -> IrInstr {
        IrInstr::Const {
            dst,
            ty: Ty::Int,
            val: IrConst::Int(n),
        }
    }

    fn main_project(blocks: Vec<IrBlock>, ret: Ty, effect: Effect) -> IrProject {
        let mut value_types = BTreeMap::new();
        for b in &blocks {
            for phi in &b.phis {
                value_types.insert(phi.dst, phi.ty.clone());
            }
            for i in &b.instrs {
                if let Some(d) = i.dst() {
                    value_types.insert(d, Ty::Int);
                }
            }
        }
        let mut funcs = BTreeMap::new();
        funcs.insert(
            "core.main".to_string(),
            IrFunc {
                params: vec![],
                param_values: vec![],
                ret,
                effect,
                blocks,
                value_types,
            },
        );
        IrProject {
            funcs,
            contracts: BTreeMap::new(),
        }
    }

    fn simple_valid() -> IrProject {
        main_project(
            vec![IrBlock {
                phis: vec![],
                instrs: vec![const_int(0, 1)],
                term: IrTerm::Return(0),
            }],
            Ty::Int,
            Effect::Io,
        )
    }

    fn check(p: &IrProject) -> Result<(), String> {
        let mut p = p.clone();
        for f in p.funcs.values_mut() {
            for b in &f.blocks {
                for phi in &b.phis {
                    f.value_types.insert(phi.dst, phi.ty.clone());
                }
                for i in &b.instrs {
                    match i {
                        IrInstr::Const { dst, ty, .. } => {
                            f.value_types.insert(*dst, ty.clone());
                        }
                        _ => {
                            if let Some(d) = i.dst() {
                                f.value_types.entry(d).or_insert(Ty::Int);
                            }
                        }
                    }
                }
            }
        }
        validate(&Project::default(), &p)
    }

    #[test]
    fn valid_ir_passes() {
        assert!(check(&simple_valid()).is_ok());
    }

    #[test]
    fn rejects_duplicate_definition() {
        let mut p = simple_valid();
        p.funcs.get_mut("core.main").unwrap().blocks[0]
            .instrs
            .push(const_int(0, 2));
        assert!(check(&p).unwrap_err().contains("defined twice"));
    }

    #[test]
    fn rejects_use_of_undefined() {
        let mut p = simple_valid();
        let f = p.funcs.get_mut("core.main").unwrap();
        f.blocks[0].instrs.push(IrInstr::Bin {
            dst: 1,
            op: aiplc::ast::BinOp::Add,
            a: 0,
            b: 99,
        });
        f.blocks[0].term = IrTerm::Return(1);
        assert!(check(&p).unwrap_err().contains("undefined value"));
    }

    #[test]
    fn rejects_unreachable_block() {
        let mut p = simple_valid();
        let f = p.funcs.get_mut("core.main").unwrap();
        f.blocks.push(IrBlock {
            phis: vec![],
            instrs: vec![const_int(5, 1)],
            term: IrTerm::Return(5),
        });
        assert!(check(&p).unwrap_err().contains("unreachable blocks"));
    }

    #[test]
    fn rejects_phi_from_non_predecessor() {
        let mut p = simple_valid();
        let f = p.funcs.get_mut("core.main").unwrap();
        f.blocks[0].phis.push(IrPhi {
            dst: 7,
            ty: Ty::Int,
            incoming: vec![(9, 0)],
        });
        assert!(check(&p).unwrap_err().contains("non-predecessor"));
    }

    #[test]
    fn rejects_return_type_mismatch() {
        let mut p = simple_valid();
        let f = p.funcs.get_mut("core.main").unwrap();
        f.blocks[0].instrs.push(IrInstr::Const {
            dst: 3,
            ty: Ty::Bool,
            val: IrConst::Bool(true),
        });
        f.value_types.insert(3, Ty::Bool);
        f.blocks[0].term = IrTerm::Return(3);
        assert!(check(&p).unwrap_err().contains("return type mismatch"));
    }

    #[test]
    fn rejects_io_in_pure_function() {
        let p = main_project(
            vec![IrBlock {
                phis: vec![],
                instrs: vec![const_int(0, 1), IrInstr::Print { arg: 0 }],
                term: IrTerm::Return(0),
            }],
            Ty::Int,
            Effect::Pure,
        );
        assert!(check(&p)
            .unwrap_err()
            .contains("io instruction in pure function"));
    }

    #[test]
    fn rejects_non_exhaustive_match() {
        let mut p = main_project(
            vec![
                IrBlock {
                    phis: vec![],
                    instrs: vec![
                        const_int(9, 1),
                        IrInstr::VariantLit {
                            dst: 0,
                            ty: "option".into(),
                            ctor: "some".into(),
                            args: vec![9],
                        },
                    ],
                    term: IrTerm::Match {
                        scrut: 0,
                        arms: vec![("some".into(), 1)],
                        default: None,
                    },
                },
                IrBlock {
                    phis: vec![],
                    instrs: vec![const_int(1, 0)],
                    term: IrTerm::Return(1),
                },
            ],
            Ty::Int,
            Effect::Io,
        );
        p.funcs
            .get_mut("core.main")
            .unwrap()
            .value_types
            .insert(0, Ty::Option_(Box::new(Ty::Int)));
        assert!(check(&p).unwrap_err().contains("non-exhaustive match"));
    }

    #[test]
    fn rejects_use_before_def_in_block() {
        let mut p = simple_valid();
        let f = p.funcs.get_mut("core.main").unwrap();
        f.blocks[0].instrs.insert(
            0,
            IrInstr::Bin {
                dst: 4,
                op: aiplc::ast::BinOp::Add,
                a: 0,
                b: 0,
            },
        );
        let e = check(&p).unwrap_err();
        assert!(
            e.contains("before def") || e.contains("undefined value"),
            "{e}"
        );
    }

    #[test]
    fn rejects_wrong_binop_types() {
        let mut p = simple_valid();
        let f = p.funcs.get_mut("core.main").unwrap();
        f.blocks[0].instrs.insert(
            1,
            IrInstr::Const {
                dst: 2,
                ty: Ty::Bool,
                val: IrConst::Bool(true),
            },
        );
        f.value_types.insert(2, Ty::Bool);
        f.blocks[0].instrs.push(IrInstr::Bin {
            dst: 3,
            op: aiplc::ast::BinOp::Add,
            a: 0,
            b: 2,
        });
        f.blocks[0].term = IrTerm::Return(3);
        assert!(check(&p).unwrap_err().contains("int required"));
    }

    #[test]
    fn rejects_wrong_ir_version() {
        assert!(aiplc::ir::read_version("aipl-ir 1\n").is_ok());
        assert!(aiplc::ir::read_version("aipl-ir 2\n").is_err());
        assert!(aiplc::ir::read_version("garbage").is_err());
    }
}
