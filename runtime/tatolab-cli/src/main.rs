// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! `tatolab`: `new` writes a stream project; `open`, `close`, `play`, `reload`, `dev`, `stop`, `pause`, `resume`, `rm`,
//! `streams` and `clock` load and manage the streams the machine's runtime holds; `graph`, `logs` and
//! `mcp` observe them; `call` runs any operation by name — each through the runtime's local API socket, at its fixed path; `logs` also reads a stream's JSONL log files; `enable-virtual-camera` grants this
//! machine's users the virtual camera's loopback device, once; `--version` adds the runtime's
//! description to the CLI's own version. No verb starts a runtime.

#![allow(
    clippy::disallowed_macros,
    reason = "stdout and stderr are this binary's output channel to the user"
)]

mod cli_and_runtime_version_flag;
mod local_api_connection;
mod local_api_mcp_stdio_pipe;
mod local_api_mcp_tool_client;
mod local_api_unix_socket_http_client;
mod machine_runtime_local_api_socket;
mod operation_call_verb;
mod process_signal_handling;
mod project_code_check_verb;
mod project_log_records_from_the_runtime;
mod project_source_change_watcher;
mod runtime_description_the_cli_reads;
mod runtime_gone_while_following_a_stream;
mod runtime_log_record_decoding_and_filters;
mod runtime_logs_verb;
mod runtime_observation_verbs;
mod stream_actions_on_the_runtime;
mod stream_argument_resolution_through_the_listing;
mod stream_followed_and_reloaded_on_every_save;
mod verb_output_table;
mod verb_standard_output;
mod virtual_camera_loopback_permission_grant;

#[cfg(test)]
#[path = "../tests/common/stub_local_api_server.rs"]
mod stub_local_api_server;

#[cfg(test)]
#[path = "../tests/common/runtime_log_line_fixtures.rs"]
mod runtime_log_line_fixtures;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{CommandFactory, Parser, Subcommand};

use crate::stream_actions_on_the_runtime::{
    STREAM_ARGUMENT_HELP, STREAM_ARGUMENT_LONG_HELP, StreamActionTool,
};
use crate::virtual_camera_loopback_permission_grant::VirtualCameraGrantTargetMachine;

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
    about = "Tatolab — write a stream project, run it on this machine's runtime, and manage and \
             observe the streams the runtime holds.",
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
    /// Create a new stream project on the runtime, print the action, and return.
    #[command(
        long_about = "Create a project in DIRECTORY, or with none in a folder <adjective>-<noun> \
                      the runtime draws under ~/streams, and queue its open: the runtime writes \
                      the starter — tatolab-project.json, streams/main.graph.json holding the \
                      test pattern's one source, pyproject.toml, .python-version and \
                      .gitignore — or, with --sample, copies that sample project the runtime \
                      carries, commits it as the project's first revision, then makes its .venv \
                      and loads the stream, held stopped until `tatolab play`, under the \
                      folder's name. A DIRECTORY already holding one of those files fails the \
                      action with nothing written, and a sample the runtime does not carry is \
                      refused, naming the ones it does. Needs the runtime running."
    )]
    New {
        /// Where to create the project (default: a new folder under ~/streams).
        directory: Option<PathBuf>,
        /// The sample project the runtime carries to start from, by name.
        #[arg(long = "sample", value_name = "NAME")]
        sample_name: Option<String>,
    },
    /// Open this project: queue the load of its streams, held stopped, print the action, and return.
    #[command(
        long_about = "Queue an open of the project on its stream action queue and return at \
                      once: once the project's earlier actions have run, the runtime makes its \
                      .venv when it does not run, reads every graph document in the project \
                      outside its hidden folders, and loads each as its own stream, held with its \
                      playback stopped so its graph reads and edits; `tatolab play` plays it. \
                      The project stays open across the runtime's restarts until `tatolab close` \
                      or `tatolab rm`. A stream whose graph document fails to read or load is \
                      recorded failed, with why in the project's log, until a load of the fixed \
                      document replaces it. Refused when the project is already open (`tatolab \
                      reload` re-reads it). Prints `<action> queued: open of <project>` and how \
                      to follow it with `tatolab logs -f`; `tatolab streams` shows each stream \
                      `preparing` until the open has run. With --play it queues `tatolab play`'s \
                      playback behind the open too, printing its action after the open's. Exits \
                      0 once queued, and 1 only when the request is refused or no runtime \
                      answers."
    )]
    Open {
        /// The project's directory (default: the working directory).
        #[arg(long = "dir", value_name = "DIR")]
        project_directory: Option<PathBuf>,
        /// Queue the project's playback behind its open.
        #[arg(long = "play")]
        play_once_open: bool,
    },
    /// Close this project: end its playback and unload its streams, deleting nothing.
    #[command(
        long_about = "Queue a close of the project on its stream action queue: once the \
                      project's earlier actions have run, its playback ends and every stream of \
                      it is unloaded and recorded closed, so the runtime leaves it unloaded \
                      across its restarts until `tatolab open`. Nothing is deleted: its files and \
                      its .venv stay. Refused when the project is not open. Prints `<action> \
                      queued: close of <project>` and how to follow it with `tatolab logs -f`."
    )]
    Close {
        /// The project's directory (default: the working directory).
        #[arg(long = "dir", value_name = "DIR")]
        project_directory: Option<PathBuf>,
    },
    /// Play this open project: start its held streams fresh from the graph each holds.
    #[command(
        long_about = "Queue the playback of the open project on its stream action queue: once \
                      the project's earlier actions have run, each stream it holds stopped \
                      starts fresh from the graph it holds, edits made while stopped included, \
                      reading no graph document and making no .venv. Each stream is recorded \
                      running, so the runtime plays the project across its restarts until \
                      `tatolab stop`. Refused when the project is not open (`tatolab open` \
                      opens it), is paused (`tatolab resume` resumes it) or already plays. \
                      Prints `<action> queued: start_playback of <project>` and how to follow it \
                      with `tatolab logs -f`."
    )]
    Play {
        /// The project's directory (default: the working directory).
        #[arg(long = "dir", value_name = "DIR")]
        project_directory: Option<PathBuf>,
    },
    /// Reload this open project: queue a soft re-read of its streams from disk, keeping its playback.
    #[command(
        long_about = "Queue a reload of the open project on its stream action queue and return \
                      at once: the runtime reads every graph document again; while the project's \
                      node code and dependency files are as they were at a stream's load, it \
                      brings that stream's graph to its document in place, and otherwise loads \
                      the stream again under the same id, retrying a failed one. The project \
                      keeps its playback: playing, paused or stopped. A hard reload is `tatolab close` \
                      then `tatolab open`. With --from-scratch the project is first brought to \
                      this runtime from nothing: each import it records is copied again from its \
                      source, its first-party packages are locked at this runtime's version, \
                      its .venv is removed and made again, and every stream is loaded again; \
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
        long_about = "`open` — or `reload`, when the project is already open — then `play` \
                      unless it already plays or is paused, then the project's log followed — each record under the project's \
                      folder name — plus a watch on the project's .py files, graph documents, \
                      tatolab-project.json and pyproject.toml: each settled save queues a \
                      reload, which replaces each stream and keeps the project's playback, and \
                      is refused once the project is closed; a saved .py file first refreshes \
                      every fragment whose graph generator its module defines. A save whose \
                      stream fails to load \
                      records it failed, with why in the log, until a save that loads. Ctrl-C ends dev and leaves the streams loaded. When the runtime \
                      goes away, dev says so, waits for it, and follows the log again as the \
                      restarted runtime re-loads the project from its records."
    )]
    Dev {
        /// The project's directory (default: the working directory).
        #[arg(long = "dir", value_name = "DIR")]
        project_directory: Option<PathBuf>,
    },
    /// Stop this project's playback: queue the teardown of every running instance, keeping its graph to edit, stopped across restarts.
    #[command(
        long_about = "Queue a stop of the whole project on its stream action queue: once the \
                      project's earlier actions have run, every running instance of it is torn \
                      down — its device claims, function-node state and clock included — and \
                      each stream is recorded stopped, its graph kept to read and edit; the \
                      runtime holds the project open and stopped across its restarts until \
                      `tatolab play` plays it again. A project plays and stops as a \
                      whole; no verb stops one stream of it. Prints `<action> queued: stop of \
                      <project>` and exits 0 once queued; `tatolab streams` shows the project's \
                      streams `stopping` until it is done."
    )]
    Stop {
        /// The project's directory (default: the working directory).
        #[arg(long = "dir", value_name = "DIR")]
        project_directory: Option<PathBuf>,
    },
    /// Pause this project: every node of each of its streams holds its state, at once.
    #[command(
        long_about = "Pause the whole project at once, never waiting behind its queued \
                      actions: every node of each loaded stream holds its state and \
                      processes nothing, a scaled or stepped stream clock holds where it stands, and a graph \
                      edit made meanwhile compiles on `tatolab resume`. A stream `tatolab reload` \
                      or `tatolab dev` loads meanwhile starts paused. Pause is recorded, so a \
                      runtime restart brings the project back paused. \
                      Prints `paused <project>: <streams>`; `tatolab streams` shows them `paused`."
    )]
    Pause {
        /// The project's directory (default: the working directory).
        #[arg(long = "dir", value_name = "DIR")]
        project_directory: Option<PathBuf>,
    },
    /// Resume this paused project: its nodes carry on from the state they held.
    #[command(
        long_about = "Resume the whole paused project at once: every node carries on from \
                      the state it held, and each stream compiles the graph edits made while it \
                      was paused. Prints `resumed <project>: <streams>`."
    )]
    Resume {
        /// The project's directory (default: the working directory).
        #[arg(long = "dir", value_name = "DIR")]
        project_directory: Option<PathBuf>,
    },
    /// Remove this project from the runtime: unload every stream of it and forget them.
    #[command(
        long_about = "Queue the removal of the whole project on its stream action queue: once \
                      the project's earlier actions have run, every stream of it is unloaded and \
                      forgotten, so the runtime no longer re-loads it. No file is deleted. Prints \
                      `<action> queued: remove of <project>` and exits 0 once queued; \
                      `tatolab streams` shows the project's streams `stopping` until it is done."
    )]
    Rm {
        /// The project's directory (default: the working directory).
        #[arg(long = "dir", value_name = "DIR")]
        project_directory: Option<PathBuf>,
    },
    /// Cancel a stream action: drop a queued one, or stop a running load at its step.
    #[command(
        long_about = "Cancel the stream action ACTION, the id `open`, `reload`, `close`, `play`, `dev`, `stop` or `rm` \
                      printed. A queued action is dropped and its streams' records stay as \
                      they were; prints `<action> cancelled`. A running open or load stops at \
                      the step it is on — a running uv sync is killed and a half-made \
                      .venv removed — and the streams it had not reached stay as recorded; \
                      prints `<action> cancelling` and ends cancelled. A running stop, close or rm has \
                      begun unloading and cannot be cut short: it is refused, and ends done."
    )]
    Cancel {
        /// The stream action's id.
        action: String,
    },
    /// List the streams the runtime holds: running, stopped, paused, closed or failed, and why each failed.
    Streams,
    /// Run a stream's scaled clock at another scale, live.
    #[command(
        long_about = "Stream time carries on from where it stands at the new scale — 0.5 runs the \
                      stream at half speed, 1 at real time — and every node's time, write stamps \
                      and continuous pace follow it. Above 1 the clock runs in steps of its \
                      step_ns, paced at the scale, behind the step barrier every node runs on. \
                      Refused for a stream on the real or a stepped clock, and for a scale above 1 \
                      while the stream holds a node that paces itself and is not paced by real \
                      time. Live only: the stream's next start runs the clock its graph document \
                      names.",
        override_usage = "tatolab clock [STREAM] --scale <SCALE>"
    )]
    Clock {
        #[arg(help = STREAM_ARGUMENT_HELP, long_help = STREAM_ARGUMENT_LONG_HELP)]
        stream: Option<String>,
        /// Stream seconds per machine second from now on.
        #[arg(long = "scale", required = true, value_parser = finite_stream_clock_scale)]
        scale: f64,
    },
    /// Export the runtime's live graph as JSON: every stream's, or one's.
    #[command(
        long_about = "Nodes, ports, links, channel names, states and metrics, as the runtime \
                      reports them right now: every loaded stream under the machine's name, or with \
                      --stream that stream's graph alone, in the shape a load takes."
    )]
    Graph {
        /// Only this loaded stream's graph.
        #[arg(long = "stream", value_name = "STREAM")]
        requested_stream: Option<String>,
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
    /// Check this project's code without running a stream, printing each finding at its place.
    #[command(
        long_about = "The runtime checks the project's code as it is on disk, with no stream \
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
    /// Read a project's log: every record its streams and their loads wrote.
    #[command(
        long_about = "Reads a project's log as the runtime reads it from the project's folder, \
                      oldest record first, by an opaque cursor — every record its streams and \
                      their loads wrote, or, with --stream or --action, those of one stream or \
                      one stream action. The project is --dir, else the working directory; -f \
                      keeps following."
    )]
    Logs(runtime_logs_verb::RuntimeLogsVerbArguments),
    /// Connect an MCP host to the runtime over this command's stdin and stdout.
    #[command(
        long_about = "For an MCP host to launch: `claude mcp add tatolab -- tatolab mcp`, or `ssh \
                      <machine> tatolab mcp` for the runtime on another machine. Copies bytes \
                      between stdio and the runtime's MCP server, through its local API socket, \
                      without reading them. A stream the host runs is recorded by the runtime and \
                      outlives this connection."
    )]
    Mcp,
    /// Grant this machine's users the permission a VirtualCameraSink needs, once.
    #[command(
        long_about = "Install the standard grant behind the virtual camera's loopback door: load \
                      v4l2loopback with no devices (persisted in modules-load.d and modprobe.d) \
                      and tag its control node `uaccess` for the logged-in user. One privileged \
                      step through pkexec (sudo in a headless shell); the engine never runs it."
    )]
    EnableVirtualCamera {
        /// Write the three files' contents and the commands to stdout and change nothing.
        #[arg(long = "print")]
        print_grant_without_installing: bool,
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
fn finite_stream_clock_scale(scale_argument: &str) -> Result<f64, String> {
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
            stream_actions_on_the_runtime::create_project(
                &caller_working_directory,
                directory.as_deref(),
                sample_name.as_deref(),
            )
        }),
        TatolabVerb::Open {
            project_directory,
            play_once_open,
        } => caller_working_directory().and_then(|caller_working_directory| {
            let open_exit_code = stream_actions_on_the_runtime::queue_a_project_stream_action(
                StreamActionTool::OpenProject,
                "open",
                &caller_working_directory,
                project_directory.as_deref(),
            )?;
            if !play_once_open {
                return Ok(open_exit_code);
            }
            stream_actions_on_the_runtime::queue_a_project_stream_action(
                StreamActionTool::StartPlayback,
                "start_playback",
                &caller_working_directory,
                project_directory.as_deref(),
            )
        }),
        TatolabVerb::Close { project_directory } => {
            caller_working_directory().and_then(|caller_working_directory| {
                stream_actions_on_the_runtime::queue_a_project_stream_action(
                    StreamActionTool::CloseProject,
                    "close",
                    &caller_working_directory,
                    project_directory.as_deref(),
                )
            })
        }
        TatolabVerb::Play { project_directory } => {
            caller_working_directory().and_then(|caller_working_directory| {
                stream_actions_on_the_runtime::queue_a_project_stream_action(
                    StreamActionTool::StartPlayback,
                    "start_playback",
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
            stream_actions_on_the_runtime::reload_project(
                &caller_working_directory,
                project_directory.as_deref(),
                from_scratch,
                remove_unrecorded_imports,
            )
        }),
        TatolabVerb::Dev { project_directory } => {
            caller_working_directory().and_then(|caller_working_directory| {
                stream_followed_and_reloaded_on_every_save::follow_the_project_log_and_load_the_project_on_every_save(
                    &caller_working_directory,
                    project_directory.as_deref(),
                )
            })
        }
        TatolabVerb::Stop { project_directory } => {
            caller_working_directory().and_then(|caller_working_directory| {
                stream_actions_on_the_runtime::stop_playback(
                    &caller_working_directory,
                    project_directory.as_deref(),
                )
            })
        }
        TatolabVerb::Pause { project_directory } => {
            caller_working_directory().and_then(|caller_working_directory| {
                stream_actions_on_the_runtime::pause_playback(
                    &caller_working_directory,
                    project_directory.as_deref(),
                )
            })
        }
        TatolabVerb::Resume { project_directory } => {
            caller_working_directory().and_then(|caller_working_directory| {
                stream_actions_on_the_runtime::resume_playback(
                    &caller_working_directory,
                    project_directory.as_deref(),
                )
            })
        }
        TatolabVerb::Rm { project_directory } => {
            caller_working_directory().and_then(|caller_working_directory| {
                stream_actions_on_the_runtime::remove_project(
                    &caller_working_directory,
                    project_directory.as_deref(),
                )
            })
        }
        TatolabVerb::Cancel { action } => stream_actions_on_the_runtime::cancel_stream_action(&action),
        TatolabVerb::Streams => stream_actions_on_the_runtime::list_streams(),
        TatolabVerb::Clock { stream, scale } => {
            stream_actions_on_the_runtime::set_stream_clock_scale(stream.as_deref(), scale)
        }
        TatolabVerb::Graph { requested_stream } => {
            runtime_observation_verbs::print_local_api_tool_result_of_the_running_runtime(
                runtime_observation_verbs::GRAPH_TOOL_NAME,
                runtime_observation_verbs::graph_tool_arguments(requested_stream.as_deref()),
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
            print_grant_without_installing: true,
        } => virtual_camera_loopback_permission_grant::print_virtual_camera_grant_for_hand_install(),
        TatolabVerb::EnableVirtualCamera {
            print_grant_without_installing: false,
        } => VirtualCameraGrantTargetMachine::this_machine()
            .map_err(|kernel_identification_failure| {
                TatolabCommandFailure::refused(format!(
                    "cannot read this machine's kernel name and release: \
                     {kernel_identification_failure}"
                ))
            })
            .and_then(|mut grant_target_machine| {
                virtual_camera_loopback_permission_grant::install_virtual_camera_grant_through_privilege_escalation_helper(
                    &mut grant_target_machine,
                )
            }),
    }
}
