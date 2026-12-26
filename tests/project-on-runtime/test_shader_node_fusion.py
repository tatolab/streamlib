# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A chain of `@node.shader` nodes on `tatolabd` fuses into one kernel, and splits only where it must.

A Python source publishes frames whose every pixel is known, a chain of shader
nodes shades them, and a Python sink reports the pixels the chain wrote. The
same chain runs fused, and unfused by a second reader of each intermediate
Image; both write the pixels the chain computes, exactly. The live graph's
`fused_group` counts the submissions and dispatches each evaluation recorded.
"""

import asyncio
import json
import time
from collections.abc import Callable
from typing import Any

import pytest
from mcp.client.client import Client
from mcp.client.stdio import StdioServerParameters
from mcp.types import TextContent

import shader_node_projects
from conftest import PrivateMachineDirectories, TatolabdUnderTest
from helper_process_observation import helper_process_ids_started_in
from local_api_client import call_operation_tool_call
from runtime_unit_under_test import RuntimeUnitUnderTest
from shader_node_probes import (
    FRAME_HEIGHT,
    FRAME_WIDTH,
    SAMPLED_COLUMNS,
    known_pixel_at_column,
)
from shader_node_shaders import TINT_AMOUNT

pytestmark = pytest.mark.requires_gpu

#: How far a channel of an 8-bit pixel may round away from the exact value.
ONE_STEP_OF_AN_8_BIT_CHANNEL = 1

#: The source and the sink: the only nodes of a fused chain with a process of their own.
HELPER_PROCESSES_OF_THE_PYTHON_SOURCE_AND_SINK = 2

POINT_WISE_CHAIN_NODE_NAMES = ["tint", "invert", "swap_red_and_blue"]


def point_wise_chain_pixel_at_column(column: int) -> "list[int]":
    """What tint, then invert, then swap red and blue writes at `column`: exact in 8 bits."""
    red, green, blue, alpha = known_pixel_at_column(column)
    tinted = [round(channel * TINT_AMOUNT) for channel in (red, green, blue)]
    inverted_red, inverted_green, inverted_blue = (255 - channel for channel in tinted)
    return [inverted_blue, inverted_green, inverted_red, alpha]


def blurred_chain_pixel_at_column(column: int) -> "list[int]":
    """What tint, then a one-column horizontal blur clamped at the edge, then invert writes."""

    def tinted(at_column: int) -> "list[int]":
        clamped_column = min(max(at_column, 0), FRAME_WIDTH - 1)
        red, green, blue, _ = known_pixel_at_column(clamped_column)
        return [round(channel * TINT_AMOUNT) for channel in (red, green, blue)]

    left, right = tinted(column - 1), tinted(column + 1)
    blurred = [
        (left_channel + right_channel) / 2
        for left_channel, right_channel in zip(left, right)
    ]
    return [round(255 - channel) for channel in blurred] + [
        known_pixel_at_column(column)[3]
    ]


def run_the_project_until_the_sink_reports(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]", loaded_project
) -> "tuple[dict[str, Any], dict[str, Any], str]":
    """Run `project`, take the sink's first report and the live graph, then stop."""
    tatolabd = start_tatolabd_running_project(loaded_project)
    project_id = tatolabd.await_the_latest_project_loaded()
    report = tatolabd.await_marker("PROBE_RESULT")
    graph = tatolabd.local_api_client().graph(project=project_id)
    stderr_text = tatolabd.stderr_text
    tatolabd.interrupt()
    tatolabd.await_clean_exit()
    assert isinstance(report, dict), f"no parseable probe result:\n{stderr_text}"
    assert "failure" not in report, report.get("failure")
    assert report["extent"] == [FRAME_WIDTH, FRAME_HEIGHT]
    assert report["format"] == "rgba8_unorm"
    return report, graph, stderr_text


def fused_group_of(graph: "dict[str, Any]", name: str) -> "dict[str, Any]":
    """The `fused_group` of the one node named `name`."""
    matches = [node for node in graph["nodes"] if node["name"] == name]
    assert len(matches) == 1, [node["name"] for node in graph["nodes"]]
    return matches[0]["components"]["fused_group"]


def assert_the_sink_read(report: "dict[str, Any]", pixel_at_column) -> None:
    for column in SAMPLED_COLUMNS:
        expected = pixel_at_column(column)
        shaded = report["pixels_by_column"][str(column)]
        assert all(
            abs(shaded_channel - expected_channel) <= ONE_STEP_OF_AN_8_BIT_CHANNEL
            for shaded_channel, expected_channel in zip(shaded, expected)
        ), f"column {column}: the chain wrote {shaded}, and it computes {expected}"


def test_a_point_wise_chain_runs_as_one_kernel_in_one_submission_per_frame(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]",
):
    report, graph, stderr_text = run_the_project_until_the_sink_reports(
        start_tatolabd_running_project, shader_node_projects.point_wise_chain_fused
    )

    for column in SAMPLED_COLUMNS:
        assert report["pixels_by_column"][
            str(column)
        ] == point_wise_chain_pixel_at_column(column)
    fused_group = fused_group_of(graph, "swap_red_and_blue")
    assert fused_group["evaluated_by"] == "swap_red_and_blue"
    assert fused_group["members"] == POINT_WISE_CHAIN_NODE_NAMES
    assert fused_group["kernels"] == [POINT_WISE_CHAIN_NODE_NAMES]
    assert fused_group["submissions"] >= 1
    assert fused_group["dispatches"] == fused_group["submissions"], fused_group
    # The graph renders one node after another while the chain runs, so a frame evaluated in between
    # leaves two members different counts. A member counting by itself would report none.
    for member in POINT_WISE_CHAIN_NODE_NAMES:
        members_group = fused_group_of(graph, member)
        for shared in ("evaluated_by", "members", "kernels"):
            assert members_group[shared] == fused_group[shared], (member, members_group)
        assert members_group["submissions"] >= 1, (member, members_group)
        assert members_group["dispatches"] == members_group["submissions"], (member, members_group)
    assert len(helper_process_ids_started_in(stderr_text)) == (
        HELPER_PROCESSES_OF_THE_PYTHON_SOURCE_AND_SINK
    ), (
        "the chain runs in the runtime, so only the Python source and sink start a helper"
    )


def test_the_unfused_chain_writes_the_same_pixels_one_submission_per_node(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]",
):
    report, graph, _ = run_the_project_until_the_sink_reports(
        start_tatolabd_running_project,
        shader_node_projects.point_wise_chain_unfused_by_a_second_reader_of_each_intermediate,
    )

    for column in SAMPLED_COLUMNS:
        assert report["pixels_by_column"][
            str(column)
        ] == point_wise_chain_pixel_at_column(column)
    for member in POINT_WISE_CHAIN_NODE_NAMES:
        fused_group = fused_group_of(graph, member)
        assert fused_group["members"] == [member], fused_group
        assert fused_group["dispatches"] == fused_group["submissions"], fused_group


def test_a_blur_in_the_middle_splits_the_chain_into_two_kernels_of_one_submission(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]",
):
    report, graph, _ = run_the_project_until_the_sink_reports(
        start_tatolabd_running_project,
        shader_node_projects.chain_with_a_blur_in_the_middle,
    )

    assert_the_sink_read(report, blurred_chain_pixel_at_column)
    fused_group = fused_group_of(graph, "invert")
    assert fused_group["members"] == ["tint", "horizontal_blur", "invert"]
    assert fused_group["kernels"] == [["tint"], ["horizontal_blur", "invert"]]
    assert fused_group["submissions"] >= 1
    assert fused_group["dispatches"] == 2 * fused_group["submissions"], fused_group


#: How long a live edit of a running island may take to reach the sink's next frame.
LIVE_EDIT_REACHES_THE_SINK_TIMEOUT_SECONDS = 30.0
# How long a shader node no viewer reads stays out of its group before it fuses again, as the
# engine's `A_NODE_NO_VIEWER_READS_FUSES_AGAIN_AFTER` says.
A_NODE_NO_VIEWER_READS_FUSES_AGAIN_AFTER_SECONDS = 2.0


def inverted_pixel_at_column(column: int) -> "list[int]":
    """What invert alone writes at `column`."""
    red, green, blue, alpha = known_pixel_at_column(column)
    return [255 - red, 255 - green, 255 - blue, alpha]


def tinted_then_inverted_pixel_at_column(column: int) -> "list[int]":
    """What tint, then invert writes at `column`: exact in 8 bits."""
    red, green, blue, alpha = known_pixel_at_column(column)
    return [255 - round(channel * TINT_AMOUNT) for channel in (red, green, blue)] + [
        alpha
    ]


def tinted_then_swapped_then_inverted_pixel_at_column(column: int) -> "list[int]":
    """What tint, then swap_red_and_blue, then invert writes at `column`: exact in 8 bits."""
    red, green, blue, alpha = tinted_then_inverted_pixel_at_column(column)
    return [blue, green, red, alpha]


def does_the_sink_read(report: "dict[str, Any]", pixel_at_column) -> bool:
    return all(
        abs(shaded_channel - expected_channel) <= ONE_STEP_OF_AN_8_BIT_CHANNEL
        for column in SAMPLED_COLUMNS
        for shaded_channel, expected_channel in zip(
            report["pixels_by_column"][str(column)], pixel_at_column(column)
        )
    )


def node_ids_by_name(graph: "dict[str, Any]") -> "dict[str, str]":
    return {node["name"]: node["id"] for node in graph["nodes"]}


def transact_live(local_api, operations: "list[dict[str, Any]]") -> "dict[str, Any]":
    return local_api.call_tool("transact", {"mode": "live", "operations": operations})


def link_operation(
    operation: str, comp: str, source: "tuple[str, str]", target: "tuple[str, str]"
) -> "dict[str, Any]":
    return {
        "operation": operation,
        "comp": comp,
        "source": {"node": source[0], "port": source[1]},
        "target": {"node": target[0], "port": target[1]},
    }


#: What the runtime logs when it hands the evaluator already running on a host its new group.
RUNNING_HOST_HANDED_ITS_NEW_GROUP_LOG_LINE = (
    "the fused group of shader nodes this edit placed on it"
)


#: What the runtime logs when a live edit stops and builds again running nodes.
RUNNING_NODES_RESTARTED_LOG_LINE = "running node(s) a live edit rebuilds"


def await_a_report_after(
    tatolabd: TatolabdUnderTest, reports_before_the_edit: int, pixel_at_column
) -> bool:
    """Whether a sink report after the first `reports_before_the_edit` reads `pixel_at_column`."""
    deadline = time.monotonic() + LIVE_EDIT_REACHES_THE_SINK_TIMEOUT_SECONDS
    while time.monotonic() < deadline:
        if any(
            "failure" not in report and does_the_sink_read(report, pixel_at_column)
            for report in tatolabd.marker_payloads("PROBE_RESULT")[
                reports_before_the_edit:
            ]
        ):
            return True
        time.sleep(0.05)
    return False


def test_a_live_edit_splitting_a_running_island_hands_its_host_the_new_group_without_a_stop(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]",
):
    tatolabd = start_tatolabd_running_project(
        shader_node_projects.tint_into_invert_fused_publishing_until_stopped
    )
    project_id = tatolabd.await_the_latest_project_loaded()
    first_report = tatolabd.await_marker("PROBE_RESULT")
    assert "failure" not in first_report, first_report.get("failure")
    assert does_the_sink_read(first_report, tinted_then_inverted_pixel_at_column), (
        first_report
    )
    local_api = tatolabd.local_api_client()
    graph = local_api.graph(project=project_id)
    assert fused_group_of(graph, "invert")["members"] == ["tint", "invert"]

    node_id_of = node_ids_by_name(graph)
    reports_before_the_edit = len(tatolabd.marker_payloads("PROBE_RESULT"))
    transact_live(
        local_api,
        [
            link_operation(
                "disconnect",
                local_api.the_comp_placed_alone(project_id),
                (node_id_of["tint"], "result"),
                (node_id_of["invert"], "image"),
            ),
            link_operation(
                "connect",
                local_api.the_comp_placed_alone(project_id),
                (node_id_of["source"], "video"),
                (node_id_of["invert"], "image"),
            ),
        ],
    )

    invert_alone_reached_the_sink = await_a_report_after(
        tatolabd, reports_before_the_edit, inverted_pixel_at_column
    )
    graph = local_api.graph(project=project_id)
    stderr_text = tatolabd.stderr_text
    tatolabd.interrupt()
    tatolabd.await_clean_exit()
    assert invert_alone_reached_the_sink, (
        f"the sink never read invert alone:\n{stderr_text}"
    )
    assert fused_group_of(graph, "invert")["members"] == ["invert"]
    assert fused_group_of(graph, "tint")["members"] == ["tint"]
    assert node_ids_by_name(graph) == node_id_of
    assert RUNNING_HOST_HANDED_ITS_NEW_GROUP_LOG_LINE in stderr_text, stderr_text


def test_a_live_link_fusing_two_running_islands_hands_the_host_the_new_group_without_a_stop(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]",
):
    tatolabd = start_tatolabd_running_project(
        shader_node_projects.tint_and_invert_each_an_island_of_its_own_publishing_until_stopped
    )
    project_id = tatolabd.await_the_latest_project_loaded()
    first_report = tatolabd.await_marker("PROBE_RESULT")
    assert "failure" not in first_report, first_report.get("failure")
    assert does_the_sink_read(first_report, inverted_pixel_at_column), first_report
    local_api = tatolabd.local_api_client()
    graph = local_api.graph(project=project_id)
    assert fused_group_of(graph, "tint")["members"] == ["tint"]
    assert fused_group_of(graph, "invert")["members"] == ["invert"]

    node_id_of = node_ids_by_name(graph)
    reports_before_the_edit = len(tatolabd.marker_payloads("PROBE_RESULT"))
    transact_live(
        local_api,
        [
            link_operation(
                "disconnect",
                local_api.the_comp_placed_alone(project_id),
                (node_id_of["tint"], "result"),
                (node_id_of["discard"], "discarded"),
            ),
            link_operation(
                "disconnect",
                local_api.the_comp_placed_alone(project_id),
                (node_id_of["source"], "video"),
                (node_id_of["invert"], "image"),
            ),
            link_operation(
                "connect",
                local_api.the_comp_placed_alone(project_id),
                (node_id_of["tint"], "result"),
                (node_id_of["invert"], "image"),
            ),
        ],
    )

    tint_then_invert_reached_the_sink = await_a_report_after(
        tatolabd, reports_before_the_edit, tinted_then_inverted_pixel_at_column
    )
    graph = local_api.graph(project=project_id)
    stderr_text = tatolabd.stderr_text
    tatolabd.interrupt()
    tatolabd.await_clean_exit()
    assert tint_then_invert_reached_the_sink, (
        f"the sink never read tint then invert:\n{stderr_text}"
    )
    assert fused_group_of(graph, "invert")["members"] == ["tint", "invert"]
    assert fused_group_of(graph, "invert")["submissions"] >= 1
    assert node_ids_by_name(graph) == node_id_of
    assert RUNNING_HOST_HANDED_ITS_NEW_GROUP_LOG_LINE in stderr_text, stderr_text


def test_a_shader_node_added_inside_a_playing_group_reaches_the_next_frames_keeping_every_node(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]",
):
    tatolabd = start_tatolabd_running_project(
        shader_node_projects.tint_into_invert_fused_publishing_until_stopped
    )
    project_id = tatolabd.await_the_latest_project_loaded()
    first_report = tatolabd.await_marker("PROBE_RESULT")
    assert "failure" not in first_report, first_report.get("failure")
    assert does_the_sink_read(first_report, tinted_then_inverted_pixel_at_column), (
        first_report
    )
    local_api = tatolabd.local_api_client()
    graph = local_api.graph(project=project_id)
    node_id_of = node_ids_by_name(graph)
    type_of_tint = next(
        node["type"] for node in graph["nodes"] if node["name"] == "tint"
    )
    type_of_swap_red_and_blue = type_of_tint.rpartition(":")[0] + ":swap_red_and_blue"

    reports_before_the_edit = len(tatolabd.marker_payloads("PROBE_RESULT"))
    transact_live(
        local_api,
        [
            {
                "operation": "add_node",
                "comp": local_api.the_comp_placed_alone(project_id),
                "type": type_of_swap_red_and_blue,
                "name": "swap_red_and_blue",
                "as": "added",
            },
            link_operation(
                "disconnect",
                local_api.the_comp_placed_alone(project_id),
                (node_id_of["tint"], "result"),
                (node_id_of["invert"], "image"),
            ),
            link_operation(
                "connect", local_api.the_comp_placed_alone(project_id), (node_id_of["tint"], "result"), ("added", "image")
            ),
            link_operation(
                "connect",
                local_api.the_comp_placed_alone(project_id),
                ("added", "result"),
                (node_id_of["invert"], "image"),
            ),
        ],
    )

    the_added_node_reached_the_sink = await_a_report_after(
        tatolabd,
        reports_before_the_edit,
        tinted_then_swapped_then_inverted_pixel_at_column,
    )
    graph = local_api.graph(project=project_id)
    stderr_text = tatolabd.stderr_text
    tatolabd.interrupt()
    tatolabd.await_clean_exit()
    assert the_added_node_reached_the_sink, (
        f"the sink never read the added node:\n{stderr_text}"
    )
    assert fused_group_of(graph, "invert")["members"] == [
        "tint",
        "swap_red_and_blue",
        "invert",
    ]
    ids_after_the_edit = node_ids_by_name(graph)
    assert {name: ids_after_the_edit[name] for name in node_id_of} == node_id_of
    assert RUNNING_HOST_HANDED_ITS_NEW_GROUP_LOG_LINE in stderr_text, stderr_text
    assert RUNNING_NODES_RESTARTED_LOG_LINE not in stderr_text, stderr_text


def test_a_shader_node_removed_from_a_playing_group_leaves_the_next_frames_keeping_every_node(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]",
):
    tatolabd = start_tatolabd_running_project(
        shader_node_projects.tint_into_swap_into_invert_fused_publishing_until_stopped
    )
    project_id = tatolabd.await_the_latest_project_loaded()
    first_report = tatolabd.await_marker("PROBE_RESULT")
    assert "failure" not in first_report, first_report.get("failure")
    assert does_the_sink_read(
        first_report, tinted_then_swapped_then_inverted_pixel_at_column
    ), first_report
    local_api = tatolabd.local_api_client()
    graph = local_api.graph(project=project_id)
    assert fused_group_of(graph, "invert")["members"] == [
        "tint",
        "swap_red_and_blue",
        "invert",
    ]
    node_id_of = node_ids_by_name(graph)

    reports_before_the_edit = len(tatolabd.marker_payloads("PROBE_RESULT"))
    transact_live(
        local_api,
        [
            {
                "operation": "remove_node",
                "comp": local_api.the_comp_placed_alone(project_id),
                "node": node_id_of["swap_red_and_blue"],
            },
            link_operation(
                "connect",
                local_api.the_comp_placed_alone(project_id),
                (node_id_of["tint"], "result"),
                (node_id_of["invert"], "image"),
            ),
        ],
    )

    the_removal_reached_the_sink = await_a_report_after(
        tatolabd, reports_before_the_edit, tinted_then_inverted_pixel_at_column
    )
    graph = local_api.graph(project=project_id)
    stderr_text = tatolabd.stderr_text
    tatolabd.interrupt()
    tatolabd.await_clean_exit()
    assert the_removal_reached_the_sink, (
        f"the sink never read the group without it:\n{stderr_text}"
    )
    assert fused_group_of(graph, "invert")["members"] == ["tint", "invert"]
    del node_id_of["swap_red_and_blue"]
    assert node_ids_by_name(graph) == node_id_of
    assert RUNNING_HOST_HANDED_ITS_NEW_GROUP_LOG_LINE in stderr_text, stderr_text
    assert RUNNING_NODES_RESTARTED_LOG_LINE not in stderr_text, stderr_text


def await_the_fused_group(
    local_api, project_id: str, name: str, members: "list[str]"
) -> "dict[str, Any]":
    """The live graph once the node named `name` is a member of a fused group of `members`, whose
    host has evaluated it since."""
    deadline = time.monotonic() + LIVE_EDIT_REACHES_THE_SINK_TIMEOUT_SECONDS
    submissions_when_it_formed = None
    while True:
        graph = local_api.graph(project=project_id)
        fused_group = fused_group_of(graph, name)
        if fused_group["members"] != members:
            submissions_when_it_formed = None
        elif submissions_when_it_formed is None:
            submissions_when_it_formed = fused_group["submissions"]
        elif fused_group["submissions"] > submissions_when_it_formed:
            return graph
        assert time.monotonic() < deadline, (
            f"{name} is in the group {fused_group['members']}, and {members} never ran"
        )
        time.sleep(0.05)


def test_a_viewer_of_a_fused_node_takes_it_out_of_its_group_until_it_closes_while_the_project_plays(
    runtime_unit: RuntimeUnitUnderTest,
    private_machine_directories: PrivateMachineDirectories,
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]",
):
    """A fused node writes no Image of its own, so a viewer of it takes it out of its group: it
    evaluates on its own while the viewer stays open, stays out while a viewer opens again soon
    after, and fuses again once none has read it for a moment. The sink
    reads the chain's pixels throughout, and every node keeps its id."""
    tatolabd = start_tatolabd_running_project(
        shader_node_projects.tint_into_invert_fused_publishing_until_stopped
    )
    project_id = tatolabd.await_the_latest_project_loaded()
    first_report = tatolabd.await_marker("PROBE_RESULT")
    assert "failure" not in first_report, first_report.get("failure")
    local_api = tatolabd.local_api_client()
    graph = local_api.graph(project=project_id)
    assert fused_group_of(graph, "invert")["members"] == ["tint", "invert"]
    node_id_of = node_ids_by_name(graph)
    tatolab_mcp = StdioServerParameters(
        command=str(runtime_unit.tatolab_executable),
        args=["mcp"],
        env=private_machine_directories.environment,
    )

    def answer_of(result: Any) -> Any:
        stated = result.content[0]
        assert isinstance(stated, TextContent), result.content
        return json.loads(stated.text)

    async def a_viewer_held_then_closed() -> None:
        async with Client(tatolab_mcp) as client:
            opened = await client.call_tool(
                *call_operation_tool_call(
                    "open_viewer",
                    {
                        "project_id": project_id,
                        "node_id": node_id_of["tint"],
                        "port": "result",
                    },
                )
            )
            assert opened.is_error is False, opened.content
            await_the_fused_group(local_api, project_id, "tint", ["tint"])
            assert fused_group_of(local_api.graph(project=project_id), "invert")[
                "members"
            ] == ["invert"]
            reports_while_viewed = len(tatolabd.marker_payloads("PROBE_RESULT"))
            assert await_a_report_after(
                tatolabd, reports_while_viewed, tinted_then_inverted_pixel_at_column
            ), "the sink stopped reading the chain while tint was viewed"
            await client.call_tool(
                *call_operation_tool_call(
                    "close_viewer", {"viewer": answer_of(opened)["viewer"]}
                )
            )
            # A viewer opened again soon after, as the studio's does once the node it restarted
            # runs, finds tint still out of the group: it neither fuses nor splits again.
            opened_again = await client.call_tool(
                *call_operation_tool_call(
                    "open_viewer",
                    {
                        "project_id": project_id,
                        "node_id": node_id_of["tint"],
                        "port": "result",
                    },
                )
            )
            assert opened_again.is_error is False, opened_again.content
            watched_until = (
                time.monotonic()
                + A_NODE_NO_VIEWER_READS_FUSES_AGAIN_AFTER_SECONDS
                + 1.0
            )
            while time.monotonic() < watched_until:
                assert fused_group_of(local_api.graph(project=project_id), "tint")[
                    "members"
                ] == ["tint"], (
                    "tint fused again while a viewer opened soon after read it"
                )
                await asyncio.sleep(0.05)
            await client.call_tool(
                *call_operation_tool_call(
                    "close_viewer", {"viewer": answer_of(opened_again)["viewer"]}
                )
            )

    asyncio.run(a_viewer_held_then_closed())
    graph = await_the_fused_group(local_api, project_id, "invert", ["tint", "invert"])
    reports_once_closed = len(tatolabd.marker_payloads("PROBE_RESULT"))
    the_fused_chain_reached_the_sink = await_a_report_after(
        tatolabd, reports_once_closed, tinted_then_inverted_pixel_at_column
    )
    stderr_text = tatolabd.stderr_text
    tatolabd.interrupt()
    tatolabd.await_clean_exit()
    assert the_fused_chain_reached_the_sink, (
        f"the sink stopped reading the chain:\n{stderr_text}"
    )
    assert node_ids_by_name(graph) == node_id_of
