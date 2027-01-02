# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A custom Python node that times blocks of its own code and reports a value, in a recording.

Asserted from outside, off the runtime's own answers about the recording it saved.
"""

from __future__ import annotations

import time
from collections.abc import Callable
from pathlib import Path
from typing import Any

import pytest

from conftest import TatolabdUnderTest
from project_runs_on_tatolabd import TatolabRunOfAProject
from runtime_process_under_test import ENGINE_STARTED_LOG_LINE

pytestmark = pytest.mark.requires_gpu

SECONDS_RECORDED = 1.5

#: Less than the second the runtime waits first.
SECONDS_BEFORE_A_NODE_THAT_DIED_IS_STARTED_AGAIN = 0.7

FINDING_NODE_SOURCE = '''\
"""A node that finds people, as its author would write it, and one that never stops marking."""

import gc
import os
import time
from pathlib import Path
from typing import Callable

from rust_function_node_fixture import (
    ask_the_engine_with_the_interpreter_released,
    mark_until_its_node_stops,
)
from tatolab.sdk import (
    OutputPin,
    RuntimeContextFullAccess,
    RuntimeContextLimitedAccess,
    Trigger,
    node,
    performance,
)


@performance.timed_block("run the model")
def run_the_model() -> int:
    return 3


@node(execution="continuous")
def FindPeople(
    *, nothing_to_downstream: OutputPin[Trigger]
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Finds people."""

    def find(ctx: RuntimeContextLimitedAccess) -> None:
        with performance.timed_block("find people"):
            performance.report_value("people", run_the_model() + 0.5)
        try:
            with performance.timed_block("read the badge"):
                raise ValueError("no badge")
        except ValueError:
            pass
        for name in (None, 7, "", "\\ud800", "nul\\0", "long" * 1000):
            with performance.timed_block(name):
                performance.report_value(name, 1)
        with performance.timed_block("tidy up"):
            gc.collect()

    return find


@node(execution="continuous")
def DiesInABlock(
    *, nothing_to_downstream: OutputPin[Trigger]
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Forks a process that marks what is not its to mark, where the system has forks, then dies,
    each time it is started."""

    def die(ctx: RuntimeContextLimitedAccess) -> None:
        if not Path("die-now").exists():
            return
        with performance.timed_block("the last block"):
            if hasattr(os, "fork"):
                if os.fork() == 0:
                    gc.collect()
                    with performance.timed_block("of the fork"):
                        os._exit(0)
                os.wait()
            time.sleep(0.05)
            os._exit(3)

    return die


@node(execution="continuous")
def MarksWithoutEnd(
    *, nothing_to_downstream: OutputPin[Trigger]
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Marks more in each run than its board holds."""

    def mark(ctx: RuntimeContextLimitedAccess) -> None:
        for _ in range(20_000):
            with performance.timed_block("step"):
                pass

    return mark


@node(execution="continuous")
def AsksTheEngine(
    *, nothing_to_downstream: OutputPin[Trigger], ctx: RuntimeContextFullAccess
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Runs a retained frame program, asks for a texture from native code that released the
    interpreter and waits for the graphics card, in each run."""
    module_host_table = ctx.open_module_host_table()
    gpu = ctx.gpu_full_access
    usage = ["render_attachment", "copy_dst"]
    target = gpu.acquire_texture(16, 16, "rgba8_unorm", usage)
    paint = gpu.create_graphics_kernel(
        color_attachment_formats=["rgba8_unorm"],
        vertex_source="float4 main(uint corner : SV_VulkanVertexID) : SV_Position "
        "{ return float4(float2((corner << 1) & 2, corner & 2) * 2.0 - 1.0, 0.0, 1.0); }",
        fragment_source="struct Paint { float4 color; }; "
        "[[vk::push_constant]] ConstantBuffer<Paint> paint; "
        "float4 main() : SV_Target0 { return paint.color; }",
        push_constant_size=16,
        label="paint",
    )
    program = gpu.frame_program("paint")
    with program.declare() as declaration:
        color = declaration.per_frame_bytes("color", bytes(16))
        declaration.draw(
            paint,
            bindings={},
            color_targets=[target],
            extent=(16, 16),
            vertex_count=3,
            push_constants=color,
            name="paint",
        )

    def ask(limited: RuntimeContextLimitedAccess) -> None:
        with program.frame() as frame:
            frame.set(color, bytes(16))
        ask_the_engine_with_the_interpreter_released(module_host_table)
        gpu.wait_device_idle()

    return ask


@node(execution="manual")
def MarksFromItsNativeCode(
    *, nothing_to_downstream: OutputPin[Trigger], ctx: RuntimeContextFullAccess
) -> None:
    """Leaves the marking to a thread of its compiled module."""
    mark_until_its_node_stops(ctx.open_module_host_table())
'''

FINDING_PROJECT_SOURCE = '''\
from tatolab.sdk import CompBuilder, graph_generator

from nodes.finding import {node}


@graph_generator
def main(comp_builder: CompBuilder) -> None:
    comp_builder.add({node}, name="marking")
'''


@pytest.fixture
def record_a_project_of(
    make_tatolab_project: "Callable[..., Any]",
    start_tatolabd: "Callable[..., TatolabdUnderTest]",
) -> "Callable[..., tuple[dict[str, Any], Callable[[str], list[list[Any]]]]]":
    """Records a project of one node; answers what stopping said and what asks the recording."""

    def record(
        node: str, *, dying: bool = False
    ) -> "tuple[dict[str, Any], Callable[[str], list[list[Any]]]]":
        project_directory = make_tatolab_project(
            {
                "nodes/__init__.py": "",
                "nodes/finding.py": FINDING_NODE_SOURCE,
                "comps.py": FINDING_PROJECT_SOURCE.format(node=node),
            }
        )
        tatolabd = start_tatolabd()
        project_id = tatolabd.run_project(
            TatolabRunOfAProject(working_directory=project_directory)
        ).await_loaded()["project_id"]
        tatolabd.await_stderr_containing(ENGINE_STARTED_LOG_LINE)
        local_api = tatolabd.local_api_client()
        local_api.await_every_node_running(project=project_id)
        started = local_api.call_tool("start_recording", {"project_id": project_id, "seconds": 30})
        if dying:
            Path(project_directory, "die-now").touch()
            time.sleep(SECONDS_BEFORE_A_NODE_THAT_DIED_IS_STARTED_AGAIN)
        else:
            time.sleep(SECONDS_RECORDED)
        saved = local_api.call_tool("stop_recording", {"recording_id": started["recording_id"]})

        def ask(sql: str) -> "list[list[Any]]":
            answered = local_api.call_tool(
                "query_recording",
                {"recording_id": started["recording_id"], "sql": sql, "at_most": 100},
            )
            return answered["rows"]

        return saved, ask

    return record


def test_a_nodes_blocks_nest_under_it_its_value_is_a_line_and_no_name_fails_it(
    record_a_project_of: "Callable[..., Any]",
):
    """Fail-without-fix: a recording holds nothing of what a node's own code did."""
    saved, ask = record_a_project_of("FindPeople")
    assert saved["events_lost"] == 0, saved

    runs = ask("select count(*) from slice where name = 'main-marking'")[0][0]
    assert runs > 10, "the node kept running whatever it named its blocks"
    [[nested]] = ask(
        "select count(*) from slice inner_block "
        "join slice outer_block on inner_block.parent_id = outer_block.id "
        "join track blocks on outer_block.track_id = blocks.id "
        "join track node on blocks.parent_id = node.id "
        "where inner_block.name = 'run the model' and outer_block.name = 'find people' "
        "and blocks.name = 'blocks' and node.name = 'main-marking' "
        "and extract_arg(inner_block.arg_set_id, 'debug.tick') is not null"
    )
    assert abs(nested - runs) <= 1
    [[inside_a_run]] = ask(
        "select count(*) from slice block join slice run "
        "on run.name = 'main-marking' and block.ts >= run.ts "
        "and block.ts + block.dur <= run.ts + run.dur where block.name = 'find people'"
    )
    assert abs(inside_a_run - runs) <= 1
    assert ask(
        "select distinct extract_arg(arg_set_id, 'debug.raised') from slice "
        "where name = 'read the badge'"
    ) == [[1]]
    assert ask(
        "select distinct counter.value from counter join track on counter.track_id = track.id "
        "where track.name = 'people'"
    ) == [[3.5]]
    [[collected_inside]] = ask(
        "select count(*) from slice collection join slice block on collection.parent_id = block.id "
        "where collection.name = 'garbage collection of generation 2' and block.name = 'tidy up'"
    )
    assert abs(collected_inside - runs) <= 1
    names = {name for [name] in ask("select distinct name from slice")}
    assert {"unnamed", "nul", "long" * 16} <= names, names
    assert any(name.startswith("garbage collection of generation") for name in names), names


#: Each request a node made, beside what the engine did of it: how many, and of those how many are
#: under the node on both sides, carry bytes, and were handled while the node waited.
REQUESTS_AND_THEIR_HANDLING = """
select handled.name, count(*),
sum(blocks.name = 'blocks' and handlings.name = 'requests handled' and asked_by.id = handled_for.id
    and asked_by.name = 'main-marking'),
sum(extract_arg(asked.arg_set_id, 'debug.bytes') > 0
    and extract_arg(asked.arg_set_id, 'debug.bytes')
    = extract_arg(handled.arg_set_id, 'debug.bytes')),
sum(asked.ts <= handled.ts and handled.ts < asked.ts + asked.dur)
from flow join slice asked on flow.slice_out = asked.id join slice handled on flow.slice_in = handled.id
join track blocks on asked.track_id = blocks.id join track asked_by on blocks.parent_id = asked_by.id
join track handlings on handled.track_id = handlings.id
join track handled_for on handlings.parent_id = handled_for.id
where asked.name = 'request ' || handled.name group by handled.name order by handled.name
"""


def test_each_request_a_node_makes_to_the_engine_is_joined_to_what_the_engine_did_of_it(
    record_a_project_of: "Callable[..., Any]",
):
    """Fail-without-fix: a node that waits for the engine shows a long block, and nothing says what it
    waited for; and one whose native code asks with the interpreter released dies as it is recorded."""
    saved, ask = record_a_project_of("AsksTheEngine")
    assert saved["events_lost"] == 0, saved
    [[runs]] = ask("select count(*) from slice where name = 'main-marking'")
    made_of_each = {op: counts for op, *counts in ask(REQUESTS_AND_THEIR_HANDLING)}
    for op in ("acquire_texture", "frame_program_tick", "wait_device_idle"):
        assert made_of_each[op][0] >= runs - 1 > 0, (op, runs, made_of_each)
    for counts in made_of_each.values():
        assert len(set(counts)) == 1, made_of_each


def test_a_request_of_a_nodes_compiled_module_is_joined_to_what_the_engine_did_of_it(
    record_a_project_of: "Callable[..., Any]",
):
    _, ask = record_a_project_of("MarksFromItsNativeCode")
    made_of_each = {op: counts for op, *counts in ask(REQUESTS_AND_THEIR_HANDLING)}
    assert made_of_each["acquire_texture"][0] > 50, "one every 5 ms or so"
    assert len(set(made_of_each["acquire_texture"])) == 1, made_of_each


def test_a_thread_of_a_nodes_compiled_module_marks_under_the_node(
    record_a_project_of: "Callable[..., Any]",
):
    """Fail-without-fix: a compiled module has no way to say what its threads do."""
    saved, ask = record_a_project_of("MarksFromItsNativeCode")
    assert saved["events_lost"] == 0, saved
    [[nested]] = ask(
        "select count(*) from slice inner_block "
        "join slice outer_block on inner_block.parent_id = outer_block.id "
        "join track blocks on outer_block.track_id = blocks.id "
        "join track node on blocks.parent_id = node.id "
        "where inner_block.name = 'convert' and outer_block.name = 'fill the device' "
        "and blocks.name = 'blocks' and node.name = 'main-marking'"
    )
    assert nested > 50, "one every 5 ms or so"
    assert ask(
        "select distinct counter.value from counter join track on counter.track_id = track.id "
        "where track.name = 'samples waiting'"
    ) == [[480.5]]


def test_a_thread_of_a_compiled_module_is_allocated_nothing_as_it_first_marks(
    record_a_project_of: "Callable[..., Any]",
):
    """Fail-without-fix: the thread locals of the engine's library, loaded as the helper runs, are
    allocated on each thread as it first touches one, in a sound device's callback too."""
    _, ask = record_a_project_of("MarksFromItsNativeCode")
    values = ask(
        "select distinct counter.value from counter join track on counter.track_id = track.id "
        "where track.name = 'has the engine''s thread locals'"
    )
    assert values == [[0.0]]


def test_a_node_marking_in_a_tight_loop_keeps_running_and_what_is_lost_is_counted(
    record_a_project_of: "Callable[..., Any]",
):
    saved, ask = record_a_project_of("MarksWithoutEnd")
    [[runs, longest_ns]] = ask("select count(*), max(dur) from slice where name = 'main-marking'")
    [[blocks]] = ask("select count(*) from slice where name = 'step'")
    assert saved["events_lost"] > 0, saved
    assert blocks > 0
    assert blocks + saved["events_lost"] >= 20_000 * (runs - 1), "each is there or counted lost"
    assert longest_ns / 20_000 < 100_000, f"a block took {longest_ns / 20_000} ns"


def test_the_block_a_node_died_in_is_drawn_up_to_then_and_a_process_it_forked_marks_nothing(
    record_a_project_of: "Callable[..., Any]",
):
    """Fail-without-fix: the block is in the recording only once the node is started again, or
    never where the recording ends first; and the fork writes over what the node marked."""
    saved, ask = record_a_project_of("DiesInABlock", dying=True)
    assert saved["events_lost"] == 0, saved
    [[died, longest_ns]] = ask(
        "select extract_arg(arg_set_id, 'debug.its_process_died'), dur from slice "
        "where name = 'the last block'"
    )
    assert died == 1
    assert 50e6 < longest_ns < 500e6, f"it slept 50 ms, and took {longest_ns / 1e6} ms"
    assert ask("select count(*) from slice where name = 'of the fork'") == [[0]]
