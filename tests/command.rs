use std::collections::HashSet;
use std::os::unix::fs::PermissionsExt;
use std::sync::{Arc, Mutex};

use zxbs::command::{
    ArchiveLib, CacheLoad, CacheStore, Command, CommandKind, CompileAsmToObject, CompileModule,
    CompileToAssembly, CompileToObject, LinkBinary, RunBinary, RunFuzz, RunTest, TestCmd,
};
use zxbs::copy_pool::CopyPool;
use zxbs::hash::{Hash, hash_bytes};

mod tmp_dir;
use tmp_dir::TempDir;

// The command structs hold `&'static str` paths, so the tests leak the strings
// they put in them. The leaks are per-test and tiny.
fn static_str(path: &std::path::Path) -> &'static str {
    Box::leak(path.to_str().unwrap().to_owned().into_boxed_str())
}

// Cache commands copy through a CopyPool. One pool per test process is enough;
// the panic-abort test harness runs every test in its own process.
fn copy_pool() -> &'static CopyPool {
    static POOL: std::sync::OnceLock<CopyPool> = std::sync::OnceLock::new();
    POOL.get_or_init(|| CopyPool::new(4))
}

// One command of every kind with recognizable fields.
fn make_commands() -> Vec<(Command, CommandKind, &'static str)> {
    let test_cmd = TestCmd {
        finished: Arc::new(Mutex::new(HashSet::default())),
        inputs: Vec::new(),
        outputs: Vec::new(),
    };

    let deep: Hash = 0x1234;

    vec![
        (
            Command::CompileModule(CompileModule {
                cxx: "clang++",
                cxxflags: &["-O2"],
                input: "in.cppm",
                object_output: "out.o",
                pcm_output: "out.pcm",
            }),
            CommandKind::CompileModule,
            "<cxx> <cxxflags> in.cppm -fmodule-output=out.pcm -c -o out.o",
        ),
        (
            Command::CompileToObject(CompileToObject {
                cxx: "clang++",
                cxxflags: &["-O2"],
                input: "in.cc",
                output: "out.o",
            }),
            CommandKind::CompileToObject,
            "<cxx> <cxxflags> in.cc -c -o out.o",
        ),
        (
            Command::CompileAsmToObject(CompileAsmToObject {
                cxx: "clang++",
                asmflags: &["--target=x86_64-linux-none"],
                input: "in.s",
                output: "out.o",
            }),
            CommandKind::CompileAsmToObject,
            "<cxx> <asmflags> in.s -c -o out.o",
        ),
        (
            Command::CompileToAssembly(CompileToAssembly {
                cxx: "clang++",
                cxxflags: &["-O2"],
                input: "in.cc",
                output: "out.s",
            }),
            CommandKind::CompileToAssembly,
            "<cxx> <cxxflags> in.cc -S -fverbose-asm -o out.s",
        ),
        (
            Command::ArchiveLib(ArchiveLib {
                ar: "llvm-ar",
                output: "out.a",
                inputs: vec!["first.o", "second.o"],
            }),
            CommandKind::ArchiveLib,
            "<ar> crs out.a first.o second.o",
        ),
        (
            Command::LinkBinary(LinkBinary {
                linker: "ld.lld",
                ldflags: &["-static"],
                output: "bin",
                object: "main.o",
                deps: &["lib1.a", "lib2.a"],
            }),
            CommandKind::LinkBinary,
            "<linker> <ldflags> -o bin main.o lib1.a lib2.a",
        ),
        (
            Command::RunBinary(RunBinary {
                path: "bin",
                parent_pid: 1234,
                args: &["--flag"],
            }),
            CommandKind::RunBinary,
            "RUN_BINARY bin",
        ),
        (
            Command::RunTest(RunTest {
                path: "test_bin",
                parent_pid: 1234,
                stamp_hash: 7,
                stamp_path: "@stamp@",
            }),
            CommandKind::RunTest,
            "RUN_TEST test_bin",
        ),
        (
            Command::RunFuzz(RunFuzz {
                path: "fuzz_bin",
                parent_pid: 1234,
                fuzz_path: "fuzz",
                fuzz_secs: 2,
            }),
            CommandKind::RunFuzz,
            "RUN_FUZZ fuzz_bin",
        ),
        (
            Command::CacheLoad(CacheLoad {
                cache_files_path: "cache",
                output_path: "out",
                deep_hash: deep,
                expected_hash: 0,
                copy_pool: copy_pool(),
            }),
            CommandKind::CacheLoad,
            "CACHE_LOAD 1234",
        ),
        (
            Command::CacheStore(CacheStore {
                cache_files_path: "cache",
                file_path: "out",
                deep_hash: deep,
                copy_pool: copy_pool(),
            }),
            CommandKind::CacheStore,
            "CACHE_STORE 1234",
        ),
        (
            Command::TestCmd(test_cmd),
            CommandKind::TestCmd,
            "Test Command",
        ),
    ]
}

// Every command reports its own kind and a useful human readable
// representation.
#[test]
fn test_command_kind_and_print() {
    for (command, kind, expected_print) in make_commands() {
        assert_eq!(command.kind(), kind);
        assert_eq!(command.print(), expected_print);
    }
}

// `RunTest` marks the child as a test and passes the zxbs PID. Fuzz
// variables are not defined for tests.
#[test]
fn test_run_test_sets_env() {
    let folder = TempDir::new();
    let script = folder.join("write-env.sh");
    let test_output = folder.join("test-env.txt");
    let fuzz_output = folder.join("fuzz-env.txt");
    let fuzz_secs_output = folder.join("fuzz-secs.txt");
    let parent_output = folder.join("parent-pid.txt");

    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\nprintf '%s' \"$ZX_TEST\" > '{}'\nprintf '%s' \"$ZX_FUZZ\" > '{}'\nprintf '%s' \"$ZX_FUZZ_SECS\" > '{}'\nprintf '%s' \"$ZX_PARENT_PID\" > '{}'\n",
            test_output.display(),
            fuzz_output.display(),
            fuzz_secs_output.display(),
            parent_output.display(),
        ),
    )
    .unwrap();

    let mut permissions = std::fs::metadata(&script).unwrap().permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&script, permissions).unwrap();

    let stamp_path = folder.join("stamp");

    let stamp_hash: Hash = 7;
    let parent_pid: u32 = 1234;

    RunTest {
        path: static_str(&script),
        parent_pid,
        stamp_hash,
        stamp_path: static_str(&stamp_path),
    }
    .run();

    assert_eq!(std::fs::read_to_string(&test_output).unwrap(), "1");
    assert_eq!(std::fs::read_to_string(&fuzz_output).unwrap(), "");
    assert_eq!(std::fs::read_to_string(&fuzz_secs_output).unwrap(), "");
    assert_eq!(
        std::fs::read_to_string(&parent_output).unwrap(),
        parent_pid.to_string()
    );
    assert_eq!(
        std::fs::read(&stamp_path).unwrap(),
        stamp_hash.to_le_bytes()
    );
}

// `RunFuzz` marks the child as a fuzz run and passes the per-target fuzz
// directory, the fuzz time hint and the zxbs PID. It is not a test, so
// `ZX_TEST` stays undefined, and it writes no stamp.
#[test]
fn test_run_fuzz_sets_env() {
    let folder = TempDir::new();
    let script = folder.join("write-env.sh");
    let fuzz_output = folder.join("fuzz-env.txt");
    let fuzz_path_output = folder.join("fuzz-path.txt");
    let fuzz_secs_output = folder.join("fuzz-secs.txt");
    let test_output = folder.join("test-env.txt");
    let parent_output = folder.join("parent-pid.txt");

    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\nprintf '%s' \"$ZX_FUZZ\" > '{}'\nprintf '%s' \"$ZX_FUZZ_PATH\" > '{}'\nprintf '%s' \"$ZX_FUZZ_SECS\" > '{}'\nprintf '%s' \"$ZX_TEST\" > '{}'\nprintf '%s' \"$ZX_PARENT_PID\" > '{}'\n",
            fuzz_output.display(),
            fuzz_path_output.display(),
            fuzz_secs_output.display(),
            test_output.display(),
            parent_output.display(),
        ),
    )
    .unwrap();

    let mut permissions = std::fs::metadata(&script).unwrap().permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&script, permissions).unwrap();

    let fuzz_path = folder.join("build/fuzz/base/fuzz_target");
    std::fs::create_dir_all(&fuzz_path).unwrap();

    let fuzz_secs: u64 = 7;
    let parent_pid: u32 = 1234;

    RunFuzz {
        path: static_str(&script),
        parent_pid,
        fuzz_path: static_str(&fuzz_path),
        fuzz_secs,
    }
    .run();

    assert_eq!(std::fs::read_to_string(&fuzz_output).unwrap(), "1");
    assert_eq!(
        std::fs::read_to_string(&fuzz_path_output).unwrap(),
        fuzz_path.to_str().unwrap()
    );
    assert_eq!(
        std::fs::read_to_string(&fuzz_secs_output).unwrap(),
        fuzz_secs.to_string()
    );
    assert_eq!(std::fs::read_to_string(&test_output).unwrap(), "");
    assert_eq!(
        std::fs::read_to_string(&parent_output).unwrap(),
        parent_pid.to_string()
    );
}

// `RunBinary` also exposes the zxbs PID to the child process.
#[test]
fn test_run_binary_sets_parent_pid_env() {
    let folder = TempDir::new();
    let output = folder.join("parent-pid.txt");

    let script = format!("printf '%s' \"$ZX_PARENT_PID\" > '{}'", output.display());
    let script: &'static str = Box::leak(script.into_boxed_str());
    let args: &'static [&'static str] = Box::leak(vec!["-c", script].into_boxed_slice());

    let parent_pid: u32 = 1234;

    RunBinary {
        path: "/bin/sh",
        parent_pid,
        args,
    }
    .run();

    assert_eq!(
        std::fs::read_to_string(&output).unwrap(),
        parent_pid.to_string()
    );
}

// Storing a file to the cache and loading it back must reproduce the exact
// contents. The file is copied (not rewritten) so the executable bit of a
// linked binary survives the roundtrip.
#[test]
fn test_cache_store_and_load_roundtrip() {
    let folder = TempDir::new();
    let cache_dir = folder.join("cache");
    std::fs::create_dir_all(cache_dir.join("wal")).unwrap();

    let content: &[u8] = b"cached artifact contents";
    let deep: Hash = 0x1234;

    let source = folder.join("artifact");
    std::fs::write(&source, content).unwrap();
    std::fs::set_permissions(&source, std::fs::Permissions::from_mode(0o755)).unwrap();

    CacheStore {
        cache_files_path: static_str(&cache_dir),
        file_path: static_str(&source),
        deep_hash: deep,
        copy_pool: copy_pool(),
    }
    .run();

    // Storing writes the cached file and a wal entry for crash recovery.
    assert!(cache_dir.join(format!("{:x}", deep)).exists());
    assert!(cache_dir.join("wal").join(format!("{:x}", deep)).exists());

    // Load the file back after the original is gone.
    std::fs::remove_file(&source).unwrap();

    CacheLoad {
        cache_files_path: static_str(&cache_dir),
        output_path: static_str(&source),
        deep_hash: deep,
        expected_hash: hash_bytes(content),
        copy_pool: copy_pool(),
    }
    .run();

    assert_eq!(std::fs::read(&source).unwrap(), content);

    let mode = std::fs::metadata(&source).unwrap().permissions().mode();
    assert_eq!(mode & 0o111, 0o111, "executable bit must survive the cache");
}

// A cached file that doesn't match the recorded hash means the cache is
// broken; loading must not silently accept it.
#[test]
#[should_panic(expected = "assertion failed")]
fn test_cache_load_rejects_a_corrupted_cache() {
    let folder = TempDir::new();
    let cache_dir = folder.join("cache");
    std::fs::create_dir_all(&cache_dir).unwrap();

    let deep: Hash = 0x1234;
    std::fs::write(cache_dir.join(format!("{:x}", deep)), b"tampered contents").unwrap();

    CacheLoad {
        cache_files_path: static_str(&cache_dir),
        output_path: static_str(&folder.join("out")),
        deep_hash: deep,
        expected_hash: hash_bytes(b"original contents"),
        copy_pool: copy_pool(),
    }
    .run();
}

// A command whose process exits with a failure status, standing in for a
// broken toolchain. `/bin/false` is used instead of a freshly written
// script: exec'ing a file that was just written is racy when other tests
// spawn processes concurrently, because the spawned child briefly inherits
// the open write fd and the kernel reports the file as busy.
fn failing_tool() -> &'static str {
    "/bin/false"
}

#[test]
#[should_panic(expected = "Compile module (.cppm) Failed")]
fn test_compile_module_failure_panics() {
    CompileModule {
        cxx: failing_tool(),
        cxxflags: &[],
        input: "in.cppm",
        object_output: "out.o",
        pcm_output: "out.pcm",
    }
    .run();
}

#[test]
#[should_panic(expected = "Compile to .o Failed")]
fn test_compile_to_object_failure_panics() {
    CompileToObject {
        cxx: failing_tool(),
        cxxflags: &[],
        input: "in.cc",
        output: "out.o",
    }
    .run();
}

#[test]
#[should_panic(expected = "Compile assembly (.s) to .o Failed")]
fn test_compile_asm_to_object_failure_panics() {
    CompileAsmToObject {
        cxx: failing_tool(),
        asmflags: &[],
        input: "in.s",
        output: "out.o",
    }
    .run();
}

#[test]
#[should_panic(expected = "Compile to assembly (.s) Failed")]
fn test_compile_to_assembly_failure_panics() {
    CompileToAssembly {
        cxx: failing_tool(),
        cxxflags: &[],
        input: "in.cc",
        output: "out.s",
    }
    .run();
}

#[test]
#[should_panic(expected = "Archiving a library failed")]
fn test_archive_lib_failure_panics() {
    ArchiveLib {
        ar: failing_tool(),
        output: "out.a",
        inputs: vec!["first.o"],
    }
    .run();
}

#[test]
#[should_panic(expected = "Linking a binary failed")]
fn test_link_binary_failure_panics() {
    LinkBinary {
        linker: failing_tool(),
        ldflags: &[],
        output: "bin",
        object: "main.o",
        deps: &[],
    }
    .run();
}

// A failing command that also prints to stdout must report the output before
// panicking. `sh -c` runs the noise script, ignoring the extra compile
// arguments passed after it.
#[test]
#[should_panic(expected = "Compile module (.cppm) Failed")]
fn test_compile_module_reports_stdout_noise() {
    CompileModule {
        cxx: "sh",
        cxxflags: &["-c", "echo some stdout noise; exit 1"],
        input: "in.cppm",
        object_output: "out.o",
        pcm_output: "out.pcm",
    }
    .run();
}

#[test]
#[should_panic(expected = "Failed to run command")]
fn test_missing_tool_panics() {
    CompileToObject {
        cxx: "not-a-real-tool-xyz",
        cxxflags: &[],
        input: "in.cc",
        output: "out.o",
    }
    .run();
}
