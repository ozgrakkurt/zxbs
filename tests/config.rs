use std::path::Path;

use zxbs::config::{self, Config, Subcommand};
use zxbs::hash::HashMap;

#[test]
fn test_simple() {
    let mut flags = HashMap::default();
    flags.insert("--build-dir".to_owned(), Some("/build123".to_owned()));
    flags.insert("--src-dir".to_owned(), Some("/src123".to_owned()));
    let cfg = Config::parse_config(flags);

    assert_eq!(cfg.build_path, Path::new("/build123/out"));
    assert_eq!(cfg.fuzz_path, Path::new("/build123/fuzz"));
    assert_eq!(cfg.cache_path, Path::new("/build123/cache"));
    assert_eq!(cfg.src_path, Path::new("/src123"));

    assert_eq!(cfg.cxx, "clang++");
    assert_eq!(cfg.ar, "llvm-ar");
    assert_eq!(cfg.clang_scan_deps, "clang-scan-deps");
    assert_eq!(cfg.clang_format, "clang-format");
}

#[test]
fn test_parse_subcommand_arg() {
    let (entry_name, part_name) = config::parse_subcommand_arg("myapp:main");
    assert_eq!(entry_name, "myapp");
    assert_eq!(part_name, "main");
}

fn flags(entries: &[(&str, Option<&str>)]) -> HashMap<String, Option<String>> {
    entries
        .iter()
        .map(|&(name, value)| (name.to_owned(), value.map(str::to_owned)))
        .collect()
}

fn has_flag(flags: &[&str], flag: &str) -> bool {
    flags.contains(&flag)
}

const FUZZ_COVERAGE_FLAGS: &str =
    "-fsanitize-coverage=trace-pc-guard,trace-cmp,trace-div,indirect-calls,stack-depth";
const FUZZ_STACK_DEPTH_CALLBACK_MIN: &str = "-fsanitize-coverage-stack-depth-callback-min=16";

#[test]
fn test_default_flag_values() {
    let cfg = Config::parse_config(HashMap::default());

    assert!(has_flag(cfg.cxxflags, "-DZX_DEV"));
    assert!(has_flag(cfg.cxxflags, "-g1"));
    assert!(!has_flag(cfg.cxxflags, "-DZX_FUZZ"));
    assert!(!has_flag(cfg.cxxflags, FUZZ_COVERAGE_FLAGS));
    assert!(!has_flag(cfg.cxxflags, FUZZ_STACK_DEPTH_CALLBACK_MIN));
    assert!(!cfg.fuzz);
    assert_eq!(cfg.fuzz_time, 2);
    assert_eq!(cfg.fuzz_engine, None);
    assert!(!cfg.emit_asm);

    // Unwinding via eh_frame is never used, regardless of debug info.
    assert!(has_flag(cfg.cxxflags, "-fno-unwind-tables"));
    assert!(has_flag(cfg.cxxflags, "-fno-asynchronous-unwind-tables"));

    // Builds with debug info keep frame pointers so stack traces work.
    assert!(has_flag(cfg.cxxflags, "-fno-omit-frame-pointer"));
    assert!(has_flag(cfg.cxxflags, "-mno-omit-leaf-frame-pointer"));
    assert!(!has_flag(cfg.cxxflags, "-fomit-frame-pointer"));
    assert!(!has_flag(cfg.cxxflags, "-momit-leaf-frame-pointer"));

    // Debug info is on by default so the linker shouldn't strip symbols.
    assert!(!has_flag(cfg.ldflags, "-s"));

    // Assembly sources use their own flag set. They get the target, position
    // independence, debug info and build definitions, but no C++ language
    // flags.
    assert!(has_flag(cfg.asmflags, "--target=x86_64-linux-none"));
    assert!(has_flag(cfg.asmflags, "-fno-pic"));
    assert!(has_flag(cfg.asmflags, "-fno-pie"));
    assert!(has_flag(cfg.asmflags, "-g1"));
    assert!(has_flag(cfg.asmflags, "-DZX_DEV"));
    assert!(has_flag(cfg.asmflags, "-DZX_DEBUG_INFO"));
    assert!(!has_flag(cfg.asmflags, "-DZX_FUZZ"));
    assert!(!has_flag(cfg.asmflags, "-std=c++23"));

    // These are compile-time features. They must stay in `cxxflags` even though
    // the direct linker does not accept them on its command line.
    assert!(has_flag(cfg.cxxflags, "-fno-pic"));
    assert!(has_flag(cfg.cxxflags, "-fno-pie"));
    assert!(has_flag(cfg.cxxflags, "-nostdinc"));
    assert!(has_flag(cfg.cxxflags, "--target=x86_64-linux-none"));
}

#[test]
fn test_linker_defaults_to_lld() {
    let cfg = Config::parse_config(HashMap::default());
    assert_eq!(cfg.linker, "ld.lld");

    // Linker flags are passed directly to the linker, with no `-Wl,` prefixes or
    // driver-side linker selection.
    assert!(has_flag(cfg.ldflags, "-m"));
    assert!(has_flag(cfg.ldflags, "elf_x86_64"));
    assert!(has_flag(cfg.ldflags, "-z"));
    assert!(has_flag(cfg.ldflags, "defs"));
    assert!(has_flag(cfg.ldflags, "--gc-sections"));
    assert!(has_flag(cfg.ldflags, "-static"));
    assert!(!cfg.ldflags.iter().any(|flag| flag.starts_with("-Wl,")));
    assert!(!cfg.ldflags.iter().any(|flag| flag.starts_with("-fuse-ld=")));

    // Compiler-driver-only flags must not reach the linker directly.
    assert!(!has_flag(cfg.ldflags, "-nostdinc"));
    assert!(!has_flag(cfg.ldflags, "--target=x86_64-linux-none"));
    assert!(!has_flag(cfg.ldflags, "-fno-pic"));
    assert!(!has_flag(cfg.ldflags, "-fno-pie"));
}

#[test]
fn test_linker_flag_is_used_verbatim() {
    // `--linker` names the executable directly. Bare names are not rewritten to
    // `ld.<name>`, so `--linker=lld` runs `lld` and `--linker=ld.lld` runs
    // `ld.lld`.
    for value in ["lld", "ld.lld", "/opt/bin/mold"] {
        let cfg = Config::parse_config(flags(&[("--linker", Some(value))]));
        assert_eq!(cfg.linker, value);
    }
}

// Only `--linker` is accepted; `--ld` is not an alias for it.
#[test]
#[should_panic(expected = "unexpected flags")]
fn test_ld_alias_is_rejected() {
    Config::parse_config(flags(&[("--ld", Some("lld"))]));
}

#[test]
#[should_panic(expected = "Expected a value for flag `--linker`")]
fn test_linker_flag_without_a_value_is_rejected() {
    Config::parse_config(flags(&[("--linker", None)]));
}

#[test]
fn test_emit_asm_flag() {
    let cfg = Config::parse_config(flags(&[("--emit-asm", None)]));
    assert!(cfg.emit_asm);

    let cfg = Config::parse_config(flags(&[("--no-emit-asm", None)]));
    assert!(!cfg.emit_asm);
}

#[test]
fn test_negative_bool_flags() {
    let cfg = Config::parse_config(flags(&[("--no-dev-mode", None), ("--no-debug-info", None)]));

    assert!(!has_flag(cfg.cxxflags, "-DZX_DEV"));

    assert!(!has_flag(cfg.cxxflags, "-g1"));

    // Unwinding via eh_frame is always disabled.
    assert!(has_flag(cfg.cxxflags, "-fno-unwind-tables"));
    assert!(has_flag(cfg.cxxflags, "-fno-asynchronous-unwind-tables"));

    // Assembly sources don't get debug info or the dev definition either.
    assert!(!has_flag(cfg.asmflags, "-g1"));
    assert!(!has_flag(cfg.asmflags, "-DZX_DEBUG_INFO"));
    assert!(!has_flag(cfg.asmflags, "-DZX_DEV"));

    // Without debug info frame pointers are omitted again.
    assert!(!has_flag(cfg.cxxflags, "-fno-omit-frame-pointer"));
    assert!(!has_flag(cfg.cxxflags, "-mno-omit-leaf-frame-pointer"));
    assert!(has_flag(cfg.cxxflags, "-fomit-frame-pointer"));
    assert!(has_flag(cfg.cxxflags, "-momit-leaf-frame-pointer"));

    assert!(has_flag(cfg.ldflags, "-s"));
}

#[test]
fn test_opt_level_is_used_for_compiling() {
    let cfg = Config::parse_config(flags(&[("--opt-level", Some("3"))]));

    assert!(has_flag(cfg.cxxflags, "-O3"));
    // Optimization level is a compiler-driver option; the linker is invoked
    // directly and does not take it.
    assert!(!has_flag(cfg.ldflags, "-O3"));
}

#[test]
fn test_fuzz_flags() {
    let cfg = Config::parse_config(flags(&[("--fuzz", None)]));
    assert!(cfg.fuzz);
    assert!(has_flag(cfg.cxxflags, "-DZX_FUZZ"));
    assert!(has_flag(cfg.cxxflags, FUZZ_COVERAGE_FLAGS));
    assert!(has_flag(cfg.cxxflags, FUZZ_STACK_DEPTH_CALLBACK_MIN));
    assert!(has_flag(cfg.asmflags, "-DZX_FUZZ"));
    assert!(!has_flag(cfg.asmflags, FUZZ_COVERAGE_FLAGS));
    assert!(!has_flag(cfg.asmflags, FUZZ_STACK_DEPTH_CALLBACK_MIN));
}

#[test]
fn test_fuzz_engine_flag() {
    let cfg = Config::parse_config(HashMap::default());
    assert_eq!(cfg.fuzz_engine, None);
    assert!(
        !cfg.cxxflags
            .iter()
            .any(|flag| flag.starts_with("-DZX_FUZZ_ENGINE="))
    );

    let cfg = Config::parse_config(flags(&[("--fuzz-engine", Some("honggfuzz"))]));
    assert_eq!(cfg.fuzz_engine, Some("honggfuzz"));
    assert!(has_flag(cfg.cxxflags, "-DZX_FUZZ_ENGINE=honggfuzz"));
    // The define is only for c++ code, not assembly sources.
    assert!(!has_flag(cfg.asmflags, "-DZX_FUZZ_ENGINE=honggfuzz"));
}

#[test]
#[should_panic(expected = "Expected a value for flag `--fuzz-engine`")]
fn test_fuzz_engine_flag_without_a_value_is_rejected() {
    Config::parse_config(flags(&[("--fuzz-engine", None)]));
}

#[test]
fn test_fuzz_time_flag() {
    let cfg = Config::parse_config(HashMap::default());
    assert_eq!(cfg.fuzz_time, 2);

    let cfg = Config::parse_config(flags(&[("--fuzz", None), ("--fuzz-time", Some("10"))]));
    assert_eq!(cfg.fuzz_time, 10);

    let cfg = Config::parse_config(flags(&[("--fuzz", None), ("--fuzz-time", Some("0"))]));
    assert_eq!(cfg.fuzz_time, 0);
}

#[test]
#[should_panic(expected = "--fuzz-time without --fuzz")]
fn test_fuzz_time_without_fuzz_is_rejected() {
    Config::parse_config(flags(&[("--fuzz-time", Some("10"))]));
}

#[test]
#[should_panic(expected = "Expected a value for flag `--fuzz-time`")]
fn test_fuzz_time_flag_without_a_value_is_rejected() {
    Config::parse_config(flags(&[("--fuzz", None), ("--fuzz-time", None)]));
}

#[test]
#[should_panic(expected = "Expected a non-negative integer for flag `--fuzz-time`")]
fn test_fuzz_time_flag_rejects_invalid_values() {
    Config::parse_config(flags(&[("--fuzz", None), ("--fuzz-time", Some("soon"))]));
}

#[test]
fn test_relative_paths_are_resolved_from_cwd() {
    let cwd = std::env::current_dir().unwrap();
    let cfg = Config::parse_config(flags(&[
        ("--src-dir", Some("relative-src")),
        ("--build-dir", Some("relative-build")),
    ]));

    assert_eq!(cfg.src_path.to_path_buf(), cwd.join("relative-src"));
    assert_eq!(cfg.build_path.to_path_buf(), cwd.join("relative-build/out"));
    assert_eq!(cfg.fuzz_path.to_path_buf(), cwd.join("relative-build/fuzz"));
    assert_eq!(
        cfg.cache_path.to_path_buf(),
        cwd.join("relative-build/cache")
    );
}

#[test]
#[should_panic(expected = "both negative and positive")]
fn test_conflicting_bool_flags_are_rejected() {
    Config::parse_config(flags(&[("--dev-mode", None), ("--no-dev-mode", None)]));
}

#[test]
#[should_panic(expected = "expected bool flag")]
fn test_bool_flag_with_a_value_is_rejected() {
    Config::parse_config(flags(&[("--dev-mode", Some("1"))]));
}

#[test]
#[should_panic(expected = "unexpected flags")]
fn test_unknown_flags_are_rejected() {
    Config::parse_config(flags(&[("--not-a-real-flag", None)]));
}

// A string flag must not appear without its value.
#[test]
#[should_panic(expected = "Expected a value for flag `--cxx`")]
fn test_str_flag_without_a_value_is_rejected() {
    Config::parse_config(flags(&[("--cxx", None)]));
}

#[test]
#[should_panic]
fn test_parse_subcommand_arg_without_separator() {
    config::parse_subcommand_arg("myapp");
}

#[test]
#[should_panic]
fn test_parse_subcommand_arg_with_extra_separator() {
    config::parse_subcommand_arg("myapp:main:extra");
}

#[test]
#[should_panic]
fn test_parse_subcommand_arg_with_invalid_name() {
    config::parse_subcommand_arg("myapp:Main");
}

// `parse_flags` splits the leading `--flag`/`--flag=value` arguments from the
// subcommand name that terminates the flag list.
#[test]
fn test_parse_flags() {
    let mut args = ["--dev-mode", "--build-dir=/some/build", "test", "extra"]
        .map(str::to_owned)
        .into_iter();

    let (flags, subcommand) = Config::parse_flags(&mut args);

    assert_eq!(subcommand, "test");
    assert_eq!(flags.get("--dev-mode"), Some(&None));
    assert_eq!(
        flags.get("--build-dir"),
        Some(&Some("/some/build".to_owned()))
    );
    assert_eq!(flags.len(), 2);
}

#[test]
#[should_panic(expected = "Duplicate flag")]
fn test_duplicate_bare_flags_are_rejected() {
    let mut args = ["--dev-mode", "--dev-mode", "build"]
        .map(str::to_owned)
        .into_iter();
    Config::parse_flags(&mut args);
}

#[test]
#[should_panic(expected = "Duplicate flag")]
fn test_duplicate_valued_flags_are_rejected() {
    let mut args = ["--cxx=a", "--cxx=b", "build"]
        .map(str::to_owned)
        .into_iter();
    Config::parse_flags(&mut args);
}

#[test]
#[should_panic(expected = "Invalid flag")]
fn test_flag_with_two_values_is_rejected() {
    let mut args = ["--cxx=a=b", "build"].map(str::to_owned).into_iter();
    Config::parse_flags(&mut args);
}

#[test]
#[should_panic(expected = "Expected a subcommand")]
fn test_missing_subcommand_is_rejected() {
    let mut args = ["--dev-mode"].map(str::to_owned).into_iter();
    Config::parse_flags(&mut args);
}

#[test]
fn test_parse_subcommand() {
    // `run` consumes the entry:bin argument and passes the rest to the binary.
    let sc = Config::parse_subcommand(
        "run",
        &mut ["myapp:main", "--foo"].map(str::to_owned).into_iter(),
    );
    assert_eq!(
        sc,
        Subcommand::RunBinary {
            entry_name: "myapp".to_owned(),
            bin_name: "main".to_owned(),
            args: &["--foo"],
        }
    );

    // `test`, `build`, `fmt` and `clean` take no arguments.
    for (name, expected) in [
        ("test", Subcommand::Test),
        ("build", Subcommand::Build),
        ("fmt", Subcommand::Fmt),
        ("clean", Subcommand::Clean),
    ] {
        let sc = Config::parse_subcommand(name, &mut std::iter::empty::<String>());
        assert_eq!(sc, expected);
    }
}

#[test]
#[should_panic(expected = "Expected argument for `run`")]
fn test_run_subcommand_requires_a_target() {
    Config::parse_subcommand("run", &mut std::iter::empty::<String>());
}

#[test]
#[should_panic(expected = "Didn't expect arguments for `test` subcommand")]
fn test_test_subcommand_rejects_arguments() {
    Config::parse_subcommand("test", &mut ["base:memcmp"].map(str::to_owned).into_iter());
}

#[test]
#[should_panic(expected = "Didn't expect arguments for `build` subcommand")]
fn test_build_subcommand_rejects_arguments() {
    Config::parse_subcommand("build", &mut ["extra"].map(str::to_owned).into_iter());
}

#[test]
#[should_panic(expected = "unexpected subcommand name")]
fn test_unknown_subcommand_is_rejected() {
    Config::parse_subcommand("deploy", &mut std::iter::empty::<String>());
}

// The full CLI pipeline: flags are turned into a config and the subcommand is
// parsed alongside them.
#[test]
fn test_parse_cli_args() {
    let (cfg, sc) = Config::parse_cli_args(
        &mut ["--fuzz", "--opt-level=2", "build"]
            .map(str::to_owned)
            .into_iter(),
    );

    assert_eq!(sc, Subcommand::Build);
    assert!(cfg.cxxflags.contains(&"-DZX_FUZZ"));
    assert!(cfg.cxxflags.contains(&"-O2"));
}

// `--fuzz-time` is a plain value flag that can be combined with the `test`
// subcommand.
#[test]
fn test_parse_cli_args_with_fuzz_time() {
    let (cfg, sc) = Config::parse_cli_args(
        &mut ["--fuzz", "--fuzz-time=7", "test"]
            .map(str::to_owned)
            .into_iter(),
    );

    assert_eq!(cfg.fuzz_time, 7);
    assert!(cfg.cxxflags.contains(&"-DZX_FUZZ"));
    assert_eq!(sc, Subcommand::Test);
}

#[test]
fn test_parse_cli_args_with_fuzz_engine() {
    let (cfg, sc) = Config::parse_cli_args(
        &mut ["--fuzz", "--fuzz-engine=libfuzzer", "test"]
            .map(str::to_owned)
            .into_iter(),
    );

    assert_eq!(cfg.fuzz_engine, Some("libfuzzer"));
    assert!(cfg.cxxflags.contains(&"-DZX_FUZZ_ENGINE=libfuzzer"));
    assert_eq!(sc, Subcommand::Test);
}
