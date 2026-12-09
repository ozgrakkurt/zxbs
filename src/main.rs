#![allow(clippy::single_match)]

use std::time::Instant;
use zxbs::base_hash::calculate_base_hash;
use zxbs::common::assert_not_symlink;
use zxbs::config::Subcommand;
use zxbs::copy_pool::CopyPool;
use zxbs::hash::HashMap;
use zxbs::thread_pool::ThreadPool;
use zxbs::timestamp::timestamp;
use zxbs::{build, cache, config, directory, format, interner, lock, plan, scan, tracer};

fn make_duration(start: &Instant) -> u64 {
    u64::try_from(start.elapsed().as_micros()).unwrap()
}

fn run() {
    // Passed to tests, fuzz targets and binaries as ZX_PARENT_PID.
    let parent_pid = std::process::id();

    // Parse the command line arguments to construct the config and the subcommand.
    let (config, subcommand) = config::Config::parse_cli();

    // It is ok to use more threads than the physical cpu count because the program does IO heavy
    // workloads in some parts.
    //
    // We don't use async or any other concurrency mechanism other than this threadpool.
    let thread_pool = ThreadPool::new(128);

    // We do the formatting without taking a lock on the build directory since we won't touch that.
    match &subcommand {
        Subcommand::Fmt => {
            format::format(&thread_pool, config.clang_format, config.src_path);
            return;
        }
        _ => {}
    }

    // Cache copies and in-memory cache writes run on their own pool whose
    // workers detach their file descriptor tables, so a writable cache
    // descriptor is never inherited by a child forked from another thread. The
    // pool is created before the build lock and every other long-lived
    // descriptor, so the workers' private tables only contain the standard
    // streams.
    //
    // Cache file writes are short and IO bound, so one worker per CPU core is
    // plenty; the build itself is also limited by the CPU count.
    let copy_pool: &'static CopyPool = Box::leak(Box::new(CopyPool::new(
        std::thread::available_parallelism().map_or(1, |n| n.get()),
    )));

    // Acquire the build lock, this will be released when this function ends, which hopefully means no other
    // build will be running while this one is running.
    let _build_lock = lock::BuildLock::acquire(config.build_lock_path);

    match &subcommand {
        Subcommand::Clean => {
            // Just short circuit to handle the clean subcommand and exit.
            directory::remove_dir_all(config.cache_path, &thread_pool);
            directory::remove_dir_all(config.build_path, &thread_pool);
            directory::remove_dir_all(config.fuzz_path, &thread_pool);
            return;
        }
        Subcommand::Fmt => {
            // handled above
            unreachable!();
        }
        _ => {}
    }

    // Leak these since it makes them easier to use in concurrent by giving them static lifetime.
    // We don't care about leaking memory since this is a short running process.
    let config: &'static config::Config = Box::leak(Box::new(config));
    let interner: &'static mut interner::Interner = Box::leak(Box::new(interner::Interner::new()));

    let start_timestamp = timestamp();

    // Used for generating the performance profile JSON.
    let tracer: &'static mut tracer::Tracer =
        Box::leak(Box::new(tracer::Tracer::new(start_timestamp)));

    let mut top_level_timings: HashMap<String, (u64, u64)> = HashMap::default();

    let beginning = Instant::now();

    let mut t0 = Instant::now();
    let cache_state_load_start = make_duration(&beginning);
    let mut cache_state = cache::load(config.cache_path, &thread_pool, start_timestamp);
    top_level_timings.insert(
        "CacheState Load".to_owned(),
        (cache_state_load_start, make_duration(&t0)),
    );

    t0 = Instant::now();
    let base_hash_start = make_duration(&beginning);
    // The base hash incorporates the build configuration and the hash of this
    // binary. It is reused by both the scan (for the clang-scan-deps cache key)
    // and plan (for the deep hashes).
    let base_hash = calculate_base_hash(config, &thread_pool);
    top_level_timings.insert(
        "Base Hash".to_owned(),
        (base_hash_start, make_duration(&t0)),
    );

    t0 = Instant::now();
    let scan_start = make_duration(&beginning);
    let info = scan::scan(
        config,
        interner,
        &thread_pool,
        copy_pool,
        base_hash,
        &mut cache_state,
        start_timestamp,
    );
    info.check_subcommand(interner, &subcommand);
    top_level_timings.insert("Scan".to_owned(), (scan_start, make_duration(&t0)));

    t0 = Instant::now();
    let dir_setup_start = make_duration(&beginning);
    directory::setup_build_directories(config, &info, interner, &thread_pool);
    top_level_timings.insert(
        "Directory Setup".to_owned(),
        (dir_setup_start, make_duration(&t0)),
    );

    t0 = Instant::now();
    let plan_start = make_duration(&beginning);
    let tasks = plan::plan(
        config,
        &subcommand,
        interner,
        &info,
        &mut cache_state,
        base_hash,
        start_timestamp,
        parent_pid,
        copy_pool,
    );
    top_level_timings.insert("Plan".to_owned(), (plan_start, make_duration(&t0)));

    t0 = Instant::now();
    let build_start = make_duration(&beginning);
    build::Build::new(
        if config.time_trace {
            Some(tracer)
        } else {
            None
        },
        interner,
        tasks,
        beginning,
        &thread_pool,
    )
    .build();
    top_level_timings.insert("Build".to_owned(), (build_start, make_duration(&t0)));

    t0 = Instant::now();
    let cache_state_finish = make_duration(&beginning);
    cache::finish(
        cache_state,
        config.cache_path,
        &thread_pool,
        start_timestamp,
    );
    top_level_timings.insert(
        "CacheState Finish".to_owned(),
        (cache_state_finish, make_duration(&t0)),
    );

    if config.time_trace {
        let json = tracer.print_json(interner, &top_level_timings);
        let time_trace_path = config.build_path.join("time_trace.json");
        assert_not_symlink(&time_trace_path);
        std::fs::write(&time_trace_path, json).unwrap();
    }
}

fn main() {
    run();
}
