// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A stress benchmark run's results: what was measured on, each stress project's measurement or
//! why it failed, keyed by the stress project's name, and the Markdown table a pull request
//! shows them in.

use std::collections::BTreeMap;

use serde::Serialize;

use super::baseline::Baseline;
use super::measurement::{Spread, StressProjectMeasurement};
use super::ticks_of_the_beat::TicksOfTheBeatReading;
use super::verdict::Verdict;
use crate::build_runtime::RuntimeUnitBuildProfile;

/// The version of the results' layout, written beside them so a reader such as a comparison
/// with a baseline can refuse a layout it does not read.
pub const RESULTS_SCHEMA_VERSION: u32 = 5;

/// What a run was measured on.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct MeasuredOn {
    /// The checkout's commit.
    pub commit: Option<String>,
    /// Whether the checkout's tracked files differed from its commit.
    pub uncommitted_changes: bool,
    /// The runtime unit's build profile.
    pub build_profile: Option<RuntimeUnitBuildProfile>,
    /// The Vulkan device the runtime drew on.
    pub device: Option<String>,
    /// The GPU driver's version.
    pub driver: Option<String>,
}

/// How one stress project's run ended.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum StressProjectOutcome {
    Measured(StressProjectMeasurement),
    Failed { why: String },
}

/// A stress benchmark run's results.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StressBenchmarkResults {
    pub schema_version: u32,
    #[serde(flatten)]
    pub measured_on: MeasuredOn,
    /// Each stress project's first run.
    pub stress_projects: BTreeMap<String, StressProjectOutcome>,
    /// Each stress project's runs after its first, asked for or run again on a gated failure.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub more_runs: BTreeMap<String, Vec<StressProjectOutcome>>,
    /// Each stress project run unpaced, when asked for.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub unpaced: BTreeMap<String, StressProjectOutcome>,
    /// The speed gate's verdict, when the run was compared with baselines.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verdict: Option<Verdict>,
}

impl StressBenchmarkResults {
    pub fn new(measured_on: MeasuredOn) -> Self {
        Self {
            schema_version: RESULTS_SCHEMA_VERSION,
            measured_on,
            stress_projects: BTreeMap::new(),
            more_runs: BTreeMap::new(),
            unpaced: BTreeMap::new(),
            verdict: None,
        }
    }

    /// Every run of `stress_project`, its first first.
    pub fn every_run_of(&self, stress_project: &str) -> Vec<&StressProjectOutcome> {
        self.stress_projects
            .get(stress_project)
            .into_iter()
            .chain(self.more_runs.get(stress_project).into_iter().flatten())
            .collect()
    }

    /// The frames a second `stress_project`'s Scene Render at `place` drew unpaced, when it was
    /// run unpaced.
    fn unpaced_frames_per_second(&self, stress_project: &str, place: usize) -> Option<f64> {
        let StressProjectOutcome::Measured(unpaced) = self.unpaced.get(stress_project)? else {
            return None;
        };
        let render = unpaced
            .scene_renders
            .iter()
            .find(|render| render.scene_render == place)?;
        (unpaced.measured_seconds > 0.0).then(|| render.frames as f64 / unpaced.measured_seconds)
    }

    /// The stress projects any run of which failed, paced or unpaced, by name.
    pub fn failed(&self) -> Vec<&str> {
        self.stress_projects
            .keys()
            .filter(|stress_project| {
                self.every_run_of(stress_project)
                    .into_iter()
                    .chain(self.unpaced.get(stress_project.as_str()))
                    .any(|outcome| matches!(outcome, StressProjectOutcome::Failed { .. }))
            })
            .map(String::as_str)
            .collect()
    }

    /// What each run of `stress_project` read of the ticks of the beat, by the run's number from
    /// 1; none for a run that failed or did not read them.
    fn ticks_of_the_beat_of_each_run(
        &self,
        stress_project: &str,
    ) -> Vec<(usize, &TicksOfTheBeatReading)> {
        self.every_run_of(stress_project)
            .into_iter()
            .zip(1..)
            .filter_map(|(outcome, run)| match outcome {
                StressProjectOutcome::Measured(measurement) => {
                    Some((run, measurement.ticks_of_the_beat.as_deref()?))
                }
                StressProjectOutcome::Failed { .. } => None,
            })
            .collect()
    }

    /// Each claim about the ticks of the beat that does not hold, by the stress project and the
    /// run it does not hold in.
    pub fn claims_that_do_not_hold(&self) -> Vec<String> {
        let mut not_held = Vec::new();
        for stress_project in self.stress_projects.keys() {
            for (run, reading) in self.ticks_of_the_beat_of_each_run(stress_project) {
                for claim in reading.claims() {
                    if !claim.holds {
                        not_held.push(format!("{stress_project}, run {run}: {}", claim.claim));
                    }
                }
            }
        }
        not_held
    }

    /// The results as a Markdown table, one row a Scene Render, under what they were measured
    /// on, with each failed stress project and why below it, and the verdict against
    /// `baselines` when there is one.
    pub fn markdown_summary(&self, baselines: &[Baseline]) -> String {
        let named = |value: Option<&str>| value.unwrap_or("unknown").to_owned();
        let on = &self.measured_on;
        let mut lines = vec![
            "### Stress benchmark".to_owned(),
            String::new(),
            format!(
                "Commit `{}`{}, a runtime unit built for {}, on {} with driver {}.",
                named(on.commit.as_deref()),
                if on.uncommitted_changes {
                    " with uncommitted changes"
                } else {
                    ""
                },
                on.build_profile
                    .map_or("an unrecorded profile", RuntimeUnitBuildProfile::name),
                named(on.device.as_deref()),
                named(on.driver.as_deref())
            ),
        ];
        if on.build_profile != Some(RuntimeUnitBuildProfile::Release) {
            lines.push(String::new());
            lines.push(
                "These timings are of a unit not built for release, so they are not comparable \
                 with a release unit's."
                    .to_owned(),
            );
        }
        lines.extend([
            String::new(),
            "Times in ms, median / p99, or the median alone. CPU wait is what the engine waited on \
             the GPU for the node from one frame to the next; CPU wait / GPU time is the ratio \
             of their medians; CPU off the wait is each frame's whole frame less what \
             its submission blocked on the GPU. Ticks not run are those dropped or refused between two frames \
             drawn. Unpaced fps is the frames a second each Scene Render drew on a clock \
             stepped with no pace, reported, not gated."
                .to_owned(),
            String::new(),
            "| stress project | Scene Render | frames | frame period | CPU wait | CPU wait / GPU \
             time | whole frame | CPU off the wait | GPU time | gaps | ticks not run | most in \
             flight | GPU busy | program epoch | unpaced fps |"
                .to_owned(),
            "|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|".to_owned(),
        ]);
        let mut notes_under_the_table = Vec::new();
        let mut failures = Vec::new();
        for (name, outcome) in &self.stress_projects {
            let measurement = match outcome {
                StressProjectOutcome::Measured(measurement) => measurement,
                StressProjectOutcome::Failed { why } => {
                    let why = the_end_of(why);
                    let fence = a_fence_for(&why);
                    failures.push(format!(
                        "- **{name}** failed; the end of why:\n\n{fence}text\n{why}\n{fence}"
                    ));
                    continue;
                }
            };
            if !measurement.gpu_shared_with.is_empty() {
                notes_under_the_table.push(format!(
                    "- {name} was measured on a GPU shared with {}.",
                    measurement.gpu_shared_with.join(", ")
                ));
            }
            for render in &measurement.scene_renders {
                lines.push(format!(
                    "| {name} | {} | {} | {} | {} | {} | {:.2} | {} | {:.2} | {} | {} | {} | {:.0}% | {} | {} |",
                    render.scene_render,
                    render.frames,
                    median_and_p99(&render.frame_period),
                    median_and_p99(&render.cpu_wait),
                    render
                        .cpu_wait_over_gpu_time
                        .map_or_else(|| "–".to_owned(), |ratio| format!("{ratio:.3}")),
                    render.whole_frame.median_ms,
                    render
                        .cpu_off_the_wait
                        .map_or_else(|| "–".to_owned(), |spread| format!("{:.2}", spread.median_ms)),
                    render.gpu_time.median_ms,
                    counted_or_a_dash(render.gaps),
                    counted_or_a_dash(render.ticks_not_run),
                    counted_or_a_dash(render.most_frames_in_flight),
                    measurement.scene_render_gpu_busy_share * 100.0,
                    render.frame_program.map_or_else(
                        || "–".to_owned(),
                        |epochs| format!(
                            "{} → {}, {} rises",
                            epochs.first_epoch, epochs.last_epoch, epochs.rises
                        )
                    ),
                    self.unpaced_frames_per_second(name, render.scene_render)
                        .map_or_else(
                            || "–".to_owned(),
                            |frames_per_second| format!("{frames_per_second:.1}")
                        ),
                ));
            }
        }
        // Every claim of the first run, and of each run after it those that do not hold.
        for name in self.stress_projects.keys() {
            for (run, reading) in self.ticks_of_the_beat_of_each_run(name) {
                for claim in reading.claims() {
                    if run == 1 || !claim.holds {
                        notes_under_the_table.push(format!("- {name}, run {run}, {}.", claim.line));
                    }
                }
            }
        }
        for (name, outcome) in &self.unpaced {
            if let StressProjectOutcome::Failed { why } = outcome {
                notes_under_the_table.push(format!(
                    "- {name}'s unpaced run failed: {}",
                    why.lines().next().unwrap_or_default()
                ));
            }
        }
        if !notes_under_the_table.is_empty() {
            lines.push(String::new());
            lines.extend(notes_under_the_table);
        }
        if let Some(verdict) = &self.verdict {
            lines.push(String::new());
            lines.push(verdict.markdown(baselines));
        }
        if !failures.is_empty() {
            lines.push(String::new());
            lines.extend(failures);
        }
        at_most_summary_characters(lines.join("\n") + "\n")
    }
}

/// The driver version `nvidia-smi --query-gpu=driver_version --format=csv,noheader` printed:
/// its first GPU's.
pub fn driver_version_in(nvidia_smi_output: &str) -> Option<String> {
    nvidia_smi_output
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_owned)
}

/// The most lines of why a stress project failed the summary shows.
pub const FAILURE_LINES_SHOWN: usize = 20;

/// The most characters of why a stress project failed the summary shows.
pub const FAILURE_CHARACTERS_SHOWN: usize = 4_000;

/// The most characters of a summary: below the 65,536 of a pull request comment, with room for
/// the lines the comment adds around it.
pub const SUMMARY_CHARACTERS_AT_MOST: usize = 60_000;

/// The end of `why`, a failure's whole chain: its last `FAILURE_LINES_SHOWN` lines, cut to its
/// last `FAILURE_CHARACTERS_SHOWN` characters, with `…` where anything is left out.
fn the_end_of(why: &str) -> String {
    let lines: Vec<&str> = why.lines().collect();
    let mut left_out = lines.len() > FAILURE_LINES_SHOWN;
    let kept = lines[lines.len().saturating_sub(FAILURE_LINES_SHOWN)..].join("\n");
    let characters = kept.chars().count();
    let kept: String = if characters > FAILURE_CHARACTERS_SHOWN {
        left_out = true;
        kept.chars()
            .skip(characters - FAILURE_CHARACTERS_SHOWN)
            .collect()
    } else {
        kept
    };
    if left_out { format!("…{kept}") } else { kept }
}

/// The shortest fence of backticks, at least three, longer than any run of backticks in `text`,
/// so no line of `text` closes the block it opens.
fn a_fence_for(text: &str) -> String {
    let longest_run = text
        .split(|character| character != '`')
        .map(str::len)
        .max()
        .unwrap_or_default();
    "`".repeat((longest_run + 1).max(3))
}

/// The fence of the text block still open at the end of `markdown`, if one is: a block opens on
/// a line starting with three or more backticks, and closes on a line of the same fence alone.
fn the_fence_left_open(markdown: &str) -> Option<String> {
    let mut open: Option<String> = None;
    for line in markdown.lines() {
        match &open {
            Some(fence) if line.trim_end() == fence => open = None,
            Some(_) => {}
            None => {
                let fence: String = line
                    .chars()
                    .take_while(|character| *character == '`')
                    .collect();
                if fence.len() >= 3 {
                    open = Some(fence);
                }
            }
        }
    }
    open
}

/// `summary`, cut to `SUMMARY_CHARACTERS_AT_MOST` characters, naming where the rest is; a text
/// block the cut lands in is closed first with its own fence, so the pointer renders outside it.
fn at_most_summary_characters(summary: String) -> String {
    const THE_REST: &str = "\n\n… The summary is cut here; the stress-benchmark artifact holds \
                            the results whole.\n";
    if summary.chars().count() <= SUMMARY_CHARACTERS_AT_MOST {
        return summary;
    }
    // Room for the longest fence a failure's text can need to be closed with.
    let closing_room = FAILURE_CHARACTERS_SHOWN + 2;
    let mut kept: String = summary
        .chars()
        .take(SUMMARY_CHARACTERS_AT_MOST - THE_REST.chars().count() - closing_room)
        .collect();
    if let Some(fence) = the_fence_left_open(&kept) {
        kept.push('\n');
        kept.push_str(&fence);
    }
    kept + THE_REST
}

/// `count`, or a dash where no record said it.
fn counted_or_a_dash(count: Option<impl ToString>) -> String {
    count.map_or_else(|| "–".to_owned(), |count| count.to_string())
}

/// A spread's median and 99th percentile, in milliseconds.
fn median_and_p99(spread: &Spread) -> String {
    format!("{:.2} / {:.2}", spread.median_ms, spread.p99_ms)
}

#[cfg(test)]
mod tests;
