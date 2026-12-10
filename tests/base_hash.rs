// The base hash must cover every tool whose output can end up in the cache. The
// linker is one of them: a linker upgrade has to invalidate cached executables
// (and the test stamps that depend on them).

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use zxbs::base_hash::calculate_base_hash;
use zxbs::config::Config;
use zxbs::hash::HashMap;
use zxbs::thread_pool::ThreadPool;

mod tmp_dir;
use tmp_dir::TempDir;

// The base hash now covers the process working directory. Tests in this binary
// must not change it concurrently, and `Config::parse_config` reads it for
// relative paths.
static CWD_LOCK: Mutex<()> = Mutex::new(());

fn cwd_lock() -> MutexGuard<'static, ()> {
    CWD_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn flags(entries: &[(&str, Option<&str>)]) -> HashMap<String, Option<String>> {
    entries
        .iter()
        .map(|&(name, value)| (name.to_owned(), value.map(str::to_owned)))
        .collect()
}

// Writes an executable linker stub. It prints the given version for any argument
// list, which is what the `--version` call that `calculate_base_hash` makes needs.
fn write_fake_linker(linker: &Path, version: &str) {
    let script = format!("#!/bin/sh\necho FAKE LINKER VERSION {}\n", version);
    std::fs::write(linker, script.as_bytes()).unwrap();
    std::fs::set_permissions(linker, std::fs::Permissions::from_mode(0o755)).unwrap();
}

// `--linker` is what zxbs runs verbatim, so the config of these two
// calculations is identical and only what the linker program prints changes.
// If the linker version were missing from the base hash, the two hashes would be
// equal.
#[test]
fn test_base_hash_covers_the_linker_version() {
    let _guard = cwd_lock();
    let folder = TempDir::new();
    let linker = folder.join("fake-ld");
    write_fake_linker(&linker, "1");

    let cfg = Config::parse_config(flags(&[
        ("--linker", Some(linker.to_str().unwrap())),
        ("--src-dir", Some(folder.join("src").to_str().unwrap())),
    ]));
    let thread_pool = ThreadPool::new(2);

    // Running the calculation twice with nothing changed must not move the hash.
    let first = calculate_base_hash(&cfg, &thread_pool);
    let unchanged = calculate_base_hash(&cfg, &thread_pool);
    assert_eq!(first, unchanged);

    write_fake_linker(&linker, "2");
    let upgraded = calculate_base_hash(&cfg, &thread_pool);
    assert_ne!(first, upgraded);
}

// Two tools that print the same version are still different tools. The base
// hash must include the configured command names, not only their output.
#[test]
fn test_base_hash_covers_tool_names() {
    let _guard = cwd_lock();
    let folder = TempDir::new();

    let linker_a = folder.join("fake-ld-a");
    let linker_b = folder.join("fake-ld-b");
    write_fake_linker(&linker_a, "1");
    write_fake_linker(&linker_b, "1");

    let src = folder.join("src");
    std::fs::create_dir_all(&src).unwrap();
    let src = src.to_str().unwrap();

    let cfg_a = Config::parse_config(flags(&[
        ("--linker", Some(linker_a.to_str().unwrap())),
        ("--src-dir", Some(src)),
    ]));
    let cfg_b = Config::parse_config(flags(&[
        ("--linker", Some(linker_b.to_str().unwrap())),
        ("--src-dir", Some(src)),
    ]));

    let thread_pool = ThreadPool::new(2);
    assert_ne!(
        calculate_base_hash(&cfg_a, &thread_pool),
        calculate_base_hash(&cfg_b, &thread_pool),
    );
}

// `--fuzz-engine` adds a compiler define, so it changes the compiled output and
// must invalidate cached artifacts.
#[test]
fn test_base_hash_covers_the_fuzz_engine() {
    let _guard = cwd_lock();
    let thread_pool = ThreadPool::new(2);

    let cfg_a = Config::parse_config(flags(&[("--fuzz-engine", Some("engine-a"))]));
    let cfg_b = Config::parse_config(flags(&[("--fuzz-engine", Some("engine-b"))]));

    assert_ne!(
        calculate_base_hash(&cfg_a, &thread_pool),
        calculate_base_hash(&cfg_b, &thread_pool),
    );
}

// Debug info embeds the compilation directory, so the same absolute source and
// build paths compiled from different working directories are not
// interchangeable.
#[test]
fn test_base_hash_covers_the_working_directory() {
    let _guard = cwd_lock();
    let folder = TempDir::new();

    let src = folder.join("src");
    std::fs::create_dir_all(&src).unwrap();
    let build = folder.join("build");
    let cwd_a = folder.join("cwd-a");
    let cwd_b = folder.join("cwd-b");
    std::fs::create_dir_all(&cwd_a).unwrap();
    std::fs::create_dir_all(&cwd_b).unwrap();

    let src = src.to_str().unwrap();
    let build = build.to_str().unwrap();

    let original_cwd = std::env::current_dir().unwrap();
    let thread_pool = ThreadPool::new(2);

    let hash_from = |cwd: &Path| {
        std::env::set_current_dir(cwd).unwrap();
        let cfg = Config::parse_config(flags(&[
            ("--src-dir", Some(src)),
            ("--build-dir", Some(build)),
        ]));
        calculate_base_hash(&cfg, &thread_pool)
    };

    let a = hash_from(&cwd_a);
    let b = hash_from(&cwd_b);

    std::env::set_current_dir(&original_cwd).unwrap();

    assert_ne!(a, b);
}
