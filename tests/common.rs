use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use zxbs::common::{check_name, make_tmp_path, run_command, try_parse_file_name};

mod tmp_dir;
use tmp_dir::TempDir;

#[test]
fn test_valid_names() {
    for name in ["a", "abc", "a1", "a_b", "z9_", "a_very_long_name_123"] {
        check_name(name).unwrap();
    }
}

#[test]
fn test_empty_name_is_invalid() {
    assert!(check_name("").is_err());
}

#[test]
fn test_name_starting_with_a_digit_is_invalid() {
    assert!(check_name("1a").is_err());
}

#[test]
fn test_name_starting_with_an_underscore_is_invalid() {
    assert!(check_name("_a").is_err());
}

#[test]
fn test_uppercase_letters_are_invalid() {
    assert!(check_name("aB").is_err());
}

#[test]
fn test_punctuation_is_invalid() {
    assert!(check_name("a-b").is_err());
}

#[test]
fn test_non_ascii_characters_are_invalid() {
    assert!(check_name("aé").is_err());
}

#[test]
fn test_try_parse_file_name() {
    assert_eq!(
        try_parse_file_name("cppm", "my_mod.cppm").unwrap(),
        "my_mod"
    );
    assert_eq!(try_parse_file_name("cc", "main.cc").unwrap(), "main");

    // Wrong extension.
    assert!(try_parse_file_name("cc", "my_mod.cppm").is_err());
    // Invalid name part.
    assert!(try_parse_file_name("cppm", "My_mod.cppm").is_err());
    assert!(try_parse_file_name("cppm", "1my_mod.cppm").is_err());
    // Not exactly one `.` character.
    assert!(try_parse_file_name("cppm", "my_mod").is_err());
    assert!(try_parse_file_name("cppm", "my.mod.cppm").is_err());
    assert!(try_parse_file_name("cppm", ".cppm").is_err());
}

// The error messages must mention the offending file name so the user can
// find it in their tree.
#[test]
fn test_try_parse_file_name_errors_mention_the_name() {
    let err = try_parse_file_name("cc", "my_mod.cppm").unwrap_err();
    assert!(err.contains("my_mod.cppm"), "unexpected error: {}", err);

    let err = try_parse_file_name("cppm", "My_mod.cppm").unwrap_err();
    assert!(err.contains("My_mod"), "unexpected error: {}", err);

    let err = try_parse_file_name("cppm", "my_mod").unwrap_err();
    assert!(err.contains("my_mod"), "unexpected error: {}", err);
}

#[test]
fn test_make_tmp_path() {
    let a = make_tmp_path("build/out/some_file");
    let b = make_tmp_path("build/out/some_file");

    // The tmp path hangs off the output path, is tagged as temporary and is
    // unique so concurrent tasks never pick the same one.
    assert!(a.starts_with("build/out/some_file."), "{}", a);
    assert!(a.ends_with(".tmp"), "{}", a);
    assert_ne!(a, b);

    let path = make_tmp_path("name_with_no_slash");
    assert!(path.starts_with("name_with_no_slash."), "{}", path);
    assert!(path.ends_with(".tmp"), "{}", path);
}

// `run_command` must preserve the stdout/stderr capture and exit status of the
// `Command::output` it replaces.
#[test]
fn test_run_command_captures_output_and_status() {
    let mut command = Command::new("sh");
    command.args(["-c", "printf out; printf err >&2"]);
    let output = run_command(&mut command).unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout, b"out");
    assert_eq!(output.stderr, b"err");

    let mut command = Command::new("/bin/false");
    let output = run_command(&mut command).unwrap();
    assert!(!output.status.success());
}

#[test]
fn test_run_command_reports_missing_tool() {
    let mut command = Command::new("zxbs-test-missing-tool-xyz");
    assert!(run_command(&mut command).is_err());
}

const CHILD_PID_FILE_ENV: &str = "ZXBS_TEST_RUN_COMMAND_CHILD_PID_FILE";
const TEST_TIMEOUT: Duration = Duration::from_secs(10);

fn wait_for_path(path: &Path, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while !path.exists() {
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    true
}

// A zombie still answers `kill(pid, 0)` but can't run anymore, so treat it as
// dead even if nobody has reaped it yet.
fn process_exists(pid: libc::pid_t) -> bool {
    let result = unsafe { libc::kill(pid, 0) };
    if result != 0 {
        return std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM);
    }

    match std::fs::read_to_string(format!("/proc/{}/stat", pid)) {
        Ok(stat) => {
            // The state is the field right after the parenthesized command name.
            let state = stat
                .rsplit_once(')')
                .unwrap()
                .1
                .trim_start()
                .chars()
                .next()
                .unwrap();
            state != 'Z'
        }
        // The process disappeared between `kill` and reading procfs.
        Err(_) => false,
    }
}

// Spawning through `run_command` arms `PR_SET_PDEATHSIG`, so the child dies
// when the process that spawned it exits. This test re-executes the test binary
// in "child mode" to act as the parent that exits while its child is running.
#[test]
fn test_run_command_child_dies_with_parent() {
    if let Ok(pid_file) = std::env::var(CHILD_PID_FILE_ENV) {
        let thread_pid_file = pid_file.clone();
        std::thread::spawn(move || {
            let mut command = Command::new("sh");
            command.args([
                "-c",
                "echo $$ > \"$1.tmp\" && mv \"$1.tmp\" \"$1\"; exec sleep 30",
                "sh",
                &thread_pid_file,
            ]);
            let _ = run_command(&mut command);
        });

        // The pid file exists only after `run_command` armed the signal and
        // exec'd the shell, so returning now can only orphan an armed child.
        if !wait_for_path(Path::new(&pid_file), TEST_TIMEOUT) {
            std::process::exit(1);
        }
        // Return instead of exiting so the harness can report success and this
        // re-executed process exits with status 0. Under panic=abort the
        // harness runs tests in a subprocess; exiting here with 0 directly
        // would be reported as an unexpected exit status.
        return;
    }

    let folder = TempDir::new();
    let pid_file = folder.join("child.pid");

    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .arg("--exact")
        .arg("test_run_command_child_dies_with_parent")
        .arg("--test-threads=1")
        .env(CHILD_PID_FILE_ENV, &pid_file)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = command.spawn().unwrap();

    if !wait_for_path(&pid_file, TEST_TIMEOUT) {
        let _ = child.kill();
        let _ = child.wait();
        panic!("timed out waiting for the child process to spawn its own child");
    }

    let grandchild_pid: libc::pid_t = std::fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();

    assert!(child.wait().unwrap().success());

    let deadline = Instant::now() + TEST_TIMEOUT;
    while process_exists(grandchild_pid) {
        if Instant::now() >= deadline {
            // Don't leak the sleeper if the parent-death signal didn't arrive.
            unsafe { libc::kill(grandchild_pid, libc::SIGKILL) };
            panic!(
                "process {} outlived the parent that spawned it",
                grandchild_pid
            );
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}
