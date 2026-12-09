use std::os::unix::fs::symlink;

use zxbs::lock::BuildLock;

mod tmp_dir;
use tmp_dir::TempDir;

#[test]
#[should_panic(expected = "Symlinks are not supported")]
fn test_lock_rejects_a_symlinked_lock_file() {
    let folder = TempDir::new();
    let target = folder.join("target");
    std::fs::write(&target, b"").unwrap();
    let link = folder.join("lock");
    symlink(&target, &link).unwrap();

    let _ = BuildLock::acquire(&link);
}
