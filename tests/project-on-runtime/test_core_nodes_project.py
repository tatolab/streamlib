# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The Core Nodes project on `tatolabd`: its projects start, and each picture node keeps running;
and a project that holds no node of its own places Core Nodes' nodes and its Program view from
the copy the runtime unit carries.

The project is loaded from a copy, since the runtime writes a project's
`pyproject.toml` and `.venv`. Beside the comps it brings, the copy is given
one more: canvases into every image input of one of each shader node, so every
shader compiles, binds and dispatches with no comp kept in the project for it.
"""

import importlib.util
import json
import os
import shutil
import time
import uuid
import zipfile
from collections.abc import Callable
from pathlib import Path
from typing import Any

import pytest

from conftest import TatolabdUnderTest
from platform_the_suite_runs_on import is_a_link_to_a_directory
from project_clock_of_a_suite_comp import stepped_project_clock
from project_runs_on_tatolabd import (
    TatolabRunOfAProject,
    write_the_project_file_unless_there,
)

pytestmark = pytest.mark.requires_gpu

CORE_NODES_PROJECT_DIRECTORY = (
    Path(__file__).resolve().parent.parent.parent / "packages" / "tatolab-core-nodes"
)

#: What a copy of the project leaves behind: what a run of it writes, and its own tests.
NOT_COPIED_WITH_THE_PROJECT = shutil.ignore_patterns(
    ".venv", ".tatolab", "__pycache__", "tests"
)

EVERY_SHADER_NODE_COMP_NAME = "every_shader_node"

AUDIO_VIDEO_PREVIEW_VIEW_TYPE = "3c8e1f47-9a2d-4b65-8e07-d14f6a2b9c58"

#: The project's first load makes its venv, which installs Numba.
PROJECT_LOAD_TIMEOUT_SECONDS = 900.0

FRAMES_WRITTEN_TIMEOUT_SECONDS = 120.0

GRAPH_POLL_INTERVAL_SECONDS = 0.5

#: More than a start alone makes: a picture node that keeps running, not one still frame.
EVALUATIONS_SHOWING_A_PROJECT_KEEPS_RUNNING = 30

#: A channel carries at most 32 destinations; each canvas feeds fewer.
LINKS_OUT_OF_ONE_CANVAS = 16


def shader_nodes_the_project_declares() -> "dict[str, list[dict[str, Any]]]":
    """Each shader node type of the project with the inputs of its signature, in order."""
    signature_inputs_by_node_type: "dict[str, list[dict[str, Any]]]" = {}
    for module_path in sorted(
        (CORE_NODES_PROJECT_DIRECTORY / "core_nodes").glob("*.py")
    ):
        if "@node.shader" not in module_path.read_text(encoding="utf-8"):
            continue
        spec = importlib.util.spec_from_file_location(
            f"core_nodes_project_{module_path.stem}", module_path
        )
        assert spec is not None and spec.loader is not None, module_path
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        for name, member in vars(module).items():
            signature = getattr(member, "__tatolab_node_shader_signature__", None)
            if signature is not None and member.__module__ == module.__name__:
                signature_inputs_by_node_type[
                    f"core_nodes.{module_path.stem}:{name}"
                ] = signature["inputs"]
    return signature_inputs_by_node_type


def a_project_of_canvases_into_one_of_each_shader_node() -> "dict[str, Any]":
    nodes: "list[dict[str, Any]]" = []
    links: "list[dict[str, Any]]" = []
    canvas_id = ""
    links_out_of_the_canvas = LINKS_OUT_OF_ONE_CANVAS
    for node_type, signature_inputs in sorted(
        shader_nodes_the_project_declares().items()
    ):
        image_ports = [
            signature_input["port"]
            for signature_input in signature_inputs
            if signature_input["value_type"] == "image_frame"
        ]
        if links_out_of_the_canvas + len(image_ports) > LINKS_OUT_OF_ONE_CANVAS:
            canvas_id = str(uuid.uuid4())
            links_out_of_the_canvas = 0
            nodes.append(
                {
                    "id": canvas_id,
                    "name": f"canvas_before_{node_type.rsplit(':', 1)[1].lower()}",
                    "type": "core_nodes.solid_color:SolidColor",
                    "config": {"width": 64, "height": 36},
                }
            )
        node_id = str(uuid.uuid4())
        nodes.append(
            {
                "id": node_id,
                "name": node_type.rsplit(":", 1)[1].lower(),
                "type": node_type,
                "config": {},
            }
        )
        links.extend(
            {
                "source": {"node": canvas_id, "port": "image"},
                "target": {"node": node_id, "port": image_port},
            }
            for image_port in image_ports
        )
        links_out_of_the_canvas += len(image_ports)
    return {
        "asset": str(uuid.uuid4()),
        "display_name": "Every shader node",
        "nodes": nodes,
        "links": links,
    }


def a_copy_of_the_core_nodes_project(directory: Path) -> Path:
    """The project copied under `directory`, with the project of every shader node added."""
    project_directory = directory / "tatolab-core-nodes"
    shutil.copytree(
        CORE_NODES_PROJECT_DIRECTORY,
        project_directory,
        ignore=NOT_COPIED_WITH_THE_PROJECT,
    )
    (
        project_directory / "comps" / f"{EVERY_SHADER_NODE_COMP_NAME}.comp.json"
    ).write_text(
        json.dumps(
            a_project_of_canvases_into_one_of_each_shader_node(),
            indent=2,
            sort_keys=True,
        )
        + "\n",
        encoding="utf-8",
    )
    return project_directory


#: What a comp of the project hands on what it draws through: the project's one Audio/Video
#: Preview, or a comp's own output.
TYPES_A_COMP_SHOWS_WHAT_IT_DRAWS_THROUGH = (AUDIO_VIDEO_PREVIEW_VIEW_TYPE, "tatolab.sdk:GraphOutput")


def names_of_the_nodes_feeding_what_the_comp_shows(
    comp_document: "dict[str, Any]",
) -> "set[str]":
    node_by_id = {node["id"]: node for node in comp_document["nodes"]}
    return {
        node_by_id[link["source"]["node"]]["name"]
        for link in comp_document["links"]
        if node_by_id[link["target"]["node"]]["type"]
        in TYPES_A_COMP_SHOWS_WHAT_IT_DRAWS_THROUGH
    }


def evaluations_of_each_node(graph: "dict[str, Any]") -> "dict[str, int]":
    """By node name: how many times a shader node's island was submitted, and for any other
    node the most it wrote on one output. A shader node nothing reads writes no counted
    message, so its submissions stand for it."""
    evaluations: "dict[str, int]" = {}
    for node in graph["nodes"]:
        components = node.get("components", {})
        fused_group = components.get("fused_group")
        if isinstance(fused_group, dict):
            evaluations[node["name"]] = fused_group.get("submissions", 0)
        else:
            written = components.get("metrics", {}).get(
                "written_bags_by_output_port", {}
            )
            evaluations[node["name"]] = max(written.values(), default=0)
    return evaluations


def await_evaluations_of(
    tatolabd: TatolabdUnderTest,
    project_id: str,
    node_names: "set[str]",
    at_least: int,
    comp_asset: "str | None" = None,
) -> None:
    """Poll the live graph until each of `node_names`, in the comp `comp_asset` the project
    places or in every comp, has evaluated `at_least` times."""
    local_api = tatolabd.local_api_client()
    deadline = time.monotonic() + FRAMES_WRITTEN_TIMEOUT_SECONDS
    while True:
        if comp_asset is None:
            evaluations = evaluations_of_each_node(local_api.graph(project=project_id))
        else:
            [placing] = [
                placing
                for placing in local_api.graph_as_rendered(project_id)["nodes"]
                if placing["id"] == comp_asset
            ]
            evaluations = evaluations_of_each_node(placing.get("fragment") or {"nodes": []})
        short_of_it = {
            node_name: evaluations.get(node_name)
            for node_name in sorted(node_names)
            if (evaluations.get(node_name) or 0) < at_least
        }
        if not short_of_it:
            return
        if time.monotonic() >= deadline:
            raise AssertionError(
                f"these evaluated fewer than {at_least} times within "
                f"{FRAMES_WRITTEN_TIMEOUT_SECONDS}s: {short_of_it}\n{tatolabd.recent_stderr()}"
            )
        time.sleep(GRAPH_POLL_INTERVAL_SECONDS)


def test_each_comp_of_the_core_nodes_project_and_each_shader_node_keeps_running(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]",
    tmp_path: Path,
):
    project_directory = a_copy_of_the_core_nodes_project(tmp_path)
    comp_documents = {
        comp_document_path.name.removesuffix(".comp.json"): json.loads(
            comp_document_path.read_text(encoding="utf-8")
        )
        for comp_document_path in (project_directory / "comps").glob("*.comp.json")
    }
    tatolabd = start_tatolabd_running_project(
        TatolabRunOfAProject(working_directory=project_directory)
    )
    ended_load = tatolabd.project_runs[-1].action_once_ended(
        timeout=PROJECT_LOAD_TIMEOUT_SECONDS
    )
    assert ended_load["state"] == "done", ended_load

    [listed] = tatolabd.local_api_client().list_open_projects()
    assert listed["failed_because"] is None, listed
    assert listed["condition"]["diagnostics"] == [], listed

    for comp_name, comp_document in comp_documents.items():
        node_names_awaited = (
            {node["name"] for node in comp_document["nodes"]}
            if comp_name == EVERY_SHADER_NODE_COMP_NAME
            else names_of_the_nodes_feeding_what_the_comp_shows(comp_document)
        )
        assert node_names_awaited, comp_name
        await_evaluations_of(
            tatolabd,
            listed["project_id"],
            node_names_awaited,
            at_least=EVALUATIONS_SHOWING_A_PROJECT_KEEPS_RUNNING,
            comp_asset=comp_document["asset"],
        )

    stderr_text = tatolabd.stderr_text
    tatolabd.interrupt()
    tatolabd.await_clean_exit()
    assert "shader node wrote no frame" not in stderr_text, stderr_text



#: The folder under `imports/` the runtime links the Core Nodes project it carries at.
CORE_NODES_IMPORT_FOLDER = "imports/core-nodes"

PYPROJECT_OF_A_PROJECT_WITH_NO_NODE_OF_ITS_OWN = """\
[project]
name = "a-show"
version = "0.1.0"
requires-python = ">=3.12"
dependencies = ["tatolab-sdk"]
"""


def a_comp_of_core_nodes_placed_from_the_runtimes_copy() -> "dict[str, Any]":
    """A canvas tinted by an amount an `Lfo` moves, into the Program view: a process node, a
    shader node, a function node and a view, each named as an import's."""
    canvas, tint, lfo, preview = (str(uuid.uuid4()) for _ in range(4))
    return {
        "asset": str(uuid.uuid4()),
        "display_name": "Main",
        "nodes": [
            {
                "id": canvas,
                "name": "canvas",
                "type": f"{CORE_NODES_IMPORT_FOLDER}/core_nodes.solid_color:SolidColor",
                "config": {"width": 64, "height": 36},
            },
            {
                "id": lfo,
                "name": "lfo",
                "type": f"{CORE_NODES_IMPORT_FOLDER}/core_nodes.animation:Lfo",
                "config": {},
            },
            {
                "id": tint,
                "name": "tint",
                "type": f"{CORE_NODES_IMPORT_FOLDER}/core_nodes.color:Invert",
                "config": {},
            },
            {"id": preview, "name": "audiovideopreview", "type": AUDIO_VIDEO_PREVIEW_VIEW_TYPE, "config": {}},
        ],
        "links": [
            {
                "source": {"node": canvas, "port": "image"},
                "target": {"node": tint, "port": "image"},
            },
            {
                "source": {"node": lfo, "port": "result"},
                "target": {"node": tint, "port": "amount"},
            },
            {
                "source": {"node": tint, "port": "result"},
                "target": {"node": preview, "port": "video"},
            },
        ],
    }


def test_a_project_with_no_node_of_its_own_places_core_nodes_from_the_runtimes_copy(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]",
    tmp_path: Path,
):
    project_directory = tmp_path / "a-show"
    (project_directory / "comps").mkdir(parents=True)
    project_file_as_written = write_the_project_file_unless_there(project_directory)
    (project_directory / "pyproject.toml").write_text(
        PYPROJECT_OF_A_PROJECT_WITH_NO_NODE_OF_ITS_OWN, encoding="utf-8"
    )
    (project_directory / ".python-version").write_text("3.12\n", encoding="utf-8")
    (project_directory / "comps" / "main.comp.json").write_text(
        json.dumps(a_comp_of_core_nodes_placed_from_the_runtimes_copy(), indent=2)
        + "\n",
        encoding="utf-8",
    )

    tatolabd = start_tatolabd_running_project(
        TatolabRunOfAProject(working_directory=project_directory)
    )
    ended_load = tatolabd.project_runs[-1].action_once_ended(
        timeout=PROJECT_LOAD_TIMEOUT_SECONDS
    )
    assert ended_load["state"] == "done", ended_load

    core_nodes_link = project_directory / CORE_NODES_IMPORT_FOLDER
    assert is_a_link_to_a_directory(core_nodes_link), (
        "the runtime links its copy, and copies nothing in"
    )
    assert (core_nodes_link / "tatolab-project.json").is_file()
    project_file_now = json.loads(
        (project_directory / "tatolab-project.json").read_text(encoding="utf-8")
    )
    assert (
        project_file_now["dependencies"]
        == project_file_as_written["dependencies"]
        == []
    )

    local_api = tatolabd.local_api_client()
    [listed] = local_api.list_open_projects()
    assert listed["failed_because"] is None, listed
    node_types = local_api.call_tool(
        "list_node_types", {"project_directory": str(project_directory)}
    )
    assert f"{CORE_NODES_IMPORT_FOLDER}/core_nodes.color:Invert" in json.dumps(node_types)
    views = local_api.call_tool(
        "list_project_views", {"project_directory": str(project_directory)}
    )
    assert AUDIO_VIDEO_PREVIEW_VIEW_TYPE in json.dumps(views)

    await_evaluations_of(
        tatolabd,
        listed["project_id"],
        {"tint"},
        at_least=EVALUATIONS_SHOWING_A_PROJECT_KEEPS_RUNNING,
    )

    stderr_text = tatolabd.stderr_text
    tatolabd.interrupt()
    tatolabd.await_clean_exit()
    assert "shader node wrote no frame" not in stderr_text, stderr_text


#: What a person leaves out of a zip of a project: what a run of it writes.
NOT_ZIPPED_WITH_A_PROJECT = {".venv", ".tatolab", "__pycache__"}


def write_a_project_placing_core_nodes(
    project_directory: Path, project_name: str
) -> None:
    (project_directory / "comps").mkdir(parents=True)
    write_the_project_file_unless_there(project_directory, project_name)
    (project_directory / "pyproject.toml").write_text(
        PYPROJECT_OF_A_PROJECT_WITH_NO_NODE_OF_ITS_OWN.replace(
            'name = "a-show"', f'name = "{project_name}"'
        ),
        encoding="utf-8",
    )
    (project_directory / ".python-version").write_text("3.12\n", encoding="utf-8")
    (project_directory / "comps" / "main.comp.json").write_text(
        json.dumps(a_comp_of_core_nodes_placed_from_the_runtimes_copy(), indent=2)
        + "\n",
        encoding="utf-8",
    )


def a_zip_of_the_project_that_followed_its_links(
    project_directory: Path, zip_path: Path
) -> Path:
    """`project_directory` zipped under its own name, each link in it written as the files it
    leads to: what `zip -r` and a file manager's compress make."""
    with zipfile.ZipFile(zip_path, "w", zipfile.ZIP_DEFLATED) as archive:
        for folder, folder_names, file_names in os.walk(
            project_directory, followlinks=True
        ):
            folder_names[:] = [
                name for name in folder_names if name not in NOT_ZIPPED_WITH_A_PROJECT
            ]
            for file_name in file_names:
                file_path = Path(folder) / file_name
                archive.write(
                    file_path, file_path.relative_to(project_directory.parent)
                )
    return zip_path


def comps_of_the_project(
    tatolabd: TatolabdUnderTest, project_directory: Path
) -> "list[dict[str, Any]]":
    return [
        listed
        for listed in tatolabd.local_api_client().list_open_projects()
        if listed["location"]["project_directory"] == str(project_directory)
    ]


def test_a_zip_of_an_opened_project_is_imported_and_unpacked_without_its_core_nodes(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]",
    tmp_path: Path,
):
    opened_project_directory = tmp_path / "a-show"
    write_a_project_placing_core_nodes(opened_project_directory, "a-show")
    tatolabd = start_tatolabd_running_project(
        TatolabRunOfAProject(working_directory=opened_project_directory)
    )
    ended_load = tatolabd.project_runs[-1].action_once_ended(
        timeout=PROJECT_LOAD_TIMEOUT_SECONDS
    )
    assert ended_load["state"] == "done", ended_load
    assert is_a_link_to_a_directory(opened_project_directory / CORE_NODES_IMPORT_FOLDER)
    zip_path = a_zip_of_the_project_that_followed_its_links(
        opened_project_directory, tmp_path / "a-show.zip"
    )
    with zipfile.ZipFile(zip_path) as archive:
        assert (
            f"a-show/{CORE_NODES_IMPORT_FOLDER}/tatolab-project.json"
            in archive.namelist()
        ), "the zip carries a copy of Core Nodes"

    importing_project_directory = tmp_path / "a-rig"
    write_a_project_placing_core_nodes(importing_project_directory, "a-rig")
    tatolabd.run_project(
        TatolabRunOfAProject(working_directory=importing_project_directory)
    )
    ended_load = tatolabd.project_runs[-1].action_once_ended(
        timeout=PROJECT_LOAD_TIMEOUT_SECONDS
    )
    assert ended_load["state"] == "done", ended_load

    local_api = tatolabd.local_api_client()
    local_api.call_tool(
        "add_dependency",
        {
            "project_directory": str(importing_project_directory),
            "source": str(zip_path),
        },
    )
    core_nodes_in_the_import = (
        importing_project_directory / "imports" / "a-show" / CORE_NODES_IMPORT_FOLDER
    )
    assert is_a_link_to_a_directory(core_nodes_in_the_import), (
        "the import's Core Nodes is the runtime's link, never the zip's copy"
    )
    assert (
        core_nodes_in_the_import.resolve()
        == (importing_project_directory / CORE_NODES_IMPORT_FOLDER).resolve()
    )
    node_types_listed = json.dumps(
        local_api.call_tool(
            "list_node_types",
            {"project_directory": str(importing_project_directory)},
        )
    )
    assert (
        node_types_listed.count(f'"{CORE_NODES_IMPORT_FOLDER}/core_nodes.color:Invert"')
        == 1
    ), node_types_listed
    [importing_project] = comps_of_the_project(tatolabd, importing_project_directory)
    assert importing_project["failed_because"] is None, importing_project

    unpacked_project_directory = tmp_path / "unpacked-show"
    local_api.call_tool(
        "import_project",
        {"source": str(zip_path), "project_directory": str(unpacked_project_directory)},
    )
    assert not (unpacked_project_directory / CORE_NODES_IMPORT_FOLDER).exists()
    tatolabd.run_project(
        TatolabRunOfAProject(working_directory=unpacked_project_directory)
    )
    ended_load = tatolabd.project_runs[-1].action_once_ended(
        timeout=PROJECT_LOAD_TIMEOUT_SECONDS
    )
    assert ended_load["state"] == "done", ended_load
    assert is_a_link_to_a_directory(unpacked_project_directory / CORE_NODES_IMPORT_FOLDER)
    [unpacked_project] = comps_of_the_project(tatolabd, unpacked_project_directory)
    assert unpacked_project["failed_because"] is None, unpacked_project
    await_evaluations_of(
        tatolabd,
        unpacked_project["project_id"],
        {"tint"},
        at_least=EVALUATIONS_SHOWING_A_PROJECT_KEEPS_RUNNING,
    )

    tatolabd.interrupt()
    tatolabd.await_clean_exit()


#: Project seconds between the firings of the `Every`, and before the one of the `After`, on a
#: clock that steps a second at a time.
EVERY_FIRES_AFTER_SECONDS = 3
AFTER_FIRES_AFTER_SECONDS = 4

FIRINGS_OF_THE_EVERY_REPORTED = 3

A_REACTIVE_NODE_THAT_REPORTS_THE_STEP_OF_EACH_FIRING = f"""\
import json

from tatolab.sdk import InputPin, Trigger, log, node


@node(execution="reactive")
def FiringReporter(*, every: InputPin[Trigger], after: InputPin[Trigger]):
    runs = []

    def each_firing(ctx):
        run = {{"step": ctx.project_clock.step_index}}
        for name, fired in (("every", every), ("after", after)):
            message = fired.read_message()
            if message is not None:
                run[name] = message.timestamp_ns
        runs.append(run)
        if sum("every" in each for each in runs) == {FIRINGS_OF_THE_EVERY_REPORTED}:
            log.info("MARKER:STEPS_FIRED_ON " + json.dumps({{"runs": runs}}))

    return each_firing
"""


def a_project_with_one_node_of_its_own(
    project_directory: Path,
    module_name: str,
    module_source: str,
    clock: "dict[str, Any] | None" = None,
) -> Path:
    """A project running on `clock`, holding the node module `nodes/<module_name>.py` and no comp yet."""
    (project_directory / "comps").mkdir(parents=True)
    (project_directory / "nodes").mkdir()
    write_the_project_file_unless_there(project_directory, clock=clock)
    (project_directory / "pyproject.toml").write_text(
        PYPROJECT_OF_A_PROJECT_WITH_NO_NODE_OF_ITS_OWN, encoding="utf-8"
    )
    (project_directory / ".python-version").write_text("3.12\n", encoding="utf-8")
    (project_directory / "nodes" / f"{module_name}.py").write_text(module_source, encoding="utf-8")
    return project_directory


def test_every_and_after_run_a_reactive_node_once_a_firing_on_exact_steps_of_a_stepped_clock(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]",
    tmp_path: Path,
):
    project_directory = a_project_with_one_node_of_its_own(
        tmp_path / "a-schedule",
        "firing_reporter",
        A_REACTIVE_NODE_THAT_REPORTS_THE_STEP_OF_EACH_FIRING,
        clock=stepped_project_clock(step_ns=1_000_000_000),
    )
    every, after, reporter = (str(uuid.uuid4()) for _ in range(3))
    schedule_module = f"{CORE_NODES_IMPORT_FOLDER}/core_nodes.every_and_after"
    comp_document = {
        "asset": str(uuid.uuid4()),
        "display_name": "Main",
        "nodes": [
            {
                "id": every,
                "name": "every",
                "type": f"{schedule_module}:Every",
                "config": {"seconds": float(EVERY_FIRES_AFTER_SECONDS)},
            },
            {
                "id": after,
                "name": "after",
                "type": f"{schedule_module}:After",
                "config": {"seconds": float(AFTER_FIRES_AFTER_SECONDS)},
            },
            {
                "id": reporter,
                "name": "reporter",
                "type": "nodes.firing_reporter:FiringReporter",
                "config": {},
            },
        ],
        "links": [
            {
                "source": {"node": source, "port": "fired"},
                "target": {"node": reporter, "port": port},
            }
            for source, port in ((every, "every"), (after, "after"))
        ],
    }
    (project_directory / "comps" / "main.comp.json").write_text(
        json.dumps(comp_document, indent=2) + "\n", encoding="utf-8"
    )

    tatolabd = start_tatolabd_running_project(
        TatolabRunOfAProject(working_directory=project_directory)
    )
    reported = tatolabd.await_marker("STEPS_FIRED_ON", timeout=PROJECT_LOAD_TIMEOUT_SECONDS)
    tatolabd.interrupt()
    tatolabd.await_clean_exit()

    runs = reported["runs"]
    fired_on = {
        name: [run["step"] for run in runs if name in run] for name in ("every", "after")
    }
    assert fired_on == {
        "every": [
            EVERY_FIRES_AFTER_SECONDS * firing
            for firing in range(1, FIRINGS_OF_THE_EVERY_REPORTED + 1)
        ],
        "after": [AFTER_FIRES_AFTER_SECONDS],
    }, runs
    assert len(runs) == FIRINGS_OF_THE_EVERY_REPORTED + 1, (
        f"the node runs once a firing and at no other time: {runs}"
    )
    first, last = runs[0], runs[-1]
    assert last["every"] - first["every"] == (last["step"] - first["step"]) * 1_000_000_000, (
        f"each firing is stamped with its step's project time: {runs}"
    )


FIRES_OF_THE_EVENT = 3

A_REACTIVE_NODE_THAT_REPORTS_WHEN_EACH_FIRE_IT_HEARD_WAS_MADE = f"""\
import json

from tatolab.sdk import Input, InputPin, Trigger, log, node


@node(execution="reactive")
def FireListener(*, marker: Input[str] = Input(""), heard: InputPin[Trigger]):
    made_at_ns = []

    def each_wake(ctx):
        while (fire := heard.read_message()) is not None:
            made_at_ns.append(fire.timestamp_ns)
        if len(made_at_ns) >= {FIRES_OF_THE_EVENT}:
            log.info("MARKER:" + marker.get() + " " + json.dumps({{"made_at_ns": made_at_ns}}))

    return each_wake
"""


def test_each_live_fire_of_an_unwired_event_reaches_every_node_wired_to_it_once(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]",
    tmp_path: Path,
):
    project_directory = a_project_with_one_node_of_its_own(
        tmp_path / "an-event",
        "fire_listener",
        A_REACTIVE_NODE_THAT_REPORTS_WHEN_EACH_FIRE_IT_HEARD_WAS_MADE,
    )
    event = str(uuid.uuid4())
    listeners = {"FIRST_LISTENER_HEARD": str(uuid.uuid4()), "SECOND_LISTENER_HEARD": str(uuid.uuid4())}
    comp_document = {
        "asset": str(uuid.uuid4()),
        "display_name": "Main",
        "nodes": [
            {
                "id": event,
                "name": "event",
                "type": f"{CORE_NODES_IMPORT_FOLDER}/core_nodes.event:Event",
                "config": {},
            },
            *(
                {
                    "id": listener,
                    "name": marker.lower(),
                    "type": "nodes.fire_listener:FireListener",
                    "config": {"marker": marker},
                }
                for marker, listener in listeners.items()
            ),
        ],
        "links": [
            {
                "source": {"node": event, "port": "fired"},
                "target": {"node": listener, "port": "heard"},
            }
            for listener in listeners.values()
        ],
    }
    (project_directory / "comps" / "main.comp.json").write_text(
        json.dumps(comp_document, indent=2) + "\n", encoding="utf-8"
    )

    tatolabd = start_tatolabd_running_project(
        TatolabRunOfAProject(working_directory=project_directory)
    )
    project_id = tatolabd.await_the_latest_project_loaded(timeout=PROJECT_LOAD_TIMEOUT_SECONDS)
    local_api = tatolabd.local_api_client()
    # A node runs once its helper is set up with its links, before which a fire is refused or unheard.
    local_api.await_every_node_running(project=project_id, timeout=PROJECT_LOAD_TIMEOUT_SECONDS)
    for _ in range(FIRES_OF_THE_EVENT):
        local_api.call_tool(
            "set_node_input_value",
            {
                "comp": local_api.the_comp_placed_alone(project_id),
                "node": event,
                "input": "fire",
                "mode": "live",
            },
        )
    heard = [tatolabd.await_marker(marker)["made_at_ns"] for marker in listeners]
    tatolabd.interrupt()
    tatolabd.await_clean_exit()

    first, second = heard
    assert first == second, "both listeners hear the same fires, each at the time it was made"
    assert len(first) == FIRES_OF_THE_EVENT
    assert first == sorted(set(first)), f"each fire keeps a time of its own: {first}"


THROTTLE_SET_LIVE = 0.75

A_REACTIVE_NODE_THAT_REPORTS_AN_ACTION_PRESSED_PUSHED_AND_LET_GO = f"""\
import json

from tatolab.sdk import InputPin, Trigger, log, node


@node(execution="reactive")
def ActionListener(
    *,
    pressed: InputPin[Trigger],
    released: InputPin[Trigger],
    held: InputPin[bool],
    amount: InputPin[float],
):
    heard = {{"pressed": [], "released": [], "held": [], "amount": []}}
    ports = {{"pressed": pressed, "released": released, "held": held, "amount": amount}}
    reported_held = []

    def each_wake(ctx):
        for name, port in ports.items():
            while (message := port.read_message()) is not None:
                heard[name].append([message.payload, message.timestamp_ns])
        if not reported_held and any(is_held for is_held, _ in heard["held"]):
            reported_held.append(True)
            log.info("MARKER:ACTION_HELD " + json.dumps(heard))
        last = {{name: messages[-1][0] for name, messages in heard.items() if messages}}
        if "released" in last and last.get("held") is False and last.get("amount") == {THROTTLE_SET_LIVE}:
            log.info("MARKER:ACTION_HEARD " + json.dumps(heard))

    return each_wake
"""


def a_project_hearing_the_action_throttle(project_directory: Path) -> "tuple[Path, str]":
    """A project whose node hears each port of one Action, and the Action's UUID."""
    project_directory = a_project_with_one_node_of_its_own(
        project_directory,
        "action_listener",
        A_REACTIVE_NODE_THAT_REPORTS_AN_ACTION_PRESSED_PUSHED_AND_LET_GO,
    )
    action, listener = str(uuid.uuid4()), str(uuid.uuid4())
    comp_document = {
        "asset": str(uuid.uuid4()),
        "display_name": "Main",
        "nodes": [
            {
                "id": action,
                "name": "throttle",
                "type": f"{CORE_NODES_IMPORT_FOLDER}/core_nodes.action:Action",
                "config": {"action": "throttle"},
            },
            {
                "id": listener,
                "name": "listener",
                "type": "nodes.action_listener:ActionListener",
                "config": {},
            },
        ],
        "links": [
            {
                "source": {"node": action, "port": port},
                "target": {"node": listener, "port": port},
            }
            for port in ("pressed", "released", "held", "amount")
        ],
    }
    (project_directory / "comps" / "main.comp.json").write_text(
        json.dumps(comp_document, indent=2) + "\n", encoding="utf-8"
    )
    return project_directory, action


def assert_pressed_once_then_let_go(heard: "dict[str, list[list[Any]]]") -> None:
    [[_, pressed_at_ns]] = heard["pressed"]
    [[_, released_at_ns]] = heard["released"]
    assert pressed_at_ns < released_at_ns
    assert heard["held"][-2:] == [[True, pressed_at_ns], [False, released_at_ns]]
    assert heard["amount"][-1][0] == THROTTLE_SET_LIVE


def test_an_action_set_live_gives_the_graph_its_press_release_hold_and_amount(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]",
    tmp_path: Path,
):
    project_directory, action = a_project_hearing_the_action_throttle(tmp_path / "an-action")
    tatolabd = start_tatolabd_running_project(
        TatolabRunOfAProject(working_directory=project_directory)
    )
    project_id = tatolabd.await_the_latest_project_loaded(timeout=PROJECT_LOAD_TIMEOUT_SECONDS)
    local_api = tatolabd.local_api_client()
    local_api.await_every_node_running(project=project_id, timeout=PROJECT_LOAD_TIMEOUT_SECONDS)

    def set_live(live_set: "dict[str, object]") -> None:
        local_api.call_tool(
            "set_node_input_value",
            {
                "comp": local_api.the_comp_placed_alone(project_id),
                "node": action,
                "mode": "live",
                **live_set,
            },
        )

    set_live({"input": "press"})
    # A Boolean link keeps only its newest value, so the release waits until the press was heard.
    tatolabd.await_marker("ACTION_HELD")
    set_live({"input": "move_to", "value": THROTTLE_SET_LIVE})
    set_live({"input": "release"})
    heard = tatolabd.await_marker("ACTION_HEARD")
    tatolabd.interrupt()
    tatolabd.await_clean_exit()

    assert_pressed_once_then_let_go(heard)


def test_a_key_joined_to_an_action_presses_it_until_it_is_let_go(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]",
    tmp_path: Path,
):
    project_directory, _ = a_project_hearing_the_action_throttle(tmp_path / "a-key")
    tatolabd = start_tatolabd_running_project(
        TatolabRunOfAProject(working_directory=project_directory)
    )
    project_id = tatolabd.await_the_latest_project_loaded(timeout=PROJECT_LOAD_TIMEOUT_SECONDS)
    local_api = tatolabd.local_api_client()
    local_api.await_every_node_running(project=project_id, timeout=PROJECT_LOAD_TIMEOUT_SECONDS)
    space = {"kind": "key", "code": "Space"}
    local_api.control_call(
        "set_external_control_binding",
        {
            "project_directory": str(project_directory),
            "control": space,
            "target": {"kind": "action", "action": "throttle"},
            "behavior": "hold",
            "low": THROTTLE_SET_LIVE,
            "high": 1.0,
        },
    )
    deadline = time.monotonic() + PROJECT_LOAD_TIMEOUT_SECONDS
    while True:
        [binding] = local_api.control_call(
            "list_external_controls", {"project_directory": str(project_directory)}
        )["bindings"]
        if "input_does_not_follow_because" not in binding:
            break
        assert time.monotonic() < deadline, binding
        time.sleep(0.05)

    def report_space_at(position: float) -> None:
        local_api.control_call(
            "report_external_control_move",
            {"project_id": project_id, "control": space, "position": position},
        )

    report_space_at(1.0)
    tatolabd.await_marker("ACTION_HELD")
    report_space_at(0.0)
    heard = tatolabd.await_marker("ACTION_HEARD")
    tatolabd.interrupt()
    tatolabd.await_clean_exit()
    assert_pressed_once_then_let_go(heard)
