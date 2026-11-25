use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn project(files: &[(&str, &str)]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "aiplc-blt-{}-{}",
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

fn run_compiler(dir: &Path, cmd: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_aiplc"))
        .arg(cmd)
        .arg(dir)
        .output()
        .expect("run aiplc")
}

fn build(dir: &Path) -> PathBuf {
    let out = run_compiler(dir, "build");
    assert!(
        out.status.success(),
        "build failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    dir.join("build")
        .join(if cfg!(windows) { "app.exe" } else { "app" })
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn app(core: &str) -> PathBuf {
    project(&[
        ("core.aipl", core),
        ("dependencies.aipl", ""),
        ("requirements.aipl", ""),
    ])
}

#[test]
fn args_returns_process_arguments() {
    let dir = app("main:\n    array<string> a = args()\n    print(len(a))\n");
    let exe = build(&dir);
    let out = Command::new(&exe).output().expect("run");
    assert_eq!(stdout(&out).trim(), "1");
    let out = Command::new(&exe).args(["x", "y"]).output().expect("run");
    assert_eq!(stdout(&out).trim(), "3");
}

#[test]
fn list_dir_returns_sorted_names() {
    let dir = app(
        "main:\n    result<array<string>, string> r = list_dir(\"data\")\n    match r:\n        ok(names):\n            for n in names:\n                print(n)\n        error(msg):\n            print(msg)\n",
    );
    let exe = build(&dir);
    fs::create_dir_all(dir.join("data")).unwrap();
    fs::write(dir.join("data/b.txt"), "").unwrap();
    fs::write(dir.join("data/a.txt"), "").unwrap();
    fs::write(dir.join("data/c.aipl"), "").unwrap();
    let out = Command::new(&exe).current_dir(&dir).output().expect("run");
    let text = stdout(&out);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines, ["a.txt", "b.txt", "c.aipl"]);
}

#[test]
fn list_dir_missing_is_error_value() {
    let dir = app(
        "main:\n    result<array<string>, string> r = list_dir(\"missing\")\n    match r:\n        ok(names):\n            print(len(names))\n        error(msg):\n            print(\"err\")\n",
    );
    let exe = build(&dir);
    let out = Command::new(&exe).current_dir(&dir).output().expect("run");
    assert_eq!(stdout(&out).trim(), "err");
}

#[test]
fn run_process_captures_output() {
    let dir = app(
        "main:\n    array<string> a = [\"hello\"]\n    array<string> r = run_process(\"echo\", a, \"\")\n    print(r[0])\n    print(r[1])\n",
    );
    let exe = build(&dir);
    let out = Command::new(&exe).current_dir(&dir).output().expect("run");
    let text = stdout(&out);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines, ["0", "hello", ""]);
}

#[test]
fn run_process_missing_program_is_defined() {
    let dir = app(
        "main:\n    array<string> r = run_process(\"nonexistent-program-xyz\", [], \"\")\n    print(r[0])\n",
    );
    let exe = build(&dir);
    let out = Command::new(&exe).current_dir(&dir).output().expect("run");
    assert_eq!(stdout(&out).trim(), "-1");
}

#[test]
fn new_builtins_are_core_only() {
    let dir = project(&[
        ("calc.aipl", "function f():\n    return len(args())\n"),
        ("core.aipl", "use calc\nmain:\n    print(calc.f())\n"),
        ("dependencies.aipl", ""),
        ("requirements.aipl", ""),
    ]);
    let out = run_compiler(&dir, "check");
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("io only allowed in core"),
        "{}",
        stderr(&out)
    );
}
