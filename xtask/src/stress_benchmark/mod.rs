// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! `cargo xtask stress-benchmark` — how hard a stress project pushes the engine on this machine.
//!
//! A stress project is a comp document in `tests/project-on-runtime/stress-projects`. The command
//! stages it as a project beside the virtual set's scene, runs it on the runtime unit under a
//! machine root of its own, and once every Scene Render in it has drawn and the warm-up has
//! passed, reads each frame Scene Render records to the project's log over the measured window.
//! It prints, and writes as `stress-benchmark.json`, each Scene Render's frame period (median,
//! 99th percentile and worst), the gaps longer than 1.5 times its interval, its CPU wait on the
//! GPU per frame, and, for the project, the GPU's busy share and the frames in flight. The run's
//! results, each stress project's beside the commit, build profile, device and driver they were
//! measured on, go to `stress-benchmark.json` under `--out`, and as a Markdown table to
//! `stress-benchmark.md`; a stress project that fails is reported there and the others still run.

pub mod first_frames;
pub mod inference_overlap;
pub mod measurement;
pub mod pacing;
pub mod records;
pub mod results;
pub mod staging;

use std::collections::BTreeSet;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use clap::Args;

use self::first_frames::{
    FirstFramesPass, FirstFramesWait, LOG_RECORDS_QUOTED, after_the_pass, quoted_log, with_the_log,
};
use self::inference_overlap::{NodePlaces, chrome_trace, inferences_of_the_window};
use self::measurement::{StressProjectMeasurement, each_frame_table};
use self::pacing::StressPacing;
use self::records::{FrameRecord, InferenceRecord, MeasuredWindow, records_in};
use self::results::{MeasuredOn, StressBenchmarkResults, StressProjectOutcome, driver_version_in};
use self::staging::{StressSources, package_build_root, stage_the_stress_project};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    GraphNodeComponentsOnTheWire, NodeHealthOnTheWire, NodeStateOnTheWire,
};
use streamlib_runtime_client_contract::runtime_log_file_paths::{
    LOG_ROTATE_BYTES_ENVIRONMENT_VARIABLE, rotated_runtime_log_segment_path,
    rotated_runtime_log_segment_sequences_on_disk,
};

/// Where the stress projects' comp documents are, from the repository root.
pub const STRESS_PROJECTS_DIRECTORY: &str = "tests/project-on-runtime/stress-projects";

/// The lines `tatolab projects` heads its listing with.
const PROJECTS_HEADER_LINES: usize = 1;

/// Every state `tatolab projects` lists a project in.
const PROJECT_STATES: [&str; 5] = ["running", "closed", "failed", "preparing", "closing"];

/// Where a test build of the runtime keeps the machine's directories, and the port its local API
/// listens on; `streamlib_runtime_client_contract` names them only in a test build.
const TEST_MACHINE_ROOT_ENVIRONMENT_VARIABLE: &str = "TATOLAB_TEST_MACHINE_ROOT";
const TEST_LOOPBACK_HTTP_PORT_ENVIRONMENT_VARIABLE: &str = "TATOLAB_TEST_LOOPBACK_HTTP_PORT";

/// Longest the runtime may take to answer once started, and to end once interrupted.
const RUNTIME_ANSWERS_WITHIN: Duration = Duration::from_secs(60);
const RUNTIME_ENDS_WITHIN: Duration = Duration::from_secs(30);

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
    /// shaders are built, the GPU is clocked up and the first frames' setup is left out.
    #[arg(long, default_value_t = 20.0)]
    warm_up_seconds: f64,
    /// Seconds a project may take to open, sync its venv, build its packages and have every
    /// Scene Render draw and every node run, before the stress project is given up.
    #[arg(long, default_value_t = 900.0)]
    first_frames_within_seconds: f64,
    /// The runtime unit, built with `cargo xtask build-runtime
    /// --machine-directories-under-a-test-root`.
    #[arg(long, default_value = "target/tatolab-runtime")]
    runtime_unit: PathBuf,
    /// Print each measured frame's split, as `frames.tsv` holds it, beside the summary.
    #[arg(long)]
    print_each_frame: bool,
    /// Directory each stress project's project, runtime log and `stress-benchmark.json` are written under.
    #[arg(long, default_value = "target/stress-benchmark")]
    out: PathBuf,
}

pub fn run(arguments: StressBenchmarkArguments) -> Result<()> {
    let repository_root = crate::workspace_root()?;
    let warm_up = Duration::try_from_secs_f64(arguments.warm_up_seconds)
        .context("--warm-up-seconds must be a non-negative number of seconds")?;
    let measured_for = Duration::try_from_secs_f64(arguments.seconds)
        .context("--seconds must be a non-negative number of seconds")?;
    let durations = StressRunDurations {
        warm_up,
        measured_for,
        first_frames_within: Duration::try_from_secs_f64(arguments.first_frames_within_seconds)
            .context("--first-frames-within-seconds must be a non-negative number of seconds")?,
    };
    let every_one = every_stress_project(&repository_root)?;
    let stress_projects = the_stress_projects_named(&arguments.stress_projects, every_one)?;
    let runtime_unit = repository_root.join(&arguments.runtime_unit);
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
    let mut results = StressBenchmarkResults::new(MeasuredOn {
        commit: the_checkout_s_commit(&repository_root),
        uncommitted_changes: the_checkout_has_uncommitted_changes(&repository_root),
        build_profile: crate::build_runtime::build_profile_of_the_unit(&runtime_unit)?,
        device: None,
        driver: the_gpu_driver_version(),
    });
    run_each_stress_project(
        &stress_projects,
        &out_root,
        &mut results,
        |stress_project, out| {
            run_one_stress_project(
                &repository_root,
                &runtime_unit,
                stress_project,
                out,
                &durations,
                arguments.print_each_frame,
            )
        },
    )?;
    println!(
        "written to {} and {}",
        out_root.join(RESULTS_FILE_NAME).display(),
        out_root.join(RESULTS_SUMMARY_FILE_NAME).display()
    );
    let failed = results.failed();
    anyhow::ensure!(
        failed.is_empty(),
        "{} of {} stress project(s) failed: {}",
        failed.len(),
        results.stress_projects.len(),
        failed.join(", ")
    );
    Ok(())
}

/// Run each of `stress_projects` with `run_one`, its out directory under `out_root`, into
/// `results`, writing them under `out_root` as each ends, so a run cut short keeps what it
/// measured; a stress project that fails is reported beside the others, which still run.
fn run_each_stress_project(
    stress_projects: &[String],
    out_root: &Path,
    results: &mut StressBenchmarkResults,
    mut run_one: impl FnMut(&str, &Path) -> Result<StressProjectMeasurement>,
) -> Result<()> {
    for stress_project in stress_projects {
        let out = out_root.join(stress_project);
        let outcome = match run_one(stress_project, &out) {
            Ok(measurement) => {
                println!("{}", measurement.report());
                write_to(
                    &out.join(RESULTS_FILE_NAME),
                    serde_json::to_string_pretty(&measurement)? + "\n",
                )?;
                if results.measured_on.device.is_none() {
                    results.measured_on.device.clone_from(&measurement.device);
                }
                StressProjectOutcome::Measured(measurement)
            }
            Err(failure) => {
                eprintln!("the stress project {stress_project} failed: {failure:#}");
                StressProjectOutcome::Failed {
                    why: format!("{failure:#}"),
                }
            }
        };
        results
            .stress_projects
            .insert(stress_project.clone(), outcome);
        write_the_results(out_root, results)?;
    }
    Ok(())
}

/// The file a run's results, and each stress project's measurement in its own directory, are
/// written to.
const RESULTS_FILE_NAME: &str = "stress-benchmark.json";

/// The file a run's results are written to as a Markdown table.
const RESULTS_SUMMARY_FILE_NAME: &str = "stress-benchmark.md";

/// Write `results` under `out_root`, as JSON and as a Markdown table, each replacing the
/// previous whole.
fn write_the_results(out_root: &Path, results: &StressBenchmarkResults) -> Result<()> {
    write_whole(
        &out_root.join(RESULTS_FILE_NAME),
        serde_json::to_string_pretty(results)? + "\n",
    )?;
    write_whole(
        &out_root.join(RESULTS_SUMMARY_FILE_NAME),
        results.markdown_summary(),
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

/// The commit `repository_root` has checked out, or `None` outside a Git checkout.
fn the_checkout_s_commit(repository_root: &Path) -> Option<String> {
    let answered = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(repository_root)
        .output()
        .ok()?;
    answered
        .status
        .success()
        .then(|| String::from_utf8_lossy(&answered.stdout).trim().to_owned())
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
    let answered = Command::new("nvidia-smi")
        .args(["--query-gpu=driver_version", "--format=csv,noheader"])
        .output()
        .ok()?;
    if !answered.status.success() {
        return None;
    }
    driver_version_in(&String::from_utf8_lossy(&answered.stdout))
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

/// Refused unless `runtime_unit` was built to keep the machine's directories under
/// `TATOLAB_TEST_MACHINE_ROOT`: a unit built without it would take this machine's real runtime
/// lock, state directory and local API socket.
fn refuse_a_unit_that_would_take_the_machine_s_runtime(runtime_unit: &Path) -> Result<()> {
    let marker =
        crate::build_runtime::machine_directories_under_a_test_root_marker_in(runtime_unit);
    anyhow::ensure!(
        marker.is_file(),
        "the runtime unit at {} carries no `{}` marker, so its binaries would take this \
         machine's real runtime; build one with `cargo xtask build-runtime \
         --machine-directories-under-a-test-root`",
        runtime_unit.display(),
        crate::build_runtime::MACHINE_DIRECTORIES_UNDER_A_TEST_ROOT_MARKER_FILE_NAME
    );
    Ok(())
}

const TATOLABD: &str = "tatolabd";
const TATOLAB: &str = "tatolab";

/// The runtime unit's executable `name`.
fn runtime_executable(runtime_unit: &Path, name: &str) -> PathBuf {
    runtime_unit.join("bin").join(name)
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

/// The environment the runtime runs in: its machine directories under `machine_root`, its local
/// API on `loopback_port`, and its logs never rolling over, as the project's log is read whole.
fn runtime_environment(machine_root: &Path, loopback_port: u16) -> Vec<(&'static str, String)> {
    vec![
        (
            TEST_MACHINE_ROOT_ENVIRONMENT_VARIABLE,
            machine_root.display().to_string(),
        ),
        (
            TEST_LOOPBACK_HTTP_PORT_ENVIRONMENT_VARIABLE,
            loopback_port.to_string(),
        ),
        (LOG_ROTATE_BYTES_ENVIRONMENT_VARIABLE, "0".to_owned()),
    ]
}

/// The runtime this command started, under its own machine root: interrupted and waited for when
/// dropped, so a failed run never leaves it behind.
struct RuntimeUnderItsOwnRoot {
    tatolabd: Child,
    tatolab: PathBuf,
    environment: Vec<(&'static str, String)>,
    _machine_root: tempfile::TempDir,
}

impl RuntimeUnderItsOwnRoot {
    fn start(runtime_unit: &Path, log: &Path) -> Result<Self> {
        let machine_root = tempfile::Builder::new()
            .prefix("stress-benchmark-root-")
            .tempdir()?;
        let loopback_port = std::net::TcpListener::bind("127.0.0.1:0")?
            .local_addr()?
            .port();
        let environment = runtime_environment(machine_root.path(), loopback_port);
        let log_file = std::fs::File::create(log)?;
        let tatolabd = Command::new(runtime_executable(runtime_unit, TATOLABD))
            .envs(environment.iter().cloned())
            .stdin(Stdio::null())
            .stdout(log_file.try_clone()?)
            .stderr(log_file)
            .spawn()
            .context("starting tatolabd")?;
        let mut runtime = Self {
            tatolabd,
            tatolab: runtime_executable(runtime_unit, TATOLAB),
            environment,
            _machine_root: machine_root,
        };
        let started = Instant::now();
        while !runtime.tatolab(&["projects"])?.status.success() {
            if let Some(ended) = runtime.tatolabd.try_wait()? {
                bail!(
                    "tatolabd ended before it answered ({ended}); see {}",
                    log.display()
                );
            }
            anyhow::ensure!(
                started.elapsed() < RUNTIME_ANSWERS_WITHIN,
                "tatolabd did not answer within {RUNTIME_ANSWERS_WITHIN:?}; see {}",
                log.display()
            );
            std::thread::sleep(Duration::from_millis(500));
        }
        Ok(runtime)
    }

    /// `tatolab <arguments>`, killed and refused if it does not answer within
    /// `RUNTIME_ANSWERS_WITHIN`.
    fn tatolab(&self, arguments: &[&str]) -> Result<std::process::Output> {
        let mut called = Command::new(&self.tatolab)
            .args(arguments)
            .envs(self.environment.iter().cloned())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("running tatolab")?;
        // Read as it writes, so a long answer never fills its pipe and stalls it.
        let read_all = |mut pipe: Box<dyn std::io::Read + Send>| {
            std::thread::spawn(move || {
                let mut bytes = Vec::new();
                pipe.read_to_end(&mut bytes).map(|_| bytes)
            })
        };
        let stdout = read_all(Box::new(called.stdout.take().context("tatolab's stdout")?));
        let stderr = read_all(Box::new(called.stderr.take().context("tatolab's stderr")?));
        let started = Instant::now();
        let status = loop {
            if let Some(status) = called.try_wait()? {
                break status;
            }
            if started.elapsed() >= RUNTIME_ANSWERS_WITHIN {
                let _ = called.kill();
                let _ = called.wait();
                bail!("tatolab {arguments:?} did not answer within {RUNTIME_ANSWERS_WITHIN:?}");
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        let joined =
            |reader: std::thread::JoinHandle<std::io::Result<Vec<u8>>>| -> Result<Vec<u8>> {
                Ok(reader
                    .join()
                    .map_err(|_| anyhow::anyhow!("reading tatolab's answer panicked"))??)
            };
        Ok(std::process::Output {
            status,
            stdout: joined(stdout)?,
            stderr: joined(stderr)?,
        })
    }

    /// The `tatolab projects` line of the one project this runtime runs.
    fn the_project_listing(&self) -> Result<ProjectListing> {
        let listed = String::from_utf8_lossy(&self.tatolab(&["projects"])?.stdout).into_owned();
        Ok(ProjectListing::of(
            listed
                .lines()
                .skip(PROJECTS_HEADER_LINES)
                .find(|line| !line.trim().is_empty())
                .map(str::to_owned),
        ))
    }

    /// The first node of the project, as `listing` lists it, that is not running, ready and
    /// healthy, as `tatolab graph` shows it, or `None` once every node is.
    fn a_node_not_ready(&self, listing: &ProjectListing) -> Result<Option<NodeNotReady>> {
        let Some(line) = &listing.line else {
            return Ok(Some(NodeNotReady::StillStarting(
                "the project is not listed yet".to_owned(),
            )));
        };
        let project_id = line.split_whitespace().next().unwrap_or_default();
        let answered = self.tatolab(&["graph", "--project", project_id])?;
        if !answered.status.success() {
            return Ok(Some(NodeNotReady::StillStarting(format!(
                "its graph is not answered yet: {}",
                String::from_utf8_lossy(&answered.stderr).trim()
            ))));
        }
        let graph: serde_json::Value =
            serde_json::from_slice(&answered.stdout).context("tatolab graph's answer")?;
        first_node_not_ready(&graph)
    }
}

/// The project's line in `tatolab projects`, when it is listed, and the state the line names.
#[derive(Debug, PartialEq)]
struct ProjectListing {
    line: Option<String>,
    state: ProjectState,
}

/// A project's state, as `tatolab projects` lists it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProjectState {
    Failed,
    /// Loaded and running, past its preparing.
    Running,
    /// Not listed yet, preparing, or closing.
    Other,
}

impl ProjectListing {
    /// The project `tatolab projects` lists as `line`, if it lists one.
    fn of(line: Option<String>) -> Self {
        // The name before the state may hold spaces, so the state is the first word after the
        // id that names one.
        let state = match line.as_deref().and_then(|line| {
            line.split_whitespace()
                .skip(1)
                .find(|word| PROJECT_STATES.contains(word))
        }) {
            Some("failed") => ProjectState::Failed,
            Some("running") => ProjectState::Running,
            _ => ProjectState::Other,
        };
        Self { line, state }
    }

    /// The line listing the project, or why there is none.
    fn line_or_not_listed(&self) -> &str {
        self.line.as_deref().unwrap_or("the project is not listed")
    }
}

/// Why a node is not running, ready and healthy.
#[derive(Debug, PartialEq)]
enum NodeNotReady {
    /// Still coming up: not running yet, or running and not ready.
    StillStarting(String),
    /// Failed, raising, or stopping, which a measurement of it would hide.
    Unhealthy(String),
}

impl std::fmt::Display for NodeNotReady {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (Self::StillStarting(why) | Self::Unhealthy(why)) = self;
        formatter.write_str(why)
    }
}

/// The nodes `graph` lists, as `tatolab graph` answers it, each comp's among them: a project's
/// root lists each comp it places as a node holding the comp's own nodes in its `fragment`.
fn every_node_of(graph: &serde_json::Value) -> Result<Vec<&serde_json::Value>> {
    let listed: Vec<&serde_json::Value> = match &graph["nodes"] {
        serde_json::Value::Object(by_id) => by_id.values().collect(),
        serde_json::Value::Array(listed) => listed.iter().collect(),
        _ => bail!("tatolab graph listed no nodes"),
    };
    let mut nodes = Vec::new();
    for node in listed {
        if node["fragment"].is_object() {
            nodes.extend(every_node_of(&node["fragment"])?);
        } else {
            nodes.push(node);
        }
    }
    Ok(nodes)
}

/// The first node of `graph`, as `tatolab graph` answers it, that is not both running and
/// reported healthy by the runtime; a node that keeps no state has neither and is left out.
fn first_node_not_ready(graph: &serde_json::Value) -> Result<Option<NodeNotReady>> {
    use serde::Deserialize as _;
    for node in every_node_of(graph)? {
        let name = node["name"].as_str().unwrap_or("a node");
        let components = GraphNodeComponentsOnTheWire::deserialize(&node["components"])
            .with_context(|| format!("{name}'s components in tatolab graph's answer"))?;
        let why = || {
            let diagnosed: Vec<&str> = components
                .diagnostics
                .iter()
                .map(|diagnostic| diagnostic.words.as_str())
                .collect();
            if diagnosed.is_empty() {
                format!(
                    "{name} is {:?} and {:?}",
                    components.state, components.health
                )
            } else {
                format!("{name}: {}", diagnosed.join("; "))
            }
        };
        let not_ready = match (components.state, components.health) {
            (None, None)
            | (Some(NodeStateOnTheWire::Running), Some(NodeHealthOnTheWire::Healthy)) => {
                continue;
            }
            (_, Some(NodeHealthOnTheWire::Raising | NodeHealthOnTheWire::Failed))
            | (
                Some(
                    NodeStateOnTheWire::Stopping
                    | NodeStateOnTheWire::Stopped
                    | NodeStateOnTheWire::Error,
                ),
                _,
            ) => NodeNotReady::Unhealthy(why()),
            _ => NodeNotReady::StillStarting(why()),
        };
        return Ok(Some(not_ready));
    }
    Ok(None)
}

impl Drop for RuntimeUnderItsOwnRoot {
    fn drop(&mut self) {
        if let Ok(Some(_)) = self.tatolabd.try_wait() {
            return;
        }
        // The interrupt `tatolabd` ends cleanly on, as a person's Ctrl-C; the stress benchmark
        // runs on Linux and macOS, which both have `kill`.
        let _ = Command::new("kill")
            .args(["-INT", &self.tatolabd.id().to_string()])
            .status();
        let interrupted = Instant::now();
        while interrupted.elapsed() < RUNTIME_ENDS_WITHIN {
            if let Ok(Some(_)) = self.tatolabd.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        eprintln!(
            "tatolabd did not end within {RUNTIME_ENDS_WITHIN:?} of its interrupt; killing it"
        );
        let _ = self.tatolabd.kill();
        let _ = self.tatolabd.wait();
    }
}

/// How long each stage of a stress project's run takes, or may take.
#[derive(Clone, Copy)]
struct StressRunDurations {
    /// From every node running to the measured window's start.
    warm_up: Duration,
    /// The measured window.
    measured_for: Duration,
    /// From opening the project to every Scene Render drawing and every node running.
    first_frames_within: Duration,
}

fn run_one_stress_project(
    repository_root: &Path,
    runtime_unit: &Path,
    stress_project: &str,
    out: &Path,
    durations: &StressRunDurations,
    print_each_frame: bool,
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
        &StressSources::of_one_checkout(repository_root),
        stress_project,
        &project,
        &package_build_root(
            repository_root,
            std::env::var_os("CARGO_TARGET_DIR"),
            &std::env::current_dir()?,
        ),
        StressPacing::Paced,
    )?;
    let runtime = RuntimeUnderItsOwnRoot::start(runtime_unit, &out.join("tatolabd.log"))?;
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
    // measurement is of every node running.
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
    // The window is set on the records' own `host_ts`, the runtime's clock, from the newest
    // record when the warm-up ends to `measured_for` after it.
    let window_start_ns = newest_record_ns(&log)?;
    let window = MeasuredWindow::new(
        window_start_ns,
        window_start_ns + u64::try_from(measured_for.as_nanos())?,
    )?;
    std::thread::sleep(measured_for);
    let measured_at = Instant::now();
    while newest_record_ns(&log)? < window.end_ns() {
        anyhow::ensure!(
            measured_at.elapsed() < RUNTIME_ANSWERS_WITHIN,
            "no frame was recorded past the measured window within {RUNTIME_ANSWERS_WITHIN:?}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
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
    let removed = runtime.tatolab(&["rm", "--dir", &project_argument])?;
    if !removed.status.success() {
        eprintln!(
            "tatolab rm refused, so tatolabd is interrupted with the project still open: {}",
            String::from_utf8_lossy(&removed.stderr)
        );
    }
    drop(runtime);

    refuse_a_log_that_rolled_over(&log)?;
    let records = records_in::<FrameRecord>(&log)?;
    let inferences = records_in::<InferenceRecord>(&log)?;
    let frames_in_the_window = window.select(&records);
    write_the_frame_table(out, &frames_in_the_window, print_each_frame)?;
    write_the_inference_trace(
        out,
        &frames_in_the_window,
        &inferences_of_the_window(&window, &frames_in_the_window, &inferences),
        &NodePlaces::of(&records, &inferences),
    )?;
    StressProjectMeasurement::of(
        stress_project,
        selected_device_in(&std::fs::read_to_string(out.join("tatolabd.log"))?),
        &records,
        &inferences,
        &window,
        staged.scene_render_count,
        StressPacing::Paced,
    )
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

/// The `host_ts` of the newest frame record in `log`.
fn newest_record_ns(log: &Path) -> Result<u64> {
    records_in::<FrameRecord>(log)?
        .iter()
        .map(|record| record.host_ns)
        .max()
        .context("no frame is recorded")
}

#[cfg(test)]
mod tests;
