// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The run of each stress project and the speed gate over it: each stress project run as many
//! times as asked, and once unpaced when asked; then, against the baselines, each gated failure
//! run again and read as the median of its runs.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::Result;

use super::baseline::Baseline;
use super::measurement::StressProjectMeasurement;
use super::pacing::StressPacing;
use super::results::{StressBenchmarkResults, StressProjectOutcome};
use super::stress_set::StressSet;
use super::verdict::{
    GatedRuns, MeasuredOnForTheGate, StressProjectVerdict, Verdict, verdict_of,
    verdict_of_a_stress_project_this_checkout_lacks,
};
use super::{RESULTS_FILE_NAME, write_the_results, write_to};

/// How many times each stress project runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct StressBenchmarkRunPlan {
    /// Paced runs of each stress project.
    pub(super) runs: usize,
    /// Whether each stress project also runs once unpaced.
    pub(super) unpaced: bool,
    /// The runs added to a gated stress project that fails or is inconclusive on a shared GPU.
    pub(super) reruns_of_a_gated_failure: usize,
}

/// Where one run of `stress_project` writes its project, logs and measurement: its first paced
/// run under its own name, a later one under its name and number, an unpaced one apart.
pub(super) fn out_of_a_run(
    out_root: &Path,
    stress_project: &str,
    pacing: StressPacing,
    run: usize,
) -> PathBuf {
    match (pacing, run) {
        (StressPacing::Unpaced, _) => out_root.join(format!("{stress_project}-unpaced")),
        (StressPacing::Paced, 1) => out_root.join(stress_project),
        (StressPacing::Paced, run) => out_root.join(format!("{stress_project}-run-{run}")),
    }
}

/// One run of `stress_project` with `run_one` into `out`, as its outcome; written beside its
/// project when it measured.
fn one_run(
    stress_project: &str,
    out: &Path,
    pacing: StressPacing,
    run_one: &mut impl FnMut(&str, &Path, StressPacing) -> Result<StressProjectMeasurement>,
) -> Result<StressProjectOutcome> {
    Ok(match run_one(stress_project, out, pacing) {
        Ok(measurement) => {
            println!("{}", measurement.report());
            std::fs::create_dir_all(out)?;
            write_to(
                &out.join(RESULTS_FILE_NAME),
                serde_json::to_string_pretty(&measurement)? + "\n",
            )?;
            StressProjectOutcome::Measured(measurement)
        }
        Err(failure) => {
            eprintln!("the stress project {stress_project} failed: {failure:#}");
            StressProjectOutcome::Failed {
                why: format!("{failure:#}"),
            }
        }
    })
}

/// Run each of `stress_projects` as `plan` asks with `run_one`, each gated one also unpaced when
/// asked as `stress_set` says, each run's out directory under `out_root`, into `results`,
/// writing them under `out_root` as each run ends, so a run cut short keeps what it measured; a
/// stress project that fails is reported beside the others, which still run.
pub(super) fn run_each_stress_project(
    stress_projects: &[String],
    out_root: &Path,
    results: &mut StressBenchmarkResults,
    plan: StressBenchmarkRunPlan,
    stress_set: &StressSet,
    mut run_one: impl FnMut(&str, &Path, StressPacing) -> Result<StressProjectMeasurement>,
) -> Result<()> {
    for stress_project in stress_projects {
        for run in 1..=plan.runs.max(1) {
            let out = out_of_a_run(out_root, stress_project, StressPacing::Paced, run);
            let outcome = one_run(stress_project, &out, StressPacing::Paced, &mut run_one)?;
            let failed = matches!(outcome, StressProjectOutcome::Failed { .. });
            if let StressProjectOutcome::Measured(measurement) = &outcome
                && results.measured_on.device.is_none()
            {
                results.measured_on.device.clone_from(&measurement.device);
            }
            if run == 1 {
                results
                    .stress_projects
                    .insert(stress_project.clone(), outcome);
            } else {
                results
                    .more_runs
                    .entry(stress_project.clone())
                    .or_default()
                    .push(outcome);
            }
            write_the_results(out_root, results, &[])?;
            // A failed run fails a gated stress project whatever the others measure.
            if failed && stress_set.report_only_until(stress_project).is_none() {
                break;
            }
        }
        // A stress project held from the gate, or whose unpaced run is left out, may not draw
        // on a stepped clock at all.
        if plan.unpaced && stress_set.runs_unpaced(stress_project) {
            let out = out_of_a_run(out_root, stress_project, StressPacing::Unpaced, 1);
            let outcome = one_run(stress_project, &out, StressPacing::Unpaced, &mut run_one)?;
            results.unpaced.insert(stress_project.clone(), outcome);
            write_the_results(out_root, results, &[])?;
        }
    }
    Ok(())
}

/// The verdict of every stress project `results` holds, each read as the median of its runs,
/// against `baselines`, and of each stress project `baselines` or `stress_set` names that is
/// not among `stress_projects_of_this_checkout`.
pub(super) fn the_verdict(
    results: &StressBenchmarkResults,
    baselines: &[Baseline],
    stress_set: &StressSet,
    stress_projects_of_this_checkout: &[String],
) -> Verdict {
    let measured_on = MeasuredOnForTheGate {
        build_profile: results.measured_on.build_profile,
        driver: results.measured_on.driver.as_deref(),
    };
    let mut stress_projects: Vec<StressProjectVerdict> = results
        .stress_projects
        .keys()
        .map(|stress_project| {
            verdict_of(
                stress_project,
                &GatedRuns::of(&results.every_run_of(stress_project)),
                stress_set.report_only_until(stress_project),
                baselines,
                measured_on,
            )
        })
        .collect();
    let named_by_the_base: BTreeSet<&str> = baselines
        .iter()
        .flat_map(|baseline| baseline.stress_projects.keys())
        .chain(stress_set.stress_projects.keys())
        .map(String::as_str)
        .collect();
    stress_projects.extend(
        named_by_the_base
            .into_iter()
            .filter(|named| {
                !stress_projects_of_this_checkout
                    .iter()
                    .any(|stress_project| stress_project == named)
            })
            .map(verdict_of_a_stress_project_this_checkout_lacks),
    );
    Verdict { stress_projects }
}

/// Compare `results` with `baselines`, and run each gated stress project that fails, or is
/// inconclusive on a shared GPU, `plan.reruns_of_a_gated_failure` more times with `run_one`
/// before reading it as the median of its runs; the verdict is kept in `results` and written
/// under `out_root`.
pub(super) fn gate_against_the_baselines(
    results: &mut StressBenchmarkResults,
    baselines: &[Baseline],
    stress_set: &StressSet,
    plan: StressBenchmarkRunPlan,
    stress_projects_of_this_checkout: &[String],
    out_root: &Path,
    mut run_one: impl FnMut(&str, &Path, StressPacing) -> Result<StressProjectMeasurement>,
) -> Result<()> {
    let first = the_verdict(
        results,
        baselines,
        stress_set,
        stress_projects_of_this_checkout,
    );
    let worth_running_again: Vec<String> = first
        .stress_projects
        .iter()
        .filter(|verdict| verdict.is_worth_running_again())
        .map(|verdict| verdict.stress_project.clone())
        .collect();
    results.verdict = Some(first);
    write_the_results(out_root, results, baselines)?;
    for stress_project in worth_running_again {
        for _ in 0..plan.reruns_of_a_gated_failure {
            let run = results.every_run_of(&stress_project).len() + 1;
            println!("{stress_project}: running it again, run {run}, as it failed the gate");
            let out = out_of_a_run(out_root, &stress_project, StressPacing::Paced, run);
            let outcome = one_run(&stress_project, &out, StressPacing::Paced, &mut run_one)?;
            let failed = matches!(outcome, StressProjectOutcome::Failed { .. });
            results
                .more_runs
                .entry(stress_project.clone())
                .or_default()
                .push(outcome);
            // The verdict written beside the run counts it, so a job cut short after it
            // publishes a standing that agrees with the runs it holds.
            results.verdict = Some(the_verdict(
                results,
                baselines,
                stress_set,
                stress_projects_of_this_checkout,
            ));
            write_the_results(out_root, results, baselines)?;
            // A failed run decides the standing; another run cannot change it.
            if failed {
                break;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
