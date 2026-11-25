use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn project(files: &[(&str, &str)]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "aiplc-diff-{}-{}",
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

/// Дифференциальная проверка: нативный бинарник vs IR-интерпретатор.
fn differential(dir: &Path) {
    let out = run_compiler(dir, "build");
    assert!(
        out.status.success(),
        "build failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let exe = dir
        .join("build")
        .join(if cfg!(windows) { "app.exe" } else { "app" });
    let bin_run = Command::new(&exe)
        .current_dir(dir)
        .output()
        .expect("run binary");

    let project = aiplc::parser::load(dir).expect("load");
    let sigs = aiplc::semantic::check(&project).expect("check");
    let ir = aiplc::lower::lower_project(&project, &sigs).expect("lower");
    aiplc::irvalidate::validate(&project, &ir).expect("validate");
    let outcome = aiplc::ireval::run_main(&project, &ir, dir);

    let bin_stdout = String::from_utf8_lossy(&bin_run.stdout).into_owned();
    let bin_lines: Vec<&str> = bin_stdout.lines().collect();
    assert_eq!(
        bin_lines,
        outcome.stdout.as_slice(),
        "stdout mismatch (binary vs ir-interpreter)"
    );
    match outcome.result {
        Ok(code) => assert_eq!(
            bin_run.status.code(),
            Some(code as i32),
            "exit code mismatch"
        ),
        Err(trap) => {
            assert_eq!(bin_run.status.code(), Some(3), "trap expected");
            let stderr = String::from_utf8_lossy(&bin_run.stderr).into_owned();
            assert!(
                stderr.contains(&format!("AIPL_RUNTIME_ERROR: {trap}")),
                "trap message mismatch: {stderr}"
            );
        }
    }
}

fn app(core: &str) -> PathBuf {
    project(&[
        ("core.aipl", core),
        ("dependencies.aipl", ""),
        ("requirements.aipl", ""),
    ])
}

#[test]
fn diff_demo_arithmetic() {
    let dir = project(&[
        (
            "calc.aipl",
            "function add(a, b):\n    int value = a\n    value = value + b\n    return value\n",
        ),
        (
            "core.aipl",
            "use calc\nmain:\n    print(calc.add(10, 20))\n",
        ),
        ("dependencies.aipl", ""),
        ("requirements.aipl", "require calc.add: result == a + b\n"),
    ]);
    differential(&dir);
}

#[test]
fn diff_boundary_wrapping() {
    let dir = project(&[
        (
            "core.aipl",
            "main:\n    print(9223372036854775807 + 1)\n    print(math.abs(0 - 9223372036854775807 - 1))\n",
        ),
        ("dependencies.aipl", "dependency math\n"),
        ("requirements.aipl", ""),
    ]);
    differential(&dir);
}

#[test]
fn diff_control_flow() {
    let dir = app(
        "main:\n    int total = 0\n    for i in range(0, 6):\n        if i == 2:\n            continue\n        if i == 5:\n            break\n        total = total + i\n    print(total)\n    int n = 0\n    while n < 3:\n        n = n + 1\n    print(n)\n",
    );
    differential(&dir);
}

#[test]
fn diff_strings_arrays() {
    let dir = app(
        "main:\n    string s = \"ab\"\n    s = s + \"cd\"\n    print(s)\n    print(len(s))\n    print(s[0])\n    array<int> a = [1, 2]\n    push(a, 3)\n    a[0] = 10\n    print(a[0])\n    print(a[2])\n    print(char(98))\n",
    );
    differential(&dir);
}

#[test]
fn diff_structs_variants_match() {
    let dir = project(&[
        (
            "shapes.aipl",
            "struct Point:\n    x: int\n    y: int\n\nvariant Shape:\n    circle(int)\n    point\n\nfunction area(s):\n    match s:\n        circle(r):\n            return r * r\n        point:\n            return 0\n\nfunction make(r):\n    return Shape.circle(r)\n\nfunction describe(p):\n    return to_string(p.x) + \",\" + to_string(p.y)\n",
        ),
        (
            "core.aipl",
            "use shapes\nmain:\n    shapes.Shape s = shapes.make(3)\n    print(shapes.area(s))\n    print(shapes.area(shapes.Shape.point))\n    shapes.Point p = shapes.Point { x: 1, y: 2 }\n    p.x = 5\n    print(shapes.describe(p))\n",
        ),
        ("dependencies.aipl", ""),
        ("requirements.aipl", ""),
    ]);
    differential(&dir);
}

#[test]
fn diff_option_result_io() {
    let dir = app(
        "main:\n    option<int> x = some(3)\n    match x:\n        some(v):\n            print(v)\n        none:\n            print(0)\n    result<int, string> w = write_file(\"data.txt\", \"hello\")\n    match w:\n        ok(n):\n            print(n)\n        error(msg):\n            print(msg)\n    result<string, string> r = read_file(\"data.txt\")\n    match r:\n        ok(content):\n            print(content)\n        error(msg):\n            print(msg)\n",
    );
    differential(&dir);
}

#[test]
fn diff_division_by_zero_trap() {
    let dir = app("main:\n    print(1 / 0)\n");
    differential(&dir);
}

#[test]
fn diff_index_out_of_bounds_trap() {
    let dir = app("main:\n    array<int> a = [1]\n    print(a[7])\n");
    differential(&dir);
}

#[test]
fn diff_lazy_logic_no_trap() {
    let dir = app(
        "main:\n    bool b = false and (1 / 0 == 0)\n    print(b)\n    bool c = true or (1 / 0 == 0)\n    print(c)\n",
    );
    differential(&dir);
}

#[test]
fn diff_recursion() {
    let dir = project(&[
        (
            "calc.aipl",
            "function fact(n):\n    if n <= 1:\n        return 1\n    else:\n        return n * fact(n - 1)\n",
        ),
        ("core.aipl", "use calc\nmain:\n    print(calc.fact(10))\n"),
        ("dependencies.aipl", ""),
        ("requirements.aipl", ""),
    ]);
    differential(&dir);
}

#[test]
fn diff_nested_loops_breaks() {
    let dir = app(
        "main:\n    int total = 0\n    int i = 0\n    while i < 5:\n        int j = 0\n        while j < 5:\n            if j == 2:\n                break\n            total = total + j\n            j = j + 1\n        i = i + 1\n    print(total)\n",
    );
    differential(&dir);
}

#[test]
fn diff_match_extract_bindings() {
    let dir = project(&[
        (
            "calc.aipl",
            "variant E:\n    leaf(int)\n    node(array<E>)\n\nfunction depth(e):\n    match e:\n        leaf(x):\n            return x\n        node(children):\n            return len(children)\n",
        ),
        (
            "core.aipl",
            "use calc\nmain:\n    calc.E a = calc.E.leaf(42)\n    print(calc.depth(a))\n    array<calc.E> kids = []\n    push(kids, a)\n    calc.E t = calc.E.node(kids)\n    print(calc.depth(t))\n",
        ),
        ("dependencies.aipl", ""),
        ("requirements.aipl", ""),
    ]);
    differential(&dir);
}

#[test]
fn diff_set_and_fieldset_values() {
    let dir = project(&[
        (
            "calc.aipl",
            "struct Acc:\n    total: int\n    count: int\n\nfunction bump(a, d):\n    Acc r = a\n    r.total = r.total + d\n    r.count = r.count + 1\n    return r\n",
        ),
        (
            "core.aipl",
            "use calc\nmain:\n    calc.Acc a = calc.Acc { total: 0, count: 0 }\n    calc.Acc b = calc.bump(a, 5)\n    calc.Acc c = calc.bump(b, 7)\n    print(c.total)\n    print(c.count)\n    array<int> xs = [1, 2, 3]\n    xs[1] = 9\n    print(xs[1])\n",
        ),
        ("dependencies.aipl", ""),
        ("requirements.aipl", ""),
    ]);
    differential(&dir);
}
