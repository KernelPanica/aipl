mod support;

use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

#[test]
fn array_self_alias_updates_preserve_value_semantics() {
    for compiler in [
        std::path::PathBuf::from(env!("CARGO_BIN_EXE_aiplc")),
        support::c1(),
    ] {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("aipl-cow-alias-{}-{nonce}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("dependencies.aipl"), "").unwrap();
        fs::write(dir.join("requirements.aipl"), "").unwrap();
        fs::write(dir.join("core.aipl"), "main:\n    array<int> a = [5, 7]\n    array<int> original = a\n    push(a, a[0])\n    a[0] = a[1]\n    print(a[0])\n    print(a[2])\n    print(original[0])\n").unwrap();
        let built = Command::new(&compiler)
            .arg("build")
            .arg(&dir)
            .output()
            .unwrap();
        assert!(
            built.status.success(),
            "{}: {}{}",
            compiler.display(),
            String::from_utf8_lossy(&built.stdout),
            String::from_utf8_lossy(&built.stderr)
        );
        let out = Command::new(dir.join("build/app")).output().unwrap();
        assert!(out.status.success());
        assert_eq!(out.stdout, b"7\n5\n5\n");
    }
}

#[test]
fn binaries_are_reproducible_across_project_paths() {
    for compiler in [
        std::path::PathBuf::from(env!("CARGO_BIN_EXE_aiplc")),
        support::c1(),
    ] {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let mut outputs = Vec::new();
        for index in 0..2 {
            let dir = std::env::temp_dir()
                .join(format!("aipl-repro-{}-{nonce}-{index}", std::process::id()));
            fs::create_dir(&dir).unwrap();
            fs::write(dir.join("dependencies.aipl"), "").unwrap();
            fs::write(dir.join("requirements.aipl"), "").unwrap();
            fs::write(
                dir.join("core.aipl"),
                "main:\n    array<int> a = [1]\n    print(a[0])\n",
            )
            .unwrap();
            let result = Command::new(&compiler)
                .arg("build")
                .arg(&dir)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}: {}{}",
                compiler.display(),
                String::from_utf8_lossy(&result.stdout),
                String::from_utf8_lossy(&result.stderr)
            );
            outputs.push(fs::read(dir.join("build/app")).unwrap());
        }
        assert_eq!(
            outputs[0],
            outputs[1],
            "{} binaries differ",
            compiler.display()
        );
    }
}
