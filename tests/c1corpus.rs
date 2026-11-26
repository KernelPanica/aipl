// Общий корпус сравнения C0/C1 (карточка STAGE-03): принятие/отклонение,
// диагностика, поведение собранных бинарников. C1 не вызывает C0.
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn c0() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_aiplc"))
}

fn c1() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("compiler/build/app")
}

fn project(files: &[(&str, &str)]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "aiplc-corpus-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create corpus dir");
    for (name, content) in files {
        fs::write(dir.join(name), content).expect("write corpus file");
    }
    dir
}

fn run(bin: &Path, dir: &Path, cmd: &str) -> Output {
    Command::new(bin)
        .arg(cmd)
        .arg(dir)
        .output()
        .expect("run compiler")
}

fn combined(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// Принятие/отклонение и коды ошибок C0 vs C1 на одном проекте.
fn compare_check(files: &[(&str, &str)]) {
    let dir = project(files);
    let c0_out = run(&c0(), &dir, "check");
    let c1_out = run(&c1(), &dir, "check");
    assert_eq!(
        c0_out.status.success(),
        c1_out.status.success(),
        "accept/reject mismatch on {:?}: c0={} c1={}",
        files,
        combined(&c0_out),
        combined(&c1_out)
    );
    // нормализованная диагностика: код класса ошибки
    let d0 = combined(&c0_out);
    let d1 = combined(&c1_out);
    let code0 = d0.split('[').nth(1).and_then(|s| s.split(']').next());
    let code1 = d1.split('[').nth(1).and_then(|s| s.split(']').next());
    assert_eq!(
        code0, code1,
        "diagnostic code mismatch on {files:?}: c0={d0} c1={d1}"
    );
}

/// Поведение бинарников, собранных C0 и C1, совпадает.
fn compare_build_run(files: &[(&str, &str)]) {
    let dir0 = project(files);
    let dir1 = project(files);
    let c0_build = run(&c0(), &dir0, "build");
    let c1_build = run(&c1(), &dir1, "build");
    assert_eq!(
        c0_build.status.success(),
        c1_build.status.success(),
        "build accept/reject mismatch on {files:?}: c0={} c1={}",
        combined(&c0_build),
        combined(&c1_build)
    );
    if !c0_build.status.success() {
        return;
    }
    let app0 = dir0.join("build/app");
    let app1 = dir1.join("build/app");
    let r0 = Command::new(&app0)
        .current_dir(&dir0)
        .output()
        .expect("run c0 app");
    let r1 = Command::new(&app1)
        .current_dir(&dir1)
        .output()
        .expect("run c1 app");
    assert_eq!(r0.status.code(), r1.status.code(), "exit code mismatch");
    assert_eq!(
        String::from_utf8_lossy(&r0.stdout),
        String::from_utf8_lossy(&r1.stdout),
        "stdout mismatch between C0-built and C1-built binaries"
    );
}

fn manifests() -> Vec<(&'static str, &'static str)> {
    vec![("dependencies.aipl", ""), ("requirements.aipl", "")]
}

const CALC: &str = "function add(a, b):\n    return a + b\n";

#[test]
fn corpus_positive_arithmetic() {
    let mut f = vec![
        ("calc.aipl", CALC),
        (
            "core.aipl",
            "use calc\nmain:\n    print(calc.add(10, 20))\n",
        ),
    ];
    f.extend(manifests());
    compare_check(&f);
    compare_build_run(&f);
}

#[test]
fn corpus_wrapping_boundary() {
    let f = vec![
        (
            "core.aipl",
            "main:\n    print(9223372036854775807 + 1)\n    print(math.abs(0 - 9223372036854775807 - 1))\n",
        ),
        ("dependencies.aipl", "dependency math\n"),
        ("requirements.aipl", ""),
    ];
    compare_check(&f);
    compare_build_run(&f);
}

#[test]
fn corpus_contract_proven() {
    let mut f = vec![
        ("calc.aipl", CALC),
        ("core.aipl", "use calc\nmain:\n    print(calc.add(1, 2))\n"),
        ("dependencies.aipl", ""),
        ("requirements.aipl", "require calc.add: result == a + b\n"),
    ];
    compare_check(&f);
    compare_build_run(&f);
}

#[test]
fn corpus_contract_violated() {
    let f = vec![
        ("calc.aipl", CALC),
        ("core.aipl", "use calc\nmain:\n    print(calc.add(1, 2))\n"),
        ("dependencies.aipl", ""),
        ("requirements.aipl", "require calc.add: result == a - b\n"),
    ];
    compare_check(&f);
}

#[test]
fn corpus_contract_unknown_blocks() {
    let f = vec![
        ("calc.aipl", CALC),
        ("core.aipl", "use calc\nmain:\n    print(calc.add(1, 2))\n"),
        ("dependencies.aipl", ""),
        ("requirements.aipl", "require calc.add: result == b + a\n"),
    ];
    compare_check(&f);
}

#[test]
fn corpus_type_error_rejected() {
    let mut f = vec![("core.aipl", "main:\n    int x = \"s\"\n")];
    f.extend(manifests());
    compare_check(&f);
}

#[test]
fn corpus_memory_error_rejected() {
    let f = vec![
        ("calc.aipl", "function f(a):\n    a = 1\n    return a\n"),
        ("core.aipl", "use calc\nmain:\n    print(calc.f(1))\n"),
        ("dependencies.aipl", ""),
        ("requirements.aipl", ""),
    ];
    compare_check(&f);
}

#[test]
fn corpus_structs_variants_match() {
    let f = vec![
        (
            "shapes.aipl",
            "struct Point:\n    x: int\n    y: int\n\nvariant Shape:\n    circle(int)\n    point\n\nfunction area(s):\n    match s:\n        circle(r):\n            return r * r\n        point:\n            return 0\n",
        ),
        (
            "core.aipl",
            "use shapes\nmain:\n    shapes.Shape s = shapes.Shape.circle(3)\n    print(shapes.area(s))\n",
        ),
        ("dependencies.aipl", ""),
        ("requirements.aipl", ""),
    ];
    compare_check(&f);
    compare_build_run(&f);
}

#[test]
fn corpus_multimodule_dependency() {
    let f = vec![
        ("lexer.aipl", "struct Token:\n    kind: int\n\nfunction make(k):\n    return Token { kind: k }\n\nfunction code(t):\n    return t.kind\n"),
        ("parser.aipl", "function parse_one(k):\n    lexer.Token t = lexer.make(k)\n    return lexer.code(t)\n"),
        ("core.aipl", "use parser\nmain:\n    print(parser.parse_one(7))\n"),
        ("dependencies.aipl", "dependency lexer for [parser.aipl]\n"),
        ("requirements.aipl", ""),
    ];
    compare_check(&f);
    compare_build_run(&f);
}

#[test]
fn corpus_control_flow() {
    let mut f = vec![(
        "core.aipl",
        "main:\n    int total = 0\n    for i in range(0, 5):\n        if i == 2:\n            continue\n        total = total + i\n    print(total)\n    int n = 0\n    while n < 3:\n        n = n + 1\n    print(n)\n")];
    f.extend(manifests());
    compare_check(&f);
    compare_build_run(&f);
}

#[test]
fn corpus_io_and_file() {
    let mut f = vec![(
        "core.aipl",
        "main:\n    result<int, string> w = write_file(\"data.txt\", \"hi\")\n    match w:\n        ok(n):\n            print(n)\n        error(m):\n            print(m)\n    result<string, string> r = read_file(\"data.txt\")\n    match r:\n        ok(c):\n            print(c)\n        error(m):\n            print(m)\n")];
    f.extend(manifests());
    compare_build_run(&f);
}
