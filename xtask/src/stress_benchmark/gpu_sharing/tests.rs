// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

const PROCESS_MONITOR: &str = "\
# gpu         pid   type     sm    mem    enc    dec    jpg    ofa    command
# Idx           #    C/G      %      %      %      %      %      %    name
    0       5693     G      2      1      -      -      -      -    gnome-shell
    0       6129     G      -      -      -      -      -      -    Xwayland
    0    1790844   C+G     31     12      -      -      -      -    chrome
    0       4242   C+G     80     40      -      -      -      -    tatolabd
    0       4300     C     55     20      -      -      -      -    python3
";

/// The GPU counts as shared only while another process computes on it, past an idle desktop's
/// share; the benchmark's own runtime and its helper processes are never another.
///
/// Mental-revert: listing every process holding the GPU calls the desktop's compositor and an
/// idle browser's GPU process a share on every run.
#[test]
fn the_gpu_is_shared_with_processes_outside_the_runtime_s_tree_past_the_idle_share() {
    let samples = process_monitor_samples(PROCESS_MONITOR);
    assert_eq!(samples.len(), 5);
    let ours = BTreeSet::from([4242, 4300]);
    let foreign = foreign_gpu_users(&samples, &ours);
    assert_eq!(
        foreign,
        [ForeignGpuUser {
            pid: 1_790_844,
            command: "chrome".to_owned(),
            gpu_utilization_percent: 31,
        }]
    );
    assert_eq!(
        foreign[0].to_string(),
        "chrome (pid 1790844) at 31% GPU utilization"
    );
}

#[test]
fn a_process_tree_is_every_descendant_of_its_root() {
    let parents = [
        (1, 0),
        (100, 1),
        (200, 100),
        (201, 200),
        (300, 1),
        (400, 300),
    ];
    assert_eq!(
        process_tree_of(100, &parents),
        BTreeSet::from([100, 200, 201])
    );
}

#[test]
fn a_process_s_parent_is_read_from_its_stat_past_a_command_holding_spaces_and_parentheses() {
    assert_eq!(
        parent_in_stat("4242 (python3 (x) y) S 4100 4242 4100 0 -1"),
        Some(4100)
    );
    assert_eq!(parent_in_stat("garbage"), None);
}

/// Mental-revert: keeping each sample apart names one process once a sample.
#[test]
fn the_users_seen_over_a_window_are_each_named_once_at_their_highest_share() {
    let seen = [
        ForeignGpuUser {
            pid: 7,
            command: "chrome".to_owned(),
            gpu_utilization_percent: 12,
        },
        ForeignGpuUser {
            pid: 7,
            command: "chrome".to_owned(),
            gpu_utilization_percent: 40,
        },
    ];
    assert_eq!(
        each_once_at_its_highest_share(seen.into_iter()),
        ["chrome (pid 7) at 40% GPU utilization"]
    );
}

/// The watch stops sampling as soon as it ends or is dropped, as on a failed run's way out.
///
/// Mental-revert: with no `Drop`, a run that bails between the window's start and end leaves
/// the sampling thread running for the rest of the benchmark; sleeping a whole second between
/// samples, ending waits up to a second.
#[test]
fn the_watch_stops_promptly_when_it_ends_or_is_dropped() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let samples = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&samples);
    let watch = GpuSharingWatch::start_with(move || {
        counted.fetch_add(1, Ordering::SeqCst);
        Ok(Vec::new())
    });
    std::thread::sleep(std::time::Duration::from_millis(50));
    drop(watch);
    std::thread::sleep(std::time::Duration::from_millis(300));
    let after_the_drop = samples.load(Ordering::SeqCst);
    std::thread::sleep(std::time::Duration::from_millis(1_500));
    assert_eq!(
        samples.load(Ordering::SeqCst),
        after_the_drop,
        "a dropped watch samples no more"
    );

    let watch = GpuSharingWatch::start_with(|| Ok(Vec::new()));
    let ending = std::time::Instant::now();
    assert!(watch.end().is_empty());
    assert!(ending.elapsed() < std::time::Duration::from_millis(400));
}

/// A window the GPU's other users could not be sampled over is never read as an idle GPU: a
/// failed `nvidia-smi pmon`, one that could not start, or a sampler that panicked each name an
/// unknown user, so the run is judged as one on a shared GPU. Each watch is ended at once: the
/// first sample is taken however soon it ends.
///
/// Mental-revert: reading a failed sample as no users counts the run as idle, so an over-limit
/// run on a busy GPU fails the pull request instead of being inconclusive; and a watch ended
/// before its thread first sampled reads as idle, whatever the GPU was doing.
#[test]
fn a_window_whose_gpu_users_could_not_be_sampled_is_never_read_as_idle() {
    let seen =
        GpuSharingWatch::start_with(|| Err("nvidia-smi pmon exited with 9".to_owned())).end();
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert!(
        seen[0].contains("nvidia-smi pmon exited with 9"),
        "{seen:?}"
    );

    let seen = GpuSharingWatch::start_with(|| panic!("the sampler broke")).end();
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert!(seen[0].contains("unknown"), "{seen:?}");

    use std::sync::atomic::{AtomicUsize, Ordering};
    let samples = std::sync::Arc::new(AtomicUsize::new(0));
    let sampled = std::sync::Arc::clone(&samples);
    let seen = GpuSharingWatch::start_with(move || {
        sampled.fetch_add(1, Ordering::SeqCst);
        Ok(Vec::new())
    })
    .end();
    assert!(seen.is_empty(), "a sampled idle GPU stays idle");
    assert_eq!(
        samples.load(Ordering::SeqCst),
        1,
        "the idle GPU was sampled"
    );
}

/// A watch ended at once still samples the GPU's users once, so a user computing on the GPU
/// then is seen.
///
/// Mental-revert: a sampler thread not scheduled before the end takes no sample, and the
/// window reads as idle.
#[test]
fn a_watch_ended_at_once_still_samples_the_gpu_once() {
    let seen = GpuSharingWatch::start_with(|| {
        Ok(vec![ForeignGpuUser {
            pid: 7,
            command: "a game".to_owned(),
            gpu_utilization_percent: 40,
        }])
    })
    .end();
    assert_eq!(seen.len(), 1, "{seen:?}");
}
