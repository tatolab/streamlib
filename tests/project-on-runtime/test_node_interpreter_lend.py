# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A project's Python nodes run from a venv holding only `tatolab-sdk`.

The suite venv has no `tatolab.runtime` of its own: a node interpreter
started from it borrows the runtime through the runtime unit's lend, and
`tatolabd` learns each node's ports by describing it there. What a load refuses
— a module that raises, an unstamped class, an interpreter that cannot load
the lent runtime — ends the `tatolab open` that asked for it, so only the
running project needs a GPU.
`tatolabd` itself is native: every node interpreter, describing or
running, is a process beneath it, and no Python is mapped into its own.
"""

from __future__ import annotations

import platform
import re
import subprocess
import sys
import textwrap
from collections.abc import Callable
from pathlib import Path

import pytest

from conftest import (
    ProjectRunWithNoVulkanDriverOutcome,
    TatolabdUnderTest,
    environment_reaching_no_vulkan_driver,
)
from helper_process_observation import assert_runs_in_a_process_of_its_own_beneath
from node_module_whose_describe_holds_the_load import NodeModuleWhoseDescribeHoldsTheLoad
from node_interpreter_lend_projects import interpreter_reporting_source_into_counting_sink
from platform_the_suite_runs_on import (
    RUNS_ON_WINDOWS,
    VENV_INTERPRETER_RELATIVE_TO_THE_VENV,
    link_directory,
    windows_module_files_loaded_into,
    write_a_venv_that_drops_the_runtimes_lend,
)
from runtime_unit_under_test import SUITE_VENV_INTERPRETER, SUITE_VENV_PREFIX, RuntimeUnitUnderTest
from project_runs_on_tatolabd import (
    TatolabRunOfAProject,
    project_id_of_the_project_in,
    write_a_graph_document,
    write_the_project_file_unless_there,
)

RunProjectOnTatolabdWithNoVulkanDriver = Callable[..., ProjectRunWithNoVulkanDriverOutcome]

#: A mapped image that is CPython or a CPython extension module.
PYTHON_LIBRARY_IMAGE = re.compile(
    r"libpython|Python\.framework|\.abi3\.so$|\.cpython-[^/]*\.so$|(?i:python3\d*t?(?:_d)?\.dll$|\.pyd$)"
)


def write_project_module(project_directory: Path, module_name: str, source: str) -> None:
    (project_directory / f"{module_name}.py").write_text(textwrap.dedent(source))


def graph_naming_one_node_of_type(node_type: str) -> "dict[str, object]":
    return {"comp": "nodeundertest", "nodes": [{"name": "nodeundertest", "type": node_type, "config": {}}]}


def refused_naming(run_outcome: ProjectRunWithNoVulkanDriverOutcome) -> str:
    """Why the run refused the graph or failed its load; fails if the graph loaded."""
    assert not run_outcome.loaded, (
        f"the graph loaded; it should have been refused:\n"
        f"{run_outcome.tatolabd_stderr_text_during_the_run[-4000:]}"
    )
    assert run_outcome.failed_or_refused_because is not None, run_outcome.tatolab_run_stderr_text
    return run_outcome.failed_or_refused_because


def loaded_with(run_outcome: ProjectRunWithNoVulkanDriverOutcome) -> int:
    """How many of the project's nodes a load that succeeded loaded; fails if it was refused."""
    assert run_outcome.loaded, (
        f"the graph was refused: {run_outcome.failed_or_refused_because}\n"
        f"{run_outcome.tatolabd_stderr_text_during_the_run[-4000:]}"
    )
    assert run_outcome.loaded_node_count is not None
    return run_outcome.loaded_node_count


def images_mapped_into(process_id: int) -> "list[str]":
    """The path of every file image mapped into `process_id`: `/proc/<pid>/maps` on
    Linux, `lsof` on macOS, its loaded modules on Windows."""
    if RUNS_ON_WINDOWS:
        return windows_module_files_loaded_into(process_id)
    if sys.platform == "linux":
        return [
            columns[5]
            for columns in (
                row.split(maxsplit=5)
                for row in Path(f"/proc/{process_id}/maps").read_text().splitlines()
            )
            if len(columns) == 6
        ]
    listed = subprocess.run(
        ["lsof", "-n", "-P", "-F", "n", "-p", str(process_id)],
        capture_output=True,
        encoding="utf-8",
        check=True,
    )
    return [line[1:] for line in listed.stdout.splitlines() if line.startswith("n")]


def assert_no_python_is_mapped_into(process_id: int) -> None:
    mapped_images = images_mapped_into(process_id)
    assert mapped_images, f"read no mapped image of {process_id}, so this proves nothing"
    python_images = sorted({image for image in mapped_images if PYTHON_LIBRARY_IMAGE.search(image)})
    assert python_images == [], f"tatolabd maps a Python library: {python_images}"


# ---- describe, from the suite venv's interpreter ------------------------------


def test_a_type_whose_module_raises_at_import_is_refused_quoting_the_interpreters_stderr(
    run_project_on_tatolabd_with_no_vulkan_driver: RunProjectOnTatolabdWithNoVulkanDriver, tmp_path: Path
):
    write_project_module(
        tmp_path,
        "lend_raising_nodes",
        """
        raise RuntimeError("lend_raising_nodes refuses to import on purpose")
        """,
    )

    refusal = refused_naming(
        run_project_on_tatolabd_with_no_vulkan_driver(
            graph_naming_one_node_of_type("lend_raising_nodes:NeverDeclared"),
            project_directory=tmp_path,
        )
    )

    assert "lend_raising_nodes:NeverDeclared" in refusal
    assert "lend_raising_nodes refuses to import on purpose" in refusal
    assert "lend_raising_nodes" not in sys.modules


def test_a_class_is_refused_by_name_showing_the_node_written_as_one_function(
    run_project_on_tatolabd_with_no_vulkan_driver: RunProjectOnTatolabdWithNoVulkanDriver, tmp_path: Path
):
    write_project_module(
        tmp_path,
        "lend_unstamped_nodes",
        """
        class NotANode:
            def process(self, ctx) -> None: ...
        """,
    )

    refusal = refused_naming(
        run_project_on_tatolabd_with_no_vulkan_driver(
            graph_naming_one_node_of_type("lend_unstamped_nodes:NotANode"),
            project_directory=tmp_path,
        )
    )

    assert "lend_unstamped_nodes:NotANode" in refusal
    assert (
        "it names the class `NotANode`, and a node is written as one function under `@node(...)`"
        in refusal
    )


def test_an_interpreter_that_cannot_load_the_lent_runtime_is_refused_naming_what_it_is(
    run_project_on_tatolabd_with_no_vulkan_driver: RunProjectOnTatolabdWithNoVulkanDriver, tmp_path: Path
):
    """The project's interpreter drops the lend from `PYTHONPATH`, by a wrapper it
    execs or on Windows as it starts, so the suite venv's interpreter — which has no runtime of its
    own — cannot import it. The refusal names the interpreter the runtime
    started, and what the describing one reported it was."""
    project_directory = tmp_path / "project"
    project_directory.mkdir()
    write_project_module(
        project_directory,
        "lend_declared_nodes_for_a_refused_interpreter",
        """
        from typing import Callable

        from tatolab.sdk import EncodedVideo, OutputPin, RuntimeContextLimitedAccess, node


        @node(execution="manual")
        def DeclaredNode(*, nothing_to_downstream: OutputPin[EncodedVideo]) -> None:
            pass
        """,
    )
    interpreter_without_the_lend = SUITE_VENV_INTERPRETER
    interpreter_that_reports_itself = SUITE_VENV_INTERPRETER
    if RUNS_ON_WINDOWS:
        write_a_venv_that_drops_the_runtimes_lend(project_directory / ".venv", SUITE_VENV_PREFIX)
        interpreter_that_reports_itself = (
            project_directory / ".venv" / VENV_INTERPRETER_RELATIVE_TO_THE_VENV
        )
    else:
        interpreter_without_the_lend = tmp_path / "python-without-the-lend"
        interpreter_without_the_lend.write_text(
            f'#!/bin/sh\nunset PYTHONPATH\nexec "{SUITE_VENV_INTERPRETER}" "$@"\n'
        )
        interpreter_without_the_lend.chmod(0o755)

    run_outcome = run_project_on_tatolabd_with_no_vulkan_driver(
        graph_naming_one_node_of_type("lend_declared_nodes_for_a_refused_interpreter:DeclaredNode"),
        project_directory=project_directory,
        node_interpreter=interpreter_without_the_lend,
    )
    refusal = refused_naming(run_outcome)

    assert "lend_declared_nodes_for_a_refused_interpreter:DeclaredNode" in refusal
    assert str(run_outcome.tatolab_run.working_directory / ".venv" / VENV_INTERPRETER_RELATIVE_TO_THE_VENV) in refusal
    assert f"interpreter: {interpreter_that_reports_itself}" in refusal
    assert f"implementation: {platform.python_implementation()}" in refusal
    assert f"version: {platform.python_version()}" in refusal
    assert "free-threaded: no" in refusal
    assert f"architecture: {platform.machine()}" in refusal
    assert "No module named 'tatolab.runtime'" in refusal


def test_a_type_that_describes_registers_without_its_module_entering_this_process(
    run_project_on_tatolabd_with_no_vulkan_driver: RunProjectOnTatolabdWithNoVulkanDriver, tmp_path: Path
):
    write_project_module(
        tmp_path,
        "lend_described_nodes",
        """
        from typing import Callable

        from tatolab.sdk import EncodedVideo, OutputPin, RuntimeContextLimitedAccess, node


        @node(execution="continuous", interval_ms=50)
        def DescribedSource(
            *, bags_to_downstream: OutputPin[EncodedVideo]
        ) -> Callable[[RuntimeContextLimitedAccess], None]:
            return lambda ctx: None
        """,
    )

    load_outcome = run_project_on_tatolabd_with_no_vulkan_driver(
        graph_naming_one_node_of_type("lend_described_nodes:DescribedSource"),
        project_directory=tmp_path,
    )

    assert loaded_with(load_outcome) == 1
    assert "lend_described_nodes" not in sys.modules


def test_a_type_described_against_the_lend_imports_the_runtime_the_runtime_unit_lends(
    run_project_on_tatolabd_with_no_vulkan_driver: RunProjectOnTatolabdWithNoVulkanDriver,
    runtime_unit: RuntimeUnitUnderTest,
    tmp_path: Path,
):
    """The describing interpreter's `tatolab.runtime` is the lend's, read off the
    module it imported: the suite venv has none to fall back on."""
    lent_runtime_file_record = tmp_path / "lent-runtime-file.txt"
    write_project_module(
        tmp_path,
        "runtime_unit_lend_described_nodes",
        f"""
        from pathlib import Path

        import tatolab.runtime
        from typing import Callable

        from tatolab.sdk import EncodedVideo, OutputPin, RuntimeContextLimitedAccess, node

        Path({str(lent_runtime_file_record)!r}).write_text(tatolab.runtime.__file__)


        @node(execution="continuous", interval_ms=50)
        def DescribedAgainstTheLendSource(
            *, bags_to_downstream: OutputPin[EncodedVideo]
        ) -> Callable[[RuntimeContextLimitedAccess], None]:
            return lambda ctx: None
        """,
    )

    load_outcome = run_project_on_tatolabd_with_no_vulkan_driver(
        graph_naming_one_node_of_type(
            "runtime_unit_lend_described_nodes:DescribedAgainstTheLendSource"
        ),
        project_directory=tmp_path,
    )

    assert loaded_with(load_outcome) == 1
    assert "runtime_unit_lend_described_nodes" not in sys.modules
    assert Path(lent_runtime_file_record.read_text()).resolve().is_relative_to(
        runtime_unit.lend_directory.resolve()
    ), lent_runtime_file_record.read_text()


def test_a_relative_dir_names_the_project_from_the_callers_directory(
    run_project_on_tatolabd_with_no_vulkan_driver: RunProjectOnTatolabdWithNoVulkanDriver, tmp_path: Path
):
    """The runtime reads the project's graph documents, and not the caller's directory,
    so `tatolab open --dir project` names the project from where it was typed."""
    callers_directory = tmp_path / "callers-directory"
    project_directory = callers_directory / "project"
    project_directory.mkdir(parents=True)
    link_directory(project_directory / ".venv", SUITE_VENV_PREFIX)
    write_project_module(
        project_directory,
        "relatively_loaded_nodes",
        """
        from typing import Callable

        from tatolab.sdk import EncodedVideo, OutputPin, RuntimeContextLimitedAccess, node


        @node(execution="continuous", interval_ms=50)
        def RelativelyLoadedSource(
            *, bags_to_downstream: OutputPin[EncodedVideo]
        ) -> Callable[[RuntimeContextLimitedAccess], None]:
            return lambda ctx: None
        """,
    )
    write_the_project_file_unless_there(project_directory)
    write_a_graph_document(
        project_directory,
        "relatively_loaded",
        graph_naming_one_node_of_type("relatively_loaded_nodes:RelativelyLoadedSource"),
    )

    load_outcome = run_project_on_tatolabd_with_no_vulkan_driver(
        TatolabRunOfAProject(working_directory=callers_directory, dir_as_typed="project")
    )

    assert loaded_with(load_outcome) == 1
    assert load_outcome.loaded_project_id == project_id_of_the_project_in(
        project_directory, "relatively_loaded"
    )


def test_tatolabd_maps_no_python_while_a_node_interpreter_describes_a_node_type(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]",
    held_node_module: NodeModuleWhoseDescribeHoldsTheLoad,
    tmp_path: Path,
):
    """Describe runs in a node interpreter of its own, beneath `tatolabd`;
    `tatolabd`, mid-load with that interpreter parked at the node module's
    import, has no Python in it."""
    tatolabd = start_tatolabd_running_project(
        graph_naming_one_node_of_type(f"{held_node_module.name}:LoadedFrameRelay"),
        project_directory=held_node_module.project_directory,
        extra_environment=environment_reaching_no_vulkan_driver(tmp_path),
    )
    assert held_node_module.wait_until_the_load_reaches_the_import(), (
        f"the load never reached the describe:\n{tatolabd.recent_stderr()}"
    )
    try:
        assert held_node_module.describing_interpreter_process_id is not None
        assert_runs_in_a_process_of_its_own_beneath(
            held_node_module.describing_interpreter_process_id, tatolabd.pid
        )
        assert_no_python_is_mapped_into(tatolabd.pid)
    finally:
        tatolabd.interrupt()
        held_node_module.release_the_load()
        tatolabd.await_exit()


# ---- a running project --------------------------------------------------------


@pytest.mark.requires_gpu
def test_a_node_runs_in_a_node_interpreter_started_from_a_venv_holding_only_tatolab_sdk(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]",
    runtime_unit: RuntimeUnitUnderTest,
):
    tatolabd = start_tatolabd_running_project(interpreter_reporting_source_into_counting_sink)
    reported = tatolabd.await_every_marker("NODE_INTERPRETER", "BAGS_PROCESSED")
    assert_runs_in_a_process_of_its_own_beneath(
        reported["NODE_INTERPRETER"]["node_interpreter_process_id"], tatolabd.pid
    )
    assert_no_python_is_mapped_into(tatolabd.pid)
    tatolabd.interrupt()
    tatolabd.await_clean_exit()

    project_venv_interpreter = str(
        tatolabd.project_runs[-1].working_directory / ".venv" / VENV_INTERPRETER_RELATIVE_TO_THE_VENV
    )
    node_interpreter = reported["NODE_INTERPRETER"]
    bags_processed = reported["BAGS_PROCESSED"]
    assert node_interpreter["node_interpreter"] == project_venv_interpreter
    assert bags_processed["sink_interpreter"] == project_venv_interpreter
    assert bags_processed["upstream_interpreter"] == project_venv_interpreter
    assert Path(node_interpreter["lent_runtime_file"]).resolve().is_relative_to(
        runtime_unit.lend_directory.resolve()
    ), (node_interpreter["lent_runtime_file"], runtime_unit.lend_directory)
