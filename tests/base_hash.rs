// The base hash must cover every tool whose output can end up in the cache. The
// linker is one of them: a linker upgrade has to invalidate cached executables
// (and the test stamps that depend on them).

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use zxbs::base_hash::calculate_base_hash;
use zxbs::config::Config;
use zxbs::hash::HashMap;
use zxbs::thread_pool::ThreadPool;

mod tmp_dir;
use tmp_dir::TempDir;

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
