use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;

pub fn c1() -> PathBuf {
    if let Some(path) = std::env::var_os("AIPL_C1_BIN") {
        return PathBuf::from(path);
    }
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| {
        let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("compiler");
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock")
            .as_nanos();
        let snapshot =
            std::env::temp_dir().join(format!("aipl-c1-source-{}-{nonce}", std::process::id()));
        fs::create_dir_all(&snapshot).expect("create C1 source snapshot");
        for entry in fs::read_dir(source).expect("read C1 sources") {
            let entry = entry.expect("read C1 source entry");
            if entry.path().extension().is_some_and(|ext| ext == "aipl") {
                fs::copy(entry.path(), snapshot.join(entry.file_name()))
                    .expect("snapshot C1 source");
            }
        }
        let out = Command::new(env!("CARGO_BIN_EXE_aiplc"))
            .arg("build")
            .arg(&snapshot)
            .output()
            .expect("build fresh C1");
        assert!(
            out.status.success(),
            "fresh C1 build failed: {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        snapshot.join("build/app")
    })
    .clone()
}
