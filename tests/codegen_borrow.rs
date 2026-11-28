use std::fs;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn fixture() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "aipl-borrow-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("dependencies.aipl"), "").unwrap();
    fs::write(dir.join("requirements.aipl"), "").unwrap();
    fs::write(dir.join("data.aipl"), "struct Box:\n    items: array<int>\n\nfunction size(values):\n    return len(values)\n\nfunction first(values):\n    return values[0]\n\nfunction field(box):\n    return box.items\n\nfunction changed(values):\n    array<int> copy = values\n    copy[0] = 99\n    push(copy, 3)\n    return copy\n").unwrap();
    fs::write(dir.join("core.aipl"), "use data\nmain:\n    array<int> source = [1, 2]\n    data.Box b = data.Box { items: source }\n    array<int> changed = data.changed(source)\n    array<int> field = data.field(b)\n    field[0] = 55\n    print(data.size(source))\n    print(data.first(source))\n    print(changed[0])\n    print(len(changed))\n    print(b.items[0])\n    print(field[0])\n").unwrap();
    dir
}

#[test]
fn composite_parameters_and_projections_borrow_the_base() {
    let dir = fixture();
    let out = Command::new(env!("CARGO_BIN_EXE_aiplc"))
        .arg("emit")
        .arg(&dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let generated = String::from_utf8(out.stdout).unwrap();
    assert!(
        !generated
            .split("fn f_4_data_size")
            .nth(1)
            .unwrap()
            .split("\nfn ")
            .next()
            .unwrap()
            .contains("(*a_values).clone()"),
        "immutable composite parameters must not be eagerly cloned"
    );
    assert!(!generated.contains("(*a_box).clone()"));
    assert!(generated.contains("std::rc::Rc::make_mut(&mut tmp)"));
    assert!(
        generated.contains("(a_values).len()"),
        "len must read the borrowed parameter"
    );
    assert!(
        generated.contains("(a_values)["),
        "index must borrow its base"
    );
    assert!(
        generated.contains("(a_box).items.clone()"),
        "field must clone only its selected owned value"
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn updates_preserve_independent_value_copies() {
    let dir = fixture();
    let build = Command::new(env!("CARGO_BIN_EXE_aiplc"))
        .arg("build")
        .arg(&dir)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let run = Command::new(dir.join("build/app")).output().unwrap();
    assert_eq!(run.status.code(), Some(0));
    assert_eq!(run.stdout, b"2\n1\n99\n3\n1\n55\n");
    assert!(run.stderr.is_empty());
    fs::remove_dir_all(dir).unwrap();
}
