// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The speed gate: each stress project's gated metrics compared with each committed baseline
//! within a stated tolerance, and its frame program checked for being declared again on most
//! frames. A measurement taken while another process computed on the GPU is never a fail against
//! a baseline taken on an idle GPU: it is inconclusive, to be run again.

use serde::Serialize;

use super::baseline::{Baseline, GatedMetrics, ranked, redeclared_on_most_frames};
use super::results::StressProjectOutcome;
use crate::build_runtime::RuntimeUnitBuildProfile;

/// One metric the gate compares.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Metric {
    Frames,
    FramePeriodMedian,
    FramePeriodP99,
    CpuWaitMedian,
    CpuWaitOverGpuTime,
    CpuOffTheWaitMedian,
}

impl Metric {
    /// The metric's name, as the gate's tables print it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Frames => "frames",
            Self::FramePeriodMedian => "frame period median ms",
            Self::FramePeriodP99 => "frame period p99 ms",
            Self::CpuWaitMedian => "CPU wait median ms",
            Self::CpuWaitOverGpuTime => "CPU wait / GPU time",
            Self::CpuOffTheWaitMedian => "CPU off the wait median ms",
        }
    }

    /// The metric of `metrics`, when it was measured.
    pub fn of(self, metrics: &GatedMetrics) -> Option<f64> {
        match self {
            Self::Frames => Some(metrics.frames),
            Self::FramePeriodMedian => Some(metrics.frame_period_median_ms),
            Self::FramePeriodP99 => Some(metrics.frame_period_p99_ms),
            Self::CpuWaitMedian => Some(metrics.cpu_wait_median_ms),
            Self::CpuWaitOverGpuTime => metrics.cpu_wait_over_gpu_time,
            Self::CpuOffTheWaitMedian => metrics.cpu_off_the_wait_median_ms,
        }
    }

    /// Whether the metric is gated at `rank` among a project's Scene Renders. The CPU wait is
    /// gated only on the Scene Render that waits least: the others also wait on another Scene
    /// Render's GPU work, which moves from run to run as they take turns.
    fn is_gated_at(self, rank: usize) -> bool {
        rank == 1 || !matches!(self, Self::CpuWaitMedian | Self::CpuWaitOverGpuTime)
    }

    /// Whether fewer is worse, as for the frames drawn; more is worse for every other metric.
    fn fewer_is_worse(self) -> bool {
        matches!(self, Self::Frames)
    }
}

/// How far a metric may move the worse way from its baseline: a share of the baseline and an
/// absolute amount past it, which keeps a small metric from failing on noise.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Tolerance {
    pub metric: Metric,
    pub relative: f64,
    pub absolute: f64,
}

impl Tolerance {
    /// The worst a metric may be against `baseline`.
    pub fn limit(&self, baseline: f64) -> f64 {
        if self.metric.fewer_is_worse() {
            baseline * (1.0 - self.relative) - self.absolute
        } else {
            baseline * (1.0 + self.relative) + self.absolute
        }
    }

    /// Whether `measured` is within the limit of `baseline`.
    pub fn within(&self, measured: f64, baseline: f64) -> bool {
        if self.metric.fewer_is_worse() {
            measured >= self.limit(baseline)
        } else {
            measured <= self.limit(baseline)
        }
    }

    /// The tolerance in words.
    pub fn describe(&self) -> String {
        let (direction, sign) = if self.metric.fewer_is_worse() {
            ("at least", '-')
        } else {
            ("at most", '+')
        };
        let mut past = Vec::new();
        if self.relative > 0.0 {
            past.push(format!("{sign} {:.0}%", self.relative * 100.0));
        }
        if self.absolute > 0.0 {
            past.push(format!("{sign} {}", self.absolute));
        }
        format!(
            "{} {direction} the baseline's {}",
            self.metric.name(),
            past.join(" ")
        )
    }
}

/// The tolerance of each gated metric, each at least one and a half times the most it moved
/// between five runs of one commit on the rig. The CPU wait is gated both in milliseconds and as
/// a ratio to the GPU time. The 99th percentile frame period moves the most: one run on a loaded
/// box can spike it by two thirds, so its tolerance is set against the medians of three runs,
/// which is what a stress project past it is read as once it runs twice more.
pub const TOLERANCES: [Tolerance; 6] = [
    Tolerance {
        metric: Metric::Frames,
        relative: 0.10,
        absolute: 0.0,
    },
    Tolerance {
        metric: Metric::FramePeriodMedian,
        relative: 0.10,
        absolute: 0.5,
    },
    Tolerance {
        metric: Metric::FramePeriodP99,
        relative: 0.25,
        absolute: 1.0,
    },
    Tolerance {
        metric: Metric::CpuWaitMedian,
        relative: 0.10,
        absolute: 0.5,
    },
    Tolerance {
        metric: Metric::CpuWaitOverGpuTime,
        relative: 0.0,
        absolute: 0.05,
    },
    Tolerance {
        metric: Metric::CpuOffTheWaitMedian,
        relative: 0.30,
        absolute: 0.5,
    },
];

/// What the gate reads of a stress project's runs.
#[derive(Debug, Clone, PartialEq)]
pub enum GatedRun {
    Measured {
        /// The Scene Renders' gated metrics, ranked.
        scene_renders: Vec<GatedMetrics>,
        /// Whether each Scene Render declared its frame program again on most frames; `None`
        /// when its records name no epoch.
        redeclared_on_most_frames: Vec<Option<bool>>,
        /// Each other process seen computing on the GPU.
        gpu_shared_with: Vec<String>,
    },
    Failed {
        why: String,
    },
}

impl GatedRun {
    /// What the gate reads of `outcome`.
    pub fn of(outcome: &StressProjectOutcome) -> Self {
        match outcome {
            StressProjectOutcome::Measured(measurement) => Self::Measured {
                scene_renders: ranked(
                    &measurement
                        .scene_renders
                        .iter()
                        .map(GatedMetrics::of)
                        .collect::<Vec<_>>(),
                ),
                redeclared_on_most_frames: measurement
                    .scene_renders
                    .iter()
                    .map(|render| redeclared_on_most_frames(render.frame_program.as_ref()))
                    .collect(),
                gpu_shared_with: measurement.gpu_shared_with.clone(),
            },
            StressProjectOutcome::Failed { why } => Self::Failed { why: why.clone() },
        }
    }

    /// The run the gate reads of several runs of one stress project: each metric's median over
    /// the runs measured on an idle GPU, or over every measured run when none was; a Scene
    /// Render declared its program again on most frames when it did in most of those runs.
    /// Failed when no run measured.
    pub fn median_of(runs: &[GatedRun]) -> Self {
        let measured: Vec<MeasuredRun<'_>> = runs
            .iter()
            .filter_map(|run| match run {
                Self::Measured {
                    scene_renders,
                    redeclared_on_most_frames,
                    gpu_shared_with,
                } => Some(MeasuredRun {
                    scene_renders,
                    redeclared_on_most_frames,
                    gpu_shared_with,
                }),
                Self::Failed { .. } => None,
            })
            .collect();
        let on_an_idle_gpu: Vec<MeasuredRun<'_>> = measured
            .iter()
            .filter(|run| run.gpu_shared_with.is_empty())
            .copied()
            .collect();
        let read = if on_an_idle_gpu.is_empty() {
            measured
        } else {
            on_an_idle_gpu
        };
        let Some(renders) = read.iter().map(|run| run.scene_renders.len()).min() else {
            return runs.last().cloned().unwrap_or(Self::Failed {
                why: "the stress project did not run".to_owned(),
            });
        };
        let scene_renders = (0..renders)
            .filter_map(|place| {
                GatedMetrics::median_of(
                    &read
                        .iter()
                        .map(|run| run.scene_renders[place])
                        .collect::<Vec<_>>(),
                )
            })
            .collect();
        let redeclared_on_most_frames = (0..renders)
            .map(|place| {
                let named: Vec<bool> = read
                    .iter()
                    .filter_map(|run| run.redeclared_on_most_frames.get(place).copied().flatten())
                    .collect();
                (!named.is_empty()).then(|| {
                    named.iter().filter(|redeclared| **redeclared).count() * 2 > named.len()
                })
            })
            .collect();
        let mut gpu_shared_with: Vec<String> = read
            .iter()
            .flat_map(|run| run.gpu_shared_with.iter().cloned())
            .collect();
        gpu_shared_with.sort();
        gpu_shared_with.dedup();
        Self::Measured {
            scene_renders,
            redeclared_on_most_frames,
            gpu_shared_with,
        }
    }
}

/// A measured run, as `GatedRun::median_of` reads it.
#[derive(Clone, Copy)]
struct MeasuredRun<'run> {
    scene_renders: &'run [GatedMetrics],
    redeclared_on_most_frames: &'run [Option<bool>],
    gpu_shared_with: &'run [String],
}

/// Where a stress project stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Standing {
    /// No baseline holds it.
    NoBaseline,
    Pass,
    /// It could not be compared like for like, as another process computed on the GPU, the
    /// driver differs from the baseline's, or the unit was not built for release.
    Inconclusive,
    Fail,
}

impl Standing {
    pub fn name(self) -> &'static str {
        match self {
            Self::NoBaseline => "no baseline",
            Self::Pass => "pass",
            Self::Inconclusive => "inconclusive, run again",
            Self::Fail => "fail",
        }
    }
}

/// One gated metric of one Scene Render against a baseline.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct MetricComparison {
    /// The Scene Render's rank on the metric, counted from 1 at the least, paired with the
    /// baseline's of the same rank.
    pub rank: usize,
    pub metric: Metric,
    pub measured: f64,
    pub baseline: f64,
    pub limit: f64,
    pub within: bool,
}

/// A stress project against one baseline.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BaselineComparison {
    pub baseline: String,
    pub standing: Standing,
    pub notes: Vec<String>,
    pub metrics: Vec<MetricComparison>,
}

/// Where one stress project stands against every baseline.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StressProjectVerdict {
    pub stress_project: String,
    pub standing: Standing,
    /// The issue the stress project is reported, not gated, until; its standing never fails the
    /// gate.
    pub report_only_until: Option<String>,
    /// Whether its measurement was taken while another process computed on the GPU.
    pub gpu_shared: bool,
    pub runs: usize,
    pub notes: Vec<String>,
    pub against: Vec<BaselineComparison>,
}

impl StressProjectVerdict {
    /// Whether the stress project fails the gate.
    pub fn fails_the_gate(&self) -> bool {
        self.report_only_until.is_none() && self.standing == Standing::Fail
    }

    /// Whether running it again could change its standing: a gated fail, or a gated
    /// inconclusive measurement taken on a shared GPU.
    pub fn is_worth_running_again(&self) -> bool {
        self.report_only_until.is_none()
            && (self.standing == Standing::Fail
                || (self.standing == Standing::Inconclusive && self.gpu_shared))
    }
}

/// What the gate's verdict is measured on, as far as it decides whether a comparison is like
/// for like.
#[derive(Debug, Clone, Copy)]
pub struct GatedOn<'a> {
    pub build_profile: Option<RuntimeUnitBuildProfile>,
    pub driver: Option<&'a str>,
}

/// Where `stress_project`, read from `runs` runs as `run`, stands against each of `baselines`,
/// reported only until `report_only_until` when that names an issue.
pub fn verdict_of(
    stress_project: &str,
    run: &GatedRun,
    runs: usize,
    report_only_until: Option<&str>,
    baselines: &[Baseline],
    gated_on: GatedOn<'_>,
) -> StressProjectVerdict {
    let mut verdict = StressProjectVerdict {
        stress_project: stress_project.to_owned(),
        standing: Standing::NoBaseline,
        report_only_until: report_only_until.map(str::to_owned),
        gpu_shared: false,
        runs,
        notes: Vec::new(),
        against: Vec::new(),
    };
    let (scene_renders, redeclared, shared_with) = match run {
        GatedRun::Failed { why } => {
            verdict.standing = Standing::Fail;
            verdict.notes.push(format!(
                "it did not run: {}",
                why.lines().next().unwrap_or_default()
            ));
            return verdict;
        }
        GatedRun::Measured {
            scene_renders,
            redeclared_on_most_frames,
            gpu_shared_with,
        } => (scene_renders, redeclared_on_most_frames, gpu_shared_with),
    };
    verdict.gpu_shared = !shared_with.is_empty();
    for baseline in baselines {
        if let Some(of_the_project) = baseline.stress_projects.get(stress_project) {
            verdict.against.push(compared_with(
                baseline,
                &of_the_project.scene_renders,
                scene_renders,
                shared_with,
                gated_on,
            ));
        } else {
            verdict.against.push(BaselineComparison {
                baseline: baseline.label.clone(),
                standing: Standing::NoBaseline,
                notes: Vec::new(),
                metrics: Vec::new(),
            });
        }
    }
    verdict.standing = verdict
        .against
        .iter()
        .map(|comparison| comparison.standing)
        .max()
        .unwrap_or(Standing::NoBaseline);
    for (index, redeclared) in redeclared.iter().enumerate() {
        if *redeclared == Some(true) {
            verdict.standing = Standing::Fail;
            verdict.notes.push(format!(
                "Scene Render {} declared its frame program again on most of its frames",
                index + 1
            ));
        }
    }
    verdict
}

/// `scene_renders`, ranked, against `baseline`'s, `of_the_baseline`: each gated metric each
/// holds, rank by rank.
fn compared_with(
    baseline: &Baseline,
    of_the_baseline: &[GatedMetrics],
    scene_renders: &[GatedMetrics],
    shared_with: &[String],
    gated_on: GatedOn<'_>,
) -> BaselineComparison {
    let mut notes = Vec::new();
    if of_the_baseline.len() != scene_renders.len() {
        notes.push(format!(
            "it drew with {} Scene Render(s) and the baseline holds {}",
            scene_renders.len(),
            of_the_baseline.len()
        ));
    }
    let mut metrics = Vec::new();
    let of_the_baseline = ranked(of_the_baseline);
    let scene_renders = ranked(scene_renders);
    for (index, (measured, base)) in scene_renders.iter().zip(&of_the_baseline).enumerate() {
        for tolerance in TOLERANCES
            .iter()
            .filter(|tolerance| tolerance.metric.is_gated_at(index + 1))
        {
            let (Some(measured), Some(base)) =
                (tolerance.metric.of(measured), tolerance.metric.of(base))
            else {
                continue;
            };
            metrics.push(MetricComparison {
                rank: index + 1,
                metric: tolerance.metric,
                measured,
                baseline: base,
                limit: tolerance.limit(base),
                within: tolerance.within(measured, base),
            });
        }
    }
    let past_a_limit = metrics.iter().any(|comparison| !comparison.within);
    let mut unlike = Vec::new();
    if gated_on.build_profile != Some(RuntimeUnitBuildProfile::Release) {
        unlike.push("the unit measured was not built for release".to_owned());
    }
    if let (Some(driver), Some(baseline_driver)) = (gated_on.driver, baseline.driver.as_deref())
        && driver != baseline_driver
    {
        unlike.push(format!(
            "the driver is {driver} and the baseline was taken on {baseline_driver}; take the \
             baseline again on this driver"
        ));
    }
    if !shared_with.is_empty() && !baseline.gpu_shared {
        unlike.push(format!(
            "the GPU was shared, with {}, and the baseline was taken on an idle GPU",
            shared_with.join(", ")
        ));
    }
    let not_built_for_release = gated_on.build_profile != Some(RuntimeUnitBuildProfile::Release);
    let standing = if (past_a_limit && !unlike.is_empty()) || not_built_for_release {
        Standing::Inconclusive
    } else if past_a_limit {
        Standing::Fail
    } else {
        Standing::Pass
    };
    if standing == Standing::Inconclusive {
        notes.extend(unlike);
    }
    BaselineComparison {
        baseline: baseline.label.clone(),
        standing,
        notes,
        metrics,
    }
}

/// Each stress project's verdict.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Verdict {
    pub stress_projects: Vec<StressProjectVerdict>,
}

impl Verdict {
    /// The stress projects that fail the gate, by name.
    pub fn failing(&self) -> Vec<&str> {
        self.stress_projects
            .iter()
            .filter(|verdict| verdict.fails_the_gate())
            .map(|verdict| verdict.stress_project.as_str())
            .collect()
    }

    /// The verdict as Markdown: a row a stress project with its standing against each baseline,
    /// then each metric past its limit and each note.
    pub fn markdown(&self, baselines: &[Baseline]) -> String {
        let mut lines = vec![
            "### Speed gate".to_owned(),
            String::new(),
            match self.failing().as_slice() {
                [] => "No gated stress project is slower than a baseline past its tolerance."
                    .to_owned(),
                failing => format!("**Failing:** {}.", failing.join(", ")),
            },
            String::new(),
        ];
        for baseline in baselines {
            lines.push(format!(
                "- **{}**: {} at {}, {} run(s), driver {}{}. {}",
                baseline.label,
                baseline
                    .captured_on
                    .as_deref()
                    .unwrap_or("an unrecorded date"),
                baseline.captured_at_commit.as_deref().map_or_else(
                    || "an unrecorded commit".to_owned(),
                    |commit| format!("`{commit}`")
                ),
                baseline.runs,
                baseline.driver.as_deref().unwrap_or("unrecorded"),
                if baseline.gpu_shared {
                    ", on a shared GPU"
                } else {
                    ""
                },
                baseline.reason
            ));
        }
        let mut header = "| stress project | runs | verdict |".to_owned();
        let mut rule = "|---|---|---|".to_owned();
        for baseline in baselines {
            header.push_str(&format!(" against {} |", baseline.label));
            rule.push_str("---|");
        }
        lines.extend([String::new(), header, rule]);
        let mut past_the_limits = Vec::new();
        let mut notes = Vec::new();
        for verdict in &self.stress_projects {
            let standing = match &verdict.report_only_until {
                Some(until) => format!("report only until {until} ({})", verdict.standing.name()),
                None if verdict.standing == Standing::Fail => "**fail**".to_owned(),
                None => verdict.standing.name().to_owned(),
            };
            let mut row = format!(
                "| {} | {} | {standing} |",
                verdict.stress_project, verdict.runs
            );
            for comparison in &verdict.against {
                row.push_str(&format!(" {} |", comparison.standing.name()));
            }
            lines.push(row);
            for note in &verdict.notes {
                notes.push(format!("- {}: {note}", verdict.stress_project));
            }
            for comparison in &verdict.against {
                for note in &comparison.notes {
                    notes.push(format!(
                        "- {} against {}: {note}",
                        verdict.stress_project, comparison.baseline
                    ));
                }
                for metric in comparison.metrics.iter().filter(|metric| !metric.within) {
                    past_the_limits.push(format!(
                        "| {} | {} | {} | {} | {:.2} | {:.2} | {:.2} |",
                        verdict.stress_project,
                        metric.rank,
                        comparison.baseline,
                        metric.metric.name(),
                        metric.measured,
                        metric.baseline,
                        metric.limit
                    ));
                }
            }
        }
        if !past_the_limits.is_empty() {
            lines.extend([
                String::new(),
                "Past their limits:".to_owned(),
                String::new(),
                "| stress project | Scene Render's rank | baseline | metric | measured | baseline | limit |"
                    .to_owned(),
                "|---|---|---|---|---|---|---|".to_owned(),
            ]);
            lines.extend(past_the_limits);
        }
        if !notes.is_empty() {
            lines.push(String::new());
            lines.extend(notes);
        }
        lines.extend([
            String::new(),
            format!(
                "Gated, each the median over a stress project's runs, against each baseline: {}. \
                 A Scene Render that declares its frame program again on more than half its \
                 frames fails whatever its timings. A project's Scene Renders are compared rank by \
                 rank on each metric, the least with the least; the CPU wait only at the least, \
                 as the others also wait on another Scene Render's GPU work. A gated failure is run twice \
                 more and read as the median of its runs.",
                TOLERANCES
                    .iter()
                    .map(Tolerance::describe)
                    .collect::<Vec<_>>()
                    .join("; ")
            ),
        ]);
        lines.join("\n") + "\n"
    }
}

#[cfg(test)]
mod tests;
