use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn project(files: &[(&str, &str)]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "aiplc-s1-{}-{}",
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

fn build_and_run(dir: &Path, expected_lines: &[&str]) {
    let out = run(dir, "build");
    assert!(out.status.success(), "build failed: {}", stderr(&out));
    let exe = dir
        .join("build")
        .join(if cfg!(windows) { "app.exe" } else { "app" });
    let run_out = Command::new(exe).output().expect("run built app");
    assert!(
        run_out.status.success(),
        "app failed: {}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    let text = stdout(&run_out);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines, expected_lines, "app output mismatch");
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

const EMPTY_MANIFESTS: &[(&str, &str)] = &[("dependencies.aipl", ""), ("requirements.aipl", "")];

fn manifests() -> Vec<(&'static str, &'static str)> {
    EMPTY_MANIFESTS.to_vec()
}

fn app(core: &str) -> PathBuf {
    let mut files = vec![("core.aipl", core)];
    files.extend(manifests());
    project(&files)
}

#[test]
fn control_flow_and_logic() {
    let dir = app(
        "main:\n    int total = 0\n    for i in range(0, 5):\n        total = total + i\n    print(total)\n    int n = 0\n    while n < 3:\n        n = n + 1\n        if n == 2:\n            continue\n        print(n)\n    if total == 10 and n == 3:\n        print(\"ok\")\n    else:\n        print(\"bad\")\n",
    );
    build_and_run(&dir, &["10", "1", "3", "ok"]);
}

#[test]
fn break_loop() {
    let dir = app(
        "main:\n    int n = 0\n    while true:\n        n = n + 1\n        if n == 4:\n            break\n    print(n)\n",
    );
    build_and_run(&dir, &["4"]);
}

#[test]
fn strings_arrays_push_index() {
    let dir = app(
        "main:\n    string s = \"ab\"\n    s = s + \"cd\"\n    print(s)\n    print(len(s))\n    print(s[0])\n    array<int> a = [1, 2]\n    push(a, 3)\n    print(a[2])\n    a[0] = 10\n    print(a[0])\n    print(char(98))\n    print(len(range(5, 0)))\n",
    );
    build_and_run(&dir, &["abcd", "4", "97", "3", "10", "b", "0"]);
}

#[test]
fn utf8_string_is_byte_indexed() {
    let dir = app("main:\n    string s = \"é\"\n    print(len(s))\n    print(s[0])\n");
    build_and_run(&dir, &["2", "195"]);
}

#[test]
fn structs_variants_match() {
    let mut files = vec![
        (
            "shapes.aipl",
            "struct Point:\n    x: int\n    y: int\n\nvariant Shape:\n    circle(int)\n    point\n\nfunction area(s):\n    match s:\n        circle(r):\n            return r * r\n        point:\n            return 0\n\nfunction make(r):\n    return Shape.circle(r)\n\nfunction describe(p):\n    return to_string(p.x) + \",\" + to_string(p.y)\n",
        ),
        (
            "core.aipl",
            "use shapes\nmain:\n    shapes.Shape s = shapes.make(3)\n    print(shapes.area(s))\n    print(shapes.area(shapes.Shape.point))\n    shapes.Point p = shapes.Point { x: 1, y: 2 }\n    p.x = 5\n    print(shapes.describe(p))\n",
        ),
    ];
    files.extend(manifests());
    let dir = project(&files);
    build_and_run(&dir, &["9", "0", "5,2"]);
}

#[test]
fn match_infers_scrutinee_from_ctors() {
    let dir = project(&[
        (
            "calc.aipl",
            "variant Shape:\n    circle(int)\n    point\n\nfunction area(s):\n    match s:\n        circle(r):\n            return r * r\n        point:\n            return 0\n",
        ),
        (
            "core.aipl",
            "use calc\nmain:\n    calc.Shape s = calc.Shape.circle(2)\n    print(calc.area(s))\n",
        ),
        ("dependencies.aipl", ""),
        ("requirements.aipl", ""),
    ]);
    build_and_run(&dir, &["4"]);
}

#[test]
fn option_result_match() {
    let dir = app(
        "main:\n    option<int> x = some(3)\n    match x:\n        some(v):\n            print(v)\n        none:\n            print(0)\n    option<int> y = none\n    match y:\n        some(v):\n            print(v)\n        none:\n            print(9)\n",
    );
    build_and_run(&dir, &["3", "9"]);
}

#[test]
fn file_io_roundtrip() {
    let dir = app(
        "main:\n    result<int, string> w = write_file(\"data.txt\", \"hello\")\n    match w:\n        ok(n):\n            print(n)\n        error(msg):\n            print(msg)\n    result<string, string> r = read_file(\"data.txt\")\n    match r:\n        ok(content):\n            print(content)\n        error(msg):\n            print(msg)\n    result<string, string> bad = read_file(\"missing.txt\")\n    match bad:\n        ok(content):\n            print(content)\n        error(msg):\n            print(\"err\")\n",
    );
    build_and_run(&dir, &["0", "hello", "err"]);
}

#[test]
fn byte_int_conversions() {
    let dir = app("main:\n    byte b = byte(259)\n    print(b)\n    print(int(b))\n");
    build_and_run(&dir, &["3", "3"]);
}

#[test]
fn type_inference_chain() {
    let dir = project(&[
        (
            "calc.aipl",
            "function add(a, b):\n    return a + b\n\nfunction double(x):\n    return add(x, x)\n",
        ),
        ("core.aipl", "use calc\nmain:\n    print(calc.double(6))\n"),
        ("dependencies.aipl", ""),
        ("requirements.aipl", ""),
    ]);
    build_and_run(&dir, &["12"]);
}

#[test]
fn recursion_works() {
    let dir = project(&[
        (
            "calc.aipl",
            "function fact(n):\n    if n <= 1:\n        return 1\n    else:\n        return n * fact(n - 1)\n",
        ),
        ("core.aipl", "use calc\nmain:\n    print(calc.fact(5))\n"),
        ("dependencies.aipl", ""),
        ("requirements.aipl", ""),
    ]);
    build_and_run(&dir, &["120"]);
}

#[test]
fn division_by_zero_traps_with_exit_3() {
    let dir = app("main:\n    print(1 / 0)\n");
    let out = run(&dir, "build");
    assert!(out.status.success(), "{}", stderr(&out));
    let exe = dir
        .join("build")
        .join(if cfg!(windows) { "app.exe" } else { "app" });
    let run_out = Command::new(exe).output().expect("run built app");
    assert_eq!(run_out.status.code(), Some(3));
    assert!(
        String::from_utf8_lossy(&run_out.stderr).contains("AIPL_RUNTIME_ERROR: division by zero")
    );
}

#[test]
fn index_out_of_bounds_traps_with_exit_3() {
    let dir = app("main:\n    array<int> a = [1]\n    print(a[5])\n");
    let out = run(&dir, "build");
    assert!(out.status.success(), "{}", stderr(&out));
    let exe = dir
        .join("build")
        .join(if cfg!(windows) { "app.exe" } else { "app" });
    let run_out = Command::new(exe).output().expect("run built app");
    assert_eq!(run_out.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&run_out.stderr)
        .contains("AIPL_RUNTIME_ERROR: index out of bounds"));
}

#[test]
fn string_index_out_of_bounds_traps() {
    let dir = app("main:\n    string s = \"ab\"\n    print(s[2])\n");
    let out = run(&dir, "build");
    assert!(out.status.success(), "{}", stderr(&out));
    let exe = dir
        .join("build")
        .join(if cfg!(windows) { "app.exe" } else { "app" });
    let run_out = Command::new(exe).output().expect("run built app");
    assert_eq!(run_out.status.code(), Some(3));
}

#[test]
fn lazy_logic_does_not_trap() {
    let dir = app(
        "main:\n    bool b = false and (1 / 0 == 0)\n    print(b)\n    bool c = true or (1 / 0 == 0)\n    print(c)\n",
    );
    build_and_run(&dir, &["false", "true"]);
}

#[test]
fn wrong_type_int_vs_string() {
    let dir = app("main:\n    int x = \"s\"\n");
    assert_rejected(&dir, "check", "type mismatch");
}

#[test]
fn wrong_type_if_condition() {
    let dir = app("main:\n    if 1:\n        print(1)\n");
    assert_rejected(&dir, "check", "type mismatch");
}

#[test]
fn wrong_argument_type() {
    let dir = project(&[
        ("calc.aipl", "function add(a, b):\n    return a + b\n"),
        (
            "core.aipl",
            "use calc\nmain:\n    print(calc.add(1, \"x\"))\n",
        ),
        ("dependencies.aipl", ""),
        ("requirements.aipl", ""),
    ]);
    assert_rejected(&dir, "check", "type mismatch");
}

#[test]
fn cannot_assign_to_parameter() {
    let dir = project(&[
        ("calc.aipl", "function f(a):\n    a = 1\n    return a\n"),
        ("core.aipl", "use calc\nmain:\n    print(calc.f(1))\n"),
        ("dependencies.aipl", ""),
        ("requirements.aipl", ""),
    ]);
    assert_rejected(&dir, "check", "cannot assign to parameter");
}

#[test]
fn cannot_push_to_parameter() {
    let dir = project(&[
        (
            "calc.aipl",
            "function f(a):\n    push(a, 1)\n    return 0\n",
        ),
        (
            "core.aipl",
            "use calc\nmain:\n    array<int> x = [1]\n    print(calc.f(x))\n",
        ),
        ("dependencies.aipl", ""),
        ("requirements.aipl", ""),
    ]);
    assert_rejected(&dir, "check", "cannot mutate parameter");
}

#[test]
fn cannot_mutate_parameter_field() {
    let dir = project(&[
        (
            "calc.aipl",
            "struct Point:\n    x: int\n\nfunction f(p):\n    p.x = 1\n    return 0\n",
        ),
        (
            "core.aipl",
            "use calc\nmain:\n    calc.Point p = calc.Point { x: 1 }\n    print(calc.f(p))\n",
        ),
        ("dependencies.aipl", ""),
        ("requirements.aipl", ""),
    ]);
    assert_rejected(&dir, "check", "cannot mutate parameter");
}

#[test]
fn match_non_exhaustive_rejected() {
    let dir = app(
        "main:\n    option<int> x = some(1)\n    match x:\n        some(v):\n            print(v)\n",
    );
    assert_rejected(&dir, "check", "non-exhaustive match: missing none");
}

#[test]
fn match_duplicate_branch_rejected() {
    let dir = app(
        "main:\n    option<int> x = some(1)\n    match x:\n        some(a):\n            print(a)\n        some(b):\n            print(b)\n",
    );
    assert_rejected(&dir, "check", "duplicate branch some");
}

#[test]
fn match_wildcard_must_be_last() {
    let dir = app(
        "main:\n    option<int> x = some(1)\n    match x:\n        _:\n            print(1)\n        some(a):\n            print(a)\n",
    );
    assert_rejected(&dir, "check", "_ must be the last branch");
}

#[test]
fn match_on_scalar_rejected() {
    let dir = app("main:\n    int x = 1\n    match x:\n        _:\n            print(1)\n");
    assert_rejected(&dir, "check", "match requires variant");
}

#[test]
fn match_on_inline_constructor_rejected() {
    let dir = app("main:\n    match some(1):\n        some(v):\n            print(v)\n");
    assert_rejected(&dir, "check", "degenerate");
}

#[test]
fn recursive_type_without_array_rejected() {
    let dir = project(&[
        (
            "calc.aipl",
            "variant E:\n    node(E)\n\nfunction f(x):\n    return 0\n",
        ),
        ("core.aipl", "main:\n    print(1)\n"),
        ("dependencies.aipl", ""),
        ("requirements.aipl", ""),
    ]);
    assert_rejected(&dir, "check", "requires array indirection");
}

#[test]
fn recursive_type_with_array_accepted() {
    let dir = project(&[
        (
            "calc.aipl",
            "variant E:\n    leaf(int)\n    node(array<E>)\n\nfunction depth(e):\n    match e:\n        leaf(x):\n            return 1\n        node(children):\n            return 2\n",
        ),
        (
            "core.aipl",
            "use calc\nmain:\n    calc.E t = calc.E.leaf(1)\n    print(calc.depth(t))\n",
        ),
        ("dependencies.aipl", ""),
        ("requirements.aipl", ""),
    ]);
    build_and_run(&dir, &["1"]);
}

#[test]
fn ambiguous_parameter_type_rejected() {
    let dir = project(&[
        ("calc.aipl", "function unused(x):\n    return 0\n"),
        ("core.aipl", "use calc\nmain:\n    print(1)\n"),
        ("dependencies.aipl", ""),
        ("requirements.aipl", ""),
    ]);
    assert_rejected(&dir, "check", "cannot infer");
}

#[test]
fn io_in_module_rejected() {
    let dir = project(&[
        (
            "calc.aipl",
            "function f():\n    result<string, string> r = read_file(\"x\")\n    return 0\n",
        ),
        ("core.aipl", "use calc\nmain:\n    print(calc.f())\n"),
        ("dependencies.aipl", ""),
        ("requirements.aipl", ""),
    ]);
    assert_rejected(&dir, "check", "io only allowed in core");
}

#[test]
fn break_outside_loop_rejected() {
    let dir = app("main:\n    break\n");
    assert_rejected(&dir, "check", "break/continue outside loop");
}

#[test]
fn empty_array_literal_with_type_works() {
    let dir = app("main:\n    array<int> a = []\n    push(a, 7)\n    print(a[0])\n");
    build_and_run(&dir, &["7"]);
}

#[test]
fn nested_blocks_and_shadowing() {
    let dir = app(
        "main:\n    int x = 1\n    if true:\n        int y = 2\n        if true:\n            print(y)\n    print(x)\n",
    );
    build_and_run(&dir, &["2", "1"]);
}
