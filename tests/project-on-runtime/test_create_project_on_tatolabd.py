# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`create_project` end to end: an MCP host creates a project through `tatolab mcp`.

The runtime writes the scaffold `tatolab new` writes, loads its graph document
`comps/main.comp.json` under the folder's name, and records it, so a later
connection finds it in `list_open_projects`. A second comp whose node module raises
is left out with its traceback in a diagnostic placed at it, while the first runs on,
and an open of a project whose `.venv` was deleted has the runtime unit's uv make it again. With no
directory, the project is created in a folder `<adjective>-<noun>` drawn under
the machine's projects root. With no network and empty uv caches, a project is
created, runs, and has its `.venv` made again from what the runtime unit carries.
`tatolabd`'s `PATH` holds no uv.
"""

from __future__ import annotations

import asyncio
import json
import re
import shutil
import time
import tomllib
from collections.abc import Callable
from pathlib import Path
from typing import Any

import pytest
from mcp.client.client import Client
from mcp.client.stdio import StdioServerParameters
from mcp.types import TextContent

from conftest import PrivateMachineDirectories, TatolabdUnderTest
from local_api_client import call_operation_tool_call
from platform_the_suite_runs_on import RUNS_ON_WINDOWS
from runtime_unit_under_test import REPOSITORY_ROOT, RuntimeUnitUnderTest
from project_runs_on_tatolabd import (
    PROJECT_FILE_NAME,
    write_a_graph_document,
)
from test_project_venv_made_by_the_runtime_unit_uv import (
    assert_uv_made_a_venv_whose_interpreter_runs,
    path_without_any_uv,
)

pytestmark = pytest.mark.requires_gpu

MCP_SESSION_TIMEOUT_SECONDS = 60.0
SCAFFOLD_WRITTEN_TIMEOUT_SECONDS = 60.0

RAISED_ON_PURPOSE = "the second comp's node module raised on purpose"

NODE_MODULE_THAT_RAISES_AS_IT_IMPORTS = f'raise ValueError("{RAISED_ON_PURPOSE}")\n'

SECOND_COMP_WHOSE_NODE_MODULE_RAISES = {
    "nodes": [{"name": "raiser", "type": "nodes.raising_node:RaisingNode", "config": {}}],
    "links": [],
}

FILES_A_NEW_PROJECT_STARTS_WITH = (
    "tatolab-project.json",
    "comps/main.comp.json",
    "pyproject.toml",
    ".python-version",
    ".gitignore",
)

DRAWN_PROJECT_FOLDER_NAME = re.compile(r"[a-z]+-[a-z]+")


def create_project_through_tatolab_mcp(
    runtime_unit: RuntimeUnitUnderTest,
    private_machine_directories: PrivateMachineDirectories,
    arguments: "dict[str, Any]",
) -> "dict[str, Any]":
    """`create_project` with `arguments`, over a `tatolab mcp` session of its own."""
    verb = StdioServerParameters(
        command=str(runtime_unit.tatolab_executable),
        args=["mcp"],
        env=private_machine_directories.environment,
    )

    async def create_through_the_verb() -> "dict[str, Any]":
        async with Client(verb) as client:
            result = await client.call_tool(*call_operation_tool_call("create_project", arguments))
            assert result.is_error is False, result.content
            stated = result.content[0]
            assert isinstance(stated, TextContent), result.content
            return json.loads(stated.text)

    return asyncio.run(asyncio.wait_for(create_through_the_verb(), MCP_SESSION_TIMEOUT_SECONDS))


UV_SOURCES_TABLE_HEADER = "[tool.uv.sources]"


def point_the_scaffolds_tatolab_distributions_at_this_checkout(project_directory: Path) -> None:
    """Have uv take `tatolab-sdk` from this checkout, as the suite tests it, in the one
    `[tool.uv.sources]` table the project holds; its core modules stay the wheels the runtime
    unit carries."""
    checkout_path_of_each_distribution = {
        "tatolab-sdk": (REPOSITORY_ROOT / "sdk" / "tatolab-sdk").as_posix(),
    }
    pyproject_path = project_directory / "pyproject.toml"
    pyproject_lines = [
        line
        for line in pyproject_path.read_text(encoding="utf-8").splitlines()
        if line.partition("=")[0].strip() not in checkout_path_of_each_distribution
    ]
    if UV_SOURCES_TABLE_HEADER not in pyproject_lines:
        pyproject_lines += ["", UV_SOURCES_TABLE_HEADER]
    after_the_header = pyproject_lines.index(UV_SOURCES_TABLE_HEADER) + 1
    pyproject_lines[after_the_header:after_the_header] = [
        f'{distribution} = {{ path = "{checkout_path}" }}'
        for distribution, checkout_path in checkout_path_of_each_distribution.items()
    ]
    pyproject_path.write_text("\n".join(pyproject_lines) + "\n", encoding="utf-8")
    uv_sources = tomllib.loads(pyproject_path.read_text(encoding="utf-8"))["tool"]["uv"]["sources"]
    assert {
        distribution: uv_sources[distribution]["path"]
        for distribution in checkout_path_of_each_distribution
    } == checkout_path_of_each_distribution, uv_sources


FIRST_PARTY_MODULE_LINKS_DIRECTORY = ".tatolab/first-party-imports"


def assert_every_first_party_package_came_from_the_runtime_unit(project_directory: Path) -> None:
    """The project's `.venv` holds `tatolab-sdk` and the core modules at the versions of the wheels
    the runtime unit carries, found through its links, and its `pyproject.toml` names no version."""
    pyproject = tomllib.loads((project_directory / "pyproject.toml").read_text(encoding="utf-8"))
    assert FIRST_PARTY_MODULE_LINKS_DIRECTORY in pyproject["tool"]["uv"]["find-links"], pyproject
    site_packages = (
        project_directory / ".venv" / "Lib" / "site-packages"
        if RUNS_ON_WINDOWS
        else next((project_directory / ".venv" / "lib").glob("python3*/site-packages"))
    )
    for escaped_distribution_name in (
        "tatolab_sdk",
        "tatolab_testpattern",
        "tatolab_compositor",
    ):
        distribution_name = escaped_distribution_name.replace("_", "-")
        assert distribution_name not in pyproject["tool"]["uv"].get("sources", {}), pyproject
        [linked_wheel] = (project_directory / FIRST_PARTY_MODULE_LINKS_DIRECTORY).glob(
            f"{escaped_distribution_name}-*.whl"
        )
        assert linked_wheel.resolve().is_file(), linked_wheel
        carried_version = linked_wheel.name.split("-")[1]
        assert (site_packages / f"{escaped_distribution_name}-{carried_version}.dist-info").is_dir(), (
            sorted(path.name for path in site_packages.glob("tatolab*"))
        )


def test_create_project_through_tatolab_mcp_runs_the_scaffold_under_its_folder_and_outlives_the_connection(
    runtime_unit: RuntimeUnitUnderTest,
    private_machine_directories: PrivateMachineDirectories,
    make_tatolab_project: "Callable[..., Path]",
    start_tatolabd: "Callable[..., TatolabdUnderTest]",
):
    project_directory = make_tatolab_project(
        directory_name="bright-lens", runs_in_the_suite_venv=False
    )
    resolved_project_directory = project_directory.resolve()
    tatolabd = start_tatolabd(extra_environment={"PATH": path_without_any_uv()})

    created = create_project_through_tatolab_mcp(
        runtime_unit, private_machine_directories, {"project_directory": str(project_directory)}
    )

    assert Path(created["project_directory"]) == resolved_project_directory, created
    local_api = tatolabd.local_api_client()
    create_once_ended = local_api.project_action_once_ended(created["action"])
    assert create_once_ended["state"] == "done", create_once_ended
    assert create_once_ended["projects"] == [
        {"project_id": created["project_id"], "display_name": "bright-lens", "state": "running"}
    ], create_once_ended
    for file_a_new_project_starts_with in FILES_A_NEW_PROJECT_STARTS_WITH:
        assert (project_directory / file_a_new_project_starts_with).is_file(), (
            file_a_new_project_starts_with
        )
    assert_every_first_party_package_came_from_the_runtime_unit(project_directory)

    [listed] = local_api.list_open_projects()
    assert listed["project_id"] == created["project_id"], listed
    assert listed["display_name"] == "bright-lens", listed
    assert listed["state"] == "running", listed
    assert listed["location"] == {
        "project_directory": str(resolved_project_directory),
        "project": json.loads((project_directory / PROJECT_FILE_NAME).read_text())["project"],
    }, listed

    (project_directory / "nodes").mkdir()
    (project_directory / "nodes" / "raising_node.py").write_text(
        NODE_MODULE_THAT_RAISES_AS_IT_IMPORTS, encoding="utf-8"
    )
    write_a_graph_document(project_directory, "broken", SECOND_COMP_WHOSE_NODE_MODULE_RAISES)
    queued_run = local_api.call_tool("reload_project", {"project_directory": str(project_directory)})
    run_once_ended = local_api.project_action_once_ended(queued_run["action"])

    assert run_once_ended["state"] == "done", run_once_ended
    assert [(project["project_id"], project["state"]) for project in run_once_ended["projects"]] == [
        (created["project_id"], "running")
    ], run_once_ended
    [listed_with_the_broken_comp] = local_api.list_open_projects()
    assert listed_with_the_broken_comp["failed_because"] is None, listed_with_the_broken_comp
    diagnostics = listed_with_the_broken_comp["condition"]["diagnostics"]
    [left_out] = [
        diagnostic
        for diagnostic in diagnostics
        if diagnostic["place"] == {"on": "comp", "comp": "broken"}
    ]
    assert "the comp `broken` is left out while the rest of the project runs" in left_out["words"], (
        left_out
    )
    assert RAISED_ON_PURPOSE in left_out["words"], left_out

    queued_close = local_api.call_tool("close_project", {"project_directory": str(project_directory)})
    assert local_api.project_action_once_ended(queued_close["action"])["state"] == "done"
    shutil.rmtree(project_directory / ".venv")
    point_the_scaffolds_tatolab_distributions_at_this_checkout(project_directory)
    queued_open = local_api.call_tool("open_project", {"project_directory": str(project_directory)})
    start_once_ended = local_api.project_action_once_ended(queued_open["action"])

    assert start_once_ended["state"] == "done", start_once_ended
    states_after_the_run = {project["project_id"]: project["state"] for project in start_once_ended["projects"]}
    assert states_after_the_run[created["project_id"]] == "running", start_once_ended
    assert_uv_made_a_venv_whose_interpreter_runs(project_directory)


#: A proxy no request gets through: every index and download uv would reach is refused.
UNREACHABLE_PROXY = "http://127.0.0.1:9"


def environment_with_no_network_and_empty_uv_caches(scratch: Path) -> "dict[str, str | None]":
    """`tatolabd`'s environment with every request refused, uv's cache and its Python installs
    empty, and uv kept to the Pythons it installs, so a sync can only use what the runtime unit
    carries."""
    return {
        "PATH": path_without_any_uv(),
        "HTTPS_PROXY": UNREACHABLE_PROXY,
        "HTTP_PROXY": UNREACHABLE_PROXY,
        "ALL_PROXY": UNREACHABLE_PROXY,
        "https_proxy": UNREACHABLE_PROXY,
        "http_proxy": UNREACHABLE_PROXY,
        "all_proxy": UNREACHABLE_PROXY,
        "NO_PROXY": None,
        "no_proxy": None,
        "UV_CACHE_DIR": str(scratch / "uv-cache"),
        "UV_PYTHON_INSTALL_DIR": str(scratch / "uv-pythons"),
        "UV_PYTHON_PREFERENCE": "only-managed",
    }


def test_create_project_with_no_network_and_empty_uv_caches_runs_the_starter_and_runs_again_offline(
    runtime_unit: RuntimeUnitUnderTest,
    private_machine_directories: PrivateMachineDirectories,
    make_tatolab_project: "Callable[..., Path]",
    start_tatolabd: "Callable[..., TatolabdUnderTest]",
    tmp_path: Path,
):
    project_directory = make_tatolab_project(
        directory_name="quiet-otter", runs_in_the_suite_venv=False
    )
    tatolabd = start_tatolabd(
        extra_environment=environment_with_no_network_and_empty_uv_caches(tmp_path)
    )

    created = create_project_through_tatolab_mcp(
        runtime_unit, private_machine_directories, {"project_directory": str(project_directory)}
    )

    local_api = tatolabd.local_api_client()
    create_once_ended = local_api.project_action_once_ended(created["action"])
    assert create_once_ended["state"] == "done", create_once_ended
    assert create_once_ended["projects"] == [
        {"project_id": created["project_id"], "display_name": "quiet-otter", "state": "running"}
    ], create_once_ended
    assert_every_first_party_package_came_from_the_runtime_unit(project_directory)
    assert (project_directory / ".tatolab" / "carried-wheels").resolve().is_dir()
    assert list((tmp_path / "uv-pythons").glob("cpython-3.12*")), (
        "the Python came from the runtime unit"
    )

    queued_close = local_api.call_tool("close_project", {"project_directory": str(project_directory)})
    assert local_api.project_action_once_ended(queued_close["action"])["state"] == "done"
    shutil.rmtree(project_directory / ".venv")
    pyproject_once_opened = (project_directory / "pyproject.toml").read_bytes()
    queued_open = local_api.call_tool("open_project", {"project_directory": str(project_directory)})
    start_once_ended = local_api.project_action_once_ended(queued_open["action"])

    assert start_once_ended["state"] == "done", start_once_ended
    assert {project["project_id"]: project["state"] for project in start_once_ended["projects"]} == {
        created["project_id"]: "running"
    }, start_once_ended
    assert_uv_made_a_venv_whose_interpreter_runs(project_directory)
    assert (project_directory / "pyproject.toml").read_bytes() == pyproject_once_opened


def test_create_project_with_no_directory_draws_an_adjective_noun_folder_under_the_projects_root(
    runtime_unit: RuntimeUnitUnderTest,
    private_machine_directories: PrivateMachineDirectories,
    start_tatolabd: "Callable[..., TatolabdUnderTest]",
):
    tatolabd = start_tatolabd(extra_environment={"PATH": path_without_any_uv()})

    created = create_project_through_tatolab_mcp(runtime_unit, private_machine_directories, {})

    project_directory = Path(created["project_directory"])
    projects_root = (private_machine_directories.machine_directories.root / "tatolab-projects").resolve()
    assert project_directory.parent == projects_root, created
    assert DRAWN_PROJECT_FOLDER_NAME.fullmatch(project_directory.name), created
    deadline = time.monotonic() + SCAFFOLD_WRITTEN_TIMEOUT_SECONDS
    while not (project_directory / ".gitignore").is_file():
        assert time.monotonic() < deadline, f"no scaffold was written into {project_directory}"
        time.sleep(0.1)
    for file_a_new_project_starts_with in FILES_A_NEW_PROJECT_STARTS_WITH:
        assert (project_directory / file_a_new_project_starts_with).is_file(), (
            file_a_new_project_starts_with
        )
    local_api = tatolabd.local_api_client()
    local_api.answer_over_mcp(
        lambda client: client.call_tool(
            *call_operation_tool_call("cancel_project_action", {"action": created["action"]})
        )
    )
    create_once_ended = local_api.project_action_once_ended(created["action"])
    assert create_once_ended["state"] in ("canceled", "done"), create_once_ended
