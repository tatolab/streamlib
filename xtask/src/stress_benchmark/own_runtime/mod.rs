// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The runtime a stress project runs on: started from the runtime unit under a machine root of
//! its own, asked about its project with `tatolab`, and interrupted when dropped.

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    GraphNodeComponentsOnTheWire, NodeBackgroundWorkStateOnTheWire, NodeHealthOnTheWire,
    NodeStateOnTheWire,
};
use streamlib_runtime_client_contract::runtime_log_file_paths::LOG_ROTATE_BYTES_ENVIRONMENT_VARIABLE;

use super::staging::SCENE_RENDER_NODE_TYPE_ENDS;

/// The lines `tatolab projects` heads its listing with.
pub(super) const PROJECTS_HEADER_LINES: usize = 1;

/// Every state `tatolab projects` lists a project in.
pub(super) const PROJECT_STATES: [&str; 5] =
    ["running", "closed", "failed", "preparing", "closing"];

/// Where a test build of the runtime keeps the machine's directories, and the port its local API
/// listens on; `streamlib_runtime_client_contract` names them only in a test build.
pub(super) const TEST_MACHINE_ROOT_ENVIRONMENT_VARIABLE: &str = "TATOLAB_TEST_MACHINE_ROOT";
pub(super) const TEST_LOOPBACK_HTTP_PORT_ENVIRONMENT_VARIABLE: &str =
    "TATOLAB_TEST_LOOPBACK_HTTP_PORT";

/// The records the runtime writes, by level and target.
pub(super) const TRACING_FILTER_ENVIRONMENT_VARIABLE: &str = "RUST_LOG";

/// Longest the runtime may take to answer once started, and to end once interrupted.
pub(super) const RUNTIME_ANSWERS_WITHIN: Duration = Duration::from_secs(60);
pub(super) const RUNTIME_ENDS_WITHIN: Duration = Duration::from_secs(30);

/// Refused unless `runtime_unit` was built to keep the machine's directories under
/// `TATOLAB_TEST_MACHINE_ROOT`: a unit built without it would take this machine's real runtime
/// lock, state directory and local API socket.
pub(super) fn refuse_a_unit_that_would_take_the_machine_s_runtime(
    runtime_unit: &Path,
) -> Result<()> {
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

pub(super) const TATOLABD: &str = "tatolabd";
pub(super) const TATOLAB: &str = "tatolab";

/// The runtime unit's executable `name`.
pub(super) fn runtime_executable(runtime_unit: &Path, name: &str) -> PathBuf {
    runtime_unit.join("bin").join(name)
}

/// The environment the runtime runs in: its machine directories under `machine_root`, its local
/// API on `loopback_port`, its logs never rolling over, as the project's log is read whole, and
/// writing the records `tracing_filter` admits, or those it would for the caller.
pub(super) fn runtime_environment(
    machine_root: &Path,
    loopback_port: u16,
    tracing_filter: Option<&str>,
) -> Vec<(&'static str, String)> {
    let mut environment = vec![
        (
            TEST_MACHINE_ROOT_ENVIRONMENT_VARIABLE,
            machine_root.display().to_string(),
        ),
        (
            TEST_LOOPBACK_HTTP_PORT_ENVIRONMENT_VARIABLE,
            loopback_port.to_string(),
        ),
        (LOG_ROTATE_BYTES_ENVIRONMENT_VARIABLE, "0".to_owned()),
    ];
    if let Some(tracing_filter) = tracing_filter {
        environment.push((
            TRACING_FILTER_ENVIRONMENT_VARIABLE,
            tracing_filter.to_owned(),
        ));
    }
    environment
}

/// The runtime this command started, under its own machine root: interrupted and waited for when
/// dropped, so a failed run never leaves it behind.
pub(super) struct RuntimeUnderItsOwnRoot {
    tatolabd: Child,
    tatolab: PathBuf,
    environment: Vec<(&'static str, String)>,
    _machine_root: tempfile::TempDir,
}

impl RuntimeUnderItsOwnRoot {
    /// Start `runtime_unit`, its output to `log`, writing the records `tracing_filter` admits.
    pub(super) fn start(
        runtime_unit: &Path,
        log: &Path,
        tracing_filter: Option<&str>,
    ) -> Result<Self> {
        // Short, as the path of the runtime's socket inside it has room for about 100 characters.
        let machine_root = tempfile::Builder::new().prefix("r-").tempdir()?;
        let loopback_port = std::net::TcpListener::bind("127.0.0.1:0")?
            .local_addr()?
            .port();
        let environment = runtime_environment(machine_root.path(), loopback_port, tracing_filter);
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

    /// The pid of the runtime's `tatolabd`.
    pub(super) fn pid(&self) -> u32 {
        self.tatolabd.id()
    }

    /// `tatolab <arguments>`, killed and refused if it does not answer within
    /// `RUNTIME_ANSWERS_WITHIN`.
    pub(super) fn tatolab(&self, arguments: &[&str]) -> Result<std::process::Output> {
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

    /// What the runtime answers `operation` with `params`; refused with its refusal.
    pub(super) fn call<Answer: serde::de::DeserializeOwned>(
        &self,
        operation: &str,
        params: &serde_json::Value,
    ) -> Result<Answer> {
        let answered = self.tatolab(&["call", operation, "--params", &params.to_string()])?;
        anyhow::ensure!(
            answered.status.success(),
            "the runtime refused {operation}: {}{}",
            String::from_utf8_lossy(&answered.stdout),
            String::from_utf8_lossy(&answered.stderr)
        );
        serde_json::from_slice(&answered.stdout)
            .with_context(|| format!("what the runtime answered {operation}"))
    }

    /// The `tatolab projects` line of the one project this runtime runs.
    pub(super) fn the_project_listing(&self) -> Result<ProjectListing> {
        let listed = String::from_utf8_lossy(&self.tatolab(&["projects"])?.stdout).into_owned();
        Ok(ProjectListing::of(
            listed
                .lines()
                .skip(PROJECTS_HEADER_LINES)
                .find(|line| !line.trim().is_empty())
                .map(str::to_owned),
        ))
    }

    /// The first node of the project, as `listing` lists it, that is not running, ready, healthy
    /// and done with its background work, or `None` once every node is.
    pub(super) fn a_node_not_ready(
        &self,
        listing: &ProjectListing,
    ) -> Result<Option<NodeNotReady>> {
        Ok(self.nodes_of_the_project(listing)?.not_ready)
    }

    /// The nodes of the project `listing` lists, as `tatolab graph` shows them.
    pub(super) fn nodes_of_the_project(&self, listing: &ProjectListing) -> Result<NodesOfAProject> {
        let not_answered = |why: String| NodesOfAProject {
            not_ready: Some(NodeNotReady::StillStarting(why)),
            scene_renders_drawing: 0,
        };
        let Some(project_id) = listing.project_id() else {
            return Ok(not_answered("the project is not listed yet".to_owned()));
        };
        let answered = self.tatolab(&["graph", "--project", project_id])?;
        if !answered.status.success() {
            return Ok(not_answered(format!(
                "its graph is not answered yet: {}",
                String::from_utf8_lossy(&answered.stderr).trim()
            )));
        }
        let graph: serde_json::Value =
            serde_json::from_slice(&answered.stdout).context("tatolab graph's answer")?;
        NodesOfAProject::of(&graph)
    }
}

/// What a wait on a project reads of its nodes.
#[derive(Debug, PartialEq)]
pub(super) struct NodesOfAProject {
    /// The first node not running, ready, healthy and done with its background work.
    pub(super) not_ready: Option<NodeNotReady>,
    /// How many Scene Renders have drawn a frame.
    pub(super) scene_renders_drawing: usize,
}

/// The timing Scene Render reports of each frame it drew.
const WHOLE_FRAME_TIMING: &str = "whole frame";

impl NodesOfAProject {
    /// What `graph`, as `tatolab graph` answers it, says of its nodes.
    pub(super) fn of(graph: &serde_json::Value) -> Result<Self> {
        let has_drawn = |node: &&serde_json::Value| {
            node["type"]
                .as_str()
                .is_some_and(|node_type| node_type.ends_with(SCENE_RENDER_NODE_TYPE_ENDS))
                && node["components"]["metrics"]["timings"]
                    .as_array()
                    .is_some_and(|timings| {
                        timings
                            .iter()
                            .any(|timing| timing["name"] == WHOLE_FRAME_TIMING)
                    })
        };
        Ok(Self {
            not_ready: first_node_not_ready(graph)?,
            scene_renders_drawing: every_node_of(graph)?.into_iter().filter(has_drawn).count(),
        })
    }
}

/// The project's line in `tatolab projects`, when it is listed, and the state the line names.
#[derive(Debug, PartialEq)]
pub(super) struct ProjectListing {
    pub(super) line: Option<String>,
    pub(super) state: ProjectState,
}

/// A project's state, as `tatolab projects` lists it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ProjectState {
    Failed,
    /// Loaded and running, past its preparing.
    Running,
    /// Not listed yet, preparing, or closing.
    Other,
}

impl ProjectListing {
    /// The project `tatolab projects` lists as `line`, if it lists one.
    pub(super) fn of(line: Option<String>) -> Self {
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

    /// The id the project is open under, when it is listed.
    pub(super) fn project_id(&self) -> Option<&str> {
        self.line.as_deref()?.split_whitespace().next()
    }

    /// The line listing the project, or why there is none.
    pub(super) fn line_or_not_listed(&self) -> &str {
        self.line.as_deref().unwrap_or("the project is not listed")
    }
}

/// Why a node is not running, ready and healthy.
#[derive(Debug, PartialEq)]
pub(super) enum NodeNotReady {
    /// Still coming up: not running yet, running and not ready, or doing work in the background
    /// that a measurement would hold the cost of.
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
pub(super) fn every_node_of(graph: &serde_json::Value) -> Result<Vec<&serde_json::Value>> {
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

/// The first node of `graph`, as `tatolab graph` answers it, that is not running, reported
/// healthy by the runtime and done with its background work; an unhealthy node comes before one
/// still starting or at work. A node that keeps no state has neither state nor health and is left
/// out.
pub(super) fn first_node_not_ready(graph: &serde_json::Value) -> Result<Option<NodeNotReady>> {
    use serde::Deserialize as _;
    let mut still_starting = None;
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
                let under_way = components
                    .background_work
                    .iter()
                    .find(|work| work.state == NodeBackgroundWorkStateOnTheWire::UnderWay);
                match under_way {
                    None => continue,
                    Some(work) => NodeNotReady::StillStarting(format!(
                        "{name} is still at work in the background: {}",
                        work.name
                    )),
                }
            }
            (_, Some(NodeHealthOnTheWire::Raising | NodeHealthOnTheWire::Failed))
            | (
                Some(
                    NodeStateOnTheWire::Stopping
                    | NodeStateOnTheWire::Stopped
                    | NodeStateOnTheWire::Error,
                ),
                _,
            ) => return Ok(Some(NodeNotReady::Unhealthy(why()))),
            _ => NodeNotReady::StillStarting(why()),
        };
        still_starting.get_or_insert(not_ready);
    }
    Ok(still_starting)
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

#[cfg(test)]
mod tests;
