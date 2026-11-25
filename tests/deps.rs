use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn project(files: &[(&str, &str)]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "aiplc-deps-{}-{}",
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

const LEXER: &str =
    "struct Token:\n    kind: int\n\nfunction make(k):\n    return Token { kind: k }\n\nfunction code(t):\n    return t.kind\n";
const PARSER: &str =
    "function parse_one(k):\n    lexer.Token t = lexer.make(k)\n    return lexer.code(t)\n";

#[test]
fn declared_dependency_allows_cross_module_call() {
    let dir = project(&[
        ("lexer.aipl", LEXER),
        ("parser.aipl", PARSER),
        (
            "core.aipl",
            "use parser\nmain:\n    print(parser.parse_one(7))\n",
        ),
        ("dependencies.aipl", "dependency lexer for [parser.aipl]\n"),
        ("requirements.aipl", ""),
    ]);
    let out = run(&dir, "build");
    assert!(out.status.success(), "{}", stderr(&out));
    let exe = dir
        .join("build")
        .join(if cfg!(windows) { "app.exe" } else { "app" });
    let run_out = Command::new(exe).output().expect("run app");
    assert_eq!(stdout(&run_out).trim(), "7");
}

#[test]
fn missing_dependency_denies_cross_module_call() {
    let dir = project(&[
        ("lexer.aipl", LEXER),
        (
            "parser.aipl",
            "function parse_one(k):\n    return lexer.code(lexer.make(k))\n",
        ),
        (
            "core.aipl",
            "use parser\nmain:\n    print(parser.parse_one(7))\n",
        ),
        ("dependencies.aipl", ""),
        ("requirements.aipl", ""),
    ]);
    assert_rejected(&dir, "check", "module access denied: parser -> lexer");
}

#[test]
fn missing_dependency_denies_type_access() {
    let dir = project(&[
        ("lexer.aipl", LEXER),
        ("parser.aipl", PARSER),
        ("core.aipl", "main:\n    print(1)\n"),
        ("dependencies.aipl", ""),
        ("requirements.aipl", ""),
    ]);
    assert_rejected(&dir, "check", "type access denied: parser -> lexer");
}

#[test]
fn bare_dependency_grants_all_modules() {
    let dir = project(&[
        ("lexer.aipl", LEXER),
        ("parser.aipl", PARSER),
        (
            "other.aipl",
            "function use_it(k):\n    return lexer.code(lexer.make(k))\n",
        ),
        (
            "core.aipl",
            "use parser\nuse other\nmain:\n    print(parser.parse_one(1))\n    print(other.use_it(2))\n",
        ),
        ("dependencies.aipl", "dependency lexer\n"),
        ("requirements.aipl", ""),
    ]);
    let out = run(&dir, "build");
    assert!(out.status.success(), "{}", stderr(&out));
}

#[test]
fn unknown_dependency_rejected() {
    let dir = project(&[
        ("core.aipl", "main:\n    print(1)\n"),
        ("dependencies.aipl", "dependency ghost\n"),
        ("requirements.aipl", ""),
    ]);
    assert_rejected(&dir, "check", "unsupported dependency: ghost");
}

#[test]
fn self_dependency_rejected() {
    let dir = project(&[
        ("lexer.aipl", LEXER),
        ("core.aipl", "main:\n    print(1)\n"),
        ("dependencies.aipl", "dependency lexer for [lexer.aipl]\n"),
        ("requirements.aipl", ""),
    ]);
    assert_rejected(&dir, "check", "self dependency");
}

#[test]
fn math_dependency_still_scoped() {
    let dir = project(&[
        (
            "calc.aipl",
            "function absolute(a):\n    return math.abs(a)\n",
        ),
        (
            "core.aipl",
            "use calc\nmain:\n    print(calc.absolute(0 - 5))\n",
        ),
        ("dependencies.aipl", "dependency math for [calc.aipl]\n"),
        ("requirements.aipl", ""),
    ]);
    let out = run(&dir, "build");
    assert!(out.status.success(), "{}", stderr(&out));
    let exe = dir
        .join("build")
        .join(if cfg!(windows) { "app.exe" } else { "app" });
    let run_out = Command::new(exe).output().expect("run app");
    assert_eq!(stdout(&run_out).trim(), "5");
}
