// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! `tatolab`: `new` writes a project; `open`, `close`, `reload`, `dev`, `rm`,
//! `projects` and `clock` open and manage the projects the machine's runtime holds; `graph`, `logs`,
//! `record` and `mcp` observe them; `recordings` manages what `record` saved; `call` runs any
//! operation by name — each through the runtime's local API socket, at its fixed path; `logs` also
//! reads a project's JSONL log files; `enable-virtual-camera` grants this machine's users the
//! virtual camera's loopback device, once; `--version` adds the runtime's description to the CLI's
//! own version. No verb starts a runtime.

#![allow(
    clippy::disallowed_macros,
    reason = "stdout and stderr are this binary's output channel to the user"
)]

mod cli_and_runtime_version_flag;
mod enable_virtual_camera_verb;
mod local_api_connected_stream;
mod local_api_connection;
mod local_api_mcp_stdio_pipe;
mod local_api_mcp_tool_client;
mod local_api_unix_socket_http_client;
mod machine_runtime_local_api_socket;
mod operation_call_verb;
mod performance_recording_verb;
mod process_signal_handling;
mod project_actions_on_the_runtime;
mod project_argument_resolution_through_the_listing;
mod project_code_check_verb;
mod project_followed_and_reloaded_on_every_save;
mod project_log_records_from_the_runtime;
mod project_source_change_watcher;
mod runtime_description_the_cli_reads;
mod runtime_gone_while_following_a_project;
mod runtime_log_record_decoding_and_filters;
mod runtime_logs_verb;
mod runtime_observation_verbs;
mod saved_recordings_verb;
mod verb_output_table;
mod verb_standard_output;

#[cfg(test)]
#[path = "../tests/common/stub_local_api_server.rs"]
mod stub_local_api_server;

#[cfg(test)]
#[path = "../tests/common/runtime_log_line_fixtures.rs"]
mod runtime_log_line_fixtures;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{CommandFactory, Parser, Subcommand};

use crate::enable_virtual_camera_verb::{
    EnableVirtualCameraRequest, run_the_enable_virtual_camera_verb,
};
use crate::project_actions_on_the_runtime::{
    PROJECT_ARGUMENT_HELP, PROJECT_ARGUMENT_LONG_HELP, ProjectActionTool,
};

/// A command that ends `tatolab` with a message on stderr and an exit code.
#[derive(Debug)]
pub(crate) struct TatolabCommandFailure {
    /// What went wrong, printed after `error: `; `None` when the failing step already said why.
    pub(crate) message_for_the_user: Option<String>,
    /// The code `tatolab` exits with.
    pub(crate) exit_code: u8,
}

impl TatolabCommandFailure {
    /// A refusal: `error: <message>`, exit 1.
    pub(crate) fn refused(message_for_the_user: String) -> Self {
        Self {
            message_for_the_user: Some(message_for_the_user),
            exit_code: 1,
        }
    }
}

#[cfg(test)]
impl TatolabCommandFailure {
    /// The message of the refusal `command_outcome` failed with, asserting it exits 1.
    pub(crate) fn refusal_message_of<CommandSuccess: std::fmt::Debug>(
        command_outcome: Result<CommandSuccess, TatolabCommandFailure>,
    ) -> String {
        let command_failure = command_outcome.expect_err("the command must refuse");
        assert_eq!(command_failure.exit_code, 1, "a refusal exits 1");
        command_failure
            .message_for_the_user
            .expect("a refusal names its reason")
    }
}

#[derive(Parser)]
#[command(
    name = "tatolab",
    disable_version_flag = true,
    arg_required_else_help = true,
    about = "Tatolab — write a project, run it on this machine's runtime, and manage and \
             observe the projects the runtime holds open.",
    disable_help_subcommand = true
)]
struct TatolabCommandLine {
    /// Print this CLI's version and, when a runtime answers, the runtime's description.
    #[arg(short = 'V', long = "version")]
    print_the_cli_and_runtime_versions: bool,
    #[command(subcommand)]
    verb: Option<TatolabVerb>,
}

#[derive(Subcommand)]
enum TatolabVerb {
    /// Create a new project on the runtime, print the action, and return.
    #[command(
        long_about = "Create a project in DIRECTORY, or with none in a folder <adjective>-<noun> \
                      the runtime draws under ~/tatolab-projects, and queue its open: the runtime writes \
                      the starter — tatolab-project.json, comps/main.comp.json holding the \
                      test pattern's one source, pyproject.toml, .python-version and \
                      .gitignore — or, with --sample, copies that sample project the runtime \
                      carries, commits it as the project's first revision, then makes its .venv \
                      and opens the project, running, under the folder's name. A DIRECTORY already holding one of those files fails the \
                      action with nothing written, and a sample the runtime does not carry is \
                      refused, naming the ones it does. Needs the runtime running."
    )]
    New {
        /// Where to create the project (default: a new folder under ~/tatolab-projects).
        directory: Option<PathBuf>,
        /// The sample project the runtime carries to start from, by name.
        #[arg(long = "sample", value_name = "NAME")]
        sample_name: Option<String>,
    },
    /// Open this project: queue its load, running, print the action, and return.
    #[command(
        long_about = "Queue an open of the project on its action queue and return at \
                      once: once the project's earlier actions have run, the runtime makes its \
                      .venv when it does not run, reads each comp under comps/ and loads the \
                      project as one graph placing every comp, running on the clock \
                      tatolab-project.json names, asking for a camera or microphone a node \
                      claims; a project whose start is refused is started again by the runtime \
                      by itself. The project stays open and running across the runtime's \
                      restarts until `tatolab close` or `tatolab rm`. A comp whose graph \
                      document fails to read is left out, with why on the project and in its \
                      log, and the other comps run. A project still holding a streams/ folder \
                      is refused: streams are no longer supported. Refused when the project is \
                      already open (`tatolab reload` re-reads it). Prints `<action> queued: \
                      open of <project>` and how to follow it with `tatolab logs -f`; `tatolab \
                      projects` shows the project `preparing` until the open has run. An open project runs: nothing else \
                      starts it, and `tatolab close` is how it stops. Exits 0 once queued, and \
                      1 only when the request is refused or no runtime answers."
    )]
    Open {
        /// The project's directory (default: the working directory).
        #[arg(long = "dir", value_name = "DIR")]
        project_directory: Option<PathBuf>,
    },
    /// Close this project: stop and unload it, deleting nothing.
    #[command(
        long_about = "Queue a close of the project on its action queue: once the \
                      project's earlier actions have run, the project stops, is unloaded \
                      and is recorded closed, so the runtime leaves it unloaded across its \
                      restarts until `tatolab open` runs it again from scratch. Closing is how a \
                      project stops. Nothing is deleted: its files and its .venv stay. Refused \
                      when the project is not open. Prints `<action> queued: close of <project>` \
                      and how to follow it with `tatolab logs -f`."
    )]
    Close {
        /// The project's directory (default: the working directory).
        #[arg(long = "dir", value_name = "DIR")]
        project_directory: Option<PathBuf>,
    },
    /// Reload this open project: queue a soft re-read of its comps from disk.
    #[command(
        long_about = "Queue a reload of the open project on its action queue and return \
                      at once: the runtime reads every comp again; while the project's \
                      node code and dependency files are as they were at its load, it \
                      brings the running graph to its comps in place, and otherwise loads \
                      the project again under the same id, retrying a failed one. A hard \
                      reload, which starts the project from scratch, is `tatolab close` then \
                      `tatolab open`. With --from-scratch the project is first brought to \
                      this runtime from nothing: each import it records is copied again from its \
                      source, its first-party packages are locked at this runtime's version, \
                      its .venv is removed and made again, and the project is loaded again; \
                      --remove-unrecorded-imports also moves each folder under imports/ that \
                      tatolab-project.json records no import in to the Trash. Refused \
                      when the project is not open (`tatolab open` opens it). Prints `<action> queued: load of <project>` and how to follow \
                      it with `tatolab logs -f`."
    )]
    Reload {
        /// The project's directory (default: the working directory).
        #[arg(long = "dir", value_name = "DIR")]
        project_directory: Option<PathBuf>,
        /// Lock the project's first-party packages at this runtime's version and make its .venv again.
        #[arg(long = "from-scratch")]
        from_scratch: bool,
        /// Move each folder under imports/ the project file records no import in to the Trash.
        #[arg(long = "remove-unrecorded-imports", requires = "from_scratch")]
        remove_unrecorded_imports: bool,
    },
    /// Queue a load of this project, follow its log, and queue another on every saved edit.
    #[command(
        long_about = "`open`, which runs the project — or `reload`, when the project is already \
                      open — then the project's log followed — each \
                      record under the project's folder name — plus a watch on the project's .py files, graph documents, \
                      tatolab-project.json and pyproject.toml: each settled save queues a \
                      reload, which brings the project to its files, and is refused once the \
                      project is closed; a saved .py file first refreshes \
                      every fragment whose graph generator its module defines. A save whose \
                      project fails to load \
                      records it failed, with why in the log, until a save that loads. Ctrl-C ends dev and leaves the project open. When the runtime \
                      goes away, dev says so, waits for it, and follows the log again as the \
                      restarted runtime re-loads the project from its records."
    )]
    Dev {
        /// The project's directory (default: the working directory).
        #[arg(long = "dir", value_name = "DIR")]
        project_directory: Option<PathBuf>,
    },
    /// Remove this project from the runtime: unload it and forget it.
    #[command(
        long_about = "Queue the removal of the whole project on its action queue: once \
                      the project's earlier actions have run, it is unloaded and \
                      forgotten, so the runtime no longer re-loads it. No file is deleted. Prints \
                      `<action> queued: remove of <project>` and exits 0 once queued; \
                      `tatolab projects` shows the project `closing` until it is done."
    )]
    Rm {
        /// The project's directory (default: the working directory).
        #[arg(long = "dir", value_name = "DIR")]
        project_directory: Option<PathBuf>,
    },
    /// Cancel a project action: drop a queued one, or stop a running load at its step.
    #[command(
        long_about = "Cancel the project action ACTION, the id `open`, `reload`, `close`, `dev` or `rm` \
                      printed. A queued action is dropped and its project's record stays as \
                      they were; prints `<action> canceled`. A running open or load stops at \
                      the step it is on — a running uv sync is killed and a half-made \
                      .venv removed — and the project stays as recorded; \
                      prints `<action> canceling` and ends canceled. A running close or rm has \
                      begun unloading and cannot be cut short: it is refused, and ends done."
    )]
    Cancel {
        /// The project action's id.
        action: String,
    },
    /// List the open projects the runtime holds: preparing, running, failed, closing or closed, and why each failed.
    Projects,
    /// Run a project's scaled clock at another scale, live.
    #[command(
        long_about = "Project time carries on from where it stands at the new scale — 0.5 runs the \
                      project at half speed, 1 at real time — and every node's time, write stamps \
                      and continuous pace follow it. Above 1 the clock runs in steps of its \
                      step_ns, paced at the scale, behind the step barrier every node runs on. \
                      Refused for a project on the real or a stepped clock, and for a scale above 1 \
                      while the project holds a node that paces itself and is not paced by real \
                      time. Live only: the project's next open runs the clock its \
                      tatolab-project.json names.",
        override_usage = "tatolab clock [PROJECT] --scale <SCALE>"
    )]
    Clock {
        #[arg(help = PROJECT_ARGUMENT_HELP, long_help = PROJECT_ARGUMENT_LONG_HELP)]
        project: Option<String>,
        /// Project seconds per machine second from now on.
        #[arg(long = "scale", required = true, value_parser = finite_project_clock_scale)]
        scale: f64,
    },
    /// Export the runtime's live graph as JSON: every open project's, or one's.
    #[command(
        long_about = "Nodes, ports, links, channel names, states and metrics, as the runtime \
                      reports them right now: every open project under the machine's name, or with \
                      --project that project's graph alone, a node placing each of its comps."
    )]
    Graph {
        /// Only this open project's graph.
        #[arg(long = "project", value_name = "PROJECT")]
        requested_project: Option<String>,
    },
    /// Record when each node of an open project runs, into a file Perfetto opens.
    #[command(
        long_about = "The runtime records the project for --seconds and saves the recording \
                      outside the project's folder, as a .pftrace file https://ui.perfetto.dev \
                      opens: one track for each node that ran, one slice for each of its runs, \
                      with the tick it was for, if any, and the processor time its thread spent, left out \
                      on Windows. Waits until it is saved, then prints the file, how many \
                      events it holds and how many were lost. Ctrl-C leaves the recording to end \
                      by itself at --seconds, saved in the file printed as it began. Refused while the \
                      project is being recorded."
    )]
    Record {
        #[arg(help = PROJECT_ARGUMENT_HELP, long_help = PROJECT_ARGUMENT_LONG_HELP)]
        project: Option<String>,
        /// How many seconds to record, at least 1; `tatolab recordings limits` prints the most.
        #[arg(
            long = "seconds",
            default_value_t = 5,
            value_parser = clap::value_parser!(u32).range(1..)
        )]
        seconds: u32,
        /// Count what the graphics card does in each pass too, such as the triangles drawn and how
        /// often its shaders ran, which slows the card a little.
        #[arg(long = "count-graphics-work")]
        count_graphics_work: bool,
        /// Count each mesh of a pass by itself as well, which `tatolab recordings meshes` prints,
        /// for the passes of a node that names its meshes. It slows the card much more: take times
        /// from another recording.
        #[arg(long = "count-each-mesh")]
        count_each_mesh: bool,
    },
    /// List the performance recordings the runtime saved, or rename, keep, export,
    /// delete or question one.
    #[command(
        long_about = "Without a subcommand, lists every recording `tatolab record`, Studio or an \
                      agent made, the latest first: its name, project, when it began, how long it \
                      records, its size, and the id each subcommand takes. When all of them pass \
                      the limit, a new one deletes the oldest that are not kept."
    )]
    Recordings {
        #[command(subcommand)]
        subcommand: Option<saved_recordings_verb::SavedRecordingsSubcommand>,
    },
    /// Run any operation the runtime serves to agents, by name, and print its JSON answer.
    #[command(
        long_about = "Run OPERATION with --params, the JSON object `describe_operations` states \
                      its params as: a tool the runtime lists is called by its own name, and \
                      any other operation through `call_operation`. Prints the operation's \
                      answer as JSON and exits 0, or prints the runtime's refusal as JSON — its \
                      refusal_code, the place it names and a suggested_call when it knows one \
                      — and exits 1. `tatolab call list_operation_groups` lists every \
                      operation."
    )]
    Call {
        /// The operation, by the name `list_operation_groups` lists.
        operation: String,
        /// The operation's params, one JSON object (default: `{}`).
        #[arg(
            long = "params",
            value_name = "JSON",
            value_parser = operation_call_verb::operation_params_argument
        )]
        params: Option<serde_json::Map<String, serde_json::Value>>,
    },
    /// Check this project's code without running it, printing each finding at its place.
    #[command(
        long_about = "The runtime checks the project's code as it is on disk, with nothing \
                      loaded: each Python module its node type listing names, or each PATH, is \
                      imported in the project's interpreter by the reader that loads the node. \
                      Prints one line per finding, `path:line:column: finding_code: words` — a \
                      declaration the reader refuses, a module that does not import, or a node \
                      declared in a retired form, a warning naming its replacement — then a \
                      line with the verdict. With --json, prints the runtime's answer whole. \
                      Exits 0 when the check passed (warnings alone pass), 1 when it found an \
                      error, and 2 when it did not run to its end or did not run at all, such as \
                      a check that ran past its 60 seconds or no runtime answering."
    )]
    Check {
        /// The files to check (default: every module the project's node type listing names).
        #[arg(value_name = "PATH")]
        paths: Vec<PathBuf>,
        /// The project's directory (default: the working directory).
        #[arg(long = "dir", value_name = "DIR")]
        project_directory: Option<PathBuf>,
        /// Print the runtime's answer as JSON instead of one line per finding.
        #[arg(long = "json")]
        answer_as_json: bool,
    },
    /// Read a project's log: every record it and its loads wrote.
    #[command(
        long_about = "Reads a project's log as the runtime reads it from the project's folder, \
                      oldest record first, by an opaque cursor — every record it and \
                      its loads wrote, or, with --project or --action, those of the open project's \
                      run or of one project action. The project is --dir, else the working directory; -f \
                      keeps following."
    )]
    Logs(runtime_logs_verb::RuntimeLogsVerbArguments),
    /// Connect an MCP host to the runtime over this command's stdin and stdout.
    #[command(
        long_about = "For an MCP host to launch: `claude mcp add tatolab -- tatolab mcp`, or `ssh \
                      <machine> tatolab mcp` for the runtime on another machine. Copies bytes \
                      between stdio and the runtime's MCP server, through its local API socket, \
                      without reading them. A project the host opens is recorded by the runtime and \
                      outlives this connection."
    )]
    Mcp,
    /// Set up what a VirtualCameraSink needs on this machine, once.
    #[command(
        long_about = "On Windows, install Tato Studio Camera for the person running this, with no \
                      administrator asked; run it again after an update. On Linux, install the \
                      standard grant behind the virtual camera's loopback door: load v4l2loopback \
                      with no devices (persisted in modules-load.d and modprobe.d) and tag its \
                      control node `uaccess` for the logged-in user. One privileged step through \
                      pkexec (sudo in a headless shell); the engine never runs it."
    )]
    EnableVirtualCamera {
        /// Say what would be installed and change nothing.
        #[arg(long = "print")]
        print_without_enabling: bool,
        /// Windows: take Tato Studio Camera off this person's cameras again.
        #[arg(long, conflicts_with = "print_without_enabling")]
        remove: bool,
    },
}

/// The working directory a project defaults to.
pub(crate) fn caller_working_directory() -> Result<PathBuf, TatolabCommandFailure> {
    std::env::current_dir().map_err(|io_failure| {
        TatolabCommandFailure::refused(format!("cannot read the working directory: {io_failure}"))
    })
}

fn main() -> ExitCode {
    let command_line = TatolabCommandLine::parse();
    let command_outcome = match (
        command_line.print_the_cli_and_runtime_versions,
        command_line.verb,
    ) {
        (true, _) => cli_and_runtime_version_flag::print_the_cli_and_runtime_versions(),
        (false, Some(verb)) => run_one_verb(verb),
        (false, None) => TatolabCommandLine::command()
            .error(
                clap::error::ErrorKind::MissingSubcommand,
                "name a verb, or pass --version",
            )
            .exit(),
    };
    match command_outcome {
        Ok(exit_code) => ExitCode::from(exit_code),
        Err(command_failure) => {
            if let Some(message_for_the_user) = command_failure.message_for_the_user {
                eprintln!("error: {message_for_the_user}");
            }
            ExitCode::from(command_failure.exit_code)
        }
    }
}

/// Run `verb` to its outcome.
/// `--scale`'s value as a finite number; JSON carries no infinity or NaN.
fn finite_project_clock_scale(scale_argument: &str) -> Result<f64, String> {
    let scale: f64 = scale_argument
        .parse()
        .map_err(|parse_error| format!("`{scale_argument}` is not a number: {parse_error}"))?;
    if scale.is_finite() {
        Ok(scale)
    } else {
        Err(format!("`{scale_argument}` is not a finite number"))
    }
}

fn run_one_verb(verb: TatolabVerb) -> Result<u8, TatolabCommandFailure> {
    match verb {
        TatolabVerb::New {
            directory,
            sample_name,
        } => caller_working_directory().and_then(|caller_working_directory| {
            project_actions_on_the_runtime::create_project(
                &caller_working_directory,
                directory.as_deref(),
                sample_name.as_deref(),
            )
        }),
        TatolabVerb::Open {
            project_directory, ..
        } => caller_working_directory().and_then(|caller_working_directory| {
            project_actions_on_the_runtime::queue_a_project_action(
                ProjectActionTool::OpenProject,
                "open",
                &caller_working_directory,
                project_directory.as_deref(),
            )
        }),
        TatolabVerb::Close { project_directory } => {
            caller_working_directory().and_then(|caller_working_directory| {
                project_actions_on_the_runtime::queue_a_project_action(
                    ProjectActionTool::CloseProject,
                    "close",
                    &caller_working_directory,
                    project_directory.as_deref(),
                )
            })
        }
        TatolabVerb::Reload {
            project_directory,
            from_scratch,
            remove_unrecorded_imports,
        } => caller_working_directory().and_then(|caller_working_directory| {
            project_actions_on_the_runtime::reload_project(
                &caller_working_directory,
                project_directory.as_deref(),
                from_scratch,
                remove_unrecorded_imports,
            )
        }),
        TatolabVerb::Dev { project_directory } => {
            caller_working_directory().and_then(|caller_working_directory| {
                project_followed_and_reloaded_on_every_save::follow_the_project_log_and_load_the_project_on_every_save(
                    &caller_working_directory,
                    project_directory.as_deref(),
                )
            })
        }
        TatolabVerb::Rm { project_directory } => {
            caller_working_directory().and_then(|caller_working_directory| {
                project_actions_on_the_runtime::remove_project(
                    &caller_working_directory,
                    project_directory.as_deref(),
                )
            })
        }
        TatolabVerb::Cancel { action } => project_actions_on_the_runtime::cancel_project_action(&action),
        TatolabVerb::Projects => project_actions_on_the_runtime::list_open_projects(),
        TatolabVerb::Clock { project, scale } => {
            project_actions_on_the_runtime::set_project_clock_scale(project.as_deref(), scale)
        }
        TatolabVerb::Record {
            project,
            seconds,
            count_graphics_work,
            count_each_mesh,
        } => performance_recording_verb::record_an_open_project(
            project.as_deref(),
            seconds,
            count_graphics_work,
            count_each_mesh,
        ),
        TatolabVerb::Recordings { subcommand } => {
            saved_recordings_verb::list_or_change_the_saved_recordings(subcommand)
        }
        TatolabVerb::Graph { requested_project } => {
            runtime_observation_verbs::print_local_api_tool_result_of_the_running_runtime(
                runtime_observation_verbs::GRAPH_TOOL_NAME,
                runtime_observation_verbs::graph_tool_arguments(requested_project.as_deref()),
            )
        }
        TatolabVerb::Call { operation, params } => {
            operation_call_verb::call_an_operation_of_the_running_runtime(
                &operation,
                params.unwrap_or_default(),
            )
        }
        TatolabVerb::Check {
            paths,
            project_directory,
            answer_as_json,
        } => caller_working_directory().and_then(|caller_working_directory| {
            project_code_check_verb::check_the_project_code_on_the_running_runtime(
                &project_code_check_verb::ProjectCodeCheckAsked {
                    caller_working_directory: &caller_working_directory,
                    project_directory: project_directory.as_deref(),
                    paths: &paths,
                    answer_as_json,
                },
            )
        }),
        TatolabVerb::Logs(logs_arguments) => runtime_logs_verb::run_runtime_logs_verb(logs_arguments),
        TatolabVerb::Mcp => local_api_mcp_stdio_pipe::pipe_stdio_to_the_running_runtimes_mcp_server(),
        TatolabVerb::EnableVirtualCamera {
            print_without_enabling,
            remove,
        } => run_the_enable_virtual_camera_verb(EnableVirtualCameraRequest::from_flags(
            print_without_enabling,
            remove,
        )),
    }
}
