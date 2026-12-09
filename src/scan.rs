// This code scans the source directory to figure out the members of the project.
// It also parses and validates module and entry dependencies.
//
// The heaviest part in this stage is calling `clang-scan-deps`. `clang-scan-deps` is very slow so we need to also
// implement caching for `clang-scan-deps` calls in this stage.

use std::io::ErrorKind as IoErrorKind;
use std::path::{Path, PathBuf};

use crate::cache::CacheState;
use crate::cache::write_wal_file as write_cache_wal_file;
use crate::common::{assert_not_symlink, check_name, try_parse_file_name};
use crate::config::{Config, Subcommand};
use crate::copy_pool::CopyPool;
use crate::hash::{Hash, HashMap, HashSet, hash_bytes, hash_ordered, mix_hashes};
use crate::interner::{Interner, Str};
use crate::thread_pool::{JoinSet, ThreadPool};

pub fn make_module_name(root_name: &str, part_name: &str) -> String {
    if root_name == part_name {
        root_name.to_owned()
    } else {
        format!("{}:{}", root_name, part_name)
    }
}

pub struct BuildInfo {
    // maps entry_name => entry_index
    pub map: HashMap<Str, u32>,
    pub name: Vec<Str>,
    pub module: Vec<Vec<Str>>,
    // matrix of mod_count * mod_count.
    // matrix[i * mod_count + j] is true if mod no i depends on mod no j.
    pub mod_dep_matrix: Vec<Vec<bool>>,
    pub lib: Vec<Vec<Str>>,
    pub asm: Vec<Vec<Str>>,
    pub bin: Vec<Vec<Str>>,
    pub test: Vec<Vec<Str>>,
    pub fuzz: Vec<Vec<Str>>,
    pub deps: Vec<Vec<Str>>,
    // Maps source file path -> basic hash of the file at that path.
    // Basic hash as opposed to the "deep" hash.
    //
    // Deep hash means the hash is an
    // aggregate of everything that the file depends on including build flags and
    // build system executable.
    //
    // Basic hash means the hash is just the hash of the source file contents combined with the hash of the source file path.
    //
    // The more complicated "deep" hash will be calculated based on these basic hashes
    // at the "plan" stage after the scanning is finished.
    //
    // Hashes are used for implementing caching.
    pub basic_hash: HashMap<Str, Hash>,
}

impl BuildInfo {
    pub fn try_check_subcommand(
        &self,
        interner: &mut Interner,
        subcommand: &Subcommand,
    ) -> Result<(), String> {
        let (entry_name, part_name) = match subcommand {
            Subcommand::RunBinary {
                entry_name,
                bin_name,
                ..
            } => (entry_name, bin_name),
            Subcommand::Test | Subcommand::Build => return Ok(()),
            Subcommand::Clean | Subcommand::Fmt => {
                // these subcommands should be handled in main.rs so should never come here.
                return Err("`clean` or `fmt` subcommand reached build info check. This should never happen.".to_owned());
            }
        };

        let entry = interner.insert(entry_name);
        let part = interner.insert(part_name);

        let eidx = match self.map.get(&entry) {
            Some(eidx) => usize::try_from(*eidx).unwrap(),
            None => {
                return Err(format!(
                    "Subcommand argument `{}:{}` has entry as `{}`. But an entry with this name wasn't found after scanning.",
                    entry_name, part_name, entry_name
                ));
            }
        };

        if self.bin[eidx].contains(&part) {
            return Ok(());
        }

        Err(format!(
            "Subcommand argument has entry `{}:{}`. But the entry `{}` doesn't have a binary named `{}`",
            entry_name, part_name, entry_name, part_name
        ))
    }

    // Check if this subcommand is valid to run on this project.
    // For example doing `run my_entry:my_bin` isn't valid if the project doesn't contain that entry or binary.
    pub fn check_subcommand(&self, interner: &mut Interner, subcommand: &Subcommand) {
        if let Err(msg) = self.try_check_subcommand(interner, subcommand) {
            panic!("{}", msg);
        }
    }
}

#[derive(Debug, PartialEq)]
pub struct CppmDeps {
    pub deps: Vec<String>,
    pub provides: Vec<String>,
}

// Parse `clang-scan-deps` output format.
//
// We parse the dependencies for constructing the dependency graph of the entry.
//
// We also parse the provides part because we want to validate that the cppm files provide
// exactly the right module interfaces. This just makes it easier to detect errors on the user side
// and it also makes things easier to reason about after the scan stage.
fn p1689_parse_error(e: nojson::JsonParseError) -> String {
    format!("Failed to parse p1689 json: {}", e)
}

pub fn try_parse_p1689(contents: &[u8]) -> Result<CppmDeps, String> {
    let contents =
        std::str::from_utf8(contents).map_err(|e| format!("Failed to parse p1689 json: {}", e))?;
    let json = nojson::RawJson::parse(contents).map_err(p1689_parse_error)?;
    let root = json.value();

    if !root.kind().is_object() {
        return Err("p1689 root is not an object".to_owned());
    }

    let mut deps = Vec::new();
    let mut provides = Vec::new();

    let Some(rules) = root
        .to_member("rules")
        .map_err(p1689_parse_error)?
        .optional()
    else {
        return Ok(CppmDeps { deps, provides });
    };
    if !rules.kind().is_array() {
        return Err("p1689 `rules` is not an array".to_owned());
    }

    for rule in rules.to_array().map_err(p1689_parse_error)? {
        if !rule.kind().is_object() {
            return Err("p1689 rule is not an object".to_owned());
        }

        if let Some(prov) = rule
            .to_member("provides")
            .map_err(p1689_parse_error)?
            .optional()
        {
            if !prov.kind().is_array() {
                return Err("p1689 `provides` is not an array".to_owned());
            }
            for p in prov.to_array().map_err(p1689_parse_error)? {
                if !p.kind().is_object() {
                    return Err("p1689 provides entry is not an object".to_owned());
                }
                let name = p
                    .to_member("logical-name")
                    .map_err(p1689_parse_error)?
                    .optional()
                    .ok_or_else(|| "p1689 provides entry has no logical-name".to_owned())?;
                if !name.kind().is_string() {
                    return Err("p1689 logical-name is not a string".to_owned());
                }
                let name = name.to_unquoted_string_str().map_err(p1689_parse_error)?;
                provides.push(name.into_owned());
            }
        }

        if let Some(reqs) = rule
            .to_member("requires")
            .map_err(p1689_parse_error)?
            .optional()
        {
            if !reqs.kind().is_array() {
                return Err("p1689 `requires` is not an array".to_owned());
            }
            for p in reqs.to_array().map_err(p1689_parse_error)? {
                if !p.kind().is_object() {
                    return Err("p1689 requires entry is not an object".to_owned());
                }
                let name = p
                    .to_member("logical-name")
                    .map_err(p1689_parse_error)?
                    .optional()
                    .ok_or_else(|| "p1689 requires entry has no logical-name".to_owned())?;
                if !name.kind().is_string() {
                    return Err("p1689 logical-name is not a string".to_owned());
                }
                let name = name.to_unquoted_string_str().map_err(p1689_parse_error)?;
                deps.push(name.into_owned());
            }
        }
    }

    Ok(CppmDeps { deps, provides })
}

pub fn parse_p1689(contents: &[u8]) -> CppmDeps {
    try_parse_p1689(contents).unwrap_or_else(|e| panic!("{}", e))
}

// Run clang-scan-deps on the file at given path. Just returns the raw stdout output.
fn run_scan_deps(config: &Config, path: &Path) -> Vec<u8> {
    let mut cmd = std::process::Command::new(config.clang_scan_deps);
    cmd.arg("-format=p1689")
        .arg("--")
        .arg(config.cxx)
        .args(config.cxxflags)
        .arg("-c")
        .arg(path);
    let output = match cmd.output() {
        Ok(out) => out,
        Err(e) => {
            panic!(
                "Failed to run scan deps command for {}: {}",
                path.display(),
                e
            );
        }
    };
    if !output.status.success() {
        panic!(
            "Failed clang_scan_deps for {}:\n{}",
            path.display(),
            str::from_utf8(&output.stderr).unwrap()
        );
    }

    output.stdout
}

// Parse the newline sepearated per-entry deps file.
pub fn try_parse_deps_file(contents: &str) -> Result<Vec<String>, String> {
    let mut deps = Vec::new();
    let mut dedup = HashSet::default();
    for line in contents.trim().split('\n') {
        let line = line.trim();
        if !line.is_empty() {
            check_name(line).map_err(|_| format!("Invalid name `{}` in deps file.", line))?;
            if !dedup.insert(line) {
                return Err(format!(
                    "Deps file contains a duplicate dependency on `{}`",
                    line
                ));
            }
            deps.push(line.to_owned());
        }
    }
    Ok(deps)
}

pub fn parse_deps_file(path: &Path, contents: &str) -> Vec<String> {
    try_parse_deps_file(contents)
        .unwrap_or_else(|e| panic!("Failed to parse deps file at: `{}`: {}", path.display(), e))
}

fn read_deps_file(path: PathBuf) -> Vec<String> {
    assert_not_symlink(&path);

    let contents = match std::fs::read(&path) {
        Ok(c) => c,
        Err(e) => {
            if e.kind() != IoErrorKind::NotFound {
                panic!(
                    "failed to read deps file at: {}. Error={}",
                    path.display(),
                    e
                )
            } else {
                return Vec::new();
            }
        }
    };

    let contents = String::from_utf8(contents).unwrap_or_else(|e| {
        panic!(
            "failed to parse UTF8 from file at: {}. Error={}",
            path.display(),
            e
        )
    });
    parse_deps_file(&path, contents.as_str())
}

// parse and validate filename of a source file.
pub fn parse_file_name<'name>(
    path: &Path,
    expected_extension: &str,
    file_name: &'name str,
) -> &'name str {
    try_parse_file_name(expected_extension, file_name)
        .unwrap_or_else(|e| panic!("{} Path={}", e, path.display()))
}

fn scan_subfolder(expected_extension: &'static str, path: &Path) -> Vec<String> {
    assert_not_symlink(path);

    let dir = match std::fs::read_dir(path) {
        Ok(v) => v,
        Err(e) => {
            if e.kind() != IoErrorKind::NotFound {
                panic!("Failed to read_dir on '{}'. Error: {}", path.display(), e);
            } else {
                return Vec::new();
            }
        }
    };
    let mut names = Vec::new();
    for file in dir {
        let file = file.unwrap();
        let file_path = file.path();
        assert_not_symlink(&file_path);
        if !file.file_type().unwrap().is_file() {
            panic!(
                "Expected the file at {} to be a regular file but it isn't.",
                file_path.display()
            );
        }
        let name = parse_file_name(
            &file_path,
            expected_extension,
            file.file_name().to_str().unwrap(),
        )
        .to_owned();
        check_name(&name)
            .map_err(|_| format!("Invalid file name at: `{}`", file_path.display()))
            .unwrap();
        names.push(name);
    }
    names
}

#[derive(Clone, Copy)]
enum ListingResultKind {
    Deps,
    Mod,
    Lib,
    Asm,
    Test,
    Fuzz,
    Bin,
}

struct ListingResult {
    kind: ListingResultKind,
    entry_index: usize,
    parts: Vec<String>,
}

#[derive(Clone, Copy)]
enum ScanTargetKind {
    Mod,
    Lib,
    Asm,
    Test,
    Fuzz,
    Bin,
}

// A single source file that needs to be scanned with clang-scan-deps (or read
// from the cache) and hashed.
#[derive(Clone, Copy)]
struct ScanTarget {
    kind: ScanTargetKind,
    entry_index: usize,
    part_index: usize,
    path: &'static str,
}

struct ScanResult {
    target: ScanTarget,
    deps: CppmDeps,
}

// Check that the module files provide the right C++ modules.
// This is nice to do so we can show nice error messages and the rest of the program can be more sure
// of the format of things.
fn check_provides(
    interner: &Interner,
    entry_names: &[Str],
    mod_list: &[Vec<Str>],
    target: &ScanTarget,
    provides: &[String],
) {
    match target.kind {
        ScanTargetKind::Mod => {
            let entry_name = interner.get(entry_names[target.entry_index]);
            let part_name = interner.get(mod_list[target.entry_index][target.part_index]);
            let expected_provides = make_module_name(entry_name, part_name);
            if provides.len() != 1 || provides[0].as_str() != expected_provides.as_str() {
                panic!(
                    "expected `{}` to provide `{}`, but it provides: `{:?}`",
                    target.path, expected_provides, provides
                );
            }
        }
        _ => {
            if !provides.is_empty() {
                panic!(
                    "Didn't expect `{}` to provide any module interface. But it provides: `{:?}`",
                    target.path, provides
                );
            }
        }
    }
}

// We first hash the files to figure out if we have a cached output of `clang-scan-deps` for them.
// We also need the content-hash for these files in plan stage to construct the deep-hashes for source files
// to determine if we can use the cached outputs.
fn spawn_hash_scan_targets(
    entry_index: usize,
    entry_path: &Path,
    parts: &[String],
    interner: &mut Interner,
    thread_pool: &ThreadPool,
    hashes_join_set: &mut JoinSet<(ScanTarget, Hash)>,
    kind_name: &str,
    extension: &str,
    target_kind: ScanTargetKind,
) {
    for (part_index, part_name) in parts.iter().enumerate() {
        let path = entry_path
            .join(kind_name)
            .join(format!("{}.{}", part_name, extension));
        let path_idx = interner.insert(path.to_str().unwrap());
        let path = interner.get(path_idx);

        let target = ScanTarget {
            kind: target_kind,
            entry_index,
            part_index,
            path,
        };

        hashes_join_set.spawn(thread_pool, move || {
            let data = std::fs::read(target.path).unwrap();
            let basic_hash = hash_ordered(&[target.path.as_bytes(), data.as_slice()]);
            (target, basic_hash)
        });
    }
}

// Check if entry dependency graph has cycles.
//
// This issues a non-recursive version of the very basic graph cycle detenction algorithm.
pub fn try_check_cyclic_dependencies_between_entries(
    interner: &Interner,
    entry_names: &[Str],
    entry_name_map: &HashMap<Str, u32>,
    deps_list: &[Vec<Str>],
) -> Result<(), String> {
    let num_entries = entry_names.len();

    assert_eq!(num_entries, deps_list.len());

    // Resolve the dependency names of each entry to indices first so the dfs
    // below can index straight into the entry list, just like the module parts
    // check indexes into its dense matrix.
    let deps_indices = deps_list
        .iter()
        .enumerate()
        .map(|(entry_index, deps)| {
            deps.iter()
                .map(|&dep_name| {
                    let dep_idx = entry_name_map.get(&dep_name).ok_or_else(|| {
                        format!(
                            "Entry `{}` depends on `{}`. But an entry with that name wasn't found while scanning",
                            interner.get(entry_names[entry_index]),
                            interner.get(dep_name),
                        )
                    })?;
                    Ok(usize::try_from(*dep_idx).unwrap())
                })
                .collect::<Result<Vec<usize>, String>>()
        })
        .collect::<Result<Vec<Vec<usize>>, String>>()?;

    if num_entries == 0 {
        return Ok(());
    }

    let mut visited = vec![false; num_entries];
    let mut current_stack = Vec::new();
    let mut is_in_current_stack = vec![false; num_entries];

    struct State {
        entry_idx: usize,
        dep_pos: usize,
    }

    for start_entry_idx in 0..num_entries {
        if visited[start_entry_idx] {
            continue;
        }

        // We use this for doing a depth first search without recursion.
        // Record current entry idx and current dep_pos we are at in the conceptual loop.
        // Think as if these are the values of the local variables at the point of recursion call.
        //
        // This is the standard algorithm you would find anywhere for cycle detection just modified to
        // run without recursion.
        let mut recursion = vec![State {
            entry_idx: start_entry_idx,
            dep_pos: 0,
        }];

        while let Some(State { entry_idx, dep_pos }) = recursion.pop() {
            // Before the dfs loop, as in we just arrived at this layer.
            if dep_pos == 0 {
                assert!(!visited[entry_idx]);
                assert!(!is_in_current_stack[entry_idx]);

                visited[entry_idx] = true;
                is_in_current_stack[entry_idx] = true;
                current_stack.push(entry_idx);
            }

            let mut dep_pos = dep_pos;

            while dep_pos < deps_indices[entry_idx].len() {
                let dep_entry_idx = deps_indices[entry_idx][dep_pos];

                if is_in_current_stack[dep_entry_idx] {
                    // We found a cycle, print the error and exit.

                    let mut err_msg =
                        String::from("Found a dependency cycle between entries. Cycle is: ");

                    let cycle_start_pos = current_stack
                        .iter()
                        .position(|&x| x == dep_entry_idx)
                        .unwrap();

                    for &p in current_stack[cycle_start_pos..].iter() {
                        err_msg.push_str(interner.get(entry_names[p]));
                        err_msg.push_str(" -> ");
                    }

                    err_msg.push_str(interner.get(entry_names[dep_entry_idx]));

                    return Err(err_msg);
                }

                // Optimization: don't go into the dep entry if the dep is already visited.
                if !visited[dep_entry_idx] {
                    // these next two pushes equate to a recursive call to dfs search

                    // resume at the next dep of the loop when we come back
                    recursion.push(State {
                        entry_idx,
                        dep_pos: dep_pos + 1,
                    });
                    // go to the lower layer
                    recursion.push(State {
                        entry_idx: dep_entry_idx,
                        dep_pos: 0,
                    });

                    break;
                }

                dep_pos += 1;
            }

            if dep_pos == deps_indices[entry_idx].len() {
                // We finished the inner dfs loop, just remove ourselves from the current search stack which
                // means to going to the above layer in dfs search.
                is_in_current_stack[entry_idx] = false;
                assert_eq!(entry_idx, current_stack.pop().unwrap());
            }
        }
    }

    for v in visited {
        assert!(v);
    }

    Ok(())
}

pub fn check_cyclic_dependencies_between_entries(
    interner: &Interner,
    entry_names: &[Str],
    entry_name_map: &HashMap<Str, u32>,
    deps_list: &[Vec<Str>],
) {
    if let Err(msg) = try_check_cyclic_dependencies_between_entries(
        interner,
        entry_names,
        entry_name_map,
        deps_list,
    ) {
        panic!("Failed entry dependency cycle check. Error = {}", msg);
    }
}

// Check if module dependency graph of an entry has cycles.
//
// This issues a non-recursive version of the very basic graph cycle detenction algorithm.
//
// Basically the same as the cycle check function for entries above.
pub fn try_check_cyclic_dependencies_between_module_parts(
    interner: &Interner,
    entry_name: Str,
    mod_list: &[Str],
    mod_deps_matrix: &[bool],
) -> Result<(), String> {
    let num_parts = mod_list.len();

    assert_eq!(num_parts * num_parts, mod_deps_matrix.len());

    if num_parts == 0 {
        return Ok(());
    }

    let mut visited = vec![false; num_parts];
    let mut current_stack = Vec::new();
    let mut is_in_current_stack = vec![false; num_parts];

    struct State {
        part_idx: usize,
        dep_idx: usize,
    }

    for start_part_idx in 0..num_parts {
        if visited[start_part_idx] {
            continue;
        }

        // We use this for doing a depth first search without recursion.
        // Record current part idx and current dep_idx we are at in the conceptual loop.
        // Think as if these are the values of the local variables at the point of recursion call.
        //
        // This is the standard algorithm you would find anywhere for cycle detection just modified to
        // run without recursion.
        let mut recursion = vec![State {
            part_idx: start_part_idx,
            dep_idx: 0,
        }];

        while let Some(State { part_idx, dep_idx }) = recursion.pop() {
            // Before the dfs loop, as in we just arrived at this layer.
            if dep_idx == 0 {
                assert!(!visited[part_idx]);
                assert!(!is_in_current_stack[part_idx]);

                visited[part_idx] = true;
                is_in_current_stack[part_idx] = true;
                current_stack.push(part_idx);
            }

            let mut dep_idx = dep_idx;

            while dep_idx < num_parts {
                if mod_deps_matrix[part_idx * num_parts + dep_idx] {
                    if is_in_current_stack[dep_idx] {
                        // We found a cycle, print the error and exit.

                        let mut err_msg = format!(
                            "Found a module dependency cycle inside the entry `{}`. Cycle is: ",
                            interner.get(entry_name)
                        );

                        let cycle_start_pos =
                            current_stack.iter().position(|&x| x == dep_idx).unwrap();

                        for &p in current_stack[cycle_start_pos..].iter() {
                            err_msg.push_str(interner.get(mod_list[p]));
                            err_msg.push_str(" -> ");
                        }

                        err_msg.push_str(interner.get(mod_list[dep_idx]));

                        return Err(err_msg);
                    }

                    // Optimization: don't go into the dep layer if the dep is already visited.
                    if !visited[dep_idx] {
                        // these next two pushes equate to a recursive call to dfs search

                        // resume at the next iteration of the loop when we come back
                        recursion.push(State {
                            part_idx,
                            dep_idx: dep_idx + 1,
                        });
                        // go to the lower layer
                        recursion.push(State {
                            part_idx: dep_idx,
                            dep_idx: 0,
                        });

                        break;
                    }
                }

                dep_idx += 1;
            }

            if dep_idx == num_parts {
                // We finished the inner dfs loop, just remove ourselves from the current search stack which
                // means to going to the above layer in dfs search.
                is_in_current_stack[part_idx] = false;
                assert_eq!(part_idx, current_stack.pop().unwrap());
            }
        }
    }

    for v in visited {
        assert!(v);
    }

    Ok(())
}

pub fn check_cyclic_dependencies_between_module_parts(
    interner: &Interner,
    entry_name: Str,
    mod_list: &[Str],
    mod_deps_matrix: &[bool],
) {
    if let Err(msg) = try_check_cyclic_dependencies_between_module_parts(
        interner,
        entry_name,
        mod_list,
        mod_deps_matrix,
    ) {
        panic!(
            "Failed cyclic dependency check between modules of entry `{}`. Error = {}",
            interner.get(entry_name),
            msg
        );
    }
}

// make sure that we only have the expected content in the entry folder.
//
// The expected contents are:
// - mod folder
// - lib folder
// - asm folder
// - bin folder
// - test folder
// - fuzz folder
// - deps file
//
// All of them are optional. The root module inside the mod folder is still
// required and is checked after scanning.
fn check_entry_folder_content(path: &Path) {
    assert_not_symlink(path);

    let dir = match std::fs::read_dir(path) {
        Ok(v) => v,
        Err(e) => {
            panic!("Failed to read_dir on '{}'. Error: {}", path.display(), e);
        }
    };

    for entry in dir {
        let entry = entry.unwrap();
        let file_path = entry.path();
        assert_not_symlink(&file_path);
        let file_name = file_path.file_name().unwrap().to_str().unwrap();
        let file_type = entry.file_type().unwrap();

        if file_type.is_dir() {
            if file_name != "mod"
                && file_name != "lib"
                && file_name != "asm"
                && file_name != "bin"
                && file_name != "test"
                && file_name != "fuzz"
            {
                panic!(
                    "Found unexpected directory `{}` in entry directory at: `{}`",
                    file_name,
                    path.display()
                );
            }
        } else if file_type.is_file() {
            if file_name != "deps" {
                panic!(
                    "Found unexpected file `{}` in entry directory at: `{}`",
                    file_name,
                    path.display()
                );
            }
        } else {
            panic!(
                "Found unexpected type of file `{}` in entry directory at: `{}`. Only expected folders and regular files.",
                file_name,
                path.display()
            );
        }
    }
}

pub fn scan(
    config: &'static Config,
    interner: &mut Interner,
    thread_pool: &ThreadPool,
    copy_pool: &'static CopyPool,
    base_hash: Hash,
    cache_state: &mut CacheState,
    timestamp: u64,
) -> BuildInfo {
    assert_not_symlink(config.src_path);

    let dir = std::fs::read_dir(config.src_path).unwrap();

    // First list the source directory to find every entry.
    let mut entry_names: Vec<Str> = Vec::new();
    let mut entry_name_map: HashMap<Str, u32> = HashMap::default();
    for (entry_index, entry) in dir.enumerate() {
        let entry = entry.unwrap();
        let path = entry.path();
        assert_not_symlink(&path);

        if !entry.file_type().unwrap().is_dir() {
            panic!(
                "Expected source directory to only contain directories but found something that isn't a directory at `{}`",
                path.display()
            );
        }

        let name = path.file_name().unwrap().to_str().unwrap();
        check_name(name)
            .map_err(|_| format!("Invalid entry name `{}`", name))
            .unwrap();

        let name = interner.insert(name);

        entry_names.push(name);
        entry_name_map.insert(name, u32::try_from(entry_index).unwrap());
    }
    let entry_names = entry_names;
    let entry_name_map = entry_name_map;

    // List each entry's mod/lib/asm/test/fuzz/bin folders and read its deps
    // file.
    let mut listing_join_set: JoinSet<ListingResult> = JoinSet::new();

    // just for checking the folder contents of each entry.
    let mut check_entry_folder_join_set: JoinSet<()> = JoinSet::new();

    for (entry_index, &entry_name) in entry_names.iter().enumerate() {
        let entry_path = config.src_path.join(interner.get(entry_name));

        let p = entry_path.join("deps");
        listing_join_set.spawn(thread_pool, move || ListingResult {
            kind: ListingResultKind::Deps,
            entry_index,
            parts: read_deps_file(p),
        });

        let p = entry_path.join("mod");
        listing_join_set.spawn(thread_pool, move || ListingResult {
            kind: ListingResultKind::Mod,
            entry_index,
            parts: scan_subfolder("cppm", &p),
        });

        let p = entry_path.join("lib");
        listing_join_set.spawn(thread_pool, move || ListingResult {
            kind: ListingResultKind::Lib,
            entry_index,
            parts: scan_subfolder("cc", &p),
        });

        let p = entry_path.join("asm");
        listing_join_set.spawn(thread_pool, move || ListingResult {
            kind: ListingResultKind::Asm,
            entry_index,
            parts: scan_subfolder("s", &p),
        });

        let p = entry_path.join("test");
        listing_join_set.spawn(thread_pool, move || ListingResult {
            kind: ListingResultKind::Test,
            entry_index,
            parts: scan_subfolder("cc", &p),
        });

        let p = entry_path.join("fuzz");
        listing_join_set.spawn(thread_pool, move || ListingResult {
            kind: ListingResultKind::Fuzz,
            entry_index,
            parts: scan_subfolder("cc", &p),
        });

        let p = entry_path.join("bin");
        listing_join_set.spawn(thread_pool, move || ListingResult {
            kind: ListingResultKind::Bin,
            entry_index,
            parts: scan_subfolder("cc", &p),
        });

        check_entry_folder_join_set.spawn(thread_pool, move || {
            check_entry_folder_content(&entry_path);
        });
    }

    let mut deps_list: Vec<Vec<Str>> = vec![Vec::new(); entry_names.len()];
    let mut mod_list: Vec<Vec<Str>> = vec![Vec::new(); entry_names.len()];
    let mut lib_list: Vec<Vec<Str>> = vec![Vec::new(); entry_names.len()];
    let mut asm_list: Vec<Vec<Str>> = vec![Vec::new(); entry_names.len()];
    let mut test_list: Vec<Vec<Str>> = vec![Vec::new(); entry_names.len()];
    let mut fuzz_list: Vec<Vec<Str>> = vec![Vec::new(); entry_names.len()];
    let mut bin_list: Vec<Vec<Str>> = vec![Vec::new(); entry_names.len()];

    // We will populate targets and start jobs on the hashes_join_set as the results
    // are coming from the listing_join_set.
    //
    // We could defer spawning into hashes_join_set until later but doing this means we are
    // pipelining two tasks as much as possible. We will use the same pattern in other parts
    // of this function.
    let mut hashes_join_set: JoinSet<(ScanTarget, Hash)> = JoinSet::new();

    while let Some(result) = listing_join_set.join_next() {
        let entry_name_idx = entry_names[result.entry_index];
        let entry_name = interner.get(entry_name_idx);
        let entry_path = config.src_path.join(entry_name);
        match result.kind {
            ListingResultKind::Mod => {
                spawn_hash_scan_targets(
                    result.entry_index,
                    &entry_path,
                    &result.parts,
                    interner,
                    thread_pool,
                    &mut hashes_join_set,
                    "mod",
                    "cppm",
                    ScanTargetKind::Mod,
                );

                mod_list[result.entry_index] = result
                    .parts
                    .iter()
                    .map(|name| interner.insert(name.as_str()))
                    .collect::<Vec<Str>>();
            }
            ListingResultKind::Lib => {
                spawn_hash_scan_targets(
                    result.entry_index,
                    &entry_path,
                    &result.parts,
                    interner,
                    thread_pool,
                    &mut hashes_join_set,
                    "lib",
                    "cc",
                    ScanTargetKind::Lib,
                );

                lib_list[result.entry_index] = result
                    .parts
                    .iter()
                    .map(|name| interner.insert(name.as_str()))
                    .collect::<Vec<Str>>();
            }
            ListingResultKind::Asm => {
                spawn_hash_scan_targets(
                    result.entry_index,
                    &entry_path,
                    &result.parts,
                    interner,
                    thread_pool,
                    &mut hashes_join_set,
                    "asm",
                    "s",
                    ScanTargetKind::Asm,
                );

                asm_list[result.entry_index] = result
                    .parts
                    .iter()
                    .map(|name| interner.insert(name.as_str()))
                    .collect::<Vec<Str>>();
            }
            ListingResultKind::Test => {
                spawn_hash_scan_targets(
                    result.entry_index,
                    &entry_path,
                    &result.parts,
                    interner,
                    thread_pool,
                    &mut hashes_join_set,
                    "test",
                    "cc",
                    ScanTargetKind::Test,
                );

                test_list[result.entry_index] = result
                    .parts
                    .iter()
                    .map(|name| interner.insert(name.as_str()))
                    .collect::<Vec<Str>>();
            }
            ListingResultKind::Fuzz => {
                spawn_hash_scan_targets(
                    result.entry_index,
                    &entry_path,
                    &result.parts,
                    interner,
                    thread_pool,
                    &mut hashes_join_set,
                    "fuzz",
                    "cc",
                    ScanTargetKind::Fuzz,
                );

                fuzz_list[result.entry_index] = result
                    .parts
                    .iter()
                    .map(|name| interner.insert(name.as_str()))
                    .collect::<Vec<Str>>();
            }
            ListingResultKind::Bin => {
                spawn_hash_scan_targets(
                    result.entry_index,
                    &entry_path,
                    &result.parts,
                    interner,
                    thread_pool,
                    &mut hashes_join_set,
                    "bin",
                    "cc",
                    ScanTargetKind::Bin,
                );

                bin_list[result.entry_index] = result
                    .parts
                    .iter()
                    .map(|name| interner.insert(name.as_str()))
                    .collect::<Vec<Str>>();
            }
            ListingResultKind::Deps => {
                // no spawn_hash_scan_targets for deps obviously, they are just a list of entry names.

                // check that the entry doesn't depend on itself (:
                //
                // We do a real cyclic dependency check for entries later in this function but doing this check here still is nice to catch
                // simple mistakes early.
                let mut deps = Vec::with_capacity(result.parts.len());
                for name in result.parts.iter() {
                    let name_idx = interner.insert(name.as_str());
                    assert!(
                        name_idx != entry_name_idx,
                        "Entry `{}` depends on itself. It lists it's own name in the deps file.",
                        entry_name
                    );
                    deps.push(name_idx);
                }

                deps_list[result.entry_index] = deps;
            }
        }
    }

    check_entry_folder_join_set.join_all();

    for (entry_index, modules) in mod_list.iter().enumerate() {
        let entry_name = entry_names[entry_index];
        assert!(
            modules.contains(&entry_name),
            "root module of entry {} not found",
            interner.get(entry_name),
        );
    }

    check_cyclic_dependencies_between_entries(interner, &entry_names, &entry_name_map, &deps_list);

    // make these immutable
    let deps_list = deps_list;
    let mod_list = mod_list;
    let lib_list = lib_list;
    let asm_list = asm_list;
    let test_list = test_list;
    let fuzz_list = fuzz_list;
    let bin_list = bin_list;

    // Pipeline finished hashing tasks into the clang_scan_deps tasks.
    let mut scan_deps_join_set: JoinSet<ScanResult> = JoinSet::new();

    let mut basic_hashes: HashMap<Str, Hash> = HashMap::default();

    while let Some((scan_target, basic_hash)) = hashes_join_set.join_next() {
        assert!(
            basic_hashes
                .insert(interner.insert(scan_target.path), basic_hash)
                .is_none()
        );

        // Assembly sources don't participate in the C++ module graph, so there
        // is nothing for clang-scan-deps to scan. They only need the basic hash
        // for their object deep hash in the plan stage.
        if matches!(scan_target.kind, ScanTargetKind::Asm) {
            continue;
        }

        // We use this deep hash for the clang-scan-deps result of this file.
        let scan_deps_hash = mix_hashes(
            mix_hashes(base_hash, basic_hash),
            // Mix a deterministic marker in so the deep hash doesn't collide with
            // some other deep hash.
            hash_bytes(b"clang-scan-deps-marker"),
        );

        let cache_path = config.cache_path.join(format!("{:x}", scan_deps_hash));
        assert_not_symlink(&cache_path);

        if let Some(target_hash) = cache_state.item(scan_deps_hash, timestamp) {
            // Just load from cache
            scan_deps_join_set.spawn(thread_pool, move || {
                let raw = std::fs::read(&cache_path).unwrap();
                assert_eq!(target_hash, hash_bytes(&raw));
                // Could store the parsed thing and avoid parsing json but
                // parsing json isn't the problem here.
                //
                // Running clang-scan-deps takes an insane amount of time so we
                // mainly want to avoid that.
                let deps = parse_p1689(&raw);

                ScanResult {
                    target: scan_target,
                    deps,
                }
            });
        } else {
            // Do actual scan and store to cache

            let path = scan_target.path;

            scan_deps_join_set.spawn(thread_pool, move || {
                let raw = run_scan_deps(config, Path::new(path));

                let output_hash = hash_bytes(&raw);
                let output_size = u32::try_from(raw.len()).unwrap();
                let deps = parse_p1689(&raw);

                // The write runs on the CopyPool, which produces the entry at
                // a temporary path and renames it into place, so a crash cannot
                // leave a partial cache entry. The temporary file's writable
                // descriptor lives only in the worker's private descriptor
                // table, so it never reaches the shared table while other scan
                // tasks fork clang.
                if let Err(e) = copy_pool.write(cache_path.to_str().unwrap().to_owned(), raw) {
                    panic!(
                        "Failed to write clang-scan-deps cache entry `{}`: {}",
                        cache_path.display(),
                        e,
                    );
                }

                write_cache_wal_file(config.cache_path, scan_deps_hash, output_hash, output_size);

                ScanResult {
                    target: scan_target,
                    deps,
                }
            });
        }
    }
    let basic_hashes = basic_hashes;

    let mut mod_dep_matrix: Vec<Vec<bool>> = Vec::with_capacity(mod_list.len());
    // Initialize beforehand so we can just index into this thing later.
    //
    // Initializing at the time we receive the values would be more annoying.
    for parts in mod_list.iter() {
        mod_dep_matrix.push(vec![false; parts.len() * parts.len()]);
    }

    while let Some(scan_result) = scan_deps_join_set.join_next() {
        let ScanResult { target, deps } = scan_result;

        // Make sure the module exports of the file is as expected.
        check_provides(interner, &entry_names, &mod_list, &target, &deps.provides);

        let entry_mod_parts = &mod_list[target.entry_index];
        let num_parts = entry_mod_parts.len();

        let entry_name_idx = entry_names[target.entry_index];
        let entry_name = interner.get(entry_name_idx);

        let entry_deps = &deps_list[target.entry_index];

        match target.kind {
            ScanTargetKind::Mod => {
                let entry_mod_parts = &mod_list[target.entry_index];
                let part_name_idx: Str = entry_mod_parts[target.part_index];
                let part_name = interner.get(part_name_idx);

                // Construct the module dependency matrix
                let matrix = &mut mod_dep_matrix[target.entry_index];
                for dep_name in deps.deps.iter() {
                    let dep_name_idx = interner.insert(dep_name.as_str());
                    if dep_name.contains(":") {
                        let parts = dep_name.split(':').collect::<Vec<&str>>();
                        if parts.len() != 2 {
                            panic!(
                                "The submodule `{}:{}` has an invalid dependency name parsed by clang-scan-deps: `{}`",
                                entry_name, part_name, dep_name
                            );
                        }

                        if parts[0] != entry_name {
                            panic!(
                                "The submodule `{}:{}` has an invalid dependency on `{}`. It is only allowed to depend on other submodules in the same entry. Depend on the root module of another entry to use a submodule of that entry.",
                                entry_name, part_name, dep_name
                            );
                        }

                        let dep_sub_name_idx = interner.insert(parts[1]);
                        let dep_sub_name = interner.get(dep_sub_name_idx);

                        if dep_sub_name_idx == part_name_idx {
                            panic!(
                                "The submodule `{}:{}` depends on itself.",
                                entry_name, part_name
                            );
                        }

                        let dep_index = match entry_mod_parts
                            .iter()
                            .position(|&x| x == dep_sub_name_idx)
                        {
                            None => {
                                panic!(
                                    "The submodule `{}:{}` depends on `{}:{}` but `{}` doesn't have a submodule named `{}`",
                                    entry_name,
                                    part_name,
                                    entry_name,
                                    dep_sub_name,
                                    entry_name,
                                    dep_sub_name,
                                );
                            }
                            Some(idx) => idx,
                        };

                        matrix[num_parts * target.part_index + dep_index] = true;
                    } else {
                        // has to be an dependended-on entry name, can't be anything else.

                        // can't depend on own root
                        if dep_name_idx == entry_name_idx {
                            panic!(
                                "The submodule `{}:{}` depends on it's own root module. This is not allowed as the root is supposed to depend on all the submodules.",
                                entry_name, part_name
                            );
                        }

                        // not a dependency
                        if !entry_deps.contains(&dep_name_idx) {
                            panic!(
                                "The submodule `{}:{}` depends on the root module of another entry `{}` but this entry isn't listed in dependencies of `{}`",
                                entry_name, part_name, dep_name, entry_name
                            );
                        }
                    }
                }
            }
            _ => {
                for dep_name in deps.deps.iter() {
                    let dep_name_idx = interner.insert(dep_name.as_str());

                    if dep_name_idx != entry_name_idx && !entry_deps.contains(&dep_name_idx) {
                        panic!(
                            "The source file at `{}` depends on `{}`, this is invalid because source files are only allowed to depend on root module of their own entry or other entries that are listed in the deps file of their own entry.",
                            target.path, dep_name
                        );
                    }
                }
            }
        }
    }
    let mod_dep_matrix = mod_dep_matrix;

    for (entry_index, matrix) in mod_dep_matrix.iter().enumerate() {
        check_cyclic_dependencies_between_module_parts(
            interner,
            entry_names[entry_index],
            &mod_list[entry_index],
            matrix,
        );

        // Check that the root module depends on all of the submodules.

        let entry_name_idx = entry_names[entry_index];
        let entry_name = interner.get(entry_name_idx);
        let mod_parts = &mod_list[entry_index];

        let root_pos = mod_parts.iter().position(|&x| x == entry_name_idx).unwrap();

        for i in 0..mod_parts.len() {
            if i != root_pos && !matrix[root_pos * mod_parts.len() + i] {
                panic!(
                    "Root module of `{}` does NOT have a dependency on the submodule `{}:{}`. Root modules are expected to depend on all submodules of the entry.",
                    entry_name,
                    entry_name,
                    interner.get(mod_parts[i]),
                );
            }
        }
    }

    BuildInfo {
        name: entry_names,
        map: entry_name_map,
        module: mod_list,
        mod_dep_matrix,
        lib: lib_list,
        asm: asm_list,
        bin: bin_list,
        test: test_list,
        fuzz: fuzz_list,
        deps: deps_list,
        basic_hash: basic_hashes,
    }
}
