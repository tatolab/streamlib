// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! `cargo xtask stress-benchmark` — how hard a stress project pushes the engine on this machine.
//!
//! A stress project is a comp document in `tests/project-on-runtime/stress-projects`. The command
//! stages it as a project beside the virtual set's scene, runs it on the runtime unit under a
//! machine root of its own, and once every Scene Render in it has drawn and the warm-up has
//! passed, records the project over the measured window and reads each frame from the recording.
//! It prints, and writes as `stress-benchmark.json`, each Scene Render's frame period (median,
//! 99th percentile and worst), the gaps longer than 1.5 times its interval, its CPU wait on the
//! GPU per frame, and, for the project, the GPU's busy share and the frames in flight. The run's
//! results, each stress project's beside the commit, build profile, device and driver they were
//! measured on, go to `stress-benchmark.json` under `--out`, and as a Markdown table to
//! `stress-benchmark.md`; a stress project that fails is reported there and the others still run.

pub mod baseline;
pub mod first_frames;
mod gate;
pub mod gpu_sharing;
pub mod inference_overlap;
pub mod measurement;
mod own_runtime;
pub mod pacing;
mod recorded_window;
pub mod records;
pub mod results;
pub mod speed_gate_metric;
pub mod staging;
pub mod stress_set;
pub mod ticks_of_the_beat;
pub mod verdict;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use crate::build_runtime::RuntimeUnitBuildProfile;
use anyhow::{Context, Result, bail};
use clap::Args;

use self::baseline::{Baseline, BaselineCapture};
use self::first_frames::{
    FirstFramesPass, FirstFramesWait, LOG_RECORDS_QUOTED, after_the_pass, quoted_log, with_the_log,
};
use self::gate::{StressBenchmarkRunPlan, gate_against_the_baselines, run_each_stress_project};
use self::gpu_sharing::GpuSharingWatch;
use self::inference_overlap::{NodePlaces, chrome_trace, inferences_of_the_window};
use self::measurement::{StressProjectMeasurement, each_frame_table};
use self::own_runtime::{
    NodeNotReady, ProjectState, RuntimeUnderItsOwnRoot, TATOLAB, TATOLABD,
    refuse_a_unit_that_would_take_the_machine_s_runtime, runtime_executable,
};
use self::pacing::StressPacing;
use self::recorded_window::SavedRecordingOfTheWindow;
use self::records::frame_program_ticks::TRACING_FILTER_ADMITTING_FRAME_PROGRAM_TICKS;
use self::records::model_form::{ModelFormRecord, each_model_s_form_at};
use self::records::{FrameRecord, InferenceRecord, MeasuredWindow, records_in};
use self::results::{MeasuredOn, StressBenchmarkResults, StressProjectOutcome, driver_version_in};
use self::staging::{StressSources, package_build_root, stage_the_stress_project};
use self::stress_set::{STRESS_SET_PATH, StressSet};
use self::ticks_of_the_beat::{FrameProgramTickRecords, TicksOfTheBeatReading};
use streamlib_runtime_client_contract::runtime_log_file_paths::{
    rotated_runtime_log_segment_path, rotated_runtime_log_segment_sequences_on_disk,
};

/// Where the stress projects' comp documents are, from the repository root.
pub const STRESS_PROJECTS_DIRECTORY: &str = "tests/project-on-runtime/stress-projects";

#[derive(Args)]
pub struct StressBenchmarkArguments {
    /// The stress projects to run, each by its comp document's name in
    /// `tests/project-on-runtime/stress-projects` (`virtual-set-1080p`), or `all`.
    #[arg(required = true)]
    stress_projects: Vec<String>,
    /// Seconds measured once the warm-up has passed.
    #[arg(long, default_value_t = 10.0)]
    seconds: f64,
    /// Seconds the project runs after every Scene Render's first frame before measuring, so
    /// shaders are built, the GPU is clocked up and the first frames' setup is left out; a
    /// stress project the stress set gives a warm-up of its own takes that one.
    #[arg(long, default_value_t = 20.0)]
    warm_up_seconds: f64,
    /// Seconds a project may take to open, sync its venv, build its packages, have every Scene
    /// Render draw and every node run, and finish what its nodes do in the background, before the
    /// stress project is given up.
    #[arg(long, default_value_t = 900.0)]
    first_frames_within_seconds: f64,
    /// The runtime unit, built with `cargo xtask build-runtime
    /// --machine-directories-under-a-test-root`; relative to the measured checkout.
    #[arg(long, default_value = "target/tatolab-runtime")]
    runtime_unit: PathBuf,
    /// Print each measured frame's split, as `frames.tsv` holds it, beside the summary.
    #[arg(long)]
    print_each_frame: bool,
    /// Also read, from each paced run, what each tick of the beat cost a project one node of which
    /// reads a slower node's frames: its queue submissions, whether it was held, and
    /// the claims on each of the slower node's frames. Every node is taken to be on the beat but
    /// those of the types the stress set names off it. The command fails when a claim does not
    /// hold, or the runtime's records cannot say. The engine logs each tick for it, so such a
    /// run's timings are not a baseline's.
    #[arg(long, conflicts_with_all = ["compare_against", "write_baseline"])]
    read_the_ticks_of_the_beat: bool,
    /// Also measure each run from the frames and inferences its nodes wrote to the project's log,
    /// to hold beside what the recording says; written as `stress-benchmark-from-the-log.json`
    /// in the run's directory.
    #[arg(long)]
    read_the_log_too: bool,
    /// Directory each stress project's project, runtime log, recording and `stress-benchmark.json` are
    /// written under.
    #[arg(long, default_value = "target/stress-benchmark")]
    out: PathBuf,
    /// Paced runs of each stress project; the gate and a written baseline read each metric's
    /// median over them.
    #[arg(long, default_value_t = 1)]
    runs: usize,
    /// Also run each stress project once on a clock stepped one frame interval at a time with no
    /// pace, and report the frames a second each Scene Render draws.
    #[arg(long)]
    unpaced: bool,
    /// Seconds an unpaced run is measured for, and warmed up for first.
    #[arg(long, default_value_t = 5.0)]
    unpaced_seconds: f64,
    #[arg(long, default_value_t = 10.0)]
    unpaced_warm_up_seconds: f64,
    /// Seconds an unpaced run may take to have every Scene Render draw, after the paced runs
    /// have synced the venv and built the packages it reuses.
    #[arg(long, default_value_t = 120.0)]
    unpaced_first_frames_within_seconds: f64,
    /// A baseline to gate against, as `rig-baseline-*.json`; give it once for each baseline.
    /// With one, the command fails only when a gated stress project fails the gate.
    #[arg(long)]
    compare_against: Vec<PathBuf>,
    /// The stress set naming what the gate holds back; this checkout's by default.
    #[arg(long)]
    stress_set: Option<PathBuf>,
    /// The runs added to a gated stress project that fails, or is inconclusive on a shared GPU.
    #[arg(long, default_value_t = 2)]
    reruns_of_a_gated_failure: usize,
    /// The checkout whose scene, packages, SDK and runtime unit are measured, with this
    /// checkout's stress projects; this checkout by default.
    #[arg(long)]
    checkout: Option<PathBuf>,
    /// Write the runs as a baseline to this path.
    #[arg(long, requires_all = ["baseline_label", "reason"])]
    write_baseline: Option<PathBuf>,
    /// What the written baseline stands for, as the gate names it.
    #[arg(long)]
    baseline_label: Option<String>,
    /// Why the baseline is written.
    #[arg(long)]
    reason: Option<String>,
}

pub fn run(arguments: StressBenchmarkArguments) -> Result<()> {
    let repository_root = crate::workspace_root()?;
    let durations = StressRunDurationsOfTheRun::of(&arguments)?;
    let sources = match &arguments.checkout {
        Some(checkout) => StressSources {
            stress_projects_checkout: repository_root.clone(),
            measured_checkout: std::fs::canonicalize(checkout)
                .with_context(|| format!("the checkout {}", checkout.display()))?,
        },
        None => StressSources::of_one_checkout(&repository_root),
    };
    let measured_checkout = sources.measured_checkout.clone();
    let every_one = every_stress_project(&repository_root)?;
    let stress_projects = the_stress_projects_named(&arguments.stress_projects, every_one.clone())?;
    let stress_set = StressSet::read(
        &arguments
            .stress_set
            .clone()
            .unwrap_or_else(|| repository_root.join(STRESS_SET_PATH)),
    )?;
    let baselines = arguments
        .compare_against
        .iter()
        .map(|path| Baseline::read(path))
        .collect::<Result<Vec<_>>>()?;
    let runtime_unit = measured_checkout.join(&arguments.runtime_unit);
    for executable in [TATOLABD, TATOLAB] {
        let path = runtime_executable(&runtime_unit, executable);
        anyhow::ensure!(
            path.is_file(),
            "{} is missing; build the unit with `cargo xtask build-runtime \
             --machine-directories-under-a-test-root`",
            path.display()
        );
    }
    refuse_a_unit_that_would_take_the_machine_s_runtime(&runtime_unit)?;
    let out_root = repository_root.join(&arguments.out);
    std::fs::create_dir_all(&out_root)
        .with_context(|| format!("creating {}", out_root.display()))?;
    let commit = the_checkout_s_commit(&measured_checkout);
    let mut package_builds = package_build_root(
        &measured_checkout,
        std::env::var_os("CARGO_TARGET_DIR"),
        &std::env::current_dir()?,
    );
    if measured_checkout != repository_root {
        // Each checkout's packages build apart, so one never takes another's library that cargo
        // counts as fresh.
        package_builds = package_builds.join(format!(
            "of-{}",
            commit.as_deref().unwrap_or("an-unknown-commit")
        ));
    }
    let mut results = StressBenchmarkResults::new(MeasuredOn {
        commit,
        uncommitted_changes: the_checkout_has_uncommitted_changes(&measured_checkout),
        build_profile: crate::build_runtime::build_profile_of_the_unit(&runtime_unit)?,
        device: None,
        driver: the_gpu_driver_version(),
    });
    if let Some(path) = &arguments.write_baseline {
        refuse_a_baseline_of(&results.measured_on, path)?;
    }
    let plan = StressBenchmarkRunPlan {
        runs: arguments.runs,
        unpaced: arguments.unpaced,
        reruns_of_a_gated_failure: arguments.reruns_of_a_gated_failure,
    };
    let run_settings = |stress_project: &str, pacing: StressPacing| StressRunSettings {
        sources: &sources,
        runtime_unit: &runtime_unit,
        package_builds: &package_builds,
        print_each_frame: arguments.print_each_frame,
        reads_the_ticks_of_the_beat: arguments.read_the_ticks_of_the_beat
            && pacing == StressPacing::Paced,
        reads_the_log_too: arguments.read_the_log_too,
        node_types_off_the_beat: stress_set.node_types_off_the_beat(stress_project),
        pacing,
    };
    let mut run_one = |stress_project: &str, out: &Path, pacing: StressPacing| {
        let durations = match pacing {
            StressPacing::Paced => StressRunDurations {
                warm_up: stress_set
                    .warm_up(stress_project)
                    .unwrap_or(durations.paced.warm_up),
                ..durations.paced
            },
            StressPacing::Unpaced => durations.unpaced,
        };
        run_one_stress_project(
            &run_settings(stress_project, pacing),
            stress_project,
            out,
            &durations,
        )
    };
    run_each_stress_project(
        &stress_projects,
        &out_root,
        &mut results,
        plan,
        &stress_set,
        &mut run_one,
    )?;
    if !baselines.is_empty() {
        gate_against_the_baselines(
            &mut results,
            &baselines,
            &stress_set,
            plan,
            &every_one,
            &out_root,
            &mut run_one,
        )?;
    }
    println!(
        "written to {} and {}",
        out_root.join(RESULTS_FILE_NAME).display(),
        out_root.join(RESULTS_SUMMARY_FILE_NAME).display()
    );
    if let (Some(path), Some(label), Some(reason)) = (
        &arguments.write_baseline,
        &arguments.baseline_label,
        &arguments.reason,
    ) {
        write_the_baseline(path, label, reason, &results)?;
    }
    if let Some(verdict) = &results.verdict {
        let failing = verdict.failing();
        anyhow::ensure!(
            failing.is_empty(),
            "{} stress project(s) failed the speed gate: {}",
            failing.len(),
            failing.join(", ")
        );
        return Ok(());
    }
    let failed = results.failed();
    anyhow::ensure!(
        failed.is_empty(),
        "{} of {} stress project(s) failed: {}",
        failed.len(),
        results.stress_projects.len(),
        failed.join(", ")
    );
    let not_held = results.claims_that_do_not_hold();
    anyhow::ensure!(
        not_held.is_empty(),
        "what the ticks of the beat were read for does not hold: {}",
        not_held.join("; ")
    );
    Ok(())
}

/// The file a run's results, and each stress project's measurement in its own directory, are
/// written to.
const RESULTS_FILE_NAME: &str = "stress-benchmark.json";

/// The file a run's results are written to as a Markdown table.
const RESULTS_SUMMARY_FILE_NAME: &str = "stress-benchmark.md";

/// Write `results` under `out_root`, as JSON and as a Markdown table, each replacing the
/// previous whole.
fn write_the_results(
    out_root: &Path,
    results: &StressBenchmarkResults,
    baselines: &[Baseline],
) -> Result<()> {
    write_whole(
        &out_root.join(RESULTS_FILE_NAME),
        serde_json::to_string_pretty(results)? + "\n",
    )?;
    write_whole(
        &out_root.join(RESULTS_SUMMARY_FILE_NAME),
        results.markdown_summary(baselines),
    )
}

/// Write `contents` to a file beside `path` and rename it over `path`, so `path` holds either its
/// previous contents or `contents`, never part of them.
fn write_whole(path: &Path, contents: String) -> Result<()> {
    use std::io::Write as _;
    let directory = path.parent().context("a results file has a directory")?;
    let mut written = tempfile::NamedTempFile::new_in(directory)
        .with_context(|| format!("creating a file beside {}", path.display()))?;
    written
        .write_all(contents.as_bytes())
        .with_context(|| format!("writing the file beside {}", path.display()))?;
    written
        .persist(path)
        .with_context(|| format!("renaming the written file to {}", path.display()))?;
    Ok(())
}

/// Write `contents` to `path`, naming the path when it cannot be written.
fn write_to(path: &Path, contents: String) -> Result<()> {
    std::fs::write(path, contents).with_context(|| format!("writing {}", path.display()))
}

/// Refused when a baseline should not be written from runs measured on `measured_on`: a checkout
/// with uncommitted changes, whose commit names something else, or a unit known not to be
/// built for release.
fn refuse_a_baseline_of(measured_on: &MeasuredOn, path: &Path) -> Result<()> {
    anyhow::ensure!(
        !measured_on.uncommitted_changes,
        "the measured checkout has uncommitted changes, so the baseline {} would name a commit \
         it was not measured on",
        path.display()
    );
    anyhow::ensure!(
        measured_on.build_profile != Some(RuntimeUnitBuildProfile::Debug),
        "the runtime unit was built for debug; a baseline is of a release unit"
    );
    Ok(())
}

/// Write `results`' paced runs as the baseline `label` at `path`, taken for `reason`; a stress
/// project with no measured run is left out, and named.
fn write_the_baseline(
    path: &Path,
    label: &str,
    reason: &str,
    results: &StressBenchmarkResults,
) -> Result<()> {
    let mut runs = std::collections::BTreeMap::new();
    for stress_project in results.stress_projects.keys() {
        let measured: Vec<StressProjectMeasurement> = results
            .every_run_of(stress_project)
            .into_iter()
            .filter_map(|outcome| match outcome {
                StressProjectOutcome::Measured(measurement) => Some(measurement.clone()),
                StressProjectOutcome::Failed { .. } => None,
            })
            .collect();
        if measured.is_empty() {
            eprintln!("{stress_project} never measured, so the baseline {label} leaves it out");
        } else {
            runs.insert(stress_project.clone(), measured);
        }
    }
    let on = &results.measured_on;
    let baseline = Baseline::of_runs(
        BaselineCapture {
            label,
            reason,
            captured_at_commit: on.commit.clone(),
            captured_on: today(),
            device: on.device.clone(),
            driver: on.driver.clone(),
            build_profile: on.build_profile,
        },
        &runs,
    )?;
    write_whole(path, serde_json::to_string_pretty(&baseline)? + "\n")?;
    println!("the baseline {label} is written to {}", path.display());
    Ok(())
}

/// Today's date, as `YYYY-MM-DD`.
fn today() -> Option<String> {
    stdout_of_success(Command::new("date").arg("+%F"))
}

/// What `command` printed, trimmed, when it ran and succeeded; `None` otherwise.
fn stdout_of_success(command: &mut Command) -> Option<String> {
    let answered = command.output().ok()?;
    answered
        .status
        .success()
        .then(|| String::from_utf8_lossy(&answered.stdout).trim().to_owned())
}

/// The commit `repository_root` has checked out, or `None` outside a Git checkout.
fn the_checkout_s_commit(repository_root: &Path) -> Option<String> {
    stdout_of_success(
        Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(repository_root),
    )
}

/// Whether a tracked file of `repository_root` differs from its commit.
fn the_checkout_has_uncommitted_changes(repository_root: &Path) -> bool {
    Command::new("git")
        .args(["status", "--porcelain", "--untracked-files=no"])
        .current_dir(repository_root)
        .output()
        .is_ok_and(|answered| answered.status.success() && !answered.stdout.is_empty())
}

/// The GPU driver's version as `nvidia-smi` prints it, or `None` on a machine without it.
fn the_gpu_driver_version() -> Option<String> {
    driver_version_in(&stdout_of_success(
        Command::new("nvidia-smi").args(["--query-gpu=driver_version", "--format=csv,noheader"]),
    )?)
}

/// The stress projects `named` names, of `every_one`: each in the order named, once, or all of
/// them for `all`; refused for a name no stress project has.
fn the_stress_projects_named(named: &[String], every_one: Vec<String>) -> Result<Vec<String>> {
    if named.iter().any(|name| name == "all") {
        return Ok(every_one);
    }
    let mut chosen: Vec<String> = Vec::new();
    for name in named {
        anyhow::ensure!(
            every_one.contains(name),
            "no stress project is named {name:?}; the stress projects are {}, or `all`",
            every_one.join(", ")
        );
        if !chosen.contains(name) {
            chosen.push(name.clone());
        }
    }
    Ok(chosen)
}

/// Every stress project's name, sorted.
fn every_stress_project(repository_root: &Path) -> Result<Vec<String>> {
    let mut stress_projects = Vec::new();
    for entry in std::fs::read_dir(repository_root.join(STRESS_PROJECTS_DIRECTORY))? {
        let name = entry?.file_name().to_string_lossy().into_owned();
        if let Some(stress_project) = name.strip_suffix(".comp.json") {
            stress_projects.push(stress_project.to_owned());
        }
    }
    stress_projects.sort();
    Ok(stress_projects)
}

/// The durations of every paced and every unpaced run, read from the flags as the run starts.
#[derive(Debug, Clone, Copy)]
struct StressRunDurationsOfTheRun {
    paced: StressRunDurations,
    unpaced: StressRunDurations,
}

impl StressRunDurationsOfTheRun {
    /// The durations `arguments` give; refused for a flag that is no number of seconds.
    fn of(arguments: &StressBenchmarkArguments) -> Result<Self> {
        let seconds = |value: f64, flag: &str| {
            Duration::try_from_secs_f64(value)
                .with_context(|| format!("{flag} must be a non-negative number of seconds"))
        };
        let paced = StressRunDurations {
            warm_up: seconds(arguments.warm_up_seconds, "--warm-up-seconds")?,
            measured_for: seconds(arguments.seconds, "--seconds")?,
            first_frames_within: seconds(
                arguments.first_frames_within_seconds,
                "--first-frames-within-seconds",
            )?,
        };
        Ok(Self {
            paced,
            unpaced: StressRunDurations {
                warm_up: seconds(
                    arguments.unpaced_warm_up_seconds,
                    "--unpaced-warm-up-seconds",
                )?,
                measured_for: seconds(arguments.unpaced_seconds, "--unpaced-seconds")?,
                first_frames_within: seconds(
                    arguments.unpaced_first_frames_within_seconds,
                    "--unpaced-first-frames-within-seconds",
                )?,
            },
        })
    }
}

/// How long each stage of a stress project's run takes, or may take.
#[derive(Debug, Clone, Copy)]
struct StressRunDurations {
    /// From every node running to the measured window's start.
    warm_up: Duration,
    /// The measured window.
    measured_for: Duration,
    /// From opening the project to every Scene Render drawing and every node running.
    first_frames_within: Duration,
}

/// What every run of a stress project shares.
struct StressRunSettings<'a> {
    sources: &'a StressSources,
    runtime_unit: &'a Path,
    package_builds: &'a Path,
    print_each_frame: bool,
    reads_the_ticks_of_the_beat: bool,
    reads_the_log_too: bool,
    /// The types of the stress project's nodes that run off the project's beat.
    node_types_off_the_beat: &'a [String],
    pacing: StressPacing,
}

fn run_one_stress_project(
    settings: &StressRunSettings<'_>,
    stress_project: &str,
    out: &Path,
    durations: &StressRunDurations,
) -> Result<StressProjectMeasurement> {
    let StressRunDurations {
        warm_up,
        measured_for,
        first_frames_within,
    } = *durations;
    if out.exists() {
        std::fs::remove_dir_all(out)?;
    }
    std::fs::create_dir_all(out).with_context(|| format!("creating {}", out.display()))?;
    let project = out.join("project");
    let staged = stage_the_stress_project(
        settings.sources,
        stress_project,
        &project,
        settings.package_builds,
        settings.pacing,
    )?;
    let runtime = RuntimeUnderItsOwnRoot::start(
        settings.runtime_unit,
        &out.join("tatolabd.log"),
        settings
            .reads_the_ticks_of_the_beat
            .then_some(TRACING_FILTER_ADMITTING_FRAME_PROGRAM_TICKS),
    )?;
    let project_argument = project.display().to_string();
    let opened = runtime.tatolab(&["open", "--dir", &project_argument])?;
    anyhow::ensure!(
        opened.status.success(),
        "tatolab open refused: {}",
        String::from_utf8_lossy(&opened.stderr)
    );

    let log = project.join(".tatolab/logs/project.jsonl");
    println!(
        "{stress_project}: waiting for its {} Scene Render(s) to draw",
        staged.scene_render_count
    );
    let opened_at = Instant::now();
    loop {
        let drawing: BTreeSet<String> = records_in::<FrameRecord>(&log)?
            .into_iter()
            .map(|record| record.node_run_id)
            .collect();
        let listing = runtime.the_project_listing()?;
        let node_not_ready = if drawing.len() < staged.scene_render_count {
            runtime.a_node_not_ready(&listing)?
        } else {
            None
        };
        let pass = FirstFramesPass {
            drawing: drawing.len(),
            scene_render_count: staged.scene_render_count,
            project: &listing,
            node_not_ready: node_not_ready.as_ref(),
            waited: opened_at.elapsed(),
            bound: first_frames_within,
        };
        match after_the_pass(&pass) {
            FirstFramesWait::Drawn => break,
            FirstFramesWait::KeepWaiting => std::thread::sleep(Duration::from_secs(2)),
            FirstFramesWait::GiveUp(why) => bail!(quoting_the_log(&why, &log, &drawing)),
        }
    }
    // A model node may still be loading its weights after Scene Render's first frame; the
    // measurement is of every node running. Work a node does in the background, such as compiling
    // its model, may begin only during the warm-up, which then starts over once that is done.
    loop {
        loop {
            match runtime.a_node_not_ready(&runtime.the_project_listing()?)? {
                None => break,
                Some(NodeNotReady::Unhealthy(why)) => bail!(quoting_the_log(
                    &format!("a node is unhealthy: {why}"),
                    &log,
                    &BTreeSet::new()
                )),
                Some(NodeNotReady::StillStarting(why)) => anyhow::ensure!(
                    opened_at.elapsed() < first_frames_within,
                    "not every node ran within {first_frames_within:?}: {why}"
                ),
            }
            std::thread::sleep(Duration::from_secs(2));
        }
        println!(
            "{stress_project}: every node running after {:.0} s; warming up for {warm_up:?}",
            opened_at.elapsed().as_secs_f64()
        );
        std::thread::sleep(warm_up);
        match runtime.a_node_not_ready(&runtime.the_project_listing()?)? {
            None => break,
            Some(not_ready) => {
                anyhow::ensure!(
                    opened_at.elapsed() < first_frames_within,
                    "not every node was ready within {first_frames_within:?}: {not_ready}"
                );
                println!("{stress_project}: {not_ready}; waiting for it");
            }
        }
    }
    let listing = runtime.the_project_listing()?;
    let project_id = listing
        .project_id()
        .context("the project is not listed as its measured window begins")?;
    let gpu_sharing = GpuSharingWatch::start(runtime.pid());
    let recording = SavedRecordingOfTheWindow::record(&runtime, project_id, measured_for)?;
    let gpu_shared_with = gpu_sharing.end();
    let listing = runtime.the_project_listing()?;
    if listing.state == ProjectState::Failed {
        bail!(quoting_the_log(
            &format!(
                "the project failed while it was measured: {}",
                listing.line_or_not_listed()
            ),
            &log,
            &BTreeSet::new()
        ));
    }
    if let Some(not_ready) = runtime.a_node_not_ready(&listing)? {
        bail!(quoting_the_log(
            &format!(
                "a node was not running, ready and healthy when the window ended: {not_ready}"
            ),
            &log,
            &BTreeSet::new()
        ));
    }
    let recorded = recording.read(&runtime, out)?;
    let removed = runtime.tatolab(&["rm", "--dir", &project_argument])?;
    if !removed.status.success() {
        eprintln!(
            "tatolab rm refused, so tatolabd is interrupted with the project still open: {}",
            String::from_utf8_lossy(&removed.stderr)
        );
    }
    drop(runtime);

    refuse_a_log_that_rolled_over(&log)?;
    let window_on_the_logs_clock = &recorded.window_on_the_logs_clock;
    for model in each_model_s_form_at(
        window_on_the_logs_clock.end_ns(),
        &records_in::<ModelFormRecord>(&log)?,
    ) {
        println!("{stress_project}: {model}");
    }
    let frames_in_the_window = recorded.window.select(&recorded.frames);
    write_the_frame_table(out, &frames_in_the_window, settings.print_each_frame)?;
    write_the_inference_trace(
        out,
        &frames_in_the_window,
        &inferences_of_the_window(
            &recorded.window,
            &frames_in_the_window,
            &recorded.inferences,
        ),
        &NodePlaces::of(&recorded.frames, &recorded.inferences),
    )?;
    let device = selected_device_in(&std::fs::read_to_string(out.join("tatolabd.log"))?);
    let measured_from = |frames: &[FrameRecord], inferences: &[InferenceRecord], window| {
        StressProjectMeasurement::of(
            stress_project,
            device.clone(),
            frames,
            inferences,
            window,
            staged.scene_render_count,
            settings.pacing,
        )
    };
    let mut measurement = measured_from(&recorded.frames, &recorded.inferences, &recorded.window)?;
    if settings.reads_the_log_too {
        let from_the_log = measured_from(
            &records_in::<FrameRecord>(&log)?,
            &records_in::<InferenceRecord>(&log)?,
            window_on_the_logs_clock,
        )?;
        println!("read from the log, {}", from_the_log.report());
        write_to(
            &out.join("stress-benchmark-from-the-log.json"),
            serde_json::to_string_pretty(&from_the_log)? + "\n",
        )?;
    }
    measurement.gpu_shared_with = gpu_shared_with;
    if settings.reads_the_ticks_of_the_beat {
        let reading = the_ticks_of_the_beat(&log, window_on_the_logs_clock, settings)?;
        write_to(&out.join("ticks-of-the-beat.tsv"), reading.table())?;
        measurement.ticks_of_the_beat = Some(Box::new(reading));
    }
    Ok(measurement)
}

/// What each tick of the beat cost over `window`, from `log`, the project's log.
fn the_ticks_of_the_beat(
    log: &Path,
    window: &MeasuredWindow,
    settings: &StressRunSettings<'_>,
) -> Result<TicksOfTheBeatReading> {
    FrameProgramTickRecords::in_the_log(log)
        .and_then(|records| {
            TicksOfTheBeatReading::of(
                &records,
                settings.node_types_off_the_beat,
                window,
                settings.pacing.frame_interval_ms(),
            )
        })
        .with_context(|| format!("reading the ticks of the beat in {}", log.display()))
}

/// `why` a stress project failed, followed by the runtime's errors and the end of `log`, the
/// project's log, of the nodes outside `drawing`, and where the log is. The log is read only
/// here, so a log that cannot be read never ends a wait.
fn quoting_the_log(why: &str, log: &Path, drawing: &BTreeSet<String>) -> String {
    let quoted = match std::fs::read_to_string(log) {
        Ok(project_log) => {
            with_the_log(why, &quoted_log(&project_log, drawing, LOG_RECORDS_QUOTED))
        }
        Err(unread) => format!("{why}; the project log could not be read: {unread}"),
    };
    format!("{quoted}\nsee {}", log.parent().unwrap_or(log).display())
}

/// Write each measured frame's split as `frames.tsv`, and print it when asked.
fn write_the_frame_table(
    out: &Path,
    frames: &[&FrameRecord],
    print_each_frame: bool,
) -> Result<()> {
    let table = each_frame_table(frames);
    std::fs::write(out.join("frames.tsv"), &table)?;
    if print_each_frame {
        print!("{table}");
    }
    Ok(())
}

/// Write the measured window's submissions and inferences as `trace.json`, when a model
/// recorded its inferences.
fn write_the_inference_trace(
    out: &Path,
    frames: &[&FrameRecord],
    inferences: &[&InferenceRecord],
    places: &NodePlaces,
) -> Result<()> {
    if inferences.is_empty() {
        return Ok(());
    }
    std::fs::write(
        out.join("trace.json"),
        serde_json::to_string(&chrome_trace(frames, inferences, places))?,
    )?;
    Ok(())
}

/// The Vulkan device a runtime's log says it selected.
pub fn selected_device_in(runtime_log: &str) -> Option<String> {
    runtime_log.lines().find_map(|line| {
        let selected = line.split_once("Selected Vulkan device: ")?.1;
        Some(
            selected
                .split_once(" (type:")
                .map_or(selected, |(device, _)| device)
                .trim()
                .to_owned(),
        )
    })
}

/// Refused when `log` rolled over into a segment beside it, which would leave part of the
/// measured window out of the records read.
fn refuse_a_log_that_rolled_over(log: &Path) -> Result<()> {
    let rotated = rotated_runtime_log_segment_sequences_on_disk(log)
        .with_context(|| format!("listing {}'s rotated segments", log.display()))?;
    anyhow::ensure!(
        rotated.is_empty(),
        "the project log rolled over into {}, so the measured window may be incomplete",
        rotated
            .iter()
            .map(|sequence| rotated_runtime_log_segment_path(log, *sequence)
                .display()
                .to_string())
            .collect::<Vec<_>>()
            .join(", ")
    );
    Ok(())
}

#[cfg(test)]
mod tests;
