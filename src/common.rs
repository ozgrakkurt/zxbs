use std::os::unix::process::CommandExt as _;
use std::process::{Command, Output};

// Run a command with a parent-death signal so it can't outlive this process.
//
// `PR_SET_PDEATHSIG` is tied to the thread that forked the child: the kernel
// signals the child when that thread exits. `run_command` waits for the child
// on the same thread, so the thread only goes away when the whole process is
// exiting, which is exactly when the child should die too.
//
// `PR_SET_PDEATHSIG` handles the parent dying after the signal is armed, but it
// cannot fire if the parent died between `fork` and `prctl`. The `getppid`
// check after `prctl` catches that race and exits before `exec`.
//
// The `pre_exec` closure runs in the forked child, so it must only use
// async-signal-safe operations. `prctl`, `getppid`, and `_exit` qualify, and
// the closure captures only the expected pid (no allocation or locking).
//
// Registering a `pre_exec` closure also forces `std` to use `fork` instead of
// `posix_spawn`, which is required for the signal to be armed before `exec`.
pub fn run_command(command: &mut Command) -> std::io::Result<Output> {
    let parent_pid = std::process::id();
    let expected_parent_pid = libc::pid_t::try_from(parent_pid).unwrap();

    // SAFETY: the closure only performs raw syscalls that are safe to call
    // after fork in a multithreaded process.
    unsafe {
        command.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL as libc::c_ulong) != 0 {
                return Err(std::io::Error::last_os_error());
            }

            if libc::getppid() != expected_parent_pid {
                // We were orphaned before `PR_SET_PDEATHSIG` was armed, so the
                // parent-death signal will never arrive.
                libc::_exit(1);
            }

            Ok(())
        });
    }

    command.output()
}

pub fn check_name(name_str: &str) -> Result<(), ()> {
    let name = name_str.as_bytes();
    if name.is_empty() {
        return Err(());
    }
    if !(name[0] >= b'a' && name[0] <= b'z') {
        return Err(());
    }
    for &byte in name {
        let is_char = byte >= b'a' && byte <= b'z';
        let is_digit = byte.is_ascii_digit();
        let is_underscore = byte == b'_';
        if !(is_char || is_digit || is_underscore) {
            return Err(());
        }
    }
    Ok(())
}

pub fn try_parse_file_name<'name>(
    expected_extension: &str,
    file_name: &'name str,
) -> Result<&'name str, String> {
    let parts: Vec<_> = file_name.split(".").collect();
    if parts.len() != 2 {
        return Err(format!(
            "invalid file name: {}, expected the file name to contain exactly one `.` character.",
            file_name,
        ));
    }
    let name = parts[0];
    let extension = parts[1];

    check_name(name).map_err(|_| {
        format!(
            "Unexpected name part of file name: {}, expected it to be a valid name.",
            name
        )
    })?;

    if expected_extension != extension {
        return Err(format!(
            "Unexpected extension on filename: {}, expected extension: {}",
            file_name, expected_extension,
        ));
    }

    Ok(name)
}

pub fn make_tmp_path(output: &str) -> String {
    format!("{}.{:x}.tmp", output, rand::random::<u128>())
}
