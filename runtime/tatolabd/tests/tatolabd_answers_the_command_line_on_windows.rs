// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! On Windows, a running `tatolabd` answers `tatolab projects`, `graph`, `logs -f` and `mcp`,
//! refuses a second `tatolabd`, and ends cleanly each way Windows asks it to.
//!
//! Built with `--features machine-directories-under-a-test-root`, beside a `tatolab` built the
//! same way: `cargo build -p tatolab-cli --features machine-directories-under-a-test-root`.

#![cfg(all(windows, feature = "machine-directories-under-a-test-root"))]

use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use streamlib::sdk::node_interpreter::{
    BINARY_DIRECTORY_RELATIVE_TO_THE_RUNTIME_UNIT_ROOT, lend_directory_in_the_runtime_unit,
    node_interpreter_bootstrap_path,
};
use streamlib_runtime_client_contract::process_umask_kept_from_iceoryx2_listener_binds::create_directory_and_its_missing_parents_at_the_process_umask;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::Console::{CTRL_BREAK_EVENT, GenerateConsoleCtrlEvent};
use windows_sys::Win32::System::Threading::CREATE_NEW_PROCESS_GROUP;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GetWindowThreadProcessId, PostMessageW, WM_CLOSE, WM_ENDSESSION,
};
use windows_sys::core::w;

const THE_RUNTIME_IS_SERVING_LOG_LINE: &str = "the runtime is serving:";
const THE_ENGINE_IS_SHUT_DOWN_LOG_LINE: &str = "The engine is shut down";
const EACH_WAIT_ENDS_WITHIN: Duration = Duration::from_secs(60);

/// A runtime unit and a machine of its own, with `tatolabd` serving on it until this is dropped.
struct TatolabdServingAMachineOfItsOwn {
    machine: MachineOfItsOwn,
    tatolabd: Child,
    standard_error_lines: Receiver<String>,
}

struct MachineOfItsOwn {
    root: tempfile::TempDir,
}

impl MachineOfItsOwn {
    fn new() -> Self {
        let machine = Self {
            // Short, as an iceoryx2 domain root inside it has a longest length.
            root: tempfile::Builder::new()
                .prefix("t")
                .rand_bytes(4)
                .tempdir()
                .expect("a temporary machine root"),
        };
        let bootstrap = node_interpreter_bootstrap_path(&lend_directory_in_the_runtime_unit(
            &machine.runtime_unit_root(),
        ));
        for directory in [
            machine.tatolabd().parent().expect("bin/").to_path_buf(),
            bootstrap.parent().expect("the lend").to_path_buf(),
            machine.root.path().join("home"),
        ] {
            create_directory_and_its_missing_parents_at_the_process_umask(directory)
                .expect("a directory of the machine is created");
        }
        std::fs::write(&bootstrap, "").expect("the bootstrap is written");
        std::fs::copy(env!("CARGO_BIN_EXE_tatolabd"), machine.tatolabd())
            .expect("tatolabd is copied into the runtime unit");
        machine
    }

    fn runtime_unit_root(&self) -> PathBuf {
        self.root.path().join("unit")
    }

    fn tatolabd(&self) -> PathBuf {
        self.runtime_unit_root()
            .join(BINARY_DIRECTORY_RELATIVE_TO_THE_RUNTIME_UNIT_ROOT)
            .join("tatolabd.exe")
    }

    /// `program` on this machine, in a process group of its own so Ctrl+Break reaches it alone.
    fn command(&self, program: &Path) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(self.root.path())
            .env("TATOLAB_TEST_MACHINE_ROOT", self.root.path())
            .env("STREAMLIB_HOME", self.root.path().join("home"))
            .env_remove("STREAMLIB_RUNTIME_ID")
            .env_remove("STREAMLIB_QUIET")
            .creation_flags(CREATE_NEW_PROCESS_GROUP)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    fn tatolab_command(&self, arguments: &[&str]) -> Command {
        let tatolab = Path::new(env!("CARGO_BIN_EXE_tatolabd")).with_file_name("tatolab.exe");
        assert!(
            tatolab.is_file(),
            "{} is not built; build tatolab-cli with \
             --features machine-directories-under-a-test-root first",
            tatolab.display()
        );
        let mut command = self.command(&tatolab);
        command.args(arguments);
        command
    }

    fn standard_output_of_tatolab(&self, arguments: &[&str]) -> String {
        let output = self
            .tatolab_command(arguments)
            .output()
            .expect("tatolab runs");
        let standard_output = String::from_utf8_lossy(&output.stdout).into_owned();
        assert!(
            output.status.success(),
            "tatolab {arguments:?} exited with {}: {standard_output}{}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
        standard_output
    }
}

impl TatolabdServingAMachineOfItsOwn {
    fn start() -> Self {
        let machine = MachineOfItsOwn::new();
        let mut tatolabd = machine
            .command(&machine.tatolabd())
            .stdout(Stdio::null())
            .spawn()
            .expect("tatolabd starts");
        let standard_error_lines =
            lines_read_in_the_background(tatolabd.stderr.take().expect("its standard error"));
        let serving = Self {
            machine,
            tatolabd,
            standard_error_lines,
        };
        serving.wait_until_standard_error_carries(THE_RUNTIME_IS_SERVING_LOG_LINE);
        serving
    }

    fn wait_until_standard_error_carries(&self, awaited_text: &str) {
        wait_for_a_line_containing(&self.standard_error_lines, awaited_text);
    }

    /// The hidden window through which Windows tells this `tatolabd` that the session ends.
    fn session_end_window(&self) -> HWND {
        let mut window: HWND = std::ptr::null_mut();
        loop {
            // SAFETY: the class name is a static string and every other argument is optional.
            window = unsafe {
                FindWindowExW(
                    std::ptr::null_mut(),
                    window,
                    w!("TatolabRuntimeSessionEndListener"),
                    std::ptr::null(),
                )
            };
            assert!(!window.is_null(), "tatolabd has no session end window");
            let mut process_id = 0;
            // SAFETY: `process_id` is written before the call returns.
            unsafe { GetWindowThreadProcessId(window, &mut process_id) };
            if process_id == self.tatolabd.id() {
                return window;
            }
        }
    }

    fn post_to_its_session_end_window(&self, message: u32, message_word: usize) {
        // SAFETY: neither message carries a pointer.
        let posted = unsafe { PostMessageW(self.session_end_window(), message, message_word, 0) };
        assert_ne!(posted, 0, "{}", std::io::Error::last_os_error());
    }

    fn expect_a_clean_exit(mut self) {
        self.wait_until_standard_error_carries(THE_ENGINE_IS_SHUT_DOWN_LOG_LINE);
        let exit_status = exit_status_of(&mut self.tatolabd);
        assert!(exit_status.success(), "tatolabd exited with {exit_status}");
    }
}

impl Drop for TatolabdServingAMachineOfItsOwn {
    fn drop(&mut self) {
        let _killed_or_already_gone = self.tatolabd.kill();
        let _reaped = self.tatolabd.wait();
    }
}

fn lines_read_in_the_background(stream: impl Read + Send + 'static) -> Receiver<String> {
    let (line_sender, lines) = channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stream).lines().map_while(Result::ok) {
            if line_sender.send(line).is_err() {
                break;
            }
        }
    });
    lines
}

fn wait_for_a_line_containing(lines: &Receiver<String>, awaited_text: &str) -> String {
    let deadline = Instant::now() + EACH_WAIT_ENDS_WITHIN;
    let mut lines_read = Vec::new();
    loop {
        match lines.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(line) if line.contains(awaited_text) => return line,
            Ok(line) => lines_read.push(line),
            Err(_) => panic!("no line held {awaited_text:?}; read: {lines_read:#?}"),
        }
    }
}

fn exit_status_of(process: &mut Child) -> ExitStatus {
    let deadline = Instant::now() + EACH_WAIT_ENDS_WITHIN;
    loop {
        if let Some(exit_status) = process.try_wait().expect("the process is waited for") {
            return exit_status;
        }
        assert!(Instant::now() < deadline, "the process did not exit");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// With no Python in the runtime unit the created project's start fails, which leaves it listed,
/// with a graph and a log.
#[test]
fn a_running_runtime_answers_projects_graph_and_logs() {
    let serving = TatolabdServingAMachineOfItsOwn::start();
    let machine = &serving.machine;
    assert_eq!(
        machine.standard_output_of_tatolab(&["projects"]).trim(),
        "No projects in this runtime."
    );

    let project_directory = machine.root.path().join("stage");
    let project_directory = project_directory.to_str().expect("a UTF-8 path");
    machine.standard_output_of_tatolab(&["new", project_directory]);
    // A project is listed while it is still being prepared, and joins the graph once it loads.
    let deadline = Instant::now() + EACH_WAIT_ENDS_WITHIN;
    let mut listed = String::new();
    let mut graph = serde_json::Value::Null;
    while graph["projects"][0]["display_name"] != "stage" {
        assert!(
            Instant::now() < deadline,
            "the project never joined the graph {graph}; `tatolab projects` says: {listed}"
        );
        std::thread::sleep(Duration::from_millis(100));
        listed = machine.standard_output_of_tatolab(&["projects"]);
        graph = serde_json::from_str(&machine.standard_output_of_tatolab(&["graph"]))
            .expect("`tatolab graph` prints JSON");
    }
    assert!(listed.contains("stage"), "{listed}");

    let mut followed_log = machine
        .tatolab_command(&["logs", "-f", "--dir", project_directory])
        .spawn()
        .expect("tatolab logs -f starts");
    let log_lines =
        lines_read_in_the_background(followed_log.stdout.take().expect("its standard output"));
    wait_for_a_line_containing(&log_lines, "Loading the project");
    assert!(
        followed_log.try_wait().expect("it is waited for").is_none(),
        "`tatolab logs -f` keeps following"
    );
    let _killed = followed_log.kill();
    let _reaped = followed_log.wait();
}

#[test]
fn tatolab_mcp_carries_a_request_and_its_answer_and_ends_with_its_input() {
    let serving = TatolabdServingAMachineOfItsOwn::start();
    let mut mcp = serving
        .machine
        .tatolab_command(&["mcp"])
        .stdin(Stdio::piped())
        .spawn()
        .expect("tatolab mcp starts");
    let answers = lines_read_in_the_background(mcp.stdout.take().expect("its standard output"));
    let mut requests = mcp.stdin.take().expect("its standard input");
    let initialize = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": { "name": "windows-test", "version": "0" },
        },
    });
    writeln!(requests, "{initialize}").expect("the request is written");

    let answer: serde_json::Value =
        serde_json::from_str(&wait_for_a_line_containing(&answers, "jsonrpc"))
            .expect("the answer is JSON");
    assert_eq!(answer["id"], 1, "{answer}");
    assert!(answer["result"]["serverInfo"].is_object(), "{answer}");

    drop(requests);
    let exit_status = exit_status_of(&mut mcp);
    assert!(
        exit_status.success(),
        "tatolab mcp exited with {exit_status}"
    );
}

#[test]
fn tatolab_mcp_ends_when_its_input_ends_right_behind_a_long_request() {
    let serving = TatolabdServingAMachineOfItsOwn::start();
    let mut mcp = serving
        .machine
        .tatolab_command(&["mcp"])
        .stdin(Stdio::piped())
        .spawn()
        .expect("tatolab mcp starts");
    let answers = lines_read_in_the_background(mcp.stdout.take().expect("its standard output"));
    let initialize = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": { "name": "w".repeat(20 * 1024), "version": "0" },
        },
    });
    {
        let mut requests = mcp.stdin.take().expect("its standard input");
        writeln!(requests, "{initialize}").expect("the request is written");
    }

    wait_for_a_line_containing(&answers, "serverInfo");
    let exit_status = exit_status_of(&mut mcp);
    assert!(
        exit_status.success(),
        "tatolab mcp exited with {exit_status}"
    );
}

#[test]
fn a_second_runtime_is_refused_naming_the_process_that_holds_the_machine() {
    let serving = TatolabdServingAMachineOfItsOwn::start();

    let Output { status, stderr, .. } = serving
        .machine
        .command(&serving.machine.tatolabd())
        .output()
        .expect("a second tatolabd runs");

    let refusal = String::from_utf8_lossy(&stderr);
    assert_eq!(status.code(), Some(1), "{refusal}");
    assert!(
        refusal.contains("another runtime holds this machine"),
        "{refusal}"
    );
    assert!(
        refusal.contains(&format!("pid {}", serving.tatolabd.id())),
        "{refusal}"
    );
}

#[test]
fn ctrl_break_ends_the_runtime_cleanly() {
    let serving = TatolabdServingAMachineOfItsOwn::start();
    // SAFETY: the call takes no pointers; the group is this test's own unreaped child's.
    let delivered = unsafe { GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, serving.tatolabd.id()) };
    assert_ne!(delivered, 0, "{}", std::io::Error::last_os_error());
    serving.expect_a_clean_exit();
}

#[test]
fn the_end_of_the_sign_in_session_ends_the_runtime_cleanly() {
    let serving = TatolabdServingAMachineOfItsOwn::start();
    serving.post_to_its_session_end_window(WM_ENDSESSION, 1);
    serving.expect_a_clean_exit();
}

#[test]
fn being_asked_to_close_ends_the_runtime_cleanly() {
    let serving = TatolabdServingAMachineOfItsOwn::start();
    serving.post_to_its_session_end_window(WM_CLOSE, 0);
    serving.expect_a_clean_exit();
}
