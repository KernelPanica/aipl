//! Compare independently lowered, canonical SSA IR from fresh source-built C1.
mod support;

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn compare(files: &[(&str, &str)]) {
    let dir = std::env::temp_dir().join(format!(
        "aipl-c1-ir-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&dir).expect("new IR fixture");
    for (name, text) in files {
        fs::write(dir.join(name), text).expect("write IR fixture");
    }
    for name in ["dependencies.aipl", "requirements.aipl"] {
        if !dir.join(name).exists() {
            fs::write(dir.join(name), "").expect("write empty manifest");
        }
    }
    let mut outputs = Vec::new();
    for bin in [PathBuf::from(env!("CARGO_BIN_EXE_aiplc")), support::c1()] {
        for _ in 0..2 {
            let result = Command::new(&bin)
                .arg("ir")
                .arg(&dir)
                .output()
                .expect("emit IR");
            assert!(
                result.status.success(),
                "{} IR failed: {}{}",
                bin.display(),
                String::from_utf8_lossy(&result.stdout),
                String::from_utf8_lossy(&result.stderr)
            );
            assert!(result.stdout.starts_with(b"aipl-ir 1\n"));
            // C1 uses print for CLI output, which adds one terminal newline.
            let text = String::from_utf8(result.stdout).expect("UTF-8 IR");
            outputs.push(text.trim_end_matches('\n').to_owned());
        }
    }
    assert_eq!(outputs[0], outputs[1], "C0 IR changed across processes");
    assert_eq!(outputs[2], outputs[3], "C1 IR changed across processes");
    assert_eq!(outputs[0], outputs[2], "C0/C1 canonical IR differs");
    fs::remove_dir_all(dir).expect("remove IR fixture");
}

fn core(text: &str) {
    compare(&[("core.aipl", text)]);
}

#[test]
fn ir_arithmetic_calls_and_contracts() {
    compare(&[
        (
            "core.aipl",
            "use calc\nmain:\n    print(calc.add(10, 20))\n",
        ),
        (
            "calc.aipl",
            "function add(a, b):\n    int n = a + b\n    return n\n",
        ),
        ("requirements.aipl", "require calc.add: result == a + b\n"),
    ]);
}

#[test]
fn ir_strings_and_arrays() {
    core("main:\n    string s = \"a\\t\\\"b\"\n    array<int> a = [1, 2]\n    a[0] = 3\n    push(a, 4)\n    print(s[0])\n    print(a[1])\n");
}

#[test]
fn ir_if_multiple_phi() {
    core("main:\n    int x = 0\n    int y = 1\n    if true:\n        x = 2\n        y = 3\n    else:\n        x = 4\n        y = 5\n    print(x + y)\n");
}

#[test]
fn ir_if_return_paths() {
    compare(&[
        ("core.aipl", "use calc\nmain:\n    print(calc.f(3))\n"),
        (
            "calc.aipl",
            "function f(a):\n    if a == 0:\n        return 0\n    return a + 1\n",
        ),
    ]);
}

#[test]
fn ir_while_break_continue() {
    core("main:\n    int x = 0\n    int y = 0\n    while x < 5:\n        x = x + 1\n        if x == 2:\n            continue\n        y = y + x\n        if y > 6:\n            break\n    print(x + y)\n");
}

#[test]
fn ir_for_break_continue() {
    core("main:\n    int total = 0\n    for x in range(0, 5):\n        if x == 1:\n            continue\n        total = total + x\n        if total > 4:\n            break\n    print(total)\n");
}

#[test]
fn ir_lazy_logic_and_traps() {
    core("main:\n    int x = 0\n    bool b = false and 1 / x == 2\n    bool c = true or 1 % x == 2\n    print(b or c)\n");
}

#[test]
fn ir_struct_updates() {
    compare(&[
        ("core.aipl", "use shapes\nmain:\n    shapes.Point p = shapes.Point { x: 1, y: 2 }\n    p.x = 3\n    print(p.x + p.y)\n"),
        ("shapes.aipl", "struct Point:\n    x: int\n    y: int\n"),
    ]);
}

#[test]
fn ir_variant_match() {
    compare(&[
        ("core.aipl", "use shapes\nmain:\n    shapes.Kind k = shapes.Kind.one(3)\n    print(shapes.value(k))\n"),
        ("shapes.aipl", "variant Kind:\n    one(int)\n    zero\n\nfunction value(k):\n    match k:\n        one(n):\n            return n\n        zero:\n            return 0\n"),
    ]);
}

#[test]
fn ir_option_result_context() {
    core("main:\n    option<int> x = none\n    result<int, string> r = ok(3)\n    match x:\n        some(n):\n            print(n)\n        none:\n            print(0)\n    match r:\n        ok(n):\n            print(n)\n        error(m):\n            print(m)\n");
}

#[test]
fn ir_multimodule_dependencies() {
    compare(&[
        ("core.aipl", "use first\nmain:\n    print(first.f(2))\n"),
        ("first.aipl", "function f(x):\n    return second.f(x)\n"),
        ("second.aipl", "function f(x):\n    return x + 1\n"),
        ("dependencies.aipl", "dependency second for [first.aipl]\n"),
    ]);
}

#[test]
fn ir_local_named_type_is_canonical() {
    compare(&[
        ("core.aipl", "use shapes\nmain:\n    print(shapes.count())\n"),
        ("shapes.aipl", "struct Point:\n    x: int\n\nfunction count():\n    array<Point> ps = []\n    return len(ps)\n"),
    ]);
}

#[test]
fn ir_io_result_types() {
    core("main:\n    result<string, string> r = read_file(\"missing\")\n    result<int, string> w = write_file(\"unused\", \"data\")\n    result<array<string>, string> d = list_dir(\".\")\n    print(0)\n");
}

#[test]
fn ir_array_of_unit_variants() {
    compare(&[
        ("core.aipl", "use shapes\nmain:\n    array<shapes.Kind> xs = [shapes.Kind.first, shapes.Kind.second]\n    print(len(xs))\n"),
        ("shapes.aipl", "variant Kind:\n    first\n    second\n"),
    ]);
}

#[test]
fn ir_contract_order_is_canonical() {
    compare(&[
        (
            "core.aipl",
            "use calc\nmain:\n    print(calc.z(1) + calc.a(2))\n",
        ),
        (
            "calc.aipl",
            "function z(x):\n    return x + 1\n\nfunction a(x):\n    return x + 2\n",
        ),
        (
            "requirements.aipl",
            "require calc.z: result == x + 1\nrequire calc.a: result == x + 2\n",
        ),
    ]);
}

#[test]
fn ir_unicode_and_control_literals() {
    core("main:\n    print(\"Привет 🙂 café\")\n    print(\"\u{1}\u{7f}\")\n");
}

#[test]
fn ir_block_shadow_restores_outer_binding() {
    core("main:\n    int x = 1\n    if true:\n        string x = \"hi\"\n        print(x)\n    else:\n        print(x)\n    print(x)\n");
}

#[test]
fn ir_for_unconditional_continue() {
    core("main:\n    int x = 0\n    for i in range(0, 3):\n        x = x + i\n        continue\n    print(x)\n");
}

#[test]
fn ir_contextual_array_variants() {
    core("main:\n    array<option<int>> xs = [none, some(1)]\n    array<result<int, string>> ys = [ok(1), error(\"bad\")]\n    print(len(xs) + len(ys))\n");
}

#[test]
fn ir_shadow_after_outer_assignment() {
    core("main:\n    int x = 1\n    if true:\n        x = x + 1\n        string x = \"hi\"\n        print(x)\n    print(x)\n");
}

#[test]
fn ir_loop_and_match_bindings_restore_outer() {
    core("main:\n    int x = 1\n    for x in [\"a\", \"b\"]:\n        print(x)\n        continue\n    option<string> v = some(\"hi\")\n    while true:\n        match v:\n            some(x):\n                print(x)\n                break\n            none:\n                break\n    print(x)\n");
}
