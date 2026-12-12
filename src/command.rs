// Command abstraction to streamline the different tasks that the build system wants to run.
//
// This lets us keep the build stage simpler since it can only run Command::run and only care about the dependency graph between the abstract Commands.
//
// The plan stage will construct these commands based on the BuildInfo coming from the scan stage. Then the build stage executes the commands to finish
// the build.

use std::collections::HashSet;
use std::path::Path;
use std::sync::{Arc, Mutex};

use crate::cache::write_wal_file as write_cache_wal_file;
use crate::common::{assert_not_symlink, make_tmp_path};
use crate::copy_pool::{CopyPool, CopyTask};
use crate::hash::{Hash, hash_bytes};
use crate::interner::Str;

// Compiles a cppm file into an object and a pcm file at once.
//
// We use this way of compiling a cppm file because it takes about the same
// time as just generating the pcm file. We get the object file for free this way.
//
// This measurement might of course change with new clang versions or changes in this codebase (or the C++ codebase that is compiled?)
// So sometime in the future, it might be a good idea to try the other variation of it which is compiling the object and pcm files seperately in parallel.
// Probably not worth the effort of refactoring the code though as it will need changes both here and in the plan stage implementation.
pub struct CompileModule {
    pub cxx: &'static str,
    pub cxxflags: &'static [&'static str],
    pub input: &'static str,
    pub object_output: &'static str,
    pub pcm_output: &'static str,
}

impl CompileModule {
    pub fn print(&self) -> String {
        let mut out = String::with_capacity(1024);

        out.push_str("<cxx> <cxxflags> ");

        out.push_str(self.input);

        out.push_str(" -fmodule-output=");

        out.push_str(self.pcm_output);

        out.push_str(" -c -o ");

        out.push_str(self.object_output);

        out
    }

    pub fn run(&self) {
        let tmp_object_output = make_tmp_path(self.object_output);
        let tmp_pcm_output = make_tmp_path(self.pcm_output);

        let output = match std::process::Command::new(self.cxx)
            .args(self.cxxflags)
            .arg(self.input)
            .arg(format!("-fmodule-output={}", tmp_pcm_output))
            .arg("-c")
            .arg("-o")
            .arg(&tmp_object_output)
            .output()
        {
            Ok(out) => out,
            Err(e) => {
                panic!(
                    "Failed to run command. Command:\n\t{}\nError = {:?}\n",
                    self.print(),
                    e,
                );
            }
        };

        if !output.status.success() {
            let stderr = String::from_utf8(output.stderr).unwrap();
            panic!(
                "Compile module (.cppm) Failed. Command:\n\t{}\nStatus: {}\nStdErr:\n{}\n",
                self.print(),
                output.status,
                stderr,
            );
        }

        let stdout = String::from_utf8(output.stdout).unwrap();
        if !stdout.trim().is_empty() {
            eprintln!("STDOUT of {}:\n{}", self.print(), stdout.as_str());
        }

        std::fs::rename(&tmp_object_output, self.object_output).unwrap();
        std::fs::rename(&tmp_pcm_output, self.pcm_output).unwrap();
    }
}

// Compiles a regular c++ `.cc` file to an object file.
pub struct CompileToObject {
    pub cxx: &'static str,
    pub cxxflags: &'static [&'static str],
    pub input: &'static str,
    pub output: &'static str,
}

impl CompileToObject {
    pub fn print(&self) -> String {
        let mut out = String::with_capacity(1024);

        out.push_str("<cxx> <cxxflags> ");

        out.push_str(self.input);

        out.push_str(" -c -o ");

        out.push_str(self.output);

        out
    }

    pub fn run(&self) {
        let tmp_output = make_tmp_path(self.output);

        let output = match std::process::Command::new(self.cxx)
            .args(self.cxxflags)
            .arg(self.input)
            .arg("-c")
            .arg("-o")
            .arg(&tmp_output)
            .output()
        {
            Ok(out) => out,
            Err(e) => {
                panic!(
                    "Failed to run command. Command:\n\t{}\nError = {:?}\n",
                    self.print(),
                    e,
                );
            }
        };

        if !output.status.success() {
            let stderr = String::from_utf8(output.stderr).unwrap();
            panic!(
                "Compile to .o Failed. Command:\n\t{}\nStatus: {}\nStdErr:\n{}\n",
                self.print(),
                output.status,
                stderr,
            );
        }

        let stdout = String::from_utf8(output.stdout).unwrap();
        if !stdout.trim().is_empty() {
            eprintln!("STDOUT of {}:\n{}", self.print(), stdout.as_str());
        }

        std::fs::rename(&tmp_output, self.output).unwrap();
    }
}

// Compiles an assembly source (.s) file to an object file.
//
// Assembly files don't go through clang's C++ frontend, so they use their own
// flags instead of cxxflags. They are still compiled with the configured
// cxx driver, which runs the integrated assembler.
pub struct CompileAsmToObject {
    pub cxx: &'static str,
    pub asmflags: &'static [&'static str],
    pub input: &'static str,
    pub output: &'static str,
}

impl CompileAsmToObject {
    pub fn print(&self) -> String {
        let mut out = String::with_capacity(1024);

        out.push_str("<cxx> <asmflags> ");

        out.push_str(self.input);

        out.push_str(" -c -o ");

        out.push_str(self.output);

        out
    }

    pub fn run(&self) {
        let tmp_output = make_tmp_path(self.output);

        let output = match std::process::Command::new(self.cxx)
            .args(self.asmflags)
            .arg(self.input)
            .arg("-c")
            .arg("-o")
            .arg(&tmp_output)
            .output()
        {
            Ok(out) => out,
            Err(e) => {
                panic!(
                    "Failed to run command. Command:\n\t{}\nError = {:?}\n",
                    self.print(),
                    e,
                );
            }
        };

        if !output.status.success() {
            let stderr = String::from_utf8(output.stderr).unwrap();
            panic!(
                "Compile assembly (.s) to .o Failed. Command:\n\t{}\nStatus: {}\nStdErr:\n{}\n",
                self.print(),
                output.status,
                stderr,
            );
        }

        let stdout = String::from_utf8(output.stdout).unwrap();
        if !stdout.trim().is_empty() {
            eprintln!("STDOUT of {}:\n{}", self.print(), stdout.as_str());
        }

        std::fs::rename(&tmp_output, self.output).unwrap();
    }
}

// Compile a translation unit to annotated assembly.
//
// This is used by the `--emit-asm` flag to put a `.s` file next to every library,
// binary, test and fuzz object file. It is a separate compiler invocation because
// clang can't emit an object file and an explicit assembly output in the same
// run.
pub struct CompileToAssembly {
    pub cxx: &'static str,
    pub cxxflags: &'static [&'static str],
    pub input: &'static str,
    pub output: &'static str,
}

impl CompileToAssembly {
    pub fn print(&self) -> String {
        let mut out = String::with_capacity(1024);

        out.push_str("<cxx> <cxxflags> ");

        out.push_str(self.input);

        out.push_str(" -S -fverbose-asm -o ");

        out.push_str(self.output);

        out
    }

    pub fn run(&self) {
        let tmp_output = make_tmp_path(self.output);

        let mut command = std::process::Command::new(self.cxx);
        command
            .args(self.cxxflags)
            .arg(self.input)
            .arg("-S")
            .arg("-fverbose-asm")
            .arg("-o")
            .arg(&tmp_output);

        let output = match command.output() {
            Ok(out) => out,
            Err(e) => {
                panic!(
                    "Failed to run command. Command:\n\t{}\nError = {:?}\n",
                    self.print(),
                    e,
                );
            }
        };

        if !output.status.success() {
            let stderr = String::from_utf8(output.stderr).unwrap();
            panic!(
                "Compile to assembly (.s) Failed. Command:\n\t{}\nStatus: {}\nStdErr:\n{}\n",
                self.print(),
                output.status,
                stderr,
            );
        }

        let stdout = String::from_utf8(output.stdout).unwrap();
        if !stdout.trim().is_empty() {
            eprintln!("STDOUT of {}:\n{}", self.print(), stdout.as_str());
        }

        std::fs::rename(&tmp_output, self.output).unwrap();
    }
}

// Creates static library archive by combining the object files.
//
// This command (`llvm-ar`) does succeed even if the input list is empty which is convenient for us.
pub struct ArchiveLib {
    pub ar: &'static str,
    pub output: &'static str,
    pub inputs: Vec<&'static str>,
}

impl ArchiveLib {
    pub fn print(&self) -> String {
        let mut out = String::with_capacity(1024);

        out.push_str("<ar> crs ");

        out.push_str(self.output);

        for input in self.inputs.iter() {
            out.push(' ');
            out.push_str(input);
        }

        out
    }

    pub fn run(&self) {
        let tmp_output = make_tmp_path(self.output);

        let output = match std::process::Command::new(self.ar)
            .arg("crs")
            .arg(&tmp_output)
            .args(self.inputs.as_slice())
            .output()
        {
            Ok(out) => out,
            Err(e) => {
                panic!(
                    "Failed to run command. Command:\n\t{}\nError = {:?}\n",
                    self.print(),
                    e,
                );
            }
        };

        if !output.status.success() {
            let stderr = String::from_utf8(output.stderr).unwrap();
            panic!(
                "Archiving a library failed. Command:\n\t{}\nStatus: {}\nStdErr:\n{}\n",
                self.print(),
                output.status,
                stderr,
            );
        }

        let stdout = String::from_utf8(output.stdout).unwrap();
        if !stdout.trim().is_empty() {
            eprintln!("STDOUT of {}:\n{}", self.print(), stdout.as_str());
        }

        std::fs::rename(&tmp_output, self.output).unwrap();
    }
}

// Link a binary file by combining the static libraries and the object file.
pub struct LinkBinary {
    pub linker: &'static str,
    pub ldflags: &'static [&'static str],
    pub output: &'static str,
    pub object: &'static str,
    pub deps: &'static [&'static str],
}

impl LinkBinary {
    pub fn print(&self) -> String {
        let mut out = String::with_capacity(1024);

        out.push_str("<linker> <ldflags> -o ");

        out.push_str(self.output);

        out.push(' ');
        out.push_str(self.object);

        for dep in self.deps.iter() {
            out.push(' ');
            out.push_str(dep);
        }

        out
    }

    pub fn run(&self) {
        let tmp_output = make_tmp_path(self.output);
        let output = match std::process::Command::new(self.linker)
            .args(self.ldflags)
            .arg("-o")
            .arg(&tmp_output)
            .arg(self.object)
            .args(self.deps)
            .output()
        {
            Ok(out) => out,
            Err(e) => {
                panic!(
                    "Failed to run command. Command:\n\t{}\nError = {:?}\n",
                    self.print(),
                    e,
                );
            }
        };

        if !output.status.success() {
            let stderr = String::from_utf8(output.stderr).unwrap();
            panic!(
                "Linking a binary failed. Command:\n\t{}\nStatus: {}\nStdErr:\n{}\n",
                self.print(),
                output.status,
                stderr,
            );
        }

        let stdout = String::from_utf8(output.stdout).unwrap();
        if !stdout.trim().is_empty() {
            eprintln!("STDOUT of {}:\n{}", self.print(), stdout.as_str());
        }

        std::fs::rename(&tmp_output, self.output).unwrap();
    }
}

// Run a test and create the stamp file if the test succeeds.
// Also passes the $ZX_TEST and $ZX_PARENT_PID env variables to the test binary
// while running it.
pub struct RunTest {
    pub path: &'static str,
    pub parent_pid: u32,
    pub stamp_hash: Hash,
    pub stamp_path: &'static str,
}

impl RunTest {
    pub fn print(&self) -> String {
        let mut out = String::with_capacity(1024);

        out.push_str("RUN_TEST ");
        out.push_str(self.path);

        out
    }

    pub fn run(&self) {
        let output = match std::process::Command::new(self.path)
            .env("ZX_TEST", "1")
            .env("ZX_PARENT_PID", self.parent_pid.to_string())
            .output()
        {
            Ok(out) => out,
            Err(e) => {
                panic!(
                    "Failed to run command. Command:\n\t{}\nError = {:?}\n",
                    self.print(),
                    e,
                );
            }
        };

        if !output.status.success() {
            let stderr = String::from_utf8(output.stderr).unwrap();
            eprintln!(
                "Running a test failed. Command:\n\t{}\nStatus: {}\nStdErr:\n{}\n",
                self.print(),
                output.status,
                stderr,
            );
            std::process::exit(output.status.code().unwrap_or(1));
        }

        let stdout = String::from_utf8(output.stdout).unwrap();
        if !stdout.trim().is_empty() {
            eprintln!("STDOUT of {}:\n{}", self.print(), stdout.as_str());
        }

        assert_not_symlink(Path::new(self.stamp_path));
        std::fs::write(self.stamp_path, self.stamp_hash.to_le_bytes()).unwrap()
    }
}

// Run a fuzz target. Fuzz runs are never cached: there is no stamp file, so a
// successful run leaves no artifact behind and the target runs again on the
// next `test` invocation with the `--fuzz` flag.
//
// The binary gets the per-target fuzz directory in $ZX_FUZZ_PATH, a time hint
// in $ZX_FUZZ_SECS that zxbs does not enforce, $ZX_FUZZ=1 to mark the run as a
// fuzz run, and the zxbs PID in $ZX_PARENT_PID.
pub struct RunFuzz {
    pub path: &'static str,
    pub parent_pid: u32,
    pub fuzz_path: &'static str,
    pub fuzz_secs: u64,
}

impl RunFuzz {
    pub fn print(&self) -> String {
        let mut out = String::with_capacity(1024);

        out.push_str("RUN_FUZZ ");
        out.push_str(self.path);

        out
    }

    pub fn run(&self) {
        let output = match std::process::Command::new(self.path)
            .env("ZX_FUZZ", "1")
            .env("ZX_FUZZ_PATH", self.fuzz_path)
            .env("ZX_FUZZ_SECS", self.fuzz_secs.to_string())
            .env("ZX_PARENT_PID", self.parent_pid.to_string())
            .output()
        {
            Ok(out) => out,
            Err(e) => {
                panic!(
                    "Failed to run command. Command:\n\t{}\nError = {:?}\n",
                    self.print(),
                    e,
                );
            }
        };

        if !output.status.success() {
            let stderr = String::from_utf8(output.stderr).unwrap();
            eprintln!(
                "Running a fuzz target failed. Command:\n\t{}\nStatus: {}\nStdErr:\n{}\n",
                self.print(),
                output.status,
                stderr,
            );
            std::process::exit(output.status.code().unwrap_or(1));
        }

        let stdout = String::from_utf8(output.stdout).unwrap();
        if !stdout.trim().is_empty() {
            eprintln!("STDOUT of {}:\n{}", self.print(), stdout.as_str());
        }
    }
}

// Run a regular binary. This is different than tests because we don't buffer the command output, we just
// direct it to our stdout/stderr so the user can instantly see the console output.
//
// We want this behavior because the binary might be a long running benchmark or just some long running program
// like a web server or a simulation test.
//
// The binary gets the zxbs process id in $ZX_PARENT_PID.
pub struct RunBinary {
    pub path: &'static str,
    pub parent_pid: u32,
    pub args: &'static [&'static str],
}

impl RunBinary {
    pub fn print(&self) -> String {
        let mut out = String::with_capacity(1024);

        out.push_str("RUN_BINARY ");
        out.push_str(self.path);

        out
    }

    pub fn run(&self) {
        let output = match std::process::Command::new(self.path)
            .env("ZX_PARENT_PID", self.parent_pid.to_string())
            .stderr(std::process::Stdio::inherit())
            .stdout(std::process::Stdio::inherit())
            .stdin(std::process::Stdio::inherit())
            .args(self.args)
            .output()
        {
            Ok(out) => out,
            Err(e) => {
                panic!(
                    "Failed to run command. Command:\n\t{}\nError = {:?}\n",
                    self.print(),
                    e,
                );
            }
        };

        if !output.status.success() {
            eprintln!(
                "Running a binary failed. Command:\n\t{}\nStatus: {}",
                self.print(),
                output.status,
            );
            std::process::exit(output.status.code().unwrap_or(1));
        }
    }
}

// Dummy command to be used when running tests and fuzzing.
//
// Just checks that everything is consistent and the build isn't running
// in the wrong order.
pub struct TestCmd {
    pub finished: Arc<Mutex<HashSet<Str>>>,
    pub inputs: Vec<Str>,
    pub outputs: Vec<Str>,
}

impl TestCmd {
    pub fn print(&self) -> String {
        String::from("Test Command")
    }

    pub fn run(&self) {
        let mut finished = self.finished.lock().unwrap();

        for input in self.inputs.iter() {
            assert!(finished.contains(input));
        }

        for &output in self.outputs.iter() {
            assert!(finished.insert(output));
        }
    }
}

// Load a file to output from cache.
// Checks the file in the cache has the expected hash.
pub struct CacheLoad {
    pub cache_files_path: &'static str,
    pub output_path: &'static str,
    pub deep_hash: Hash,
    pub expected_hash: Hash,
    pub copy_pool: &'static CopyPool,
}

impl CacheLoad {
    pub fn print(&self) -> String {
        let mut out = String::with_capacity(1024);

        out.push_str("CACHE_LOAD ");
        out.push_str(&format!("{:x}", self.deep_hash));

        out
    }

    pub fn run(&self) {
        let cache_path = format!("{}/{:x}", self.cache_files_path, self.deep_hash);
        assert_not_symlink(Path::new(&cache_path));
        assert_not_symlink(Path::new(self.output_path));
        let data = std::fs::read(&cache_path).unwrap();
        let hash = hash_bytes(&data);
        assert!(hash == self.expected_hash);

        // It is crucial to copy (not rewrite) the file so it keeps the same
        // permissions; the output may be an executable.
        //
        // The copy runs on the CopyPool, which writes a temporary file next to
        // the output and renames it into place. The temporary file's writable
        // descriptor lives only in the worker's private descriptor table, so a
        // forked child of another thread cannot inherit it and keep the
        // executable busy (ETXTBSY). Cache loads are often used for test
        // binaries that are executed right after being loaded. See
        // copy_pool.rs.
        if let Err(e) = self.copy_pool.copy(CopyTask {
            source: cache_path,
            destination: self.output_path.to_owned(),
        }) {
            panic!(
                "Failed to copy cached file to `{}`: {}",
                self.output_path, e,
            );
        }
    }
}

// Store a build artifact to the cache so it can be loaded later.
pub struct CacheStore {
    pub cache_files_path: &'static str,
    pub file_path: &'static str,
    pub deep_hash: Hash,
    pub copy_pool: &'static CopyPool,
}

impl CacheStore {
    pub fn print(&self) -> String {
        let mut out = String::with_capacity(1024);

        out.push_str("CACHE_STORE ");
        out.push_str(&format!("{:x}", self.deep_hash));

        out
    }

    pub fn run(&self) {
        assert_not_symlink(Path::new(self.file_path));
        let data = std::fs::read(self.file_path).unwrap();
        let output_hash = hash_bytes(&data);

        let cache_path = format!("{}/{:x}", self.cache_files_path, self.deep_hash);
        assert_not_symlink(Path::new(&cache_path));

        // It is crucial to copy (not rewrite) the file so it keeps the same
        // permissions; it may be an executable.
        //
        // The copy runs on the CopyPool, which writes a temporary file next to
        // the cache file and renames it into place. That keeps a crash from
        // truncating an existing cache entry, and the temporary file's
        // writable descriptor lives only in the worker's private descriptor
        // table, so it cannot leak into a forked child. See copy_pool.rs.
        if let Err(e) = self.copy_pool.copy(CopyTask {
            source: self.file_path.to_owned(),
            destination: cache_path.clone(),
        }) {
            panic!("Failed to store `{}` in the cache: {}", self.file_path, e);
        }

        let output_size: u32 = u32::try_from(data.len()).unwrap();

        write_cache_wal_file(
            Path::new(self.cache_files_path),
            self.deep_hash,
            output_hash,
            output_size,
        );
    }
}

// We could use a trait for this but listing like this here isn't too bad and
// we do match on the kind enum in tracer.
pub enum Command {
    CompileModule(CompileModule),
    CompileToObject(CompileToObject),
    CompileAsmToObject(CompileAsmToObject),
    CompileToAssembly(CompileToAssembly),
    ArchiveLib(ArchiveLib),
    LinkBinary(LinkBinary),
    RunBinary(RunBinary),
    RunTest(RunTest),
    RunFuzz(RunFuzz),
    CacheLoad(CacheLoad),
    CacheStore(CacheStore),
    TestCmd(TestCmd),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandKind {
    CompileModule,
    CompileToObject,
    CompileAsmToObject,
    CompileToAssembly,
    ArchiveLib,
    LinkBinary,
    RunBinary,
    RunTest,
    RunFuzz,
    CacheLoad,
    CacheStore,
    TestCmd,
}

impl Command {
    pub fn print(&self) -> String {
        match self {
            Command::CompileModule(x) => x.print(),
            Command::CompileToObject(x) => x.print(),
            Command::CompileAsmToObject(x) => x.print(),
            Command::CompileToAssembly(x) => x.print(),
            Command::ArchiveLib(x) => x.print(),
            Command::LinkBinary(x) => x.print(),
            Command::RunBinary(x) => x.print(),
            Command::RunTest(x) => x.print(),
            Command::RunFuzz(x) => x.print(),
            Command::CacheLoad(x) => x.print(),
            Command::CacheStore(x) => x.print(),
            Command::TestCmd(x) => x.print(),
        }
    }

    pub fn run(&self) {
        match self {
            Command::CompileModule(x) => x.run(),
            Command::CompileToObject(x) => x.run(),
            Command::CompileAsmToObject(x) => x.run(),
            Command::CompileToAssembly(x) => x.run(),
            Command::ArchiveLib(x) => x.run(),
            Command::LinkBinary(x) => x.run(),
            Command::RunBinary(x) => x.run(),
            Command::RunTest(x) => x.run(),
            Command::RunFuzz(x) => x.run(),
            Command::CacheLoad(x) => x.run(),
            Command::CacheStore(x) => x.run(),
            Command::TestCmd(x) => x.run(),
        }
    }

    pub fn kind(&self) -> CommandKind {
        match self {
            Command::CompileModule(_) => CommandKind::CompileModule,
            Command::CompileToObject(_) => CommandKind::CompileToObject,
            Command::CompileAsmToObject(_) => CommandKind::CompileAsmToObject,
            Command::CompileToAssembly(_) => CommandKind::CompileToAssembly,
            Command::ArchiveLib(_) => CommandKind::ArchiveLib,
            Command::LinkBinary(_) => CommandKind::LinkBinary,
            Command::RunBinary(_) => CommandKind::RunBinary,
            Command::RunTest(_) => CommandKind::RunTest,
            Command::RunFuzz(_) => CommandKind::RunFuzz,
            Command::CacheLoad(_) => CommandKind::CacheLoad,
            Command::CacheStore(_) => CommandKind::CacheStore,
            Command::TestCmd(_) => CommandKind::TestCmd,
        }
    }
}
