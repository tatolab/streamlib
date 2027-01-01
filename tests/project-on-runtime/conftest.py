# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only


from __future__ import annotations

import functools
import importlib.util
import os
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import time
from collections.abc import Callable, Iterator
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

import pytest

from local_api_client import LocalApiClient
from platform_the_suite_runs_on import (
    MACHINE_ROOT_NAME_PREFIX,
    RUNS_ON_WINDOWS,
    lower_this_windows_process_to_what_an_app_a_person_opens_runs_at,
    SHORT_TEMPORARY_DIRECTORY,
    options_that_start_a_process_in_a_group_of_its_own,
)
from runtime_process_under_test import (
    DEFAULT_RUNTIME_WAIT_TIMEOUT_SECONDS,
    NOT_YET_SEEN,
    TATOLAB_REFUSAL_LINE_PREFIX,
    TATOLABD_REFUSAL_LINE_PREFIX,
    RuntimeProcessUnderTest,
)
from runtime_unit_under_test import (
    PROJECT_ON_RUNTIME_SUITE_DIRECTORY,
    SUITE_VENV_PREFIX,
    TEST_MACHINE_ROOT_ENVIRONMENT_VARIABLE,
    MachineDirectoriesUnderATestRoot,
    RuntimeUnitUnderTest,
    locate_the_runtime_unit,
)
from project_runs_on_tatolabd import (
    CompOrGraph,
    TatolabRunOfAProject,
    write_a_hand_written_graph_project,
    write_a_one_comp_project_of_a_suite_comp_function,
)

pytest_plugins = ["runtime_launching_fixtures", "project_scaffolding_fixtures"]

#: Set to 1 to run the tests an `awaiting_macos_parity` mark would not run on
#: macOS — what the ticket bringing them does to prove it.
RUN_AWAITING_MACOS_PARITY_ENVIRONMENT_VARIABLE = "STREAMLIB_RUN_AWAITING_MACOS_PARITY"

#: Set to 1, with someone listening, to run the tests an `audible_on_macos`
#: mark would not run on macOS. The standing sweep there stays silent.
RUN_ATTENDED_AUDIBLE_TESTS_ENVIRONMENT_VARIABLE = "STREAMLIB_RUN_ATTENDED_AUDIBLE_TESTS"

#: Engine variables a test's runtime must not inherit from the shell running
#: the suite; a test that wants one passes it in `extra_environment`.
ENGINE_VARIABLES_NOT_INHERITED = (
    "STREAMLIB_QUIET",
    "STREAMLIB_HOME",
    "STREAMLIB_ICEORYX2_DOMAIN_ROOT",
    TEST_MACHINE_ROOT_ENVIRONMENT_VARIABLE,
)

#: The variable a test build reads its loopback HTTP listener's port from; on
#: macOS its bind is the machine runtime lock, so a test build there needs one.
TEST_LOOPBACK_HTTP_PORT_ENVIRONMENT_VARIABLE = "TATOLAB_TEST_LOOPBACK_HTTP_PORT"

#: The Vulkan loader's own variables naming the driver files to load. Pointed
#: at a path that does not exist, they leave the loader no driver, so a project
#: loads and its start is then refused at the GPU, before any device opens.
#: They also keep `tatolabd` from naming the driver its lend carries.
VULKAN_LOADER_DRIVER_FILE_VARIABLES = ("VK_DRIVER_FILES", "VK_ICD_FILENAMES", "VK_ADD_DRIVER_FILES")

#: How the engine's refusal when the Vulkan loader finds no driver begins, on every platform.
NO_VULKAN_DRIVER_REFUSAL = "No usable Vulkan driver"

PROJECT_UNLOAD_REMOVED_NODES_LOG_LINE_PATTERN = re.compile(
    r"\[stop\] Queued removal of (?P<node_count>\d+) node\(s\)"
)

#: The line `tatolab open`, `reload`, `close` and `rm` print for the project action they
#: queued, and `tatolab dev`'s note on standard error for each action it queues, prefixed
#: `tatolab dev: `.
QUEUED_PROJECT_ACTION_LINE_PATTERN = re.compile(
    r"^(?:tatolab dev: )?(?P<action>\S+) queued: (?P<kind>\S+) of ", re.MULTILINE
)

#: The verb `run_project` starts a comp with: the open of its project, which runs it.
OPEN_VERB = "open"

TATOLAB_RUN_TO_COMPLETION_TIMEOUT_SECONDS = 120.0

#: How often a wait on the local API socket looks again.
LOCAL_API_SOCKET_POLL_INTERVAL_SECONDS = 0.05


def reason_a_reasoned_marker_carries(item: pytest.Item, reasoned_marker_name: str) -> "str | None":
    """The `reason=` the item's `reasoned_marker_name` marker carries, `None` when it has no such
    marker; a marker without one is a usage error."""
    reasoned_marker = item.get_closest_marker(reasoned_marker_name)
    if reasoned_marker is None:
        return None
    reason = reasoned_marker.kwargs.get("reason")
    if not reason:
        raise pytest.UsageError(f"{item.nodeid}: {reasoned_marker_name} needs reason=")
    return reason


def pytest_collection_modifyitems(config: pytest.Config, items: "list[pytest.Item]") -> None:
    """Turns the platform markers and the audible marker into a skip or a strict xfail, and
    refuses a reasoned marker without its reason or a rig-only test that needs no device."""
    for item in items:
        reason_a_reasoned_marker_carries(item, "opens_a_default_audio_device")
        audible_reason = reason_a_reasoned_marker_carries(item, "audible_on_macos")
        if audible_reason is not None:
            if (
                sys.platform == "darwin"
                and os.environ.get(RUN_ATTENDED_AUDIBLE_TESTS_ENVIRONMENT_VARIABLE) != "1"
            ):
                item.add_marker(
                    pytest.mark.skip(
                        reason=f"audible on a Mac, so attended only ({audible_reason}) — set "
                        f"{RUN_ATTENDED_AUDIBLE_TESTS_ENVIRONMENT_VARIABLE}=1 with someone listening"
                    )
                )
        linux_only_reason = reason_a_reasoned_marker_carries(item, "linux_only_capability")
        if linux_only_reason is not None and sys.platform != "linux":
            item.add_marker(pytest.mark.skip(reason=f"Linux-only: {linux_only_reason}"))
        missing_on_macos_reason = reason_a_reasoned_marker_carries(
            item, "missing_on_macos_capability"
        )
        if missing_on_macos_reason is not None and sys.platform == "darwin":
            item.add_marker(pytest.mark.skip(reason=f"not on macOS: {missing_on_macos_reason}"))
        rig_only_reason = reason_a_reasoned_marker_carries(item, "rig_only_capability")
        # The rig's run selects `-m requires_gpu`, so a rig-only test without it runs nowhere.
        if rig_only_reason is not None and item.get_closest_marker("requires_gpu") is None:
            raise pytest.UsageError(
                f"{item.nodeid}: rig_only_capability ({rig_only_reason}) needs requires_gpu too"
            )
        awaiting = item.get_closest_marker("awaiting_macos_parity")
        if awaiting is not None:
            issue = awaiting.kwargs.get("issue")
            if not isinstance(issue, int):
                raise pytest.UsageError(f"{item.nodeid}: awaiting_macos_parity needs issue=<number>")
            if sys.platform == "darwin":
                # Not run by default: a test waiting on another ticket's code
                # fails slowly, often at a timeout. The ticket that brings it
                # sets the variable, and the strict xfail then turns red the
                # moment the test passes, forcing the mark off.
                item.add_marker(
                    pytest.mark.xfail(
                        strict=True,
                        run=os.environ.get(RUN_AWAITING_MACOS_PARITY_ENVIRONMENT_VARIABLE) == "1",
                        reason=f"#{issue} brings this to macOS",
                    )
                )
        awaiting_windows = item.get_closest_marker("awaiting_windows")
        if awaiting_windows is not None:
            issue = awaiting_windows.kwargs.get("issue")
            if not isinstance(issue, str) or re.fullmatch(r"TAT-\d+", issue) is None:
                raise pytest.UsageError(f'{item.nodeid}: awaiting_windows needs issue="TAT-<number>"')
            if RUNS_ON_WINDOWS:
                item.add_marker(
                    pytest.mark.xfail(strict=True, reason=f"{issue} brings this to Windows")
                )


def pytest_sessionstart(session: pytest.Session) -> None:
    if RUNS_ON_WINDOWS and not sys.flags.utf8_mode:
        pytest.exit(
            "the suite's files are UTF-8, which Python reads as the machine's own code page on "
            "Windows: run it with `python -X utf8 -m pytest`",
            returncode=4,
        )
    if RUNS_ON_WINDOWS:
        lower_this_windows_process_to_what_an_app_a_person_opens_runs_at()
    lent_runtime_spec = importlib.util.find_spec("tatolab.runtime")
    if lent_runtime_spec is not None:
        pytest.exit(
            f"the suite venv at {SUITE_VENV_PREFIX} imports `tatolab.runtime` from "
            f"{lent_runtime_spec.origin or lent_runtime_spec.submodule_search_locations}: the "
            f"integration suite's venv holds `tatolab-sdk` only, and node interpreters "
            f"borrow the runtime from the lend. Unset PYTHONPATH, or rebuild the venv with "
            f"`uv sync` in {PROJECT_ON_RUNTIME_SUITE_DIRECTORY}.",
            returncode=4,
        )
    if importlib.util.find_spec("tatolab.sdk") is None:
        pytest.exit(
            f"the suite venv at {SUITE_VENV_PREFIX} cannot import `tatolab.sdk`. Build it "
            f"with `uv sync` in {PROJECT_ON_RUNTIME_SUITE_DIRECTORY}.",
            returncode=4,
        )


@pytest.fixture(scope="session")
def runtime_unit() -> RuntimeUnitUnderTest:
    """The runtime unit's `bin/tatolabd`, `bin/tatolab` and lend; a missing one, or one
    built without the test-root marker, ends the session."""
    located = locate_the_runtime_unit()
    if isinstance(located, str):
        pytest.exit(located, returncode=4)
    return located


@dataclass(frozen=True)
class PrivateMachineDirectories:
    """This test's machine root, the directories under it, and the environment naming it.

    `environment` is the suite's own minus the engine variables a runtime must
    not inherit, with `TATOLAB_TEST_MACHINE_ROOT` naming the root and
    `STREAMLIB_HOME` a directory under it. On macOS it names this root's own
    loopback HTTP port too, `loopback_http_port_on_macos`, whose bind is the
    machine runtime lock there. `XDG_RUNTIME_DIR` stays the user's, so their
    PipeWire, PulseAudio and Wayland sessions stay reachable.
    """

    machine_directories: MachineDirectoriesUnderATestRoot
    streamlib_home: Path
    environment: "dict[str, str]"
    loopback_http_port_on_macos: "int | None"


@pytest.fixture
def private_machine_directories() -> "Iterator[PrivateMachineDirectories]":
    """This test's machine root, made fresh and removed afterwards."""
    root = Path(tempfile.mkdtemp(prefix=MACHINE_ROOT_NAME_PREFIX, dir=SHORT_TEMPORARY_DIRECTORY))
    root.chmod(0o700)
    machine_directories = MachineDirectoriesUnderATestRoot(root=root)
    loopback_http_port_on_macos = (
        a_tcp_port_free_on_loopback() if sys.platform == "darwin" else None
    )
    streamlib_home = root / "home"
    streamlib_home.mkdir()
    environment = {
        name: value
        for name, value in os.environ.items()
        if name not in ENGINE_VARIABLES_NOT_INHERITED
    }
    environment[TEST_MACHINE_ROOT_ENVIRONMENT_VARIABLE] = str(root)
    environment["STREAMLIB_HOME"] = str(streamlib_home)
    if loopback_http_port_on_macos is not None:
        environment[TEST_LOOPBACK_HTTP_PORT_ENVIRONMENT_VARIABLE] = str(loopback_http_port_on_macos)
    try:
        yield PrivateMachineDirectories(
            machine_directories=machine_directories,
            streamlib_home=streamlib_home,
            environment=environment,
            loopback_http_port_on_macos=loopback_http_port_on_macos,
        )
    finally:
        try:
            keep_the_service_logs_of(root)
        finally:
            shutil.rmtree(root, ignore_errors=True)


def keep_the_service_logs_of(root: Path) -> None:
    """Copy each service's CEF log out of `root`, into the directory
    `TATOLAB_TEST_KEPT_SERVICE_LOGS` names, before the root is removed."""
    kept = os.environ.get("TATOLAB_TEST_KEPT_SERVICE_LOGS")
    if not kept:
        return
    for log in (root / "state" / "services").glob("*/cef/cef.log"):
        destination = Path(kept) / root.name / log.relative_to(root)
        try:
            destination.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(log, destination)
        except OSError as failure:
            print(f"the CEF log {log} was not kept: {failure}", file=sys.stderr)


def a_tcp_port_free_on_loopback() -> int:
    """A TCP port nothing holds on `127.0.0.1` now."""
    with socket.create_server(("127.0.0.1", 0)) as probe:
        return probe.getsockname()[1]


def environment_overlaid_with(
    environment: "dict[str, str]", extra_environment: "dict[str, str | None] | None"
) -> "dict[str, str]":
    """`environment` with `extra_environment` laid over it; a `None` value unsets that variable."""
    overlaid = {**environment, **(extra_environment or {})}
    return {name: value for name, value in overlaid.items() if value is not None}


def environment_reaching_no_vulkan_driver(directory: Path) -> "dict[str, str]":
    """Variables that leave the Vulkan loader no driver, so a project's start is refused at the GPU."""
    no_such_driver_file = str(directory / "no-vulkan-driver-here.json")
    return {variable: no_such_driver_file for variable in VULKAN_LOADER_DRIVER_FILE_VARIABLES}


@dataclass
class StartedRuntimeProcesses:
    """Every process a test started, killed with its descendants at teardown."""

    started: "list[RuntimeProcessUnderTest]"

    def kill_every_one(self) -> None:
        for started_process in reversed(self.started):
            started_process.kill_every_process_it_started()


class TatolabRunOrDevOnTheRuntime(RuntimeProcessUnderTest):
    """A started `tatolab open` or `tatolab dev`. `open` prints `<action> queued:
    open of <project>` — the open runs the project — and exits 0 once
    it is queued, and 1 with its refusal on standard error. `dev` writes that line as a note on
    standard error — its open, or a load when the project is already open, then a load per
    settled save — and follows the project's log on standard output; a Ctrl-C to it ends the
    following and leaves the projects loaded. The open is the load a test follows: what it did is
    its action's, read with `describe_project_action`, and its projects' listing."""

    def __init__(
        self,
        process: "subprocess.Popen[str]",
        *,
        command_description: str,
        refusal_line_prefix: str,
        verb: str,
        working_directory: Path,
        project_dir_argument: str,
        tatolab_commands: "TatolabCommandsOfThisTest",
    ) -> None:
        super().__init__(
            process,
            command_description=command_description,
            refusal_line_prefix=refusal_line_prefix,
        )
        self.verb = verb
        self.working_directory = working_directory
        self.project_dir_argument = project_dir_argument
        self._tatolab_commands = tatolab_commands
        self._ended_actions: "dict[str, dict[str, Any]]" = {}

    def _local_api(self) -> LocalApiClient:
        return LocalApiClient(
            self._tatolab_commands.private_machine_directories.machine_directories.local_api_socket_path
        )

    def _actions_open_queued(
        self, *, timeout: float = DEFAULT_RUNTIME_WAIT_TIMEOUT_SECONDS
    ) -> "list[re.Match[str]]":
        """Each action `open` queued — its open — once it exited 0; a refused one fails
        the test with the refusal."""
        exit_status = self.await_exit(timeout=timeout)
        assert exit_status == 0, (
            f"`{self.command_description}` exited {exit_status}, its load refused: "
            f"{self.refusal()}\nstandard error:\n{self.recent_stderr()}"
        )
        queued_actions = list(QUEUED_PROJECT_ACTION_LINE_PATTERN.finditer(self.stdout_text))
        assert queued_actions, (
            f"`{self.command_description}` exited 0 naming no action; standard output:\n"
            f"{self.stdout_text}"
        )
        return queued_actions

    def queued_action(
        self, *, timeout: float = DEFAULT_RUNTIME_WAIT_TIMEOUT_SECONDS, occurrence: int = 1
    ) -> str:
        """The id of the `occurrence`-th load this verb queued, the open first. `open`
        queues one: it is waited to its exit, and a refused load fails the test with the
        refusal."""
        if self.verb != "dev":
            assert occurrence == 1, "`tatolab open` queues one open"
            return self._actions_open_queued(timeout=timeout)[-1].group("action")
        queued_note_count = 0

        def observe(line: str) -> Any:
            nonlocal queued_note_count
            queued_note = QUEUED_PROJECT_ACTION_LINE_PATTERN.match(line.rstrip("\n"))
            if queued_note is None:
                return NOT_YET_SEEN
            queued_note_count += 1
            return queued_note.group("action") if queued_note_count == occurrence else NOT_YET_SEEN

        return self._await_stderr_line_satisfying(
            observe, f"its note that a load was queued (occurrence {occurrence})", timeout
        )

    def action_once_ended(
        self, *, timeout: float = DEFAULT_RUNTIME_WAIT_TIMEOUT_SECONDS, occurrence: int = 1
    ) -> "dict[str, Any]":
        """`describe_project_action` of the `occurrence`-th load this verb queued, once it ended
        `done` or `failed`."""
        action = self.queued_action(timeout=timeout, occurrence=occurrence)
        if action not in self._ended_actions:
            self._ended_actions[action] = self._local_api().project_action_once_ended(
                action, timeout=timeout
            )
        return self._ended_actions[action]

    def await_loaded(
        self, *, timeout: float = DEFAULT_RUNTIME_WAIT_TIMEOUT_SECONDS, occurrence: int = 1
    ) -> "dict[str, str]":
        """Follow the `occurrence`-th load this verb queued to its end, and answer the open
        project it took in, running — its id as `project_id`, `display_name`, `project_directory`
        and `project`; a load that failed, or took in a failed project, fails the test with
        why."""
        ended_action = self.action_once_ended(timeout=timeout, occurrence=occurrence)
        assert ended_action["state"] == "done", (
            f"the load {ended_action['action']} failed: {ended_action['failed_because']}"
        )
        assert len(ended_action["projects"]) == 1, (
            f"the load {ended_action['action']} took in other than one project: {ended_action}"
        )
        [loaded_project] = ended_action["projects"]
        project_id = loaded_project["project_id"]
        listed_projects = self._local_api().list_open_projects()
        listed_project = next(
            (listed for listed in listed_projects if listed["project_id"] == project_id), None
        )
        assert listed_project is not None, (
            f"the load {ended_action['action']} took in {project_id}, which the runtime does not "
            f"list: {listed_projects}"
        )
        assert loaded_project["state"] == "running", (
            f"the load {ended_action['action']} recorded {project_id} failed: "
            f"{listed_project['failed_because']}"
        )
        return {
            "project_id": project_id,
            "display_name": listed_project["display_name"],
            "project_directory": listed_project["location"]["project_directory"],
            "project": listed_project["location"]["project"],
        }

    def actions_once_ended(
        self, *, timeout: float = DEFAULT_RUNTIME_WAIT_TIMEOUT_SECONDS, occurrence: int = 1
    ) -> "list[dict[str, Any]]":
        """`describe_project_action` of the `occurrence`-th load — or, for `open`, of its
        open — once each ended."""
        if self.verb == "dev":
            return [self.action_once_ended(timeout=timeout, occurrence=occurrence)]
        return [
            self._local_api().project_action_once_ended(queued.group("action"), timeout=timeout)
            for queued in self._actions_open_queued(timeout=timeout)
        ]

    def failed_project(
        self, *, timeout: float = DEFAULT_RUNTIME_WAIT_TIMEOUT_SECONDS, occurrence: int = 1
    ) -> "tuple[str, str] | None":
        """The project the `occurrence`-th load — or, for `open`, its open — recorded
        failed and why, as the runtime lists it; `None` when it took in
        none failed."""
        ended_actions = self.actions_once_ended(timeout=timeout, occurrence=occurrence)
        failed_project_ids = [
            project["project_id"]
            for ended_action in ended_actions
            for project in ended_action["projects"]
            if project["state"] == "failed"
        ]
        if not failed_project_ids:
            return None
        listed_failed_because = {
            listed["project_id"]: listed["failed_because"] for listed in self._local_api().list_open_projects()
        }
        return failed_project_ids[0], listed_failed_because.get(failed_project_ids[0]) or ""

    def failed_because(self) -> "str | None":
        """Why the project the load recorded failed is failed; `None` when none failed."""
        failed_project = self.failed_project()
        return failed_project[1] if failed_project is not None else None

    def close_the_project(self, *, timeout: float = DEFAULT_RUNTIME_WAIT_TIMEOUT_SECONDS) -> int:
        """Run `tatolab close --dir <dir>` on the project this load ran, once its project is
        loaded, to its exit, and follow the close it queued to its end; return its exit status.
        Every comp of the project is unloaded and recorded closed."""
        self.await_loaded(timeout=timeout)
        close = self._tatolab_commands.start_tatolab(
            "close", "--dir", self.project_dir_argument, working_directory=self.working_directory
        )
        exit_status = close.await_exit(timeout=timeout)
        assert exit_status == 0, (
            f"`tatolab close --dir {self.project_dir_argument}` exited {exit_status}; "
            f"standard error:\n"
            f"{close.recent_stderr()}"
        )
        queued_close = QUEUED_PROJECT_ACTION_LINE_PATTERN.search(close.stdout_text)
        assert queued_close is not None, f"`tatolab close` printed no action: {close.stdout_text}"
        close_once_ended = self._local_api().project_action_once_ended(
            queued_close.group("action"), timeout=timeout
        )
        assert close_once_ended["state"] == "done", close_once_ended
        return exit_status


@dataclass
class TatolabCommandsOfThisTest:
    """Starts the runtime unit's `tatolab` in this test's machine environment, and
    turns what a test hands a loading fixture into the project `tatolab open` loads."""

    runtime_unit: RuntimeUnitUnderTest
    private_machine_directories: PrivateMachineDirectories
    started_runtime_processes: StartedRuntimeProcesses
    scratch_directory: Path
    written_project_count: int = field(default=0)

    def start_tatolab(
        self,
        *arguments: "str | Path",
        working_directory: Path,
        extra_environment: "dict[str, str | None] | None" = None,
        process_class: "Callable[..., RuntimeProcessUnderTest]" = RuntimeProcessUnderTest,
    ) -> Any:
        """`tatolab <arguments...>` started in a session of its own."""
        process = subprocess.Popen(
            [str(self.runtime_unit.tatolab_executable), *map(str, arguments)],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            encoding="utf-8",
            errors="replace",
            bufsize=1,
            **options_that_start_a_process_in_a_group_of_its_own(),
            cwd=working_directory,
            env=environment_overlaid_with(
                self.private_machine_directories.environment, extra_environment
            ),
        )
        started_tatolab = process_class(
            process,
            command_description=" ".join(["tatolab", *map(str, arguments)]),
            refusal_line_prefix=TATOLAB_REFUSAL_LINE_PREFIX,
        )
        self.started_runtime_processes.started.append(started_tatolab)
        return started_tatolab

    def tatolab_run_of(
        self,
        comp_or_graph: CompOrGraph,
        *,
        project_directory: "Path | None" = None,
        node_interpreter: "Path | None" = None,
    ) -> TatolabRunOfAProject:
        """The `tatolab open` that loads `comp_or_graph`; see the module docstring."""
        if isinstance(comp_or_graph, TatolabRunOfAProject):
            assert project_directory is None and node_interpreter is None, (
                "a project run as it is names its own project"
            )
            return comp_or_graph
        self.written_project_count += 1
        if isinstance(comp_or_graph, (dict, str)):
            return write_a_hand_written_graph_project(
                self.scratch_directory / f"hand-written-graph-project-{self.written_project_count}",
                comp_or_graph,
                reported_project_directory=project_directory,
                node_interpreter=node_interpreter,
            ).tatolab_run
        assert project_directory is None and node_interpreter is None, (
            "a `@graph_generator` function of the suite runs in a one-comp project of its own; run "
            "another project's comp with `TatolabRunOfAProject`"
        )
        return write_a_one_comp_project_of_a_suite_comp_function(
            self.scratch_directory / f"suite-project-project-{self.written_project_count}",
            comp_or_graph,
        )


class TatolabdUnderTest(RuntimeProcessUnderTest):
    """This test's started `tatolabd`, its local API at `<root>/run/local-api.sock`,
    and the projects run on it with `tatolab open`."""

    def __init__(
        self,
        process: "subprocess.Popen[str]",
        *,
        tatolab_commands: TatolabCommandsOfThisTest,
    ) -> None:
        super().__init__(
            process, command_description="tatolabd", refusal_line_prefix=TATOLABD_REFUSAL_LINE_PREFIX
        )
        self._tatolab_commands = tatolab_commands
        self.machine_directories = tatolab_commands.private_machine_directories.machine_directories
        #: Each `tatolab open` or `dev` started on this `tatolabd`, in order.
        self.project_runs: "list[TatolabRunOrDevOnTheRuntime]" = []

    @property
    def local_api_socket_path(self) -> Path:
        """`<root>/run/local-api.sock`, the one socket the runtime serves its local API on."""
        return self.machine_directories.local_api_socket_path

    def await_serving(self, *, timeout: float = DEFAULT_RUNTIME_WAIT_TIMEOUT_SECONDS) -> None:
        """Wait until the local API answers `/health`; a `tatolabd` that exits first fails the test."""
        deadline = time.monotonic() + timeout
        local_api = LocalApiClient(self.local_api_socket_path)
        while True:
            if self.process.poll() is not None:
                raise AssertionError(
                    f"tatolabd exited {self.process.returncode} before its local API answered at "
                    f"{self.local_api_socket_path}; standard error:\n{self.recent_stderr()}"
                )
            try:
                if local_api.health() == "ok":
                    return
            except OSError:
                pass
            if time.monotonic() >= deadline:
                raise AssertionError(
                    f"tatolabd's local API did not answer at {self.local_api_socket_path} within "
                    f"{timeout}s; standard error:\n{self.recent_stderr()}"
                )
            time.sleep(LOCAL_API_SOCKET_POLL_INTERVAL_SECONDS)

    def local_api_client(self, *, timeout: float = DEFAULT_RUNTIME_WAIT_TIMEOUT_SECONDS) -> LocalApiClient:
        """A client of this runtime's local API, once it answers."""
        self.await_serving(timeout=timeout)
        return LocalApiClient(self.local_api_socket_path)

    def await_the_latest_project_loaded(
        self, *, timeout: float = DEFAULT_RUNTIME_WAIT_TIMEOUT_SECONDS
    ) -> str:
        """Follow the latest `tatolab open`'s load to its end; return the id of the project it
        loaded."""
        assert self.project_runs, "no `tatolab open` was started on this tatolabd"
        return self.project_runs[-1].await_loaded(timeout=timeout)["project_id"]

    def run_project(
        self,
        comp_or_graph: CompOrGraph,
        *,
        project_directory: "Path | None" = None,
        node_interpreter: "Path | None" = None,
        extra_environment: "dict[str, str | None] | None" = None,
        verb: str = OPEN_VERB,
    ) -> TatolabRunOrDevOnTheRuntime:
        tatolab_run = self._tatolab_commands.tatolab_run_of(
            comp_or_graph,
            project_directory=project_directory,
            node_interpreter=node_interpreter,
        )
        project_run = self._tatolab_commands.start_tatolab(
            verb,
            "--dir",
            tatolab_run.dir_argument,
            working_directory=tatolab_run.working_directory,
            extra_environment=extra_environment,
            process_class=functools.partial(
                TatolabRunOrDevOnTheRuntime,
                verb=verb,
                working_directory=tatolab_run.working_directory,
                project_dir_argument=tatolab_run.dir_argument,
                tatolab_commands=self._tatolab_commands,
            ),
        )
        self.project_runs.append(project_run)
        return project_run


@dataclass(frozen=True)
class ProjectRunWithNoVulkanDriverOutcome:
    """How one `tatolab open` on a `tatolabd` that reaches no Vulkan driver ended."""

    #: Whether the project's graph loaded — its start then refused at the GPU.
    loaded: bool
    #: The project id the engine loaded it under, once it loaded.
    loaded_project_id: "str | None"
    loaded_node_count: "int | None"
    #: Whether the load ended without a running project: refused, failed, or a project it took in
    #: recorded failed.
    failed_or_refused: bool
    #: Why: the failed project's `failed_because` as the runtime listed it, the failed load's
    #: `failed_because`, or `tatolab open`'s refusal, from its `error: <reason>` line on.
    failed_or_refused_because: "str | None"
    tatolab_run_stderr_text: str
    #: `tatolabd`'s standard error from the moment `tatolab open` started.
    tatolabd_stderr_text_during_the_run: str
    #: The runtime it ran on, still serving.
    tatolabd: TatolabdUnderTest
    #: The `tatolab open` that loaded it: for a hand-written graph, its project's
    #: `working_directory/.venv/bin/python` is the wrapper the runtime started.
    tatolab_run: TatolabRunOfAProject
    #: The graph of each project the run took in, by project id, and of each of its comps, by
    #: comp asset, as the runtime served it once the run ended, before the fixture removed its
    #: project; one holding no graph, as one recorded failed before its graph loaded, is left out.
    graphs_of_the_comps_it_took_in: "dict[str, dict[str, Any]]"
