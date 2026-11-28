use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn project(files: &[(&str, &str)]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "aiplc-vir-{}-{}",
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

fn verdict_of(dir: &Path, target: &str) -> aiplc::verify_ir::Verdict {
    let project = aiplc::parser::load(dir).expect("load");
    let sigs = aiplc::semantic::check(&project).expect("check");
    let ir = aiplc::lower::lower_project(&project, &sigs).expect("lower");
    aiplc::irvalidate::validate(&project, &ir).expect("validate");
    let f = ir.funcs.get(target).expect("target");
    let params = project.funcs.get(target).unwrap().args.clone();
    let expected = ir.contracts.get(target).expect("contract");
    aiplc::verify_ir::verdict_ir(f, &params, expected)
}

fn project_with(calc: &str, req: &str) -> PathBuf {
    project(&[
        ("calc.aipl", calc),
        ("core.aipl", "use calc\nmain:\n    print(calc.f(1, 2, 1))\n"),
        ("dependencies.aipl", ""),
        ("requirements.aipl", req),
    ])
}

#[test]
fn proven_through_both_branches() {
    let dir = project_with(
        "function f(a, b, c):\n    if c == 1:\n        return a + b\n    else:\n        return a + b\n",
        "require calc.f: result == a + b\n",
    );
    assert_eq!(
        verdict_of(&dir, "calc.f"),
        aiplc::verify_ir::Verdict::Proven
    );
}

#[test]
fn violated_on_one_branch() {
    let dir = project_with(
        "function f(a, b, c):\n    if c == 1:\n        return a + b\n    else:\n        return a - b\n",
        "require calc.f: result == a + b\n",
    );
    match verdict_of(&dir, "calc.f") {
        aiplc::verify_ir::Verdict::Violated(w) => assert!(w.contains("!="), "{w}"),
        other => panic!("expected Violated, got {other:?}"),
    }
}

#[test]
fn unknown_on_commuted_branch_not_violated() {
    let dir = project_with(
        "function f(a, b, c):\n    if c == 1:\n        return a + b\n    else:\n        return b + a\n",
        "require calc.f: result == a + b\n",
    );
    assert_eq!(
        verdict_of(&dir, "calc.f"),
        aiplc::verify_ir::Verdict::Unknown("structurally different, no counterexample")
    );
}

#[test]
fn unknown_on_loop_in_proof() {
    let dir = project_with(
        "function f(a, b, c):\n    int x = a\n    int k = c\n    while k > 0:\n        x = x + b\n        k = k - 1\n    return x\n",
        "require calc.f: result == a + b\n",
    );
    assert_eq!(
        verdict_of(&dir, "calc.f"),
        aiplc::verify_ir::Verdict::Unknown("loop in proof")
    );
}

#[test]
fn unknown_on_match_in_proof() {
    let dir = project_with(
        "function f(a, b, c):\n    option<int> x = some(a)\n    match x:\n        some(v):\n            return v + b\n        none:\n            return b\n",
        "require calc.f: result == a + b\n",
    );
    assert_eq!(
        verdict_of(&dir, "calc.f"),
        aiplc::verify_ir::Verdict::Unknown("match outside the proof fragment")
    );
}

#[test]
fn proven_straight_line_via_ir() {
    let dir = project_with(
        "function f(a, b, c):\n    int value = a\n    value = value + b\n    return value\n",
        "require calc.f: result == a + b\n",
    );
    assert_eq!(
        verdict_of(&dir, "calc.f"),
        aiplc::verify_ir::Verdict::Proven
    );
}

#[test]
fn unreachable_counterexample_is_not_a_violation() {
    let dir = project_with(
        "function f(a, b, c):\n    if a == 0:\n        return 0\n    else:\n        return a\n",
        "require calc.f: result == a\n",
    );
    assert!(
        matches!(
            verdict_of(&dir, "calc.f"),
            aiplc::verify_ir::Verdict::Unknown(_)
        ),
        "a witness must follow a feasible branch"
    );
}
