// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Strace target for the `logging_strace_no_syscalls` integration test.
//! Installs the unified logging pathway and emits exactly 1000
//! `tracing::info!` events on the main thread. Writes `BURST_BEGIN` /
//! `BURST_END` sentinels directly to fd 1 via `libc::write` so the test
//! can locate the burst window in the strace output and count
//! intermediate writes (expected: zero).
//!
//! Also prints `EMITTER_TID=<n>` to stdout so the test can pick the
//! emitting thread's per-thread strace file produced by `strace -ff`.
//! This binary necessarily uses raw stdout/stderr (not tracing!) to
//! communicate with the parent test harness — routing through tracing
//! would land bytes in the pipeline under measurement.
#![allow(
    clippy::disallowed_macros,
    reason = "the helper reports on stdout so its bytes stay out of the logging pipeline under measurement"
)]

use streamlib_engine::logging::{
    LoggingTunables, ProjectLogRouteEntry, StreamlibLoggingConfig, init_for_tests,
};

#[cfg(windows)]
fn raw_write_stdout(bytes: &[u8]) {
    use std::io::Write as _;
    let mut stdout = std::io::stdout();
    let _ = stdout.write_all(bytes).and_then(|()| stdout.flush());
}

#[cfg(unix)]
fn raw_write_stdout(bytes: &[u8]) {
    unsafe {
        libc::write(
            libc::STDOUT_FILENO,
            bytes.as_ptr() as *const libc::c_void,
            bytes.len(),
        );
    }
}

fn main() {
    // `gettid` is the Linux thread id the parent's per-thread strace file is
    // named after; the test that reads it runs nowhere else.
    #[cfg(target_os = "linux")]
    let tid = unsafe { libc::syscall(libc::SYS_gettid) } as i64;
    #[cfg(not(target_os = "linux"))]
    let tid: i64 = -1;
    // Plain println! is fine here — this prefix is consumed by the
    // parent test reading the child's stdout, and the `write(1, ...)`
    // syscall it produces happens BEFORE the BURST_BEGIN sentinel so
    // the test doesn't count it.
    println!("EMITTER_TID={tid}");
    // Flush so the EMITTER_TID line reaches the parent before the
    // child proceeds into the measured burst window.
    use std::io::Write as _;
    let _ = std::io::stdout().flush();

    let jsonl_path = std::env::var_os("STREAMLIB_STRACE_JSONL")
        .map(std::path::PathBuf::from)
        .expect("STREAMLIB_STRACE_JSONL must point at a temp dir");

    unsafe {
        std::env::set_var("STREAMLIB_QUIET", "1");
        std::env::set_var("RUST_LOG", "info");
    }

    let config = StreamlibLoggingConfig {
        service_name: "log_emit_1000".into(),
        pretty_log_mirror_stream: None,
        intercept_stdio: false,
        tunables: LoggingTunables {
            batch_ms: Some(100),
            batch_bytes: Some(64 * 1024),
            channel_capacity: Some(65_536),
            fsync_on_every_batch: None,
            ..LoggingTunables::default()
        },
    };
    let guard = init_for_tests(config).expect("install logging pathway");
    let route = ProjectLogRouteEntry::for_a_comp_of_the_project_in(
        &jsonl_path,
        "RstraceEmit",
        "main",
        None,
    );
    let entered = route.enter_on_this_thread();

    // Unbuffered sentinels straddle the 1000-event burst. Between these
    // two `write(1, ...)` calls on this tid, the test expects zero
    // further `write()` syscalls — any other write would indicate the
    // hot path is hitting I/O.
    raw_write_stdout(b"BURST_BEGIN\n");

    for i in 0u32..1000 {
        tracing::info!(
            pipeline_id = "strace-test",
            node_run_id = "emitter",
            rhi_op = "tick",
            i,
            "strace-no-syscalls"
        );
    }

    raw_write_stdout(b"BURST_END\n");

    drop(entered);
    drop(guard);
}
