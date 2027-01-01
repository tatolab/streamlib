# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Every example under `examples/`, as a person meets it: created from the sample the runtime unit
carries, opened, played, watched through each view node the way Tato Studio's Preview watches it,
and stopped.

A sample breaks for the person the moment any one of these breaks: its venv does not build, a
node fails or keeps raising, a link of its graph is set aside, a view's input cannot be opened as
a viewer (Preview stays black), no frame reaches a view, or a node's thread ignores Stop. Each
example is its own test, so a failure names the example and the step.

An example that needs what a CI runner lacks says so in `RIG_ONLY_CAPABILITY_BY_EXAMPLE` and runs
on the rig alone; one missing from that table fails the listing test, so a new example is never
left out of this check.

A camera, microphone or speaker an example holds plays on a virtual device, never on one someone
plugged in: the camera on `vivid` (`camera_under_test`), the speaker on a PipeWire null sink and
the microphone on that sink's monitor (`audio_under_test`). Each such node's `device_id` is set
before the project first plays, so an example with one is laid out from the sample the runtime
unit carries with its devices set, and opened, rather than created, which plays it at once. An
example the rig alone plays fails without its virtual device, naming how to make it.
"""

from __future__ import annotations

import asyncio
import json
import os
import shutil
import time
from collections.abc import Callable
from pathlib import Path
from typing import Any

import pytest
from mcp.client.client import Client
from mcp.client.stdio import StdioServerParameters
from mcp.types import TextContent

from audio_under_test import (
    VirtualAudioDevices,
    reason_this_rig_has_no_virtual_audio_device,
    start_the_virtual_audio_devices,
    stop_the_virtual_audio_devices,
)
from camera_under_test import reason_this_rig_has_no_camera, the_camera_under_test
from conftest import PrivateMachineDirectories, TatolabdUnderTest
from local_api_client import (
    LocalApiClient,
    GRAPH_INTERFACE_COMPONENT_KEY,
    GRAPH_VARIABLE_COMPONENT_KEY,
    call_operation_tool_call,
    each_comp_lifted_into_one_level,
)
from performance_recording_file import runs_on_each_track
from runtime_unit_under_test import RuntimeUnitUnderTest

EXAMPLES_DIRECTORY = Path(__file__).resolve().parents[2] / "examples"

#: The marks of an example that needs what a CI runner cannot give, each reason spelled as one
#: literal from the closed list the platform-marker check holds it to.
NEEDS_A_CAMERA = pytest.mark.rig_only_capability(reason="a camera")
NEEDS_AN_AUDIO_DEVICE = pytest.mark.rig_only_capability(reason="an audio device")

#: What each example needs that a CI runner cannot give, or `None` for one that plays on the
#: bundled software device.
RIG_ONLY_CAPABILITY_BY_EXAMPLE: dict[str, pytest.MarkDecorator | None] = {
    "audio-mixer-demo": NEEDS_AN_AUDIO_DEVICE,
    "camera-compute-kernel": NEEDS_A_CAMERA,
    "camera-display": NEEDS_A_CAMERA,
    "camera-halftone": NEEDS_A_CAMERA,
    "camera-point-cloud": NEEDS_A_CAMERA,
    "camera-python-effects": NEEDS_A_CAMERA,
    "camera-virtual-camera": NEEDS_A_CAMERA,
    "camera-webrtc-publish": NEEDS_A_CAMERA,
    "every-pin-kind": None,
    "face-filter": NEEDS_A_CAMERA,
    "fisheye-object-detection": NEEDS_A_CAMERA,
    "gulf-stream-neon": None,
    "lower-third": NEEDS_A_CAMERA,
    "microphone-reverb-speaker": NEEDS_AN_AUDIO_DEVICE,
    "neon-street": None,
    "paint-pulse": None,
    "pulse-stage": NEEDS_AN_AUDIO_DEVICE,
    "raytracing-showcase": None,
    "test-pattern-halftone-lens": None,
    "virtual-set": NEEDS_A_CAMERA,
}

#: The examples a CI runner plays that open the machine's own microphone.
EXAMPLES_OPENING_THE_MICROPHONE_ANYWHERE = {"paint-pulse"}
OPENS_THE_MICROPHONE = pytest.mark.opens_a_default_audio_device(reason="the default microphone")

#: The variable from the runtime's environment an example needs and what it names, for an example
#: that takes a credential no repository holds. Unset, the example is skipped naming it.
ENVIRONMENT_VARIABLE_AN_EXAMPLE_NEEDS: dict[str, tuple[str, str]] = {
    "camera-webrtc-publish": (
        "STREAMLIB_WHIP_URL",
        "the WHIP endpoint it publishes to",
    ),
}

#: The nodes of an example that a recording of it must hold runs of, by the end of each one's path
#: of names: the scene's render, a model's node and a node written in Python.
NODES_A_RECORDING_OF_AN_EXAMPLE_HOLDS: dict[str, tuple[str, ...]] = {
    "virtual-set": ("scene_render", "estimate_depth", "color_grade"),
}
RECORDED_FOR_SECONDS = 3.0

#: Each node type that opens a device of the machine, and what kind of device it opens.
CAMERA_SOURCE_NODE_TYPE = "tatolab.camera.camera_source:CameraSource"
MICROPHONE_SOURCE_NODE_TYPE = "tatolab.microphone:MicrophoneSource"
SPEAKER_SINK_NODE_TYPE = "tatolab.speaker:SpeakerSink"
AUDIO_DEVICE_NODE_TYPES = {MICROPHONE_SOURCE_NODE_TYPE, SPEAKER_SINK_NODE_TYPE}

#: The input every device node names its device by.
DEVICE_ID_INPUT = "device_id"

#: The folder beside the runtime unit's lend that holds the samples it carries.
SAMPLE_PROJECTS_DIRECTORY_NAME = "samples"

#: A sample's first load makes its venv, building any module it takes from the checkout.
PROJECT_LOAD_TIMEOUT_SECONDS = 900.0
EVERY_NODE_RUNNING_TIMEOUT_SECONDS = 180.0
FRAMES_REACH_EACH_VIEW_TIMEOUT_SECONDS = 120.0
POLL_INTERVAL_SECONDS = 0.5

#: What the runtime logs when Stop abandons a node thread that did not return.
A_NODE_THREAD_IGNORED_STOP = "ignored shutdown past their budget"


def nodes_in_a_comp_document(document: Any) -> list[dict[str, Any]]:
    """Every node of a comp document, at every level of the graphs it holds."""
    found: list[dict[str, Any]] = []
    if isinstance(document, dict):
        if isinstance(document.get("nodes"), list):
            found.extend(node for node in document["nodes"] if isinstance(node, dict))
        for value in document.values():
            found.extend(nodes_in_a_comp_document(value))
    elif isinstance(document, list):
        for value in document:
            found.extend(nodes_in_a_comp_document(value))
    return found


def device_node_types_of(project_directory: Path) -> set[str]:
    """The types of the device nodes the project's comps hold."""
    return {
        node["type"]
        for comp in sorted((project_directory / "comps").rglob("*.comp.json"))
        for node in nodes_in_a_comp_document(json.loads(comp.read_text()))
        if node.get("type") in AUDIO_DEVICE_NODE_TYPES | {CAMERA_SOURCE_NODE_TYPE}
    }


def set_every_device_node_to_its_virtual_device(
    project_directory: Path, device_id_of_each_node_type: dict[str, str]
) -> int:
    """Set `device_id` on each device node of the project's comps to its virtual device, and
    answer how many were set."""
    set_count = 0
    for comp in sorted((project_directory / "comps").rglob("*.comp.json")):
        document = json.loads(comp.read_text())
        for node in nodes_in_a_comp_document(document):
            device_id = device_id_of_each_node_type.get(node.get("type", ""))
            if device_id is not None:
                node.setdefault("input_values", {})[DEVICE_ID_INPUT] = device_id
                set_count += 1
        comp.write_text(json.dumps(document, indent=2, sort_keys=True) + "\n")
    return set_count


def examples_shipped() -> list[str]:
    return sorted(
        directory.name
        for directory in EXAMPLES_DIRECTORY.iterdir()
        if (directory / "tatolab-project.json").is_file()
    )


def each_example_with_what_it_needs() -> list[Any]:
    return [
        pytest.param(
            example,
            id=example,
            marks=[
                *([rig_only_capability] if rig_only_capability else []),
                *([OPENS_THE_MICROPHONE] if example in EXAMPLES_OPENING_THE_MICROPHONE_ANYWHERE else []),
            ],
        )
        for example, rig_only_capability in sorted(
            RIG_ONLY_CAPABILITY_BY_EXAMPLE.items()
        )
    ]


def test_every_example_is_listed_as_a_sample_and_says_what_it_needs(
    start_tatolabd: Callable[..., TatolabdUnderTest],
):
    """The table names every example, and the runtime unit carries each as a sample."""
    assert sorted(RIG_ONLY_CAPABILITY_BY_EXAMPLE) == examples_shipped()
    samples = {
        sample["name"]
        for sample in start_tatolabd()
        .local_api_client()
        .call_tool("list_samples", {})["samples"]
    }
    assert set(examples_shipped()) <= samples, sorted(set(examples_shipped()) - samples)


def nodes_at_every_level(
    nodes: list[dict[str, Any]], path_of_names: str = ""
) -> list[tuple[str, dict[str, Any]]]:
    """Each node that runs, under its path of names, inside every fragment: an interface or a
    variable node runs nothing, at any level, and is left out."""
    running: list[tuple[str, dict[str, Any]]] = []
    for node in nodes:
        path = f"{path_of_names}{node['name']}"
        components = node.get("components", {})
        if isinstance(node.get("fragment"), dict):
            running.extend(nodes_at_every_level(node["fragment"]["nodes"], f"{path}/"))
        elif not (
            GRAPH_INTERFACE_COMPONENT_KEY in components
            or GRAPH_VARIABLE_COMPONENT_KEY in components
        ):
            running.append((path, node))
    return running


def what_is_wrong_with(graph: dict[str, Any]) -> list[str]:
    """Each running node that is not Running or raises, and each link in error, in words."""
    wrong = []
    for path, node in nodes_at_every_level(graph["nodes"]):
        components = node.get("components", {})
        if components.get("state") != "Running":
            wrong.append(f"node {path}: {components.get('state')}")
        if components.get("process_raising_because"):
            wrong.append(f"node {path} raises: {components['process_raising_because']}")
        if components.get("health") in ("raising", "failed"):
            wrong.append(
                f"node {path} is {components['health']}: {components.get('diagnostics')}"
            )
    for link in graph["links"]:
        if link.get("state") == "error":
            wrong.append(
                f"link {link['source']['node']}.{link['source']['port']} -> "
                f"{link['target']['node']}.{link['target']['port']}: {link.get('error_reason')}"
            )
    return wrong


def view_inputs_wired(graph: dict[str, Any]) -> list[dict[str, Any]]:
    """What Preview opens for each view node of the project's own level: for each link into a node
    whose type is a view's UUID, the node by `id` and the port the link comes from, as `graph`
    renders it, which may be a subgraph's Output."""
    node_by_name = {node["name"]: node for node in graph["nodes"]}
    view_names = {node["name"] for node in graph["nodes"] if _is_a_uuid(node["type"])}
    return [
        {
            "view": link["target"]["node"],
            "input": link["target"]["port"],
            "node_id": node_by_name[link["source"]["node"]]["id"],
            "node": link["source"]["node"],
            "port": link["source"]["port"],
        }
        for link in graph["links"]
        if link["target"]["node"] in view_names
        and link["source"]["node"] in node_by_name
    ]


def _is_a_uuid(text: str) -> bool:
    parts = text.split("-")
    return [len(part) for part in parts] == [8, 4, 4, 4, 12]


def _a_node_named_or_with_the_id(
    nodes: list[dict[str, Any]], reference: str
) -> dict[str, Any]:
    [node] = [node for node in nodes if reference in (node["name"], node.get("id"))]
    return node


def the_running_node_and_port_behind(
    node: dict[str, Any], port: str
) -> tuple[dict[str, Any], str]:
    """The node that runs and its output a link out of `port` of `node` reads: the node itself,
    or, for a subgraph, the port its `GraphOutput` of that name reads, at any depth."""
    fragment = node.get("fragment")
    if not isinstance(fragment, dict):
        return node, port
    [graph_output] = [
        inner
        for inner in fragment["nodes"]
        if (inner.get("components", {}).get(GRAPH_INTERFACE_COMPONENT_KEY) or {}).get(
            "direction"
        )
        == "output"
        and inner["components"][GRAPH_INTERFACE_COMPONENT_KEY]["port"] == port
    ]
    [link_into_it] = [
        link
        for link in fragment["links"]
        if link["target"]["node"] in (graph_output["name"], graph_output.get("id"))
    ]
    return the_running_node_and_port_behind(
        _a_node_named_or_with_the_id(fragment["nodes"], link_into_it["source"]["node"]),
        link_into_it["source"]["port"],
    )


def frames_written_to_each_view(graph: dict[str, Any]) -> dict[str, int]:
    """How many frames the port each view input reads, the one a link into it reads, has
    written, by the view input."""
    node_by_name = {node["name"]: node for node in graph["nodes"]}
    written = {}
    for wired in view_inputs_wired(graph):
        node, port = the_running_node_and_port_behind(
            node_by_name[wired["node"]], wired["port"]
        )
        written[
            f"{wired['view']}.{wired['input']} from {wired['node']}.{wired['port']}"
        ] = (
            (node.get("components", {}).get("metrics") or {})
            .get("written_bags_by_output_port", {})
            .get(port, 0)
        )
    return written


def each_view_shows_frames(
    runtime_unit: RuntimeUnitUnderTest,
    private_machine_directories: PrivateMachineDirectories,
    tatolabd: TatolabdUnderTest,
    example: str,
    project_id: str,
) -> None:
    """As Preview does, over one connection that stays open: open a viewer on each port wired into
    a view node, once however many views it feeds, hold them all until each view's port writes
    more frames than it had before they opened, then close them."""
    tatolab_mcp = StdioServerParameters(
        command=str(runtime_unit.tatolab_executable),
        args=["mcp"],
        env=private_machine_directories.environment,
    )

    def answer_of(result: Any) -> Any:
        stated = result.content[0]
        assert isinstance(stated, TextContent), result.content
        return json.loads(stated.text)

    async def viewers_held() -> None:
        async with Client(tatolab_mcp) as client:
            graph = each_comp_lifted_into_one_level(
                answer_of(await client.call_tool("graph", {"comp": project_id}))
            )
            written_before_the_viewers_opened = frames_written_to_each_view(graph)
            viewers = []
            ports_viewed = set()
            for wired in view_inputs_wired(graph):
                if (wired["node_id"], wired["port"]) in ports_viewed:
                    continue
                ports_viewed.add((wired["node_id"], wired["port"]))
                opened = await client.call_tool(
                    *call_operation_tool_call(
                        "open_viewer",
                        {
                            "project_id": project_id,
                            "node_id": wired["node_id"],
                            "port": wired["port"],
                        },
                    )
                )
                assert opened.is_error is False, (
                    f"Preview of {example} {wired['view']}.{wired['input']} cannot open "
                    f"{wired['node']}.{wired['port']}: {opened.content}"
                )
                viewers.append(answer_of(opened)["viewer"])
            deadline = time.monotonic() + FRAMES_REACH_EACH_VIEW_TIMEOUT_SECONDS
            while starved := [
                view_input
                for view_input, written in frames_written_to_each_view(
                    each_comp_lifted_into_one_level(
                        answer_of(await client.call_tool("graph", {"comp": project_id}))
                    )
                ).items()
                if written <= written_before_the_viewers_opened.get(view_input, 0)
            ]:
                assert time.monotonic() < deadline, (
                    f"no frame reached a view of {example}/{project_id}: {starved}\n"
                    f"{tatolabd.recent_stderr()}"
                )
                await asyncio.sleep(POLL_INTERVAL_SECONDS)
            for viewer in viewers:
                await client.call_tool(
                    *call_operation_tool_call("close_viewer", {"viewer": viewer})
                )

    asyncio.run(viewers_held())


@pytest.fixture(scope="module")
def virtual_audio_devices() -> Any:
    """The PipeWire null sink and its monitor, made once for the module and destroyed after it;
    None where no PipeWire session is reachable."""
    if reason_this_rig_has_no_virtual_audio_device() is not None:
        yield None
        return
    try:
        devices = start_the_virtual_audio_devices()
    except BaseException:
        # A start that failed part way may have made the sink; it is not left in the session.
        try:
            stop_the_virtual_audio_devices()
        except Exception:
            pass
        raise
    try:
        yield devices
    finally:
        stop_the_virtual_audio_devices()


def virtual_device_of_each_node_type(
    example: str,
    device_node_types: set[str],
    virtual_audio_devices: VirtualAudioDevices | None,
) -> dict[str, str]:
    """The virtual device each device node type of the example opens. An example the rig alone
    plays fails without one, naming how to make it; one any runner plays keeps a node with no
    virtual device unset, as a runner with no such device has nothing for it to open."""
    rig_only = RIG_ONLY_CAPABILITY_BY_EXAMPLE[example] is not None
    device_ids: dict[str, str] = {}
    if CAMERA_SOURCE_NODE_TYPE in device_node_types:
        camera = the_camera_under_test()
        if camera is not None:
            device_ids[CAMERA_SOURCE_NODE_TYPE] = camera
        elif rig_only:
            pytest.fail(
                f"{example} plays on a virtual camera: {reason_this_rig_has_no_camera()}"
            )
    if device_node_types & AUDIO_DEVICE_NODE_TYPES:
        if virtual_audio_devices is not None:
            device_ids[SPEAKER_SINK_NODE_TYPE] = (
                virtual_audio_devices.playback_device_id
            )
            device_ids[MICROPHONE_SOURCE_NODE_TYPE] = (
                virtual_audio_devices.capture_device_id
            )
        elif rig_only:
            pytest.fail(
                f"{example} plays on a virtual audio device: "
                f"{reason_this_rig_has_no_virtual_audio_device()}"
            )
    return device_ids


def a_recording_holds_runs_of_each_node(
    local_api: LocalApiClient, project_id: str, node_names: tuple[str, ...]
) -> None:
    """Record the running project and find runs of each of `node_names` in the recording."""
    started = local_api.call_tool("start_recording", {"project_id": project_id, "seconds": 60})
    time.sleep(RECORDED_FOR_SECONDS)
    saved = local_api.call_tool("stop_recording", {"recording_id": started["recording_id"]})
    runs = runs_on_each_track(Path(saved["path"]).read_bytes())
    print(f"{project_id} recorded: {runs}, {saved['events_lost']} lost")
    for node_name in node_names:
        assert any(track.endswith(node_name) for track in runs.all_runs), (
            f"the recording of {project_id} holds no run of {node_name}: {runs}"
        )
    assert saved["events_lost"] == 0, saved


@pytest.mark.requires_gpu
@pytest.mark.parametrize("example", each_example_with_what_it_needs())
def test_the_example_opens_plays_shows_in_each_view_and_stops(
    example: str,
    runtime_unit: RuntimeUnitUnderTest,
    private_machine_directories: PrivateMachineDirectories,
    start_tatolabd: Callable[..., TatolabdUnderTest],
    virtual_audio_devices: VirtualAudioDevices | None,
    tmp_path: Path,
):
    if example in ENVIRONMENT_VARIABLE_AN_EXAMPLE_NEEDS:
        variable, what_it_names = ENVIRONMENT_VARIABLE_AN_EXAMPLE_NEEDS[example]
        if not os.environ.get(variable):
            pytest.skip(
                f"{example} needs {variable}, {what_it_names}, set where the suite runs"
            )
    sample = (
        runtime_unit.lend_directory.parent / SAMPLE_PROJECTS_DIRECTORY_NAME / example
    )
    device_ids = virtual_device_of_each_node_type(
        example, device_node_types_of(sample), virtual_audio_devices
    )
    tatolabd = start_tatolabd()
    local_api = tatolabd.local_api_client()

    if device_ids:
        laid_out = tmp_path / example
        shutil.copytree(sample, laid_out, symlinks=True)
        assert set_every_device_node_to_its_virtual_device(laid_out, device_ids) > 0, (
            example
        )
        queued = local_api.call_tool(
            "open_project", {"project_directory": str(laid_out)}
        )
        project_directory = str(laid_out)
    else:
        queued = local_api.call_tool(
            "create_project",
            {"project_directory": str(tmp_path / example), "sample": example},
        )
        project_directory = queued["project_directory"]
    opened = local_api.project_action_once_ended(
        queued["action"], timeout=PROJECT_LOAD_TIMEOUT_SECONDS
    )
    assert opened["state"] == "done", (
        f"{example} did not open: {json.dumps(opened)}\n{tatolabd.recent_stderr()}"
    )

    states = {project["project_id"]: project["state"] for project in opened["projects"]}
    assert set(states.values()) == {"running"}, (
        f"{example} did not play: {json.dumps(opened)}\n{tatolabd.recent_stderr()}"
    )

    for project_id in states:
        deadline = time.monotonic() + EVERY_NODE_RUNNING_TIMEOUT_SECONDS
        while wrong := what_is_wrong_with(local_api.graph(project=project_id)):
            assert time.monotonic() < deadline, (
                f"{example}/{project_id} does not run cleanly: {wrong}\n{tatolabd.recent_stderr()}"
            )
            time.sleep(POLL_INTERVAL_SECONDS)
        each_view_shows_frames(
            runtime_unit, private_machine_directories, tatolabd, example, project_id
        )
        if example in NODES_A_RECORDING_OF_AN_EXAMPLE_HOLDS:
            a_recording_holds_runs_of_each_node(
                local_api, project_id, NODES_A_RECORDING_OF_AN_EXAMPLE_HOLDS[example]
            )
        wrong = what_is_wrong_with(local_api.graph(project=project_id))
        assert not wrong, (
            f"{example}/{project_id} stopped running cleanly while watched: {wrong}\n"
            f"{tatolabd.recent_stderr()}"
        )

    closed = local_api.call_tool(
        "close_project", {"project_directory": project_directory}
    )
    ended = local_api.project_action_once_ended(
        closed["action"], timeout=PROJECT_LOAD_TIMEOUT_SECONDS
    )
    assert ended["state"] == "done", f"{example} did not close: {json.dumps(ended)}"
    assert A_NODE_THREAD_IGNORED_STOP not in tatolabd.stderr_text, (
        f"a node thread of {example} ignored Stop:\n{tatolabd.recent_stderr()}"
    )
