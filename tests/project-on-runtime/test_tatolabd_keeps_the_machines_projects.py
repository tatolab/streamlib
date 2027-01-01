# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`tatolabd` keeps the machine's projects: past the `tatolab` that loaded them,
and across its own restarts; and how one an app started as its child ends with that app.

Each test drives the runtime unit's own `tatolabd` and `tatolab` under the
test's machine root, as a user at a terminal does: `tatolab open` from two
project directories, `tatolabd` restarted with a Ctrl-C and again after a
SIGKILL, `close`, `rm` and `projects` one call at a time, and a `tatolab dev`
ended by a Ctrl-C and by a SIGKILL leaving its project running.

A started project needs a GPU context, so most tests here are `requires_gpu`;
their projects are a test pattern into a Python node that reads its frames, so
no camera and no display is needed. A closed project through restarts and `rm`
runs without one.
"""

from __future__ import annotations

import json
import subprocess
from collections.abc import Callable
from pathlib import Path
from typing import Any

import pytest

from conftest import (
    QUEUED_PROJECT_ACTION_LINE_PATTERN,
    PrivateMachineDirectories,
    TatolabdUnderTest,
    TatolabRunOrDevOnTheRuntime,
)
from local_api_client import LocalApiClient
from platform_the_suite_runs_on import (
    assert_only_its_owner_can_open,
    EXIT_STATUS_OF_A_PROCESS_KILLED_AT_ONCE,
    VENV_INTERPRETER_RELATIVE_TO_THE_VENV,
    kill_process_at_once,
)
from project_runs_on_tatolabd import (
    TatolabRunOfAProject,
    project_id_of_the_project_in,
    write_the_project_file_unless_there,
)
from tatolabd_pattern_comp_projects import (
    ALPHA_PROJECT_FUNCTION,
    BRAVO_PROJECT_FUNCTION,
    PROJECT_COMP_NODE_COUNT,
    PROJECT_RUNNING_TIMEOUT_SECONDS,
    TATOLABD_EXIT_TIMEOUT_SECONDS,
    await_the_reloads_queued_at_the_start,
    listed_projects_by_id,
    listing_of,
    location_of_the_pattern_project,
    make_project_running_a_pattern_project,
    restart_tatolabd,
    stop_tatolabd_cleanly,
    project_id_of_the_pattern_project,
    project_record_path,
)


PROJECT_RECORD_FILE_MODE = 0o600
PROJECT_RECORD_SCHEMA_VERSION = 10


def follow_every_action_the_verb_queued(
    tatolabd: TatolabdUnderTest,
    verb_standard_output: str,
    *,
    timeout: float = PROJECT_RUNNING_TIMEOUT_SECONDS,
) -> "list[dict[str, Any]]":
    """Follow each project action a `tatolab open`, `close` or `rm` printed it
    queued to `done`, in order; return each as `describe_project_action` ended it."""
    queued_actions = list(QUEUED_PROJECT_ACTION_LINE_PATTERN.finditer(verb_standard_output))
    assert queued_actions, verb_standard_output
    local_api = tatolabd.local_api_client()
    described_actions = []
    for queued in queued_actions:
        described = local_api.project_action_once_ended(queued.group("action"), timeout=timeout)
        assert described["state"] == "done", described
        described_actions.append(described)
    return described_actions


def follow_the_action_the_verb_queued(
    tatolabd: TatolabdUnderTest,
    verb_standard_output: str,
    *,
    timeout: float = PROJECT_RUNNING_TIMEOUT_SECONDS,
) -> "dict[str, Any]":
    """The last project action the verb printed it queued, once every one of them is `done`."""
    return follow_every_action_the_verb_queued(tatolabd, verb_standard_output, timeout=timeout)[-1]


def assert_the_pattern_is_wired_to_the_reader_inside_the_project(
    local_api: LocalApiClient, project_id: str
) -> None:
    """The project's one link, the pattern into the reader, reaches `wired`: proof it runs,
    read from inside the project, never by reading a port across its edge."""
    project_links = local_api.graph(project_id)["links"]
    assert len(project_links) == 1, project_links
    link_state = local_api.await_link_state(project_links[0]["id"], "wired", project=project_id)
    assert link_state == "wired", f"the pattern-to-reader link of `{project_id}` is {link_state}"


def project_ids_in_the_machine_graph(local_api: LocalApiClient) -> "list[str]":
    """Each loaded comp's id, from `graph` with no comp named."""
    return sorted(comp_graph["project_id"] for comp_graph in local_api.graph()["projects"])


def read_project_record(tatolabd: TatolabdUnderTest, project_id: str) -> "dict[str, Any]":
    """The project record the runtime wrote, after checking it is its owner's alone."""
    record_path = project_record_path(tatolabd.machine_directories, project_id)
    assert_only_its_owner_can_open(record_path, PROJECT_RECORD_FILE_MODE)
    return json.loads(record_path.read_text(encoding="utf-8"))


def assert_tatolab_succeeded(completed: "subprocess.CompletedProcess[str]") -> str:
    """Require exit 0 from a `tatolab` verb; return its standard output."""
    assert completed.returncode == 0, (
        f"`{' '.join(map(str, completed.args))}` exited {completed.returncode}; "
        f"stdout:\n{completed.stdout}\nstderr:\n{completed.stderr}"
    )
    return completed.stdout


def write_the_record_run_leaves(
    private_machine_directories: PrivateMachineDirectories,
    project_directory: Path,
    *,
    closed: bool,
) -> "dict[str, Any]":
    """Write the comp record `tatolab open` leaves for the project's
    one project — and, `closed`, the one a `tatolab close` after it leaves —
    its location read from the project file and its graph document, under the id
    they compute to; return the record.

    Starting a project needs a GPU context, so a GPU-free test cannot have the
    runtime write it; a restart leaves a closed project's comp unloaded, never
    starting it, so from here on the runtime treats it exactly as one it closed
    itself. A record not closed is one a `tatolabd` start re-loads running.
    """
    [graph_document_path] = sorted((project_directory / "comps").glob("*.comp.json"))
    comp_name = graph_document_path.name.removesuffix(".comp.json")
    record = {
        "schema_version": PROJECT_RECORD_SCHEMA_VERSION,
        "project_id": project_id_of_the_project_in(project_directory, comp_name),
        # An open project is recorded at its project's root, whose asset is the project's own.
        "location": {
            **location_of_the_pattern_project(project_directory.resolve(), comp_name),
            "comp_asset": write_the_project_file_unless_there(project_directory)["project"],
        },
        "interpreter": str(project_directory / ".venv" / VENV_INTERPRETER_RELATIVE_TO_THE_VENV),
        "closed": closed,
        "failed_because": None,
        "runtime_crashes_in_a_row_implicating_it": 0,
        "pending_project_actions": [],
    }
    record_path = project_record_path(
        private_machine_directories.machine_directories, record["project_id"]
    )
    record_path.parent.mkdir(parents=True, mode=0o700, exist_ok=True)
    record_path.write_text(json.dumps(record), encoding="utf-8")
    record_path.chmod(PROJECT_RECORD_FILE_MODE)
    return record


def test_a_closed_project_stays_closed_across_restarts_and_rm_forgets_it(
    private_machine_directories: PrivateMachineDirectories,
    make_tatolab_project: "Callable[..., Path]",
    run_tatolab: "Callable[..., subprocess.CompletedProcess[str]]",
    start_tatolabd: "Callable[..., TatolabdUnderTest]",
):
    project_directory = make_project_running_a_pattern_project(make_tatolab_project, ALPHA_PROJECT_FUNCTION)
    alpha_project_id = project_id_of_the_pattern_project(project_directory, ALPHA_PROJECT_FUNCTION)
    record = write_the_record_run_leaves(
        private_machine_directories, project_directory, closed=True
    )
    assert record["project_id"] == alpha_project_id, record
    recorded_project_directory = record["location"]["project_directory"]
    closed_listing = listing_of(
        alpha_project_id,
        ALPHA_PROJECT_FUNCTION,
        "closed",
        Path(recorded_project_directory),
        PROJECT_COMP_NODE_COUNT,
    )

    tatolabd = start_tatolabd()
    await_the_reloads_queued_at_the_start(tatolabd, 0)
    assert tatolabd.local_api_client().list_open_projects() == [closed_listing]
    listed_table = assert_tatolab_succeeded(run_tatolab("projects", working_directory=project_directory))
    assert listed_table.splitlines()[0].split() == [
        "ID",
        "NAME",
        "STATE",
        "NODES",
        "PROJECT",
    ]
    assert listed_table.splitlines()[1].split() == [
        alpha_project_id,
        project_directory.name,
        "closed",
        "-",
        recorded_project_directory,
    ]

    tatolabd = restart_tatolabd(tatolabd, start_tatolabd)
    await_the_reloads_queued_at_the_start(tatolabd, 0)
    assert tatolabd.local_api_client().list_open_projects() == [closed_listing]
    restarted_record = read_project_record(tatolabd, alpha_project_id)
    assert restarted_record["closed"] is True
    refused_close = run_tatolab("close", working_directory=project_directory)
    assert refused_close.returncode == 1, refused_close.stderr
    assert "none to close" in refused_close.stderr, refused_close.stderr

    removed = assert_tatolab_succeeded(run_tatolab("rm", working_directory=project_directory))
    assert removed.endswith(f" queued: remove of {recorded_project_directory}\n"), removed
    removal = follow_the_action_the_verb_queued(tatolabd, removed)
    assert (removal["kind"], removal["project_directory"]) == ("remove", recorded_project_directory)
    assert not project_record_path(tatolabd.machine_directories, alpha_project_id).exists()
    assert assert_tatolab_succeeded(
        run_tatolab("projects", working_directory=project_directory)
    ) == "No projects in this runtime.\n"
    refused_rm = run_tatolab("rm", working_directory=project_directory)
    assert refused_rm.returncode == 1, refused_rm.stderr
    assert "does not hold the project" in refused_rm.stderr, refused_rm.stderr

    tatolabd = restart_tatolabd(tatolabd, start_tatolabd)
    await_the_reloads_queued_at_the_start(tatolabd, 0)
    assert tatolabd.local_api_client().list_open_projects() == []
    stop_tatolabd_cleanly(tatolabd)


@pytest.mark.requires_gpu
def test_two_projects_comps_run_come_back_after_a_restart_and_close_open_rm_hold(
    make_tatolab_project: "Callable[..., Path]",
    run_tatolab: "Callable[..., subprocess.CompletedProcess[str]]",
    start_tatolabd: "Callable[..., TatolabdUnderTest]",
):
    alpha_project = make_project_running_a_pattern_project(make_tatolab_project, ALPHA_PROJECT_FUNCTION)
    alpha_project_id = project_id_of_the_pattern_project(alpha_project, ALPHA_PROJECT_FUNCTION)
    bravo_project = make_project_running_a_pattern_project(make_tatolab_project, BRAVO_PROJECT_FUNCTION)
    bravo_project_id = project_id_of_the_pattern_project(bravo_project, BRAVO_PROJECT_FUNCTION)
    tatolabd = start_tatolabd()

    for project_id, comp_function_name, project_directory in (
        (alpha_project_id, ALPHA_PROJECT_FUNCTION, alpha_project),
        (bravo_project_id, BRAVO_PROJECT_FUNCTION, bravo_project),
    ):
        queued = assert_tatolab_succeeded(
            run_tatolab("open", working_directory=project_directory)
        )
        [opened] = follow_every_action_the_verb_queued(tatolabd, queued)
        assert queued == (
            f"{opened['action']} queued: open of {project_directory}\n"
            f"  follow it: tatolab logs -f\n"
        )
        assert opened["kind"] == "open"
        assert opened["projects"] == [
            {"project_id": project_id, "display_name": project_directory.name, "state": "running"}
        ], opened
    alpha_running = listing_of(alpha_project_id, ALPHA_PROJECT_FUNCTION, "running", alpha_project, PROJECT_COMP_NODE_COUNT)
    bravo_running = listing_of(bravo_project_id, BRAVO_PROJECT_FUNCTION, "running", bravo_project, PROJECT_COMP_NODE_COUNT)

    def assert_both_projects_run(tatolabd: TatolabdUnderTest) -> None:
        local_api = tatolabd.local_api_client()
        for project_id in (alpha_project_id, bravo_project_id):
            local_api.await_every_node_running(
                project=project_id, timeout=PROJECT_RUNNING_TIMEOUT_SECONDS
            )
        assert listed_projects_by_id(local_api) == {
            alpha_project_id: alpha_running,
            bravo_project_id: bravo_running,
        }
        assert project_ids_in_the_machine_graph(local_api) == [alpha_project_id, bravo_project_id]
        for project_id in (alpha_project_id, bravo_project_id):
            assert_the_pattern_is_wired_to_the_reader_inside_the_project(local_api, project_id)

    assert_both_projects_run(tatolabd)
    table_rows = [
        row.split()
        for row in assert_tatolab_succeeded(
            run_tatolab("projects", working_directory=alpha_project)
        ).splitlines()[1:]
    ]
    assert sorted(table_rows) == [
        [
            alpha_project_id,
            alpha_project.name,
            "running",
            str(PROJECT_COMP_NODE_COUNT),
            str(alpha_project),
        ],
        [
            bravo_project_id,
            bravo_project.name,
            "running",
            str(PROJECT_COMP_NODE_COUNT),
            str(bravo_project),
        ],
    ]
    for project_id, project_directory in ((alpha_project_id, alpha_project), (bravo_project_id, bravo_project)):
        record = read_project_record(tatolabd, project_id)
        assert (record["project_id"], record["location"]["project_directory"], record["closed"]) == (
            project_id,
            str(project_directory),
            False,
        )

    tatolabd = restart_tatolabd(tatolabd, start_tatolabd)
    await_the_reloads_queued_at_the_start(tatolabd, 2)
    assert_both_projects_run(tatolabd)

    closed = assert_tatolab_succeeded(run_tatolab("close", working_directory=alpha_project))
    assert closed.endswith(f" queued: close of {alpha_project}\n  follow it: tatolab logs -f\n"), closed
    assert follow_the_action_the_verb_queued(tatolabd, closed)["kind"] == "close"
    alpha_closed = listing_of(
        alpha_project_id, ALPHA_PROJECT_FUNCTION, "closed", alpha_project, PROJECT_COMP_NODE_COUNT
    )
    local_api = tatolabd.local_api_client()
    assert listed_projects_by_id(local_api) == {alpha_project_id: alpha_closed, bravo_project_id: bravo_running}
    assert project_ids_in_the_machine_graph(local_api) == [bravo_project_id]

    tatolabd = restart_tatolabd(tatolabd, start_tatolabd)
    await_the_reloads_queued_at_the_start(tatolabd, 1)
    local_api = tatolabd.local_api_client()
    local_api.await_every_node_running(project=bravo_project_id, timeout=PROJECT_RUNNING_TIMEOUT_SECONDS)
    assert listed_projects_by_id(local_api) == {alpha_project_id: alpha_closed, bravo_project_id: bravo_running}
    assert project_ids_in_the_machine_graph(local_api) == [bravo_project_id]

    opened = assert_tatolab_succeeded(run_tatolab("open", working_directory=alpha_project))
    assert opened.endswith(f" queued: open of {alpha_project}\n  follow it: tatolab logs -f\n"), opened
    open_action = follow_the_action_the_verb_queued(tatolabd, opened)
    assert [(loaded_project["project_id"], loaded_project["state"]) for loaded_project in open_action["projects"]] == [
        (alpha_project_id, "running")
    ], open_action
    assert_both_projects_run(tatolabd)
    assert read_project_record(tatolabd, alpha_project_id)["closed"] is False

    removed = assert_tatolab_succeeded(run_tatolab("rm", working_directory=alpha_project))
    assert removed.endswith(f" queued: remove of {alpha_project}\n"), removed
    assert follow_the_action_the_verb_queued(tatolabd, removed)["kind"] == "remove"
    assert not project_record_path(tatolabd.machine_directories, alpha_project_id).exists()
    assert listed_projects_by_id(local_api) == {bravo_project_id: bravo_running}
    assert project_ids_in_the_machine_graph(local_api) == [bravo_project_id]

    tatolabd = restart_tatolabd(tatolabd, start_tatolabd)
    await_the_reloads_queued_at_the_start(tatolabd, 1)
    local_api = tatolabd.local_api_client()
    local_api.await_every_node_running(project=bravo_project_id, timeout=PROJECT_RUNNING_TIMEOUT_SECONDS)
    assert listed_projects_by_id(local_api) == {bravo_project_id: bravo_running}
    stop_tatolabd_cleanly(tatolabd)


@pytest.mark.requires_gpu
def test_a_project_dev_loaded_runs_on_past_a_ctrl_c_and_a_killed_cli(
    make_tatolab_project: "Callable[..., Path]",
    run_tatolab: "Callable[..., subprocess.CompletedProcess[str]]",
    start_tatolabd: "Callable[..., TatolabdUnderTest]",
):
    """Every load persists: a `tatolab dev` ended by a Ctrl-C, and another
    killed outright, each leave the project it loaded running and recorded,
    beside a project `tatolab open` loaded."""
    alpha_project = make_project_running_a_pattern_project(make_tatolab_project, ALPHA_PROJECT_FUNCTION)
    alpha_project_id = project_id_of_the_pattern_project(alpha_project, ALPHA_PROJECT_FUNCTION)
    bravo_project = make_project_running_a_pattern_project(make_tatolab_project, BRAVO_PROJECT_FUNCTION)
    bravo_project_id = project_id_of_the_pattern_project(bravo_project, BRAVO_PROJECT_FUNCTION)
    tatolabd = start_tatolabd()
    follow_the_action_the_verb_queued(
        tatolabd,
        assert_tatolab_succeeded(run_tatolab("open", working_directory=bravo_project)),
    )
    local_api = tatolabd.local_api_client()
    bravo_running = listing_of(bravo_project_id, BRAVO_PROJECT_FUNCTION, "running", bravo_project, PROJECT_COMP_NODE_COUNT)
    alpha_running = listing_of(alpha_project_id, ALPHA_PROJECT_FUNCTION, "running", alpha_project, PROJECT_COMP_NODE_COUNT)

    def dev_alpha() -> TatolabRunOrDevOnTheRuntime:
        dev = tatolabd.run_project(TatolabRunOfAProject(working_directory=alpha_project), verb="dev")
        loaded = dev.await_loaded(timeout=PROJECT_RUNNING_TIMEOUT_SECONDS)
        assert (loaded["project_id"], loaded["display_name"]) == (alpha_project_id, alpha_project.name)
        local_api.await_every_node_running(project=alpha_project_id, timeout=PROJECT_RUNNING_TIMEOUT_SECONDS)
        assert listed_projects_by_id(local_api) == {
            alpha_project_id: alpha_running,
            bravo_project_id: bravo_running,
        }
        return dev

    dev_ended_by_ctrl_c = dev_alpha()
    dev_ended_by_ctrl_c.interrupt()
    assert dev_ended_by_ctrl_c.await_exit(timeout=TATOLABD_EXIT_TIMEOUT_SECONDS) == 0, (
        dev_ended_by_ctrl_c.recent_stderr()
    )
    assert listed_projects_by_id(local_api) == {
        alpha_project_id: alpha_running,
        bravo_project_id: bravo_running,
    }, "a Ctrl-C to `dev` ends the following, never the project"

    dev_ended_by_sigkill = dev_alpha()
    kill_process_at_once(dev_ended_by_sigkill.pid)
    assert dev_ended_by_sigkill.await_exit() == EXIT_STATUS_OF_A_PROCESS_KILLED_AT_ONCE
    local_api.await_every_node_running(project=alpha_project_id, timeout=PROJECT_RUNNING_TIMEOUT_SECONDS)
    local_api.await_every_node_running(project=bravo_project_id, timeout=PROJECT_RUNNING_TIMEOUT_SECONDS)
    assert listed_projects_by_id(local_api) == {
        alpha_project_id: alpha_running,
        bravo_project_id: bravo_running,
    }, "a killed `dev` leaves its project running"
    assert project_ids_in_the_machine_graph(local_api) == [alpha_project_id, bravo_project_id]
    assert read_project_record(tatolabd, alpha_project_id)["closed"] is False
    stop_tatolabd_cleanly(tatolabd)


#: The project functions of the recorded projects a start re-loads ahead of the two
#: an owner changes while it re-loads; each is a GPU start of its own, which
#: holds the window open.
PROJECT_FUNCTIONS_RE_LOADED_AHEAD = tuple(f"a{index}_pattern" for index in range(6))
#: Each named so its project folder, the leading part of its project id, sorts
#: after every project re-loaded ahead, as a start re-loads in record-file order.
CLOSED_WHILE_RE_LOADING_PROJECT_FUNCTION = "zz_closed_pattern"
REMOVED_WHILE_RE_LOADING_PROJECT_FUNCTION = "zz_removed_pattern"
#: How long the re-loads a start queued for eight projects may take to end.
RE_LOAD_OF_SEVEN_PROJECTS_TIMEOUT_SECONDS = 2 * PROJECT_RUNNING_TIMEOUT_SECONDS


@pytest.mark.requires_gpu
def test_a_close_or_rm_made_while_tatolabd_re_loads_its_recorded_projects_holds(
    private_machine_directories: PrivateMachineDirectories,
    make_tatolab_project: "Callable[..., Path]",
    run_tatolab: "Callable[..., subprocess.CompletedProcess[str]]",
    start_tatolabd: "Callable[..., TatolabdUnderTest]",
):
    """`tatolabd` serves before it re-loads its recorded projects. An owner who
    closes one project and removes another the moment the socket answers — before
    the re-load reaches them — is never overruled by it: neither project is loaded,
    the closed one is recorded closed, and the removed one is forgotten."""
    projects_by_comp_function = {
        comp_function_name: make_project_running_a_pattern_project(
            make_tatolab_project, comp_function_name
        )
        for comp_function_name in (
            *PROJECT_FUNCTIONS_RE_LOADED_AHEAD,
            CLOSED_WHILE_RE_LOADING_PROJECT_FUNCTION,
            REMOVED_WHILE_RE_LOADING_PROJECT_FUNCTION,
        )
    }
    records_by_project_function = {
        comp_function_name: write_the_record_run_leaves(
            private_machine_directories, project_directory, closed=False
        )
        for comp_function_name, project_directory in projects_by_comp_function.items()
    }
    project_id_of = {
        comp_function_name: record["project_id"]
        for comp_function_name, record in records_by_project_function.items()
    }
    closed_project_id = project_id_of[CLOSED_WHILE_RE_LOADING_PROJECT_FUNCTION]
    removed_project_id = project_id_of[REMOVED_WHILE_RE_LOADING_PROJECT_FUNCTION]

    tatolabd = start_tatolabd()
    some_project = projects_by_comp_function[CLOSED_WHILE_RE_LOADING_PROJECT_FUNCTION]
    close_queued = assert_tatolab_succeeded(
        run_tatolab("close", working_directory=some_project)
    )
    removal_queued = assert_tatolab_succeeded(
        run_tatolab(
            "rm",
            "--dir",
            str(projects_by_comp_function[REMOVED_WHILE_RE_LOADING_PROJECT_FUNCTION]),
            working_directory=some_project,
        )
    )
    local_api = tatolabd.local_api_client()
    re_load_reached_them_first = any(
        listed["project_id"] in (closed_project_id, removed_project_id)
        and listed["state"] == "running"
        for listed in local_api.list_open_projects()
    )
    await_the_reloads_queued_at_the_start(
        tatolabd, len(projects_by_comp_function), timeout=RE_LOAD_OF_SEVEN_PROJECTS_TIMEOUT_SECONDS
    )
    for verb_standard_output in (close_queued, removal_queued):
        follow_the_action_the_verb_queued(
            tatolabd, verb_standard_output, timeout=RE_LOAD_OF_SEVEN_PROJECTS_TIMEOUT_SECONDS
        )

    # A re-load is done once the project's graph is loaded, its nodes' first values still building.
    for comp_function_name in PROJECT_FUNCTIONS_RE_LOADED_AHEAD:
        local_api.await_every_node_running(
            project=project_id_of[comp_function_name], timeout=PROJECT_RUNNING_TIMEOUT_SECONDS
        )
    assert read_project_record(tatolabd, closed_project_id)["closed"] is True
    assert not project_record_path(tatolabd.machine_directories, removed_project_id).exists()

    def listing_of_the_recorded(comp_function_name: str, state: str, node_count: "int | None") -> "dict[str, Any]":
        return listing_of(
            project_id_of[comp_function_name],
            comp_function_name,
            state,
            Path(records_by_project_function[comp_function_name]["location"]["project_directory"]),
            node_count,
        )

    project_functions_running = PROJECT_FUNCTIONS_RE_LOADED_AHEAD
    assert listed_projects_by_id(local_api) == {
        **{
            project_id_of[comp_function_name]: listing_of_the_recorded(
                comp_function_name, "running", PROJECT_COMP_NODE_COUNT
            )
            for comp_function_name in project_functions_running
        },
        closed_project_id: listing_of_the_recorded(
            CLOSED_WHILE_RE_LOADING_PROJECT_FUNCTION, "closed", PROJECT_COMP_NODE_COUNT
        ),
    }, f"a re-load had already loaded one of them when the owner acted: {re_load_reached_them_first}"
    assert project_ids_in_the_machine_graph(local_api) == sorted(
        project_id_of[comp_function_name] for comp_function_name in project_functions_running
    )
    stop_tatolabd_cleanly(tatolabd)


def test_a_tatolabd_started_as_an_apps_child_ends_once_the_app_is_gone(
    start_tatolabd: "Callable[..., TatolabdUnderTest]",
):
    """Tato Studio holds the runtime's standard input; however the app ends, the kernel closes it,
    and the runtime ends as a Ctrl-C ends it, freeing the machine for the next copy's runtime."""
    tatolabd = start_tatolabd(ends_with_its_standard_input=True)
    assert tatolabd.process.stdin is not None
    tatolabd.process.stdin.close()
    assert tatolabd.await_exit(timeout=TATOLABD_EXIT_TIMEOUT_SECONDS) == 0, tatolabd.recent_stderr()
    assert "the app that started it is gone" in tatolabd.stderr_text, tatolabd.recent_stderr()
    stop_tatolabd_cleanly(start_tatolabd())


@pytest.mark.requires_gpu
def test_a_project_an_apps_runtime_ran_comes_back_on_the_runtime_of_the_apps_next_copy(
    make_tatolab_project: "Callable[..., Path]",
    run_tatolab: "Callable[..., subprocess.CompletedProcess[str]]",
    start_tatolabd: "Callable[..., TatolabdUnderTest]",
):
    """An app that quits for an update, crashes or is killed takes its runtime with it, running
    project and all, and the runtime the app's next copy starts brings the project back running."""
    project = make_project_running_a_pattern_project(make_tatolab_project, ALPHA_PROJECT_FUNCTION)
    project_id = project_id_of_the_pattern_project(project, ALPHA_PROJECT_FUNCTION)
    tatolabd = start_tatolabd(ends_with_its_standard_input=True)
    follow_every_action_the_verb_queued(
        tatolabd, assert_tatolab_succeeded(run_tatolab("open", working_directory=project))
    )
    tatolabd.local_api_client().await_every_node_running(
        project=project_id, timeout=PROJECT_RUNNING_TIMEOUT_SECONDS
    )

    assert tatolabd.process.stdin is not None
    tatolabd.process.stdin.close()
    assert tatolabd.await_exit(timeout=TATOLABD_EXIT_TIMEOUT_SECONDS) == 0, tatolabd.recent_stderr()

    next_copys_tatolabd = start_tatolabd(ends_with_its_standard_input=True)
    await_the_reloads_queued_at_the_start(next_copys_tatolabd, 1)
    local_api = next_copys_tatolabd.local_api_client()
    local_api.await_every_node_running(project=project_id, timeout=PROJECT_RUNNING_TIMEOUT_SECONDS)
    assert listed_projects_by_id(local_api) == {
        project_id: listing_of(project_id, ALPHA_PROJECT_FUNCTION, "running", project, PROJECT_COMP_NODE_COUNT)
    }
    stop_tatolabd_cleanly(next_copys_tatolabd)
