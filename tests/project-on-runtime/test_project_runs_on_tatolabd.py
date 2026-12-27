# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""How the harness turns what a test hands it into the project `tatolab open` loads.

Needs no runtime: these check the project the harness would hand `tatolab open` — its
project file, the graph documents it writes and the venv it links — and the interpreter of
a hand-written graph's project, run directly.
"""

from __future__ import annotations

import json
import subprocess
import uuid
from collections.abc import Callable
from pathlib import Path

import pytest

from runtime_load_projects import named_pattern_into_a_named_sink
from runtime_unit_under_test import (
    PROJECT_ON_RUNTIME_SUITE_DIRECTORY,
    SUITE_VENV_PREFIX,
)
from project_runs_on_tatolabd import (
    OPEN_PROJECT_ROOT_NAME,
    PROJECT_FILE_NAME,
    SUITE_FILES_THE_SUITE_VENV_IS_SYNCED_FROM,
    CompFunctionNotRunnableFromTheSuiteProject,
    TatolabRunOfAProject,
    graph_document_path_of,
    graph_nodes_holding_a_uuid_each,
    project_id_named,
    project_id_of_a_one_comp_project,
    write_a_hand_written_graph_project,
    write_a_one_comp_project_of_a_suite_comp_function,
    write_the_graph_documents_the_comp_py_compiles_to,
)
from tatolab.sdk import CompBuilder
from tatolab.sdk._comp_graph_builder import run_graph_generator

WRAPPER_INVOCATION_TIMEOUT_SECONDS = 30.0


def a_project_function_defined_in_this_test_module(comp_builder: CompBuilder) -> None:
    """Never run: a test module is no place a node interpreter imports."""


def test_a_suite_comp_function_runs_as_a_one_comp_project_holding_its_graph_document(
    tmp_path: Path,
):
    project_directory = tmp_path / "project"

    tatolab_run = write_a_one_comp_project_of_a_suite_comp_function(
        project_directory, named_pattern_into_a_named_sink
    )

    assert tatolab_run == TatolabRunOfAProject(working_directory=project_directory)
    assert (project_directory / ".venv").resolve() == SUITE_VENV_PREFIX.resolve()
    assert (project_directory / "runtime_load_projects.py").samefile(
        PROJECT_ON_RUNTIME_SUITE_DIRECTORY / "runtime_load_projects.py"
    )
    assert not (project_directory / "comps.py").exists()
    project_file = json.loads((project_directory / PROJECT_FILE_NAME).read_text())
    assert project_file["name"] == "named_pattern_into_a_named_sink"
    graph_document = json.loads(
        graph_document_path_of(project_directory, "named_pattern_into_a_named_sink").read_text()
    )
    comp_asset = graph_document.pop("asset")
    assert graph_document == graph_nodes_holding_a_uuid_each(
        run_graph_generator(named_pattern_into_a_named_sink), comp_asset
    )
    assert project_id_of_a_one_comp_project(
        project_directory, named_pattern_into_a_named_sink
    ) == project_id_named(
        "named_pattern_into_a_named_sink",
        OPEN_PROJECT_ROOT_NAME,
        project_file["project"],
        project_file["project"],
    )


def test_a_written_project_holds_nothing_the_runtime_would_sync_the_suite_venv_from(
    tmp_path: Path,
):
    """The runtime syncs a project's `.venv` again from its own `pyproject.toml`, `uv.lock`
    and `.python-version`; the suite's, read from a project under the test's tmp directory,
    name path sources that are not there."""
    one_comp_project = tmp_path / "one-project"
    write_a_one_comp_project_of_a_suite_comp_function(
        one_comp_project, named_pattern_into_a_named_sink
    )
    hand_written_project = write_a_hand_written_graph_project(
        tmp_path / "hand-written", '{"nodes": []}'
    ).tatolab_run.working_directory

    for suite_file in SUITE_FILES_THE_SUITE_VENV_IS_SYNCED_FROM:
        assert (PROJECT_ON_RUNTIME_SUITE_DIRECTORY / suite_file).is_file(), suite_file
        assert not (one_comp_project / suite_file).exists(), suite_file
        assert not (hand_written_project / suite_file).exists(), suite_file


def test_a_made_project_given_its_own_pyproject_is_refused_the_suite_venv(
    make_tatolab_project: "Callable[..., Path]",
):
    """The runtime syncs a project's `.venv` to the project's own `pyproject.toml`; one
    linked to the suite venv would strip the suite's packages for every later test."""
    with pytest.raises(ValueError, match="runs_in_the_suite_venv=False"):
        make_tatolab_project({"pyproject.toml": '[project]\nname = "own"\nversion = "0"\n'})


def test_a_made_project_not_run_in_the_suite_venv_holds_no_venv_for_the_runtime_to_make(
    make_tatolab_project: "Callable[..., Path]",
):
    project_directory = make_tatolab_project(
        {"pyproject.toml": '[project]\nname = "own"\nversion = "0"\n'},
        runs_in_the_suite_venv=False,
    )

    assert not (project_directory / ".venv").exists()
    assert not (project_directory / ".venv").is_symlink()
    assert (project_directory / "pyproject.toml").is_file()


def test_the_project_id_oracle_is_the_project_name_the_comp_name_and_six_hex_of_the_two_uuids():
    project = "4b2a8c58-9d9f-4f43-9a52-1f1f6b7f2a10"
    comp_asset = "e3c0d9b4-1d55-4b8e-8a8f-0b3a7c7f9a21"

    project_id = project_id_named("Robot Cell", "arm control", project, comp_asset)

    assert project_id.startswith("robot-cell-arm-control-")
    assert len(project_id.rsplit("-", 1)[-1]) == 6
    assert project_id != project_id_named("Robot Cell", "arm control", project, str(uuid.uuid4()))


def test_a_project_function_in_a_test_module_is_refused_naming_where_to_move_it(tmp_path: Path):
    with pytest.raises(CompFunctionNotRunnableFromTheSuiteProject) as refusal:
        write_a_one_comp_project_of_a_suite_comp_function(
            tmp_path / "project", a_project_function_defined_in_this_test_module
        )

    assert "test_project_runs_on_tatolabd" in str(refusal.value)
    assert "`*_projects.py`" in str(refusal.value)


def test_a_project_function_defined_inside_a_function_is_refused_as_not_importable(
    tmp_path: Path,
):
    def built_at_run_time(comp_builder: CompBuilder) -> None: ...

    with pytest.raises(CompFunctionNotRunnableFromTheSuiteProject) as refusal:
        write_a_one_comp_project_of_a_suite_comp_function(
            tmp_path / "project", built_at_run_time
        )

    assert "<locals>" in str(refusal.value)
    assert "not a module-level function" in str(refusal.value)


def test_a_hand_written_graph_is_written_verbatim_but_for_its_comp_asset(tmp_path: Path):
    graph_text = '{"comp": "hand-written", "nodes": [], "value": NaN}'

    project = write_a_hand_written_graph_project(tmp_path / "project", graph_text)

    document_text = project.graph_document_path.read_text()
    assert project.graph_document_path == graph_document_path_of(
        tmp_path / "project", "hand-written"
    )
    assert document_text.endswith(' "comp": "hand-written", "nodes": [], "value": NaN}')
    assert document_text.startswith('{"asset": "')
    assert project.tatolab_run == TatolabRunOfAProject(working_directory=tmp_path / "project")

    rewritten = write_a_hand_written_graph_project(
        tmp_path / "project", "not json", reported_project_directory=tmp_path / "project"
    )
    assert rewritten.comp_name == "main"
    assert rewritten.graph_document_path.read_text() == "not json"


def test_hand_written_graphs_of_one_reported_project_share_its_project_file(tmp_path: Path):
    nodes_live_here = tmp_path / "nodes-live-here"

    first = write_a_hand_written_graph_project(
        tmp_path / "unused", {"comp": "first", "nodes": []},
        reported_project_directory=nodes_live_here,
    )
    project_file_text = (nodes_live_here / PROJECT_FILE_NAME).read_text()
    second = write_a_hand_written_graph_project(
        tmp_path / "unused", {"comp": "second", "nodes": []},
        reported_project_directory=nodes_live_here,
    )

    assert first.project_directory == second.project_directory == nodes_live_here
    assert (nodes_live_here / PROJECT_FILE_NAME).read_text() == project_file_text
    assert first.project_id == second.project_id
    assert not (tmp_path / "unused").exists()


def test_a_hand_written_graph_projects_interpreter_execs_the_node_interpreter(
    tmp_path: Path,
):
    project = write_a_hand_written_graph_project(tmp_path / "project", {"comp": "x", "nodes": []})

    ran = subprocess.run(
        [str(project.venv_interpreter), "-c", "import sys; print(sys.executable)"],
        capture_output=True,
        encoding="utf-8",
        timeout=WRAPPER_INVOCATION_TIMEOUT_SECONDS,
        check=True,
    )

    ran_in_venv = Path(ran.stdout.strip()).parent.parent
    assert ran_in_venv.samefile(SUITE_VENV_PREFIX)
    assert (project.project_directory / "runtime_load_projects.py").samefile(
        PROJECT_ON_RUNTIME_SUITE_DIRECTORY / "runtime_load_projects.py"
    )


def test_a_comp_py_compiles_to_one_graph_document_per_comp_keeping_each_asset(
    tmp_path: Path,
):
    (tmp_path / "comps.py").write_text(
        "from tatolab.sdk import CompBuilder, graph_generator\n\n\n"
        "@graph_generator\ndef camera(comp_builder: CompBuilder) -> None: ...\n\n\n"
        "@graph_generator\ndef preview(comp_builder: CompBuilder) -> None: ...\n",
        encoding="utf-8",
    )

    assert write_the_graph_documents_the_comp_py_compiles_to(tmp_path) == ["camera", "preview"]
    camera_id = json.loads(graph_document_path_of(tmp_path, "camera").read_text())["asset"]
    (tmp_path / "comps.py").write_text(
        "from tatolab.sdk import CompBuilder, graph_generator\n\n\n"
        "@graph_generator\ndef camera(comp_builder: CompBuilder) -> None: ...\n",
        encoding="utf-8",
    )

    assert write_the_graph_documents_the_comp_py_compiles_to(tmp_path) == ["camera"]
    assert json.loads(graph_document_path_of(tmp_path, "camera").read_text())["asset"] == camera_id
    assert not graph_document_path_of(tmp_path, "preview").exists()
