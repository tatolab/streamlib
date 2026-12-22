// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The speed gate: each stress project's gated metrics compared with each committed baseline
//! within a stated tolerance, and its frame program checked for being declared again on most
//! frames. A measurement taken while another process computed on the GPU is never a fail against
//! a baseline taken on an idle GPU: it is inconclusive, to be run again.

use serde::Serialize;
use streamlib_runtime_client_contract::local_api_wire_contract::ProjectBeat;

use super::baseline::Baseline;
use super::measurement::{FrameProgramEpochs, StressProjectMeasurement};
use super::pacing::StressPacing;
use super::results::StressProjectOutcome;
use super::speed_gate_metric::{
    GatedMetrics, SpeedGateMetric, SpeedGateMetricTolerance, median, ranked,
};
use crate::build_runtime::RuntimeUnitBuildProfile;

/// Whether a Scene Render declared its frame program again on more than half its frames: a
/// program that is never retained, whatever the timings say. `None` when no record names an
/// epoch, which passes.
pub fn redeclared_on_most_frames(frame_program: Option<&FrameProgramEpochs>) -> Option<bool> {
    frame_program.map(|epochs| epochs.rises * 2 > epochs.frames)
}

/// The idle runs a regression must be read from when some run was on a shared GPU.
const MOST_IDLE_RUNS_TO_JUDGE_BESIDE_SHARED_ONES: usize = 2;

/// How far a run's window may be from its baseline's and still count the same frames.
const WINDOW_DIFFERENCE_AT_MOST: f64 = 0.01;

/// The beat of the runs the gate compares: the paced runs, on their staged project's beat.
const THE_BEAT_OF_THE_RUNS_GATED: ProjectBeat = StressPacing::Paced.beat();

/// What the gate reads of a stress project's runs.
#[derive(Debug, Clone, PartialEq)]
pub struct GatedRuns {
    /// The Scene Renders' gated metrics, ranked: each metric's median over the runs on an idle
    /// GPU, or over every measured run when none was. Empty when no run measured.
    pub scene_renders: Vec<GatedMetrics>,
    /// Whether the Scene Render that declared its frame program again most, the next most and
    /// so on, did so on most frames in most of the runs read, whatever place each drew at;
    /// `None` when its records name no epoch.
    pub redeclared_on_most_frames: Vec<Option<bool>>,
    /// Each other process seen computing on the GPU, over every run.
    pub gpu_shared_with: Vec<String>,
    /// The measured runs on an idle GPU, and those on a GPU another process computed on.
    pub idle_runs: usize,
    pub shared_runs: usize,
    /// Why each run that did not measure failed, by its first line.
    pub failures: Vec<String>,
    /// The median of the measured runs' windows.
    pub measured_seconds: Option<f64>,
}

impl GatedRuns {
    /// What the gate reads of `measured`, a stress project's measured runs, beside the
    /// `failures` of its runs that did not measure.
    pub fn of_measurements(measured: &[&StressProjectMeasurement], failures: Vec<String>) -> Self {
        let on_an_idle_gpu: Vec<&StressProjectMeasurement> = measured
            .iter()
            .copied()
            .filter(|run| run.gpu_shared_with.is_empty())
            .collect();
        let idle_runs = on_an_idle_gpu.len();
        let read = if on_an_idle_gpu.is_empty() {
            measured.to_vec()
        } else {
            on_an_idle_gpu
        };
        let renders = read
            .iter()
            .map(|run| run.scene_renders.len())
            .min()
            .unwrap_or_default();
        let ranked_runs: Vec<Vec<GatedMetrics>> = read
            .iter()
            .map(|run| {
                ranked(
                    &run.scene_renders
                        .iter()
                        .map(GatedMetrics::of)
                        .collect::<Vec<_>>(),
                )
            })
            .collect();
        let scene_renders = (0..renders)
            .filter_map(|rank| {
                GatedMetrics::median_of(
                    &ranked_runs.iter().map(|run| run[rank]).collect::<Vec<_>>(),
                )
            })
            .collect();
        // Each run's Scene Renders are read most redeclaring first, not by the place each drew
        // at: their first draws race, so a render's place can differ between runs, and a vote
        // place by place would split one that always redeclares across two places.
        // Every measured run votes, also one on a shared GPU: sharing the GPU waives a run's
        // timing, never what its frame program did.
        let redeclared_runs: Vec<Vec<Option<bool>>> = measured
            .iter()
            .map(|run| {
                let mut redeclared: Vec<Option<bool>> = run
                    .scene_renders
                    .iter()
                    .map(|render| redeclared_on_most_frames(render.frame_program.as_ref()))
                    .collect();
                redeclared.sort_by_key(|redeclared| match redeclared {
                    Some(true) => 0,
                    Some(false) => 1,
                    None => 2,
                });
                redeclared
            })
            .collect();
        let redeclared_on_most_frames = (0..renders)
            .map(|nth_most| {
                let named: Vec<bool> = redeclared_runs
                    .iter()
                    .filter_map(|run| run[nth_most])
                    .collect();
                (!named.is_empty()).then(|| {
                    named.iter().filter(|redeclared| **redeclared).count() * 2 > named.len()
                })
            })
            .collect();
        let mut gpu_shared_with: Vec<String> = measured
            .iter()
            .flat_map(|run| run.gpu_shared_with.iter().cloned())
            .collect();
        gpu_shared_with.sort();
        gpu_shared_with.dedup();
        Self {
            scene_renders,
            redeclared_on_most_frames,
            gpu_shared_with,
            idle_runs,
            shared_runs: measured.len() - idle_runs,
            failures,
            measured_seconds: median(read.iter().map(|run| run.measured_seconds).collect()),
        }
    }

    /// What the gate reads of a stress project's `runs`.
    pub fn of(runs: &[&StressProjectOutcome]) -> Self {
        let mut measured = Vec::new();
        let mut failures = Vec::new();
        for run in runs {
            match run {
                StressProjectOutcome::Measured(measurement) => measured.push(measurement),
                StressProjectOutcome::Failed { why } => {
                    failures.push(why.lines().next().unwrap_or_default().to_owned());
                }
            }
        }
        Self::of_measurements(&measured, failures)
    }

    /// How many runs it was read from.
    pub fn runs(&self) -> usize {
        self.idle_runs + self.shared_runs + self.failures.len()
    }

    /// Whether the runs read are too few on an idle GPU to judge a regression by: another
    /// process computed on the GPU during some run, and fewer than two ran on an idle one.
    fn judged_on_a_shared_gpu(&self) -> bool {
        self.shared_runs > 0 && self.idle_runs < MOST_IDLE_RUNS_TO_JUDGE_BESIDE_SHARED_ONES
    }
}

/// Where a stress project stands against the baselines. The variants are declared from least to
/// most severe, and a stress project stands at the most severe of its comparisons, so their
/// order is the order of the derived `Ord`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StressProjectStandingAgainstBaselines {
    /// No baseline holds it.
    NoBaseline,
    Pass,
    /// It could not be compared like for like, as another process computed on the GPU, the
    /// driver differs from the baseline's, or the unit was not built for release.
    Inconclusive,
    Fail,
}

impl StressProjectStandingAgainstBaselines {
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
    pub metric: SpeedGateMetric,
    pub measured: f64,
    pub baseline: f64,
    pub limit: f64,
    pub within: bool,
}

/// A stress project against one baseline.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BaselineComparison {
    pub baseline: String,
    pub standing: StressProjectStandingAgainstBaselines,
    pub notes: Vec<String>,
    pub metrics: Vec<MetricComparison>,
}

/// Where one stress project stands against every baseline.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StressProjectVerdict {
    pub stress_project: String,
    pub standing: StressProjectStandingAgainstBaselines,
    /// The issue the stress project is reported, not gated, until; its standing never fails the
    /// gate.
    pub report_only_until: Option<String>,
    /// Whether its measurement was taken while another process computed on the GPU.
    pub gpu_shared: bool,
    pub runs: usize,
    /// How many of its runs failed; any fails a gated stress project.
    pub failed_runs: usize,
    pub notes: Vec<String>,
    pub against: Vec<BaselineComparison>,
}

impl StressProjectVerdict {
    /// Whether the stress project fails the gate.
    pub fn fails_the_gate(&self) -> bool {
        self.report_only_until.is_none()
            && self.standing == StressProjectStandingAgainstBaselines::Fail
    }

    /// Whether running it again could change its standing: a gated fail on its metrics, or a
    /// gated inconclusive measurement taken on a shared GPU; never one with a failed run, which
    /// fails whatever another run measures.
    pub fn is_worth_running_again(&self) -> bool {
        self.report_only_until.is_none()
            && self.failed_runs == 0
            && (self.standing == StressProjectStandingAgainstBaselines::Fail
                || (self.standing == StressProjectStandingAgainstBaselines::Inconclusive
                    && self.gpu_shared))
    }
}

/// The verdict of `stress_project`, which the base's baselines or stress set name and this
/// checkout has no stress project of: inconclusive, as its removal or rename may be meant, and
/// named, so it never drops out of the gate unseen.
pub fn verdict_of_a_stress_project_this_checkout_lacks(
    stress_project: &str,
) -> StressProjectVerdict {
    StressProjectVerdict {
        stress_project: stress_project.to_owned(),
        standing: StressProjectStandingAgainstBaselines::Inconclusive,
        report_only_until: None,
        gpu_shared: false,
        runs: 0,
        failed_runs: 0,
        notes: vec![
            "a baseline or the stress set names it, and this checkout has no stress project of \
             that name"
                .to_owned(),
        ],
        against: Vec::new(),
    }
}

/// What the gate's verdict is measured on, as far as it decides whether a comparison is like
/// for like.
#[derive(Debug, Clone, Copy)]
pub struct MeasuredOnForTheGate<'a> {
    pub build_profile: Option<RuntimeUnitBuildProfile>,
    pub driver: Option<&'a str>,
}

/// Where `stress_project`, read from its `runs`, stands against each of `baselines`, reported
/// only until `report_only_until` when that names an issue.
pub fn verdict_of(
    stress_project: &str,
    runs: &GatedRuns,
    report_only_until: Option<&str>,
    baselines: &[Baseline],
    measured_on: MeasuredOnForTheGate<'_>,
) -> StressProjectVerdict {
    let mut verdict = StressProjectVerdict {
        stress_project: stress_project.to_owned(),
        standing: StressProjectStandingAgainstBaselines::NoBaseline,
        report_only_until: report_only_until.map(str::to_owned),
        gpu_shared: false,
        runs: runs.runs(),
        failed_runs: runs.failures.len(),
        notes: Vec::new(),
        against: Vec::new(),
    };
    if runs.scene_renders.is_empty() {
        verdict.standing = StressProjectStandingAgainstBaselines::Fail;
        verdict.notes.push(format!(
            "it did not run: {}",
            runs.failures.last().map_or("", String::as_str)
        ));
        return verdict;
    }
    let redeclared = &runs.redeclared_on_most_frames;
    if !runs.failures.is_empty() {
        verdict.notes.push(format!(
            "{} of its {} runs failed: {}",
            runs.failures.len(),
            runs.runs(),
            runs.failures.join("; ")
        ));
    }
    verdict.gpu_shared = runs.judged_on_a_shared_gpu();
    let not_built_for_release = measured_on.build_profile != Some(RuntimeUnitBuildProfile::Release);
    for baseline in baselines {
        if let Some(of_the_project) = baseline.stress_projects.get(stress_project) {
            verdict.against.push(compared_with(
                baseline,
                stress_project,
                &of_the_project.scene_renders,
                runs,
                ComparedOn {
                    driver: measured_on.driver,
                    not_built_for_release,
                },
            ));
        } else {
            verdict.against.push(BaselineComparison {
                baseline: baseline.label.clone(),
                standing: StressProjectStandingAgainstBaselines::NoBaseline,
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
        .unwrap_or(StressProjectStandingAgainstBaselines::NoBaseline);
    if !runs.failures.is_empty() {
        verdict.standing = StressProjectStandingAgainstBaselines::Fail;
    }
    let redeclaring = redeclared
        .iter()
        .filter(|redeclared| **redeclared == Some(true))
        .count();
    if redeclaring > 0 {
        verdict.standing = StressProjectStandingAgainstBaselines::Fail;
        verdict.notes.push(format!(
            "{redeclaring} of its {} Scene Render(s) declared its frame program again on most of \
             its frames",
            redeclared.len()
        ));
    }
    verdict
}

/// What a comparison is measured on, as far as it decides whether it is like for like.
#[derive(Clone, Copy)]
struct ComparedOn<'a> {
    driver: Option<&'a str>,
    not_built_for_release: bool,
}

/// The Scene Renders of `runs`, ranked as they are read, against `baseline`'s of
/// `stress_project`, `of_the_baseline`: each gated metric each holds, rank by rank.
fn compared_with(
    baseline: &Baseline,
    stress_project: &str,
    of_the_baseline: &[GatedMetrics],
    runs: &GatedRuns,
    compared_on: ComparedOn<'_>,
) -> BaselineComparison {
    let scene_renders = &runs.scene_renders;
    let mut notes = Vec::new();
    if of_the_baseline.len() != scene_renders.len() {
        notes.push(format!(
            "it drew with {} Scene Render(s) and the baseline holds {}",
            scene_renders.len(),
            of_the_baseline.len()
        ));
    }
    let mut held_by_the_baseline_alone = Vec::new();
    let cpu_wait_compared = baseline.why_its_cpu_wait_is_not_compared().is_none();
    let mut metrics = Vec::new();
    let of_the_baseline = ranked(of_the_baseline);
    for (index, (measured, baseline_metrics)) in
        scene_renders.iter().zip(&of_the_baseline).enumerate()
    {
        for tolerance in SpeedGateMetric::ALL
            .map(|metric| metric.tolerance(THE_BEAT_OF_THE_RUNS_GATED))
            .iter()
            .filter(|tolerance| tolerance.metric.is_gated_at(index + 1))
            .filter(|tolerance| cpu_wait_compared || !tolerance.metric.is_of_the_cpu_wait())
        {
            let (Some(baseline_value), Some(limit)) = (
                tolerance.metric.of(baseline_metrics),
                tolerance.limit(baseline_metrics),
            ) else {
                continue;
            };
            let Some(measured) = tolerance.metric.of(measured) else {
                if !held_by_the_baseline_alone.contains(&tolerance.metric) {
                    held_by_the_baseline_alone.push(tolerance.metric);
                }
                continue;
            };
            metrics.push(MetricComparison {
                rank: index + 1,
                metric: tolerance.metric,
                measured,
                baseline: baseline_value,
                limit,
                within: tolerance.within(measured, limit),
            });
        }
    }
    notes.extend(held_by_the_baseline_alone.iter().map(|metric| {
        format!(
            "the baseline holds its {} and the run measured none, so it is not compared",
            metric.name()
        )
    }));
    let past_a_limit = metrics.iter().any(|comparison| !comparison.within);
    let mut unlike = Vec::new();
    if compared_on.not_built_for_release {
        unlike.push("the unit measured was not built for release".to_owned());
    }
    if let (Some(driver), Some(baseline_driver)) = (compared_on.driver, baseline.driver.as_deref())
        && driver != baseline_driver
    {
        unlike.push(format!(
            "the driver is {driver} and the baseline was taken on {baseline_driver}; take the \
             baseline again on this driver"
        ));
    }
    let other_window = runs.measured_seconds.filter(|measured_seconds| {
        (measured_seconds - baseline.measured_seconds).abs()
            > baseline.measured_seconds * WINDOW_DIFFERENCE_AT_MOST
    });
    if let Some(measured_seconds) = other_window {
        unlike.push(format!(
            "it was measured over {measured_seconds:.1} s and the baseline over {:.1} s, so \
             their frames count different windows",
            baseline.measured_seconds
        ));
    }
    if runs.judged_on_a_shared_gpu() && !baseline.stress_project_was_on_a_shared_gpu(stress_project)
    {
        unlike.push(format!(
            "the GPU was shared, with {}, and the baseline was taken on an idle GPU",
            runs.gpu_shared_with.join(", ")
        ));
    }
    let standing = if (past_a_limit && !unlike.is_empty())
        || compared_on.not_built_for_release
        || other_window.is_some()
    {
        StressProjectStandingAgainstBaselines::Inconclusive
    } else if past_a_limit {
        StressProjectStandingAgainstBaselines::Fail
    } else {
        StressProjectStandingAgainstBaselines::Pass
    };
    if standing == StressProjectStandingAgainstBaselines::Inconclusive {
        notes.extend(unlike);
    }
    BaselineComparison {
        baseline: baseline.label.clone(),
        standing,
        notes,
        metrics,
    }
}

/// How the verdict's text starts the line naming the gated stress projects it could not judge;
/// the rig's workflow looks for it to warn.
pub const INCONCLUSIVE_HEADLINE: &str = "**Inconclusive, run again:**";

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

    /// The gated stress projects that could not be judged like for like, by name.
    pub fn inconclusive(&self) -> Vec<&str> {
        self.stress_projects
            .iter()
            .filter(|verdict| {
                verdict.report_only_until.is_none()
                    && verdict.standing == StressProjectStandingAgainstBaselines::Inconclusive
            })
            .map(|verdict| verdict.stress_project.as_str())
            .collect()
    }

    /// The verdict as Markdown: a row a stress project with its standing against each baseline,
    /// then each metric past its limit and each note.
    pub fn markdown(&self, baselines: &[Baseline]) -> String {
        let mut lines = vec!["### Speed gate".to_owned(), String::new()];
        let (failing, inconclusive) = (self.failing(), self.inconclusive());
        if !failing.is_empty() {
            lines.push(format!("**Failing:** {}.", failing.join(", ")));
        }
        if !inconclusive.is_empty() {
            lines.push(format!(
                "{INCONCLUSIVE_HEADLINE} {}.",
                inconclusive.join(", ")
            ));
        }
        if failing.is_empty() && inconclusive.is_empty() {
            lines.push(
                "No gated stress project is slower than a baseline past its tolerance.".to_owned(),
            );
        }
        lines.push(String::new());
        for baseline in baselines {
            lines.push(format!(
                "- **{}**: {} at {}, {} run(s), driver {}{}. {}{}",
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
                baseline.reason,
                baseline
                    .why_its_cpu_wait_is_not_compared()
                    .map_or_else(String::new, |why| format!(" {why}."))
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
                None if verdict.standing == StressProjectStandingAgainstBaselines::Fail => {
                    "**fail**".to_owned()
                }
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
                 as the others also wait on another Scene Render's GPU work. A gated stress project past a \
                 limit is run twice more and read as the median of its runs; one with a failed \
                 run fails, and is not run again.",
                SpeedGateMetric::ALL
                    .map(|metric| metric.tolerance(THE_BEAT_OF_THE_RUNS_GATED))
                    .iter()
                    .map(SpeedGateMetricTolerance::describe)
                    .collect::<Vec<_>>()
                    .join("; ")
            ),
        ]);
        lines.join("\n") + "\n"
    }
}

#[cfg(test)]
mod tests;
