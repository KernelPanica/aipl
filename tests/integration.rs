use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn project(files: &[(&str, &str)]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "aiplc-test-{}-{}",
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

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn assert_rejected(dir: &Path, cmd: &str, needle: &str) {
    let out = run(dir, cmd);
    assert!(
        !out.status.success(),
        "expected {cmd} to reject {}: {}",
        dir.display(),
        stdout(&out)
    );
    let combined = format!("{}{}", stdout(&out), stderr(&out));
    assert!(
        combined.contains(needle),
        "expected output to contain {needle:?}, got: {combined}"
    );
}

const DEMO: &[(&str, &str)] = &[
    (
        "core.aipl",
        "use calc\nmain:\n    int result_value = calc.add(10, 20)\n    print(result_value)\n",
    ),
    (
        "calc.aipl",
        "function add(a, b):\n    int value = a\n    value = value + b\n    return value\n\nfunction absolute(a):\n    return math.abs(a)\n",
    ),
    ("dependencies.aipl", "dependency math for [calc.aipl]\n"),
    ("requirements.aipl", "require calc.add: result == a + b\n"),
];

fn demo() -> PathBuf {
    project(DEMO)
}

fn demo_with(overrides: &[(&str, &str)]) -> PathBuf {
    let mut files: Vec<(&str, &str)> = DEMO.to_vec();
    for o in overrides {
        if let Some(slot) = files.iter_mut().find(|(n, _)| n == &o.0) {
            *slot = *o;
        } else {
            files.push(*o);
        }
    }
    project(&files)
}

#[test]
fn demo_check_ok() {
    let dir = demo();
    let out = run(&dir, "check");
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("OK: syntax and semantic checks"));
}

#[test]
fn demo_verify_proven() {
    let dir = demo();
    let out = run(&dir, "verify");
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("PROVEN: calc.add"));
    assert!(stdout(&out).contains("1 contract(s); 1 function(s) without contracts"));
}

#[test]
fn demo_build_and_run_prints_30() {
    let dir = demo();
    let out = run(&dir, "build");
    assert!(out.status.success(), "{}", stderr(&out));
    let exe = dir
        .join("build")
        .join(if cfg!(windows) { "app.exe" } else { "app" });
    let run_out = Command::new(exe).output().expect("run built app");
    assert!(run_out.status.success());
    assert_eq!(stdout(&run_out).trim(), "30");
}

#[test]
fn boundary_arithmetic_wraps() {
    let dir = project(&[
        (
            "core.aipl",
            "main:\n    print(9223372036854775807 + 1)\n    print(math.abs(0 - 9223372036854775807 - 1))\n",
        ),
        ("dependencies.aipl", "dependency math\n"),
        ("requirements.aipl", ""),
    ]);
    let out = run(&dir, "build");
    assert!(out.status.success(), "{}", stderr(&out));
    let exe = dir
        .join("build")
        .join(if cfg!(windows) { "app.exe" } else { "app" });
    let run_out = Command::new(exe).output().expect("run built app");
    let output = stdout(&run_out);
    let lines: Vec<&str> = output.lines().collect();
    assert_eq!(lines, ["-9223372036854775808", "-9223372036854775808"]);
}

#[test]
fn rejects_unsupported_dependency() {
    let dir = demo_with(&[("dependencies.aipl", "dependency json\n")]);
    assert_rejected(&dir, "check", "unsupported dependency");
}

#[test]
fn rejects_unknown_dependency_target() {
    let dir = demo_with(&[("dependencies.aipl", "dependency math for [ghost.aipl]\n")]);
    assert_rejected(&dir, "check", "unknown dependency target");
}

#[test]
fn rejects_unknown_function() {
    let dir = demo_with(&[(
        "calc.aipl",
        "function add(a, b):\n    return helper.inc(a)\n\nfunction helper(x):\n    return x\n",
    )]);
    assert_rejected(&dir, "check", "unknown or unavailable function");
}

#[test]
fn rejects_cross_module_call_from_module() {
    let dir = project(&[
        ("core.aipl", "use a\nmain:\n    print(a.one())\n"),
        ("a.aipl", "function one():\n    return b.two()\n"),
        ("b.aipl", "function two():\n    return 2\n"),
        ("dependencies.aipl", ""),
        ("requirements.aipl", ""),
    ]);
    assert_rejected(&dir, "check", "module access denied: a -> b");
}

#[test]
fn rejects_math_without_dependency() {
    let dir = demo_with(&[("dependencies.aipl", "")]);
    assert_rejected(&dir, "check", "math access denied: calc");
}

#[test]
fn rejects_short_assignment() {
    let dir = demo_with(&[(
        "calc.aipl",
        "function add(a, b):\n    int value = a\n    value += b\n    return value\n",
    )]);
    assert_rejected(&dir, "check", "invalid identifier");
}

#[test]
fn false_contract_is_violated_and_blocks_build() {
    let dir = demo_with(&[("requirements.aipl", "require calc.add: result == a - b\n")]);
    let out = run(&dir, "build");
    assert!(!out.status.success(), "build must fail");
    let text = stdout(&out);
    assert!(text.contains("VIOLATED: calc.add"), "{text}");
    assert!(text.contains("counterexample:"), "{text}");
}

#[test]
fn unprovable_contract_is_unknown_and_blocks_build() {
    let dir = demo_with(&[("requirements.aipl", "require calc.add: result == b + a\n")]);
    let out = run(&dir, "build");
    assert!(!out.status.success(), "build must fail on UNKNOWN contract");
    assert!(
        stdout(&out).contains("UNKNOWN: calc.add"),
        "{}",
        stdout(&out)
    );
}

#[test]
fn contract_on_function_with_calls_is_unknown() {
    let dir = demo_with(&[("requirements.aipl", "require calc.absolute: result == a\n")]);
    let out = run(&dir, "build");
    assert!(!out.status.success());
    assert!(
        stdout(&out).contains("UNKNOWN: calc.absolute"),
        "{}",
        stdout(&out)
    );
}

#[test]
fn rejects_out_of_range_literal() {
    let dir = project(&[
        ("core.aipl", "main:\n    print(9223372036854775808)\n"),
        ("dependencies.aipl", ""),
        ("requirements.aipl", ""),
    ]);
    assert_rejected(&dir, "check", "invalid numeric literal");
}

#[test]
fn empty_manifests_are_allowed() {
    let dir = project(&[
        ("core.aipl", "main:\n    print(1)\n"),
        ("dependencies.aipl", ""),
        ("requirements.aipl", ""),
    ]);
    let out = run(&dir, "check");
    assert!(out.status.success(), "{}", stderr(&out));
}

#[test]
fn rejects_duplicate_variable() {
    let dir = demo_with(&[(
        "calc.aipl",
        "function add(a, b):\n    int value = a\n    int value = b\n    return value\n",
    )]);
    assert_rejected(&dir, "check", "duplicate variable");
}

#[test]
fn rejects_undeclared_variable() {
    let dir = demo_with(&[(
        "calc.aipl",
        "function add(a, b):\n    value = a + b\n    return value\n",
    )]);
    assert_rejected(&dir, "check", "undeclared variable");
}

#[test]
fn rejects_missing_return() {
    let dir = demo_with(&[("calc.aipl", "function add(a, b):\n    int value = a + b\n")]);
    assert_rejected(&dir, "check", "missing return");
}

#[test]
fn rejects_unreachable_statement() {
    let dir = demo_with(&[(
        "calc.aipl",
        "function add(a, b):\n    return a\n    return b\n",
    )]);
    assert_rejected(&dir, "check", "unreachable statement");
}

#[test]
fn rejects_return_in_main() {
    let dir = project(&[
        ("core.aipl", "main:\n    return 1\n"),
        ("dependencies.aipl", ""),
        ("requirements.aipl", ""),
    ]);
    assert_rejected(&dir, "check", "return in main");
}

#[test]
fn rejects_print_outside_core() {
    let dir = demo_with(&[(
        "calc.aipl",
        "function add(a, b):\n    print(a)\n    return a + b\n",
    )]);
    assert_rejected(&dir, "check", "print only allowed in core");
}

#[test]
fn rejects_missing_main() {
    let dir = project(&[
        ("core.aipl", "use calc\n"),
        ("calc.aipl", "function add(a, b):\n    return a + b\n"),
        ("dependencies.aipl", ""),
        ("requirements.aipl", ""),
    ]);
    assert_rejected(&dir, "check", "missing main:");
}

#[test]
fn rejects_reserved_module_math() {
    let dir = project(&[
        ("core.aipl", "main:\n    print(1)\n"),
        ("math.aipl", "function one():\n    return 1\n"),
        ("dependencies.aipl", ""),
        ("requirements.aipl", ""),
    ]);
    assert_rejected(&dir, "check", "reserved module math");
}

#[test]
fn rejects_wrong_argument_count() {
    let dir = demo_with(&[("core.aipl", "use calc\nmain:\n    print(calc.add(1))\n")]);
    assert_rejected(&dir, "check", "wrong argument count: calc.add");
}

#[test]
fn rejects_duplicate_function() {
    let dir = demo_with(&[(
        "calc.aipl",
        "function add(a, b):\n    return a + b\n\nfunction add(a, b):\n    return a\n",
    )]);
    assert_rejected(&dir, "check", "duplicate function");
}

#[test]
fn rejects_duplicate_parameter() {
    let dir = demo_with(&[("calc.aipl", "function add(a, a):\n    return a\n")]);
    assert_rejected(&dir, "check", "duplicate parameter");
}

#[test]
fn rejects_unknown_contract_target() {
    let dir = demo_with(&[("requirements.aipl", "require calc.missing: result == a\n")]);
    assert_rejected(&dir, "check", "unknown contract target");
}

#[test]
fn rejects_contract_variable_outside_params() {
    let dir = demo_with(&[("requirements.aipl", "require calc.add: result == a + c\n")]);
    assert_rejected(&dir, "check", "unknown parameter c");
}

#[test]
fn rejects_calls_in_contracts() {
    let dir = demo_with(&[(
        "requirements.aipl",
        "require calc.add: result == calc.add(a, b)\n",
    )]);
    assert_rejected(&dir, "check", "calls are not allowed in contracts");
}

#[test]
fn rejects_unclosed_indent_nesting() {
    let dir = demo_with(&[(
        "calc.aipl",
        "function add(a, b):\n        int value = a\n    return value\n",
    )]);
    assert_rejected(&dir, "check", "unexpected indentation");
}

#[test]
fn rejects_invalid_identifier_characters() {
    let dir = demo_with(&[(
        "calc.aipl",
        "function add(a, b):\n    int значение = a\n    return значение\n",
    )]);
    assert_rejected(&dir, "check", "invalid identifier");
}
