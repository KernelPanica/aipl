use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

/// Копирует пример во временный каталог (изоляция от параллельных тестов).
fn copy_example(name: &str) -> PathBuf {
    let src = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("examples")
        .join(name);
    let dir = std::env::temp_dir().join(format!(
        "aiplc-trial-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp dir");
    for entry in fs::read_dir(&src).expect("read example dir") {
        let entry = entry.expect("dir entry");
        if entry.path().extension().and_then(|x| x.to_str()) == Some("aipl") {
            fs::copy(entry.path(), dir.join(entry.file_name())).expect("copy");
        }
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

fn run_app(dir: &Path, source: &str) -> Output {
    let out = run_compiler(dir, "build");
    assert!(
        out.status.success(),
        "build failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    fs::write(dir.join("source.aipl"), source).expect("write source");
    let exe = dir
        .join("build")
        .join(if cfg!(windows) { "app.exe" } else { "app" });
    let out = Command::new(exe)
        .current_dir(dir)
        .output()
        .expect("run trial app");
    assert!(
        out.status.success(),
        "trial app must exit 0: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn trial_lexer_valid_input() {
    let dir = copy_example("aipl-lexer");
    let out = run_app(&dir, "int x = 1 + 2\nprint(x)\n");
    let text = stdout(&out);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines,
        ["1:int", "1:x", "4:=", "2:1", "4:+", "2:2", "5:", "1:print", "4:(", "1:x", "4:)", "5:"]
    );
}

#[test]
fn trial_lexer_invalid_input_is_defined_error() {
    let dir = copy_example("aipl-lexer");
    let out = run_app(&dir, "x = ~");
    assert_eq!(stdout(&out).trim(), "error: invalid character at 4");
}

#[test]
fn trial_lexer_unterminated_string() {
    let dir = copy_example("aipl-lexer");
    let out = run_app(&dir, "x = \"abc");
    assert_eq!(stdout(&out).trim(), "error: unterminated string");
}

#[test]
fn trial_parser_valid_input() {
    let dir = copy_example("aipl-parser");
    let out = run_app(
        &dir,
        "int x = 1 + 2 * 3\nx = x - 4\nprint(x * 2)\nreturn x\n",
    );
    let text = stdout(&out);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines,
        [
            "int x = (1 + (2 * 3))",
            "x = (x - 4)",
            "print((x * 2))",
            "return x"
        ]
    );
}

#[test]
fn trial_parser_calls_and_parens() {
    let dir = copy_example("aipl-parser");
    let out = run_app(&dir, "int y = f(1, 2) * (3 + 4)\n");
    let text = stdout(&out);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines, ["int y = (f(1,2) * (3 + 4))"]);
}

#[test]
fn trial_parser_invalid_input_is_defined_error() {
    let dir = copy_example("aipl-parser");
    let out = run_app(&dir, "int x = (1 +\n");
    assert_eq!(stdout(&out).trim(), "parse: expected expression");
}
