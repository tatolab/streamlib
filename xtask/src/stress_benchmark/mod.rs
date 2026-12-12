// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! `cargo xtask stress-benchmark` — how hard a stress stream pushes the engine on this machine.
//!
//! A stress stream is a graph document in `tests/stream-on-runtime/stress-streams`. The command
//! stages it as a project beside the virtual set's scene, runs it on the runtime unit under a
//! machine root of its own, and once every Scene Render in it has drawn and the warm-up has
//! passed, reads each frame Scene Render records to the project's log over the measured window.
//! It prints, and writes as `stress-benchmark.json`, each Scene Render's frame period (median,
//! 99th percentile and worst), the gaps longer than 1.5 times its interval, its CPU wait on the
//! GPU per frame, and, for the stream, the GPU's busy share and the frames in flight.

pub mod inference_overlap;
pub mod measurement;
pub mod records;
pub mod staging;

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use clap::Args;

use self::inference_overlap::chrome_trace;
use self::measurement::{StressStreamMeasurement, each_frame_table};
use self::records::{FrameRecord, InferenceRecord, MeasuredWindow, records_in};
use self::staging::stage_the_stress_stream_project;

/// Where the stress streams' graph documents are, from the repository root.
pub const STRESS_STREAMS_DIRECTORY: &str = "tests/stream-on-runtime/stress-streams";

/// Longest a stream may take to open, sync its venv and have every Scene Render draw a frame.
const STREAM_DRAWS_WITHIN: Duration = Duration::from_secs(1800);

/// The lines `tatolab streams` heads its listing with.
const STREAMS_HEADER_LINES: usize = 1;

/// The column of `tatolab streams` that holds a stream's state.
const STREAMS_STATE_COLUMN: usize = 2;

/// Longest the runtime may take to answer once started, and to end once interrupted.
const RUNTIME_ANSWERS_WITHIN: Duration = Duration::from_secs(60);
const RUNTIME_ENDS_WITHIN: Duration = Duration::from_secs(30);

#[derive(Args)]
pub struct StressBenchmarkArguments {
    /// The stress stream to run, by its graph document's name in
    /// `tests/stream-on-runtime/stress-streams` (`virtual-set-1080p`), or `all`.
    stream: String,
    /// Seconds measured once the warm-up has passed.
    #[arg(long, default_value_t = 10.0)]
    seconds: f64,
    /// Seconds the stream runs after every Scene Render's first frame before measuring, so
    /// shaders are built, the GPU is clocked up and the first frames' setup is left out.
    #[arg(long, default_value_t = 20.0)]
    warm_up_seconds: f64,
    /// The runtime unit, built with `cargo xtask build-runtime
    /// --machine-directories-under-a-test-root`.
    #[arg(long, default_value = "target/tatolab-runtime")]
    runtime_unit: PathBuf,
    /// Print each measured frame's split, as `frames.tsv` holds it, beside the summary.
    #[arg(long)]
    print_each_frame: bool,
    /// Directory each stream's project, runtime log and `stress-benchmark.json` are written under.
    #[arg(long, default_value = "target/stress-benchmark")]
    out: PathBuf,
}

pub fn run(arguments: StressBenchmarkArguments) -> Result<()> {
    let repository_root = crate::workspace_root()?;
    let warm_up = Duration::try_from_secs_f64(arguments.warm_up_seconds)
        .context("--warm-up-seconds must be a non-negative number of seconds")?;
    let measured_for = Duration::try_from_secs_f64(arguments.seconds)
        .context("--seconds must be a non-negative number of seconds")?;
    let every_stream = every_stress_stream(&repository_root)?;
    let streams = if arguments.stream == "all" {
        every_stream
    } else {
        anyhow::ensure!(
            every_stream.contains(&arguments.stream),
            "no stress stream is named {:?}; the stress streams are {}, or `all`",
            arguments.stream,
            every_stream.join(", ")
        );
        vec![arguments.stream]
    };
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
    let out_root = repository_root.join(&arguments.out);
    let mut measured = Vec::new();
    for stream in &streams {
        let out = out_root.join(stream);
        let measurement = run_one_stress_stream(
            &repository_root,
            &runtime_unit,
            stream,
            &out,
            warm_up,
            measured_for,
            arguments.print_each_frame,
        )
        .with_context(|| format!("the stress stream {stream}"))?;
        println!("{}", measurement.report());
        std::fs::write(
            out.join("stress-benchmark.json"),
            serde_json::to_string_pretty(&measurement)? + "\n",
        )?;
        measured.push(measurement);
    }
    if measured.len() > 1 {
        let all = out_root.join("stress-benchmark.json");
        std::fs::write(&all, serde_json::to_string_pretty(&measured)? + "\n")?;
        println!("written to {}", all.display());
    }
    Ok(())
}

const TATOLABD: &str = "tatolabd";
const TATOLAB: &str = "tatolab";

/// The runtime unit's executable `name`.
fn runtime_executable(runtime_unit: &Path, name: &str) -> PathBuf {
    runtime_unit.join("bin").join(name)
}

/// Every stress stream's name, sorted.
fn every_stress_stream(repository_root: &Path) -> Result<Vec<String>> {
    let mut streams = Vec::new();
    for entry in std::fs::read_dir(repository_root.join(STRESS_STREAMS_DIRECTORY))? {
        let name = entry?.file_name().to_string_lossy().into_owned();
        if let Some(stream) = name.strip_suffix(".graph.json") {
            streams.push(stream.to_owned());
        }
    }
    streams.sort();
    Ok(streams)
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
        let environment = vec![
            (
                "TATOLAB_TEST_MACHINE_ROOT",
                machine_root.path().display().to_string(),
            ),
            ("TATOLAB_TEST_LOOPBACK_HTTP_PORT", loopback_port.to_string()),
        ];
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
        while !runtime.tatolab(&["streams"])?.status.success() {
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

    /// The `tatolab streams` line of the one stream this runtime runs.
    fn the_stream_line(&self) -> Result<Option<String>> {
        let listed = String::from_utf8_lossy(&self.tatolab(&["streams"])?.stdout).into_owned();
        Ok(listed
            .lines()
            .skip(STREAMS_HEADER_LINES)
            .find(|line| line.split_whitespace().nth(STREAMS_STATE_COLUMN).is_some())
            .map(str::to_owned))
    }

    /// The `tatolab streams` line of the stream, if it failed.
    fn failed_stream(&self) -> Result<Option<String>> {
        Ok(self
            .the_stream_line()?
            .filter(|line| line.split_whitespace().nth(STREAMS_STATE_COLUMN) == Some("failed")))
    }

    /// Why a node of the stream is not running and ready yet, as `tatolab graph` shows it, or
    /// `None` once every node is.
    fn a_node_not_ready(&self) -> Result<Option<String>> {
        let Some(line) = self.the_stream_line()? else {
            return Ok(Some("the stream is not listed yet".to_owned()));
        };
        let stream_id = line.split_whitespace().next().unwrap_or_default();
        let answered = self.tatolab(&["graph", "--stream", stream_id])?;
        if !answered.status.success() {
            return Ok(Some(format!(
                "its graph is not answered yet: {}",
                String::from_utf8_lossy(&answered.stderr).trim()
            )));
        }
        let graph: serde_json::Value =
            serde_json::from_slice(&answered.stdout).context("tatolab graph's answer")?;
        let nodes: Vec<&serde_json::Value> = match &graph["nodes"] {
            serde_json::Value::Object(by_id) => by_id.values().collect(),
            serde_json::Value::Array(listed) => listed.iter().collect(),
            _ => bail!("tatolab graph listed no nodes"),
        };
        Ok(nodes.into_iter().find_map(|node| {
            let name = node["name"].as_str().unwrap_or("a node");
            let components = &node["components"];
            if components["state"] != "Running" {
                Some(format!("{name} is {}", components["state"]))
            } else {
                components["not_ready_because"]
                    .as_str()
                    .map(|why| format!("{name} is not ready: {why}"))
            }
        }))
    }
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

fn run_one_stress_stream(
    repository_root: &Path,
    runtime_unit: &Path,
    stream: &str,
    out: &Path,
    warm_up: Duration,
    measured_for: Duration,
    print_each_frame: bool,
) -> Result<StressStreamMeasurement> {
    if out.exists() {
        std::fs::remove_dir_all(out)?;
    }
    std::fs::create_dir_all(out)?;
    let project = out.join("project");
    let staged = stage_the_stress_stream_project(repository_root, stream, &project)?;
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
        "{stream}: waiting for its {} Scene Render(s) to draw",
        staged.scene_render_count
    );
    let opened_at = Instant::now();
    loop {
        let drawing = records_in::<FrameRecord>(&log)?
            .iter()
            .map(|record| record.node_run_id.as_str())
            .collect::<std::collections::BTreeSet<_>>()
            .len();
        if drawing >= staged.scene_render_count {
            break;
        }
        if let Some(failed) = runtime.failed_stream()? {
            bail!(
                "the stream failed: {failed}; see {}",
                project.join(".tatolab/logs").display()
            );
        }
        anyhow::ensure!(
            opened_at.elapsed() < STREAM_DRAWS_WITHIN,
            "{drawing} of {} Scene Render(s) drew within {STREAM_DRAWS_WITHIN:?}",
            staged.scene_render_count
        );
        std::thread::sleep(Duration::from_secs(2));
    }
    // A model node may still be loading its weights after Scene Render's first frame; the
    // measurement is of every node running.
    while let Some(not_ready) = runtime.a_node_not_ready()? {
        anyhow::ensure!(
            opened_at.elapsed() < STREAM_DRAWS_WITHIN,
            "not every node ran within {STREAM_DRAWS_WITHIN:?}: {not_ready}"
        );
        std::thread::sleep(Duration::from_secs(2));
    }
    println!(
        "{stream}: every node running after {:.0} s; warming up for {warm_up:?}",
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
    if let Some(failed) = runtime.failed_stream()? {
        bail!(
            "the stream failed while it was measured: {failed}; see {}",
            project.join(".tatolab/logs").display()
        );
    }
    if let Some(not_ready) = runtime.a_node_not_ready()? {
        bail!("a node stopped while the stream was measured: {not_ready}");
    }
    let removed = runtime.tatolab(&["rm", "--dir", &project_argument])?;
    if !removed.status.success() {
        eprintln!(
            "tatolab rm refused, so tatolabd is interrupted with the stream still open: {}",
            String::from_utf8_lossy(&removed.stderr)
        );
    }
    drop(runtime);

    let records = records_in::<FrameRecord>(&log)?;
    let inferences = records_in::<InferenceRecord>(&log)?;
    write_the_frame_table(out, &window.select(&records), print_each_frame)?;
    write_the_inference_trace(out, &window.select(&records), &window.select(&inferences))?;
    StressStreamMeasurement::of(
        stream,
        selected_device_in(&std::fs::read_to_string(out.join("tatolabd.log"))?),
        &records,
        &inferences,
        &window,
        staged.scene_render_count,
    )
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
) -> Result<()> {
    if inferences.is_empty() {
        return Ok(());
    }
    std::fs::write(
        out.join("trace.json"),
        serde_json::to_string(&chrome_trace(frames, inferences))?,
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
