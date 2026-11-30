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
"""

from __future__ import annotations

import asyncio
import json
import time
from collections.abc import Callable
from pathlib import Path
from typing import Any

import pytest
from mcp.types import TextContent

from conftest import TatolabdUnderTest
from local_api_client import (
    GRAPH_INTERFACE_COMPONENT_KEY,
    GRAPH_VARIABLE_COMPONENT_KEY,
    LocalApiClient,
    call_operation_tool_call,
    node_states_at_every_level,
)

EXAMPLES_DIRECTORY = Path(__file__).resolve().parents[2] / "examples"

#: What each example needs that a CI runner cannot give, from the closed list, or `None` for one
#: that plays on the bundled software device.
RIG_ONLY_CAPABILITY_BY_EXAMPLE: dict[str, str | None] = {
    "audio-mixer-demo": "an audio device",
    "camera-compute-kernel": "a camera",
    "camera-display": "a camera",
    "camera-halftone": "a camera",
    "camera-python-effects": "a camera",
    "camera-virtual-camera": "a camera",
    "camera-webrtc-publish": "a camera",
    "every-pin-kind": None,
    "fisheye-object-detection": "a camera",
    "gulf-stream-neon": None,
    "lower-third": "a camera",
    "microphone-reverb-speaker": "an audio device",
    "paint-pulse": None,
    "pulse-stage": "an audio device",
    "raytracing-showcase": None,
    "test-pattern-halftone-lens": None,
}

#: A sample's first load makes its venv, building any module it takes from the checkout.
PROJECT_LOAD_TIMEOUT_SECONDS = 900.0
EVERY_NODE_RUNNING_TIMEOUT_SECONDS = 180.0
FRAMES_REACH_EACH_VIEW_TIMEOUT_SECONDS = 120.0
VIEWER_HELD_OPEN_SECONDS = 2.0
POLL_INTERVAL_SECONDS = 0.5

#: What the runtime logs when Stop abandons a node thread that did not return.
A_NODE_THREAD_IGNORED_STOP = "ignored shutdown past their budget"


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
            marks=[pytest.mark.rig_only_capability(reason=reason)] if reason else [],
        )
        for example, reason in sorted(RIG_ONLY_CAPABILITY_BY_EXAMPLE.items())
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
    """Each node that runs, under its path of names, inside every fragment."""
    running: list[tuple[str, dict[str, Any]]] = []
    for node in nodes:
        path = f"{path_of_names}{node['name']}"
        components = node.get("components", {})
        if isinstance(node.get("fragment"), dict):
            running.extend(nodes_at_every_level(node["fragment"]["nodes"], f"{path}/"))
        elif not (
            path_of_names
            and (
                GRAPH_INTERFACE_COMPONENT_KEY in components
                or GRAPH_VARIABLE_COMPONENT_KEY in components
            )
        ):
            running.append((path, node))
    return running


def what_is_wrong_with(graph: dict[str, Any]) -> list[str]:
    """Each node that failed or raises and each link set aside or in error, in words."""
    wrong = [
        f"node {path}: {state}"
        for path, state in node_states_at_every_level(graph["nodes"], "").items()
        if state != "Running"
    ]
    for path, node in nodes_at_every_level(graph["nodes"]):
        components = node.get("components", {})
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
    """What Preview opens for each view node of the stream's own level: for each link into a node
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


def frames_a_viewer_reads(
    local_api: LocalApiClient, stream_id: str, wired: dict[str, Any]
) -> dict[str, Any]:
    """Open a viewer on the port wired into a view, as Preview does, hold it open, and answer what
    `open_viewer` answered; refused with the runtime's words."""

    async def held_open(client: Any) -> dict[str, Any]:
        opened = await client.call_tool(
            *call_operation_tool_call(
                "open_viewer",
                {
                    "stream": stream_id,
                    "node_id": wired["node_id"],
                    "port": wired["port"],
                },
            )
        )
        stated = opened.content[0]
        assert isinstance(stated, TextContent), opened.content
        answer = json.loads(stated.text)
        assert opened.is_error is False, (
            f"Preview of {wired['view']}.{wired['input']} cannot open {wired['node']}."
            f"{wired['port']}: {answer}"
        )
        await asyncio.sleep(VIEWER_HELD_OPEN_SECONDS)
        await client.call_tool(
            *call_operation_tool_call("close_viewer", {"viewer": answer["viewer"]})
        )
        return answer

    return local_api.answer_over_mcp(held_open)


def views_no_frame_reaches(graph: dict[str, Any]) -> list[str]:
    """Each view input whose source has written nothing yet: the node linked into it, or, for a
    subgraph, every node it runs."""
    node_by_name = {node["name"]: node for node in graph["nodes"]}
    starved = []
    for wired in view_inputs_wired(graph):
        source = node_by_name[wired["node"]]
        running = (
            [node for _, node in nodes_at_every_level(source["fragment"]["nodes"])]
            if isinstance(source.get("fragment"), dict)
            else [source]
        )
        written = [
            sum(
                (node.get("components", {}).get("metrics") or {})
                .get("written_bags_by_output_port", {})
                .values()
            )
            for node in running
        ]
        if not any(written):
            starved.append(
                f"{wired['view']}.{wired['input']} from {wired['node']}.{wired['port']}"
            )
    return starved


@pytest.mark.requires_gpu
@pytest.mark.parametrize("example", each_example_with_what_it_needs())
def test_the_example_opens_plays_shows_in_each_view_and_stops(
    example: str,
    start_tatolabd: Callable[..., TatolabdUnderTest],
    tmp_path: Path,
):
    tatolabd = start_tatolabd()
    local_api = tatolabd.local_api_client()

    created = local_api.call_tool(
        "create_project",
        {"project_directory": str(tmp_path / example), "sample": example},
    )
    project_directory = created["project_directory"]
    opened = local_api.stream_action_once_ended(
        created["action"], timeout=PROJECT_LOAD_TIMEOUT_SECONDS
    )
    assert opened["state"] == "done", (
        f"{example} did not open: {json.dumps(opened)}\n{tatolabd.recent_stderr()}"
    )

    queued = local_api.call_tool(
        "start_playback", {"project_directory": project_directory}
    )
    played = local_api.stream_action_once_ended(
        queued["action"], timeout=PROJECT_LOAD_TIMEOUT_SECONDS
    )
    states = {stream["stream"]: stream["state"] for stream in played["streams"]}
    assert played["state"] == "done" and set(states.values()) == {"running"}, (
        f"{example} did not play: {json.dumps(played)}\n{tatolabd.recent_stderr()}"
    )

    for stream_id in states:
        deadline = time.monotonic() + EVERY_NODE_RUNNING_TIMEOUT_SECONDS
        while True:
            graph = local_api.graph(stream=stream_id)
            wrong = what_is_wrong_with(graph)
            if not wrong:
                break
            assert time.monotonic() < deadline, (
                f"{example}/{stream_id} does not run cleanly: {wrong}\n{tatolabd.recent_stderr()}"
            )
            time.sleep(POLL_INTERVAL_SECONDS)

        for wired in view_inputs_wired(graph):
            frames_a_viewer_reads(local_api, stream_id, wired)

        deadline = time.monotonic() + FRAMES_REACH_EACH_VIEW_TIMEOUT_SECONDS
        while starved := views_no_frame_reaches(local_api.graph(stream=stream_id)):
            assert time.monotonic() < deadline, (
                f"no frame reached a view of {example}/{stream_id}: {starved}"
            )
            time.sleep(POLL_INTERVAL_SECONDS)

    stopped = local_api.call_tool(
        "stop_playback", {"project_directory": project_directory}
    )
    ended = local_api.stream_action_once_ended(
        stopped["action"], timeout=PROJECT_LOAD_TIMEOUT_SECONDS
    )
    assert ended["state"] == "done", f"{example} did not stop: {json.dumps(ended)}"
    assert A_NODE_THREAD_IGNORED_STOP not in tatolabd.stderr_text, (
        f"a node thread of {example} ignored Stop:\n{tatolabd.recent_stderr()}"
    )
