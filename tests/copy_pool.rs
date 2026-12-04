use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::OnceLock;

use zxbs::copy_pool::{CopyPool, CopyTask};

mod tmp_dir;
use tmp_dir::TempDir;

fn copy_pool() -> &'static CopyPool {
    static POOL: OnceLock<CopyPool> = OnceLock::new();
    POOL.get_or_init(|| CopyPool::new(4))
}

// Copying must reproduce contents and permission bits. Cache loads rely on the
// executable bit of a binary surviving the round trip.
#[test]
fn test_copy_preserves_contents_and_mode() {
    let folder = TempDir::new();
    let source = folder.join("source");
    let destination = folder.join("destination");

    let content: &[u8] = b"some artifact contents\x00with a zero byte";
    std::fs::write(&source, content).unwrap();
    std::fs::set_permissions(&source, std::fs::Permissions::from_mode(0o751)).unwrap();

    copy_pool()
        .copy(CopyTask {
            source: source.to_str().unwrap().to_owned(),
            destination: destination.to_str().unwrap().to_owned(),
        })
        .unwrap();

    assert_eq!(std::fs::read(&destination).unwrap(), content);
    let mode = std::fs::metadata(&destination)
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o751);
}

#[test]
fn test_write_writes_the_buffer() {
    let folder = TempDir::new();
    let destination = folder.join("written");
    let data = b"written through the pool".to_vec();

    copy_pool()
        .write(destination.to_str().unwrap().to_owned(), data.clone())
        .unwrap();

    assert_eq!(std::fs::read(&destination).unwrap(), data);
}

#[test]
fn test_copy_missing_source_returns_error() {
    let folder = TempDir::new();

    let result = copy_pool().copy(CopyTask {
        source: folder.join("does-not-exist").to_str().unwrap().to_owned(),
        destination: folder.join("out").to_str().unwrap().to_owned(),
    });

    assert!(result.is_err(), "copying a missing file must fail");
}

// Multiple threads may submit copies at the same time; the pool must handle
// them all without mixing up sources and destinations.
#[test]
fn test_concurrent_copies() {
    let folder = TempDir::new();

    let mut handles = Vec::new();
    for i in 0..32 {
        let source = folder.join(format!("source-{i}"));
        let destination = folder.join(format!("destination-{i}"));
        std::fs::write(&source, format!("contents-{i}")).unwrap();

        let source = source.to_str().unwrap().to_owned();
        let destination = destination.to_str().unwrap().to_owned();
        handles.push(std::thread::spawn(move || {
            copy_pool()
                .copy(CopyTask {
                    source,
                    destination,
                })
                .unwrap();
        }));
    }

    for handle in handles {
        handle.join().unwrap();
    }

    for i in 0..32 {
        assert_eq!(
            std::fs::read_to_string(folder.join(format!("destination-{i}"))).unwrap(),
            format!("contents-{i}"),
        );
    }
}

// The pool exists to keep writable descriptors out of the process-wide
// descriptor table. The copy tests above would also pass if the workers shared
// that table, so this checks the invariant itself.
#[test]
fn test_workers_have_private_file_descriptor_tables() {
    let folder = TempDir::new();

    // The probe is opened before the pool, so a worker that still shares the
    // process descriptor table keeps seeing it.
    let probe = folder.join("probe");
    std::fs::write(&probe, b"probe").unwrap();
    let probe_path = std::fs::canonicalize(&probe).unwrap();
    let _probe = std::fs::File::open(&probe_path).unwrap();

    let before = thread_ids();
    let pool = CopyPool::new(1);

    // A worker detaches before it handles its first job, so waiting for this
    // copy to finish guarantees the worker's descriptor table is final.
    let source = folder.join("source");
    let destination = folder.join("destination");
    std::fs::write(&source, b"source").unwrap();
    pool.copy(CopyTask {
        source: source.to_str().unwrap().to_owned(),
        destination: destination.to_str().unwrap().to_owned(),
    })
    .unwrap();

    let workers: Vec<libc::pid_t> = thread_ids()
        .into_iter()
        .filter(|tid| !before.contains(tid))
        .collect();
    assert!(!workers.is_empty(), "the CopyPool worker did not start");

    for tid in workers {
        let targets = fd_targets(tid);

        // The worker has only stdin/stdout/stderr and cannot see the probe.
        assert!(
            targets.len() <= 3,
            "worker {tid} kept descriptors from the shared table: {targets:?}",
        );
        assert!(
            !targets.contains(&probe_path),
            "worker {tid} still sees the process-wide descriptor table: {targets:?}",
        );
    }

    // Sanity check: the probe really is in the shared table the workers would
    // have inherited.
    let current_tid = unsafe { libc::syscall(libc::SYS_gettid) } as libc::pid_t;
    assert!(
        fd_targets(current_tid).contains(&probe_path),
        "the probe descriptor is missing from the calling thread",
    );
}

fn thread_ids() -> Vec<libc::pid_t> {
    std::fs::read_dir("/proc/self/task")
        .unwrap()
        .map(|entry| {
            entry
                .unwrap()
                .file_name()
                .to_str()
                .unwrap()
                .parse()
                .unwrap()
        })
        .collect()
}

fn fd_targets(tid: libc::pid_t) -> Vec<PathBuf> {
    std::fs::read_dir(format!("/proc/self/task/{tid}/fd"))
        .unwrap()
        .map(|entry| std::fs::read_link(entry.unwrap().path()).unwrap())
        .collect()
}
