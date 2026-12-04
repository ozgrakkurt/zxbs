// Pool of worker threads that copy or write files.
//
// It handles the cache file work that the build system itself produces:
// `CacheLoad`/`CacheStore` copies and the `clang-scan-deps` cache writes done
// by `scan`.
//
// Doing that on a regular thread is dangerous: every thread shares the
// process-wide descriptor table, and the copy/write holds a writable descriptor
// for the artifact while it runs. Any thread can fork a compiler/linker in that
// window and the child inherits the descriptor (`O_CLOEXEC` only closes it at
// exec, not at fork). If the artifact is a test executable, exec'ing it fails
// with ETXTBSY until the forked child execs.
//
// Each worker therefore starts with
// `close_range(3, ~0, CLOSE_RANGE_UNSHARE)`: one syscall gives it a private
// descriptor table and closes everything except the standard streams. Files it
// writes are invisible to the rest of the process and to children forked by
// other threads, and descriptors other threads open are invisible to it.
//
// Jobs still publish atomically: each one produces a unique temporary file next
// to the destination and renames it into place, so a crash can never leave a
// partial file at the destination. The temporary file's writable descriptor is
// opened in the worker's private table, so the rename does not reintroduce the
// ETXTBSY problem above.
//
// This pool is deliberately separate from `thread_pool::ThreadPool` because it
// has to control the state of its threads. Never do cache file writes on the
// general thread pool.

use crossbeam_channel::{Sender, unbounded};
use std::thread;

use crate::common::make_tmp_path;

// A single file copy job.
pub struct CopyTask {
    pub source: String,
    pub destination: String,
}

enum Task {
    Copy { source: String, destination: String },
    Write { destination: String, data: Vec<u8> },
}

struct Job {
    task: Task,
    done: Sender<std::io::Result<()>>,
}

pub struct CopyPool {
    sender: Sender<Job>,
}

impl CopyPool {
    pub fn new(num_threads: usize) -> Self {
        assert!(num_threads > 0);

        let (sender, receiver) = unbounded::<Job>();

        for _ in 0..num_threads {
            let receiver = receiver.clone();

            thread::spawn(move || {
                detach_fd_table();

                while let Ok(job) = receiver.recv() {
                    let result = match job.task {
                        Task::Copy {
                            source,
                            destination,
                        } => {
                            let tmp_path = make_tmp_path(&destination);
                            std::fs::copy(&source, &tmp_path)
                                .map(|_| ())
                                .and_then(|()| std::fs::rename(&tmp_path, &destination))
                        }
                        Task::Write { destination, data } => {
                            let tmp_path = make_tmp_path(&destination);
                            std::fs::write(&tmp_path, &data)
                                .and_then(|()| std::fs::rename(&tmp_path, &destination))
                        }
                    };
                    // The caller always waits and has no use for a closed
                    // result channel, so send unconditionally.
                    let _ = job.done.send(result);
                }
            });
        }

        CopyPool { sender }
    }

    // Copy a file and wait until the copy is done.
    //
    // Errors are returned instead of panicking so callers can attach their own
    // context (and so tests can observe them).
    pub fn copy(&self, task: CopyTask) -> std::io::Result<()> {
        self.run(Task::Copy {
            source: task.source,
            destination: task.destination,
        })
    }

    // Write an in-memory buffer to a file and wait until the write is done.
    //
    // Some cache files are produced as bytes and have no source path to copy
    // from, but the write still has to happen on a worker for the same reason.
    pub fn write(&self, destination: String, data: Vec<u8>) -> std::io::Result<()> {
        self.run(Task::Write { destination, data })
    }

    fn run(&self, task: Task) -> std::io::Result<()> {
        let (done_sender, done_receiver) = unbounded::<std::io::Result<()>>();

        self.sender
            .send(Job {
                task,
                done: done_sender,
            })
            .unwrap();

        done_receiver.recv().unwrap()
    }
}

// Atomically give this thread a private file descriptor table that only
// contains the standard streams.
fn detach_fd_table() {
    // SAFETY: `close_range` with `CLOSE_RANGE_UNSHARE` only changes the calling
    // thread's descriptor table; it does not touch memory or locks.
    let result = unsafe {
        libc::syscall(
            libc::SYS_close_range,
            3u32,
            u32::MAX,
            libc::CLOSE_RANGE_UNSHARE,
        )
    };

    assert_eq!(
        result,
        0,
        "Failed to detach the file descriptor table for a CopyPool thread: {}",
        std::io::Error::last_os_error(),
    );
}
