use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

mod support;

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn fixture(body: &str, args: &str, call: &str, expected: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "aipl-c1verify-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("core.aipl"),
        format!("use calc\nmain:\n    print(calc.f({call}))\n"),
    )
    .unwrap();
    fs::write(
        dir.join("calc.aipl"),
        format!("function f({args}):\n{body}"),
    )
    .unwrap();
    fs::write(dir.join("dependencies.aipl"), "").unwrap();
    fs::write(
        dir.join("requirements.aipl"),
        format!("require calc.f: result == {expected}\n"),
    )
    .unwrap();
    dir
}

fn compare(body: &str, args: &str, call: &str, expected: &str, verdict: &str) {
    let dir = fixture(body, args, call, expected);
    let c1 = support::c1();
    for bin in [PathBuf::from(env!("CARGO_BIN_EXE_aiplc")), c1] {
        let out = Command::new(&bin).arg("verify").arg(&dir).output().unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            out.status.code(),
            Some(if verdict == "PROVEN" { 0 } else { 1 }),
            "{}: {text}",
            bin.display()
        );
        assert!(
            text.contains(&format!("{verdict}: calc.f")),
            "{}: {text}",
            bin.display()
        );
        if verdict != "PROVEN" {
            let build = Command::new(&bin).arg("build").arg(&dir).output().unwrap();
            assert_eq!(build.status.code(), Some(1));
            assert!(!dir.join("build/app").exists());
        }
    }
}

#[test]
fn unsupported_return_does_not_fabricate_counterexample() {
    compare("    return a / 1\n", "a", "7", "a", "UNKNOWN");
}

#[test]
fn three_parameters_do_not_trap_in_counterexample_search() {
    compare(
        "    return a + b + c\n",
        "a, b, c",
        "1, 2, 3",
        "a + b - c",
        "VIOLATED",
    );
}

#[test]
fn identical_branch_returns_are_proven() {
    compare(
        "    if c == 1:\n        return a + b\n    else:\n        return a + b\n",
        "a, b, c",
        "1, 2, 1",
        "a + b",
        "PROVEN",
    );
}

#[test]
fn branch_assignments_preserve_outer_scope() {
    compare("    int x = a\n    if c == 1:\n        x = x + b\n    else:\n        x = x + b\n    return x\n", "a, b, c", "1, 2, 1", "a + b", "PROVEN");
}

#[test]
fn opaque_unused_value_does_not_prevent_proof() {
    compare("    int x = a / 1\n    return a\n", "a", "7", "a", "PROVEN");
}

#[test]
fn commuted_expression_remains_unknown() {
    compare("    return b + a\n", "a, b", "1, 2", "a + b", "UNKNOWN");
}

#[test]
fn infeasible_branch_inputs_are_not_counterexamples() {
    compare(
        "    if a == 0:\n        return 0\n    else:\n        return a\n",
        "a",
        "7",
        "a",
        "UNKNOWN",
    );
}

#[test]
fn reachable_branch_violation_has_a_witness() {
    compare(
        "    if a == 0:\n        return 1\n    else:\n        return a\n",
        "a",
        "7",
        "a",
        "VIOLATED",
    );
}

#[test]
fn non_integer_parameters_do_not_get_integer_witnesses() {
    compare(
        "    if a:\n        return 1\n    else:\n        return 0\n",
        "a",
        "true",
        "0",
        "UNKNOWN",
    );
}

#[test]
fn zero_parameter_violation_blocks_build() {
    compare("    return 1\n", "", "", "2", "VIOLATED");
}

#[test]
fn loops_remain_unknown() {
    compare(
        "    int x = a\n    while x > 0:\n        x = x - 1\n    return x\n",
        "a",
        "7",
        "0",
        "UNKNOWN",
    );
}
