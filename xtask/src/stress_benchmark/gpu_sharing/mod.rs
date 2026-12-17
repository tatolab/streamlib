// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Whether another process computed on the GPU while a stress project was measured: sampled
//! from `nvidia-smi pmon` over the measured window, leaving out the benchmark's own runtime and
//! the helper processes it starts. A measurement taken on a shared GPU is not compared like for
//! like with one taken on an idle GPU.

use std::collections::{BTreeMap, BTreeSet};

/// A share of the GPU's streaming multiprocessors at or above which another process counts as
/// sharing the GPU; a desktop's compositor and an idle browser stay below it.
pub const SHARED_STREAMING_MULTIPROCESSOR_PERCENT: u32 = 5;

/// One process `nvidia-smi pmon` listed on the GPU in one sample.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuProcessSample {
    pub pid: u32,
    /// The share of the GPU's streaming multiprocessors it ran on; none when idle.
    pub streaming_multiprocessor_percent: Option<u32>,
    pub command: String,
}

/// Another process computing on the GPU.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForeignGpuUser {
    pub pid: u32,
    pub command: String,
    pub streaming_multiprocessor_percent: u32,
}

impl std::fmt::Display for ForeignGpuUser {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "{} (pid {}) on {}% of the GPU's SMs",
            self.command, self.pid, self.streaming_multiprocessor_percent
        )
    }
}

/// The processes `nvidia-smi pmon -c 1 -s u` printed: each line past its `#` headings, as GPU,
/// pid, type, SM share and the other shares, ending with the command.
pub fn process_monitor_samples(output: &str) -> Vec<GpuProcessSample> {
    output
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let pid = fields.get(1)?.parse().ok()?;
            Some(GpuProcessSample {
                pid,
                streaming_multiprocessor_percent: fields.get(3)?.parse().ok(),
                command: (*fields.last()?).to_owned(),
            })
        })
        .collect()
}

/// The processes of `samples` outside `ours` running on at least
/// `SHARED_STREAMING_MULTIPROCESSOR_PERCENT` of the GPU's streaming multiprocessors.
pub fn foreign_gpu_users(
    samples: &[GpuProcessSample],
    ours: &BTreeSet<u32>,
) -> Vec<ForeignGpuUser> {
    samples
        .iter()
        .filter(|sample| !ours.contains(&sample.pid))
        .filter_map(|sample| {
            let share = sample.streaming_multiprocessor_percent?;
            (share >= SHARED_STREAMING_MULTIPROCESSOR_PERCENT).then(|| ForeignGpuUser {
                pid: sample.pid,
                command: sample.command.clone(),
                streaming_multiprocessor_percent: share,
            })
        })
        .collect()
}

/// `root` and every process descending from it, from each process's `(pid, parent)`.
pub fn process_tree_of(root: u32, parents: &[(u32, u32)]) -> BTreeSet<u32> {
    let mut tree = BTreeSet::from([root]);
    loop {
        let grown = tree.len();
        for (pid, parent) in parents {
            if tree.contains(parent) {
                tree.insert(*pid);
            }
        }
        if tree.len() == grown {
            return tree;
        }
    }
}

/// The parent pid a `/proc/<pid>/stat` line names: the field after the state, which follows
/// the command's closing parenthesis.
pub fn parent_in_stat(stat: &str) -> Option<u32> {
    let (_, after_the_command) = stat.rsplit_once(')')?;
    after_the_command.split_whitespace().nth(1)?.parse().ok()
}

/// Each process of `seen` once, at the highest share it was seen on, described.
pub fn each_once_at_its_highest_share(seen: impl Iterator<Item = ForeignGpuUser>) -> Vec<String> {
    let mut highest: BTreeMap<u32, ForeignGpuUser> = BTreeMap::new();
    for user in seen {
        match highest.get(&user.pid) {
            Some(kept)
                if kept.streaming_multiprocessor_percent
                    >= user.streaming_multiprocessor_percent => {}
            _ => {
                highest.insert(user.pid, user);
            }
        }
    }
    highest.values().map(ToString::to_string).collect()
}

/// Every process's `(pid, parent)` this machine's `/proc` lists; none where there is no `/proc`.
fn every_process_s_parent() -> Vec<(u32, u32)> {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    entries
        .filter_map(|entry| {
            let pid: u32 = entry.ok()?.file_name().to_str()?.parse().ok()?;
            let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
            Some((pid, parent_in_stat(&stat)?))
        })
        .collect()
}

/// One sample of the processes outside `runtime_pid`'s tree computing on the GPU; none on a
/// machine without `nvidia-smi`.
fn sample_the_foreign_gpu_users(runtime_pid: u32) -> Vec<ForeignGpuUser> {
    let Ok(answered) = std::process::Command::new("nvidia-smi")
        .args(["pmon", "--count", "1", "--select", "u"])
        .output()
    else {
        return Vec::new();
    };
    if !answered.status.success() {
        return Vec::new();
    }
    let ours = process_tree_of(runtime_pid, &every_process_s_parent());
    foreign_gpu_users(
        &process_monitor_samples(&String::from_utf8_lossy(&answered.stdout)),
        &ours,
    )
}

/// How long the watch waits between two samples.
const SAMPLED_EVERY: std::time::Duration = std::time::Duration::from_secs(1);

/// Samples the GPU's other users on a thread of its own until it is ended.
pub struct GpuSharingWatch {
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    sampler: std::thread::JoinHandle<Vec<ForeignGpuUser>>,
}

impl GpuSharingWatch {
    /// Start sampling the processes outside `runtime_pid`'s tree computing on the GPU.
    pub fn start(runtime_pid: u32) -> Self {
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stopped = std::sync::Arc::clone(&stop);
        let sampler = std::thread::spawn(move || {
            let mut seen = Vec::new();
            while !stopped.load(std::sync::atomic::Ordering::Relaxed) {
                seen.extend(sample_the_foreign_gpu_users(runtime_pid));
                std::thread::sleep(SAMPLED_EVERY);
            }
            seen
        });
        Self { stop, sampler }
    }

    /// End the sampling: each other process seen computing on the GPU, described once.
    pub fn end(self) -> Vec<String> {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        each_once_at_its_highest_share(self.sampler.join().unwrap_or_default().into_iter())
    }
}

#[cfg(test)]
mod tests;
