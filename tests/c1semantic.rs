//! Behavior checks for the declaration-only recursive checking context.
mod support;

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn compare(files: &[(&str, &str)], accepted: bool, message: &str) {
    let dir = std::env::temp_dir().join(format!(
        "aipl-sem-context-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&dir).unwrap();
    for (name, text) in files {
        fs::write(dir.join(name), text).unwrap();
    }
    for name in ["dependencies.aipl", "requirements.aipl"] {
        if !dir.join(name).exists() {
            fs::write(dir.join(name), "").unwrap();
        }
    }
    for bin in [PathBuf::from(env!("CARGO_BIN_EXE_aiplc")), support::c1()] {
        let out = Command::new(&bin).arg("check").arg(&dir).output().unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(out.status.success(), accepted, "{}: {text}", bin.display());
        assert!(text.contains(message), "{}: {text}", bin.display());
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn recursive_calls_keep_full_signatures_and_contract_parameter_names() {
    compare(&[
        ("core.aipl", "use calc\nmain:\n    print(calc.f(3))\n"),
        ("calc.aipl", "function f(value):\n    if value == 0:\n        return 0\n    return f(value - 1) + 1\n"),
        ("requirements.aipl", "require calc.f: result == value\n"),
    ], true, "OK:");
}

#[test]
fn reduced_context_preserves_imported_types_and_dependency_grants() {
    compare(&[
        ("core.aipl", "use calc\nmain:\n    print(calc.f(3))\n"),
        ("calc.aipl", "function f(value):\n    shapes.Point p = shapes.make(value)\n    return p.x\n"),
        ("shapes.aipl", "struct Point:\n    x: int\n\nfunction make(value):\n    return Point { x: value }\n"),
        ("dependencies.aipl", "dependency shapes for [calc.aipl]\n"),
    ], true, "OK:");
}

#[test]
fn call_arity_is_checked_against_original_signature() {
    compare(
        &[
            ("core.aipl", "use calc\nmain:\n    print(calc.f())\n"),
            ("calc.aipl", "function f(value):\n    return value + 1\n"),
        ],
        false,
        "argument count",
    );
}

#[test]
fn contract_unknown_parameter_is_still_rejected() {
    compare(
        &[
            ("core.aipl", "use calc\nmain:\n    print(calc.f(3))\n"),
            ("calc.aipl", "function f(value):\n    return value + 1\n"),
            ("requirements.aipl", "require calc.f: result == other\n"),
        ],
        false,
        "unknown parameter",
    );
}

#[test]
fn nested_named_local_types_keep_declarations_in_checking_context() {
    compare(
        &[
            (
                "core.aipl",
                "use shapes\nmain:\n    print(shapes.f(3))\n",
            ),
            (
                "shapes.aipl",
                "struct Point:\n    x: int\n\nfunction f(value):\n    Point p = Point { x: value }\n    array<Point> points = [p]\n    option<array<Point>> nested = some(points)\n    match nested:\n        some(items):\n            return items[0].x\n        none:\n            return 0\n",
            ),
        ],
        true,
        "OK:",
    );
}
