// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Whether another process computed on the GPU while a stress project was measured: sampled
//! from `nvidia-smi pmon` over the measured window, leaving out the benchmark's own runtime and
//! the helper processes it starts. A measurement taken on a shared GPU is not compared like for
//! like with one taken on an idle GPU.

use std::collections::{BTreeMap, BTreeSet};

/// The GPU utilization, `nvidia-smi pmon`'s `sm` share, at or above which another process
/// counts as sharing the GPU; a desktop's compositor and an idle browser stay below it.
pub const SHARED_GPU_UTILIZATION_PERCENT: u32 = 5;

/// One process `nvidia-smi pmon` listed on the GPU in one sample.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuProcessSample {
    pub pid: u32,
    /// Its GPU utilization, as `pmon`'s `sm` share; none when idle.
    pub gpu_utilization_percent: Option<u32>,
    pub command: String,
}

/// Another process computing on the GPU.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForeignGpuUser {
    pub pid: u32,
    pub command: String,
    pub gpu_utilization_percent: u32,
}

impl std::fmt::Display for ForeignGpuUser {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "{} (pid {}) at {}% GPU utilization",
            self.command, self.pid, self.gpu_utilization_percent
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
                gpu_utilization_percent: fields.get(3)?.parse().ok(),
                command: (*fields.last()?).to_owned(),
            })
        })
        .collect()
}

/// The processes of `samples` outside `ours` running on at least
/// `SHARED_GPU_UTILIZATION_PERCENT` GPU utilization.
pub fn foreign_gpu_users(
    samples: &[GpuProcessSample],
    ours: &BTreeSet<u32>,
) -> Vec<ForeignGpuUser> {
    samples
        .iter()
        .filter(|sample| !ours.contains(&sample.pid))
        .filter_map(|sample| {
            let share = sample.gpu_utilization_percent?;
            (share >= SHARED_GPU_UTILIZATION_PERCENT).then(|| ForeignGpuUser {
                pid: sample.pid,
                command: sample.command.clone(),
                gpu_utilization_percent: share,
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
            Some(kept) if kept.gpu_utilization_percent >= user.gpu_utilization_percent => {}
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

/// One sample of the processes outside `runtime_pid`'s tree computing on the GPU, or why the
/// GPU's users could not be sampled: `nvidia-smi` could not start or answered with a failure.
fn sample_the_foreign_gpu_users(runtime_pid: u32) -> Result<Vec<ForeignGpuUser>, String> {
    let answered = std::process::Command::new("nvidia-smi")
        .args(["pmon", "--count", "1", "--select", "u"])
        .output()
        .map_err(|why| format!("nvidia-smi pmon could not start: {why}"))?;
    if !answered.status.success() {
        return Err(format!("nvidia-smi pmon exited with {}", answered.status));
    }
    let ours = process_tree_of(runtime_pid, &every_process_s_parent());
    Ok(foreign_gpu_users(
        &process_monitor_samples(&String::from_utf8_lossy(&answered.stdout)),
        &ours,
    ))
}

/// How a window the GPU's users could not all be sampled over is named among them, so the run
/// is judged as one on a shared GPU rather than an idle one.
fn an_unknown_user(why: &str) -> String {
    format!("{AN_UNKNOWN_USER}{why}")
}

const AN_UNKNOWN_USER: &str = "an unknown process, as the GPU's users could not be sampled: ";

/// Whether `described`, one of the users a watch ended with, stands for users that could not
/// be sampled rather than one that was seen.
pub fn is_an_unknown_user(described: &str) -> bool {
    described.starts_with(AN_UNKNOWN_USER)
}

/// How long the watch waits between two samples, and the steps it waits in, so it stops soon
/// after it is asked to.
const SAMPLED_EVERY: std::time::Duration = std::time::Duration::from_secs(1);
const WAITED_IN_STEPS_OF: std::time::Duration = std::time::Duration::from_millis(50);

/// What a watch sampled: each other user seen, and why the first sample that failed did.
type Sampled = (Vec<ForeignGpuUser>, Option<String>);

/// Samples the GPU's other users on a thread of its own until it is ended or dropped.
pub struct GpuSharingWatch {
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    sampler: Option<std::thread::JoinHandle<Sampled>>,
}

impl GpuSharingWatch {
    /// Start sampling the processes outside `runtime_pid`'s tree computing on the GPU.
    pub fn start(runtime_pid: u32) -> Self {
        Self::start_with(move || sample_the_foreign_gpu_users(runtime_pid))
    }

    /// Start sampling with `sample`, once a sample; a sample that fails names why.
    pub fn start_with(
        sample: impl Fn() -> Result<Vec<ForeignGpuUser>, String> + Send + 'static,
    ) -> Self {
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stopped = std::sync::Arc::clone(&stop);
        let sampler = std::thread::spawn(move || {
            let is_stopped = || stopped.load(std::sync::atomic::Ordering::Relaxed);
            let mut seen = Vec::new();
            let mut failed = None;
            // The first sample is taken however soon the watch ends, so a window is never
            // read as idle for having had no sample in it.
            loop {
                match sample() {
                    Ok(users) => seen.extend(users),
                    Err(why) => {
                        failed.get_or_insert(why);
                    }
                }
                let sampled = std::time::Instant::now();
                while !is_stopped() && sampled.elapsed() < SAMPLED_EVERY {
                    std::thread::sleep(WAITED_IN_STEPS_OF);
                }
                if is_stopped() {
                    break;
                }
            }
            (seen, failed)
        });
        Self {
            stop,
            sampler: Some(sampler),
        }
    }

    /// End the sampling: each other process seen computing on the GPU, described once, and an
    /// unknown one when a sample failed or the sampler did not finish, so a window the GPU's
    /// users are not known over is never read as idle.
    pub fn end(mut self) -> Vec<String> {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let (seen, failed) = match self.sampler.take().map(std::thread::JoinHandle::join) {
            Some(Ok(sampled)) => sampled,
            Some(Err(_)) | None => (Vec::new(), Some("the sampler did not finish".to_owned())),
        };
        let mut described = each_once_at_its_highest_share(seen.into_iter());
        described.extend(failed.as_deref().map(an_unknown_user));
        described
    }
}

impl Drop for GpuSharingWatch {
    /// Stop the sampling of a watch never ended, as on a failed run's way out.
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests;
