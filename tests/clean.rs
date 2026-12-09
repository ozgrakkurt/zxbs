mod tmp_dir;
use tmp_dir::TempDir;

// `clean` removes the output, cache and fuzz trees but keeps the build
// directory and the lock file in it.
#[test]
fn test_clean_removes_build_outputs_and_keeps_the_lock() {
    let folder = TempDir::new();
    let build = folder.join("build");

    for name in ["out", "cache", "fuzz"] {
        let dir = build.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("marker"), b"x").unwrap();
    }

    let keep = build.join("keep");
    std::fs::write(&keep, b"keep").unwrap();

    let status = std::process::Command::new(env!("CARGO_BIN_EXE_zxbs"))
        .arg(format!("--build-dir={}", build.display()))
        .arg("clean")
        .status()
        .unwrap();

    assert!(status.success());

    for name in ["out", "cache", "fuzz"] {
        assert!(!build.join(name).exists(), "`{name}` was not removed");
    }

    assert!(keep.exists(), "clean removed an unrelated file");
    assert!(build.join("lock").exists(), "clean removed the lock file");
    assert!(build.is_dir());
}
