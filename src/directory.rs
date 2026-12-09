use std::io::ErrorKind as IoErrorKind;
use std::path::{Path, PathBuf};

use crate::common::assert_not_symlink;
use crate::config::Config;
use crate::interner::Interner;
use crate::scan::BuildInfo;
use crate::thread_pool::{JoinSet, ThreadPool};

// Lists a directory, splitting its entries into files and directories.
//
// Returns (paths of directories, paths of files)
pub fn list_dir(dir: &Path) -> (Vec<PathBuf>, Vec<PathBuf>) {
    assert_not_symlink(dir);

    let mut files = Vec::new();
    let mut dirs = Vec::new();

    for entry in std::fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        assert_not_symlink(&path);
        let file_type = entry.file_type().unwrap();

        if file_type.is_dir() {
            dirs.push(path);
        } else if file_type.is_file() {
            files.push(path);
        } else {
            panic!(
                "Unexpected file kind at `{}` while listing directories.",
                path.display()
            );
        }
    }

    (dirs, files)
}

// Removes `root` and everything inside it. This is similar to
// `std::fs::remove_dir_all`, except that the files are unlinked in parallel.
pub fn remove_dir_all(root: &Path, thread_pool: &ThreadPool) {
    assert_not_symlink(root);

    if !std::fs::exists(root).unwrap() {
        return;
    }

    let mut ls_join_set: JoinSet<(Vec<PathBuf>, Vec<PathBuf>)> = JoinSet::new();
    let mut delete_join_set: JoinSet<()> = JoinSet::new();

    // Every level of the tree, starting with `root` itself. The levels are
    // removed in reverse order once all files have been deleted.
    let mut levels: Vec<Vec<PathBuf>> = Vec::new();
    let mut current_level = vec![root.to_path_buf()];

    // Delete every file, one level of directories at a time. The loop stops
    // once there are no more subdirectories to list, at which point every file
    // in the tree has been scheduled for deletion.
    while !current_level.is_empty() {
        levels.push(current_level.clone());

        for dir in current_level.drain(..) {
            ls_join_set.spawn(thread_pool, move || list_dir(&dir));
        }

        let mut next_level = Vec::new();
        while let Some((dirs, files)) = ls_join_set.join_next() {
            next_level.extend_from_slice(&dirs);

            for file in files {
                delete_join_set.spawn(thread_pool, move || {
                    std::fs::remove_file(file).unwrap();
                });
            }
        }

        current_level = next_level;
    }

    assert!(ls_join_set.is_empty());

    delete_join_set.join_all();

    // Every file is gone, so the directories can be removed. Going from the
    // deepest level to `root` guarantees that each directory is empty by the
    // time it is removed.
    for level in levels.into_iter().rev() {
        for dir in level {
            delete_join_set.spawn(thread_pool, move || {
                std::fs::remove_dir(dir).unwrap();
            });
        }

        delete_join_set.join_all();
    }
}

pub fn create_dir_if_not_exists(path: &Path) {
    assert_not_symlink(path);

    if let Err(e) = std::fs::create_dir(path) {
        if e.kind() != IoErrorKind::AlreadyExists {
            panic!(
                "Failed to create directory at: `{}`. Error={:?}",
                path.display(),
                e
            );
        } else if !path.is_dir() {
            panic!(
                "Found a file that is not a directory at: `{}`. Expected a folder there.",
                path.display(),
            );
        }
    }
}

pub fn create_build_directories(
    config: &Config,
    info: &BuildInfo,
    interner: &Interner,
    thread_pool: &ThreadPool,
) {
    assert_not_symlink(config.build_path);
    std::fs::create_dir_all(config.build_path).unwrap();

    let mut join_set: JoinSet<()> = JoinSet::new();

    // Directories are created level by level with `create_dir`, since each
    // level depends on the previous one existing. A single JoinSet is reused
    // and joined between levels so every directory within a level is created
    // in parallel.

    // Layer 0:
    let entries_build_path = config.build_path.join("entry");
    {
        let p = entries_build_path.clone();
        join_set.spawn(thread_pool, move || {
            std::fs::create_dir(p).unwrap();
        });
    }

    let modules_build_path = config.build_path.join("mod");
    join_set.spawn(thread_pool, move || {
        std::fs::create_dir(modules_build_path).unwrap();
    });

    let fuzz_build_path = config.fuzz_path;
    join_set.spawn(thread_pool, move || {
        create_dir_if_not_exists(fuzz_build_path);
    });

    join_set.join_all();

    // Level 1: children of the build directory.

    for &entry_name_idx in info.name.iter() {
        let entry_name = interner.get(entry_name_idx);
        let entries_build_path = entries_build_path.join(entry_name);
        join_set.spawn(thread_pool, move || {
            std::fs::create_dir(entries_build_path).unwrap();
        });

        let entry_fuzz_path = fuzz_build_path.join(entry_name);
        join_set.spawn(thread_pool, move || {
            create_dir_if_not_exists(&entry_fuzz_path);
        });
    }

    join_set.join_all();

    // Level 2: children of each entry directory.
    for &entry_name_idx in info.name.iter() {
        let entry_name = interner.get(entry_name_idx);
        let entry_path = entries_build_path.join(entry_name);

        let lib_build_path = entry_path.join("lib");
        join_set.spawn(thread_pool, move || {
            std::fs::create_dir(lib_build_path).unwrap();
        });

        let asm_build_path = entry_path.join("asm");
        join_set.spawn(thread_pool, move || {
            std::fs::create_dir(asm_build_path).unwrap();
        });

        let bin_build_path = entry_path.join("bin");
        join_set.spawn(thread_pool, move || {
            std::fs::create_dir(bin_build_path).unwrap();
        });

        let test_build_path = entry_path.join("test");
        join_set.spawn(thread_pool, move || {
            std::fs::create_dir(test_build_path).unwrap();
        });

        let fuzz_build_path = entry_path.join("fuzz");
        join_set.spawn(thread_pool, move || {
            std::fs::create_dir(fuzz_build_path).unwrap();
        });

        // don't need persistent fuzz dirs here; they are like
        // <fuzz-dir>/<entry-name>/<fuzz-name>
    }

    join_set.join_all();

    // Level 3: test stamps and persistent fuzz target directories.
    for (entry_idx, &entry_name_idx) in info.name.iter().enumerate() {
        let entry_name = interner.get(entry_name_idx);
        let test_stamp_path = entries_build_path
            .join(entry_name)
            .join("test")
            .join("@stamp@");
        join_set.spawn(thread_pool, move || {
            std::fs::create_dir(test_stamp_path).unwrap();
        });

        let entry_fuzz_path = fuzz_build_path.join(entry_name);
        for &fuzz_name_idx in info.fuzz[entry_idx].iter() {
            let path = entry_fuzz_path.join(interner.get(fuzz_name_idx));

            join_set.spawn(thread_pool, move || {
                create_dir_if_not_exists(&path);
            });
        }
    }

    join_set.join_all();
}

pub fn setup_build_directories(
    config: &Config,
    info: &BuildInfo,
    interner: &Interner,
    thread_pool: &ThreadPool,
) {
    // Remove the previous build directory. We parallelize this instead of
    // just doing a single remove_dir_all because unlinking all those build
    // files is actually a bottleneck here.
    remove_dir_all(config.build_path, thread_pool);

    create_build_directories(config, info, interner, thread_pool);
}
