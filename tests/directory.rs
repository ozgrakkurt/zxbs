use std::os::unix::fs::symlink;
use std::path::PathBuf;

use zxbs::directory::{create_dir_if_not_exists, list_dir, remove_dir_all};
use zxbs::thread_pool::ThreadPool;

mod tmp_dir;
use tmp_dir::TempDir;

fn sorted(mut paths: Vec<PathBuf>) -> Vec<PathBuf> {
    paths.sort_unstable();
    paths
}

#[test]
fn test_list_and_remove_directory_tree() {
    let folder = TempDir::new();
    let root = folder.join("root");

    std::fs::create_dir_all(root.join("a").join("b")).unwrap();
    std::fs::create_dir(root.join("empty")).unwrap();
    std::fs::write(root.join("file_at_root"), b"x").unwrap();
    std::fs::write(root.join("a").join("file_in_a"), b"y").unwrap();

    let (dirs, files) = list_dir(&root);
    assert_eq!(sorted(dirs), vec![root.join("a"), root.join("empty")],);
    assert_eq!(sorted(files), vec![root.join("file_at_root")]);

    let (dirs, files) = list_dir(&root.join("a"));
    assert_eq!(sorted(dirs), vec![root.join("a").join("b")]);
    assert_eq!(sorted(files), vec![root.join("a").join("file_in_a")]);

    // An empty directory has no entries.
    let (dirs, files) = list_dir(&root.join("empty"));
    assert!(dirs.is_empty());
    assert!(files.is_empty());

    let thread_pool = ThreadPool::new(4);
    remove_dir_all(&root, &thread_pool);

    assert!(!root.exists());

    // Removing a directory that doesn't exist anymore is a no-op.
    remove_dir_all(&root, &thread_pool);
    assert!(!root.exists());
}

#[test]
fn test_create_dir_if_not_exists() {
    let folder = TempDir::new();
    let path = folder.join("new");

    create_dir_if_not_exists(&path);
    assert!(path.is_dir());

    // Fuzz directories persist across runs, so an existing directory is not
    // an error.
    create_dir_if_not_exists(&path);
    assert!(path.is_dir());
}

#[test]
#[should_panic(expected = "Found a file that is not a directory")]
fn test_create_dir_if_not_exists_rejects_a_file() {
    let folder = TempDir::new();
    let path = folder.join("file");
    std::fs::write(&path, b"x").unwrap();

    create_dir_if_not_exists(&path);
}

#[test]
#[should_panic(expected = "Symlinks are not supported")]
fn test_list_dir_rejects_a_symlinked_directory() {
    let folder = TempDir::new();
    let target = folder.join("target");
    std::fs::create_dir(&target).unwrap();
    let link = folder.join("link");
    symlink(&target, &link).unwrap();

    list_dir(&link);
}

#[test]
#[should_panic(expected = "Symlinks are not supported")]
fn test_list_dir_rejects_a_symlink_entry() {
    let folder = TempDir::new();
    let root = folder.join("root");
    std::fs::create_dir(&root).unwrap();
    let target = folder.join("target");
    std::fs::write(&target, b"x").unwrap();
    symlink(&target, root.join("link")).unwrap();

    list_dir(&root);
}

#[test]
#[should_panic(expected = "Symlinks are not supported")]
fn test_remove_dir_all_rejects_a_symlinked_root() {
    let folder = TempDir::new();
    let target = folder.join("target");
    std::fs::create_dir(&target).unwrap();
    std::fs::write(target.join("keep"), b"x").unwrap();
    let link = folder.join("link");
    symlink(&target, &link).unwrap();

    let thread_pool = ThreadPool::new(1);
    remove_dir_all(&link, &thread_pool);
}

#[test]
#[should_panic(expected = "Symlinks are not supported")]
fn test_create_dir_if_not_exists_rejects_a_symlink() {
    let folder = TempDir::new();
    let target = folder.join("target");
    std::fs::create_dir(&target).unwrap();
    let link = folder.join("link");
    symlink(&target, &link).unwrap();

    create_dir_if_not_exists(&link);
}
