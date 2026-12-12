# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only


from __future__ import annotations

import errno
import inspect
import os
import signal
import sys
import time
from collections.abc import Callable
from pathlib import Path
from typing import Any

import pytest

from conftest import (
    ProjectRunWithNoVulkanDriverOutcome,
    TatolabdUnderTest,
    environment_reaching_no_vulkan_driver,
)
from graph_fragment_comps import pattern_into_a_look_holding_a_fragment
from node_module_whose_describe_holds_the_load import (
    HELD_DESCRIBE_DEADLINE_SECONDS,
    NodeModuleWhoseDescribeHoldsTheLoad,
)
from runtime_load_projects import (
    named_pattern_into_a_named_sink,
    pattern_linked_from_a_port_it_lacks_into_an_encoder,
)
from runtime_process_under_test import COMP_NEVER_STARTED_LOG_LINE_FRAGMENT
from project_runs_on_tatolabd import (
    TatolabRunOfAProject,
    comp_asset_held_at,
    project_id_of_a_hand_written_graph,
    project_id_of_a_one_comp_project,
)
from tatolab.sdk import _built_in_nodes
from tatolab.sdk._built_in_node import BuiltInNode

#: The H.264 encoder module's node type, which the suite venv installs.
H264_ENCODER_MODULE_TYPE = "tatolab.h264.nodes:H264Encoder"
#: The test pattern module's node type, which the suite venv installs.
TEST_PATTERN_MODULE_TYPE = "tatolab.testpattern:TestPatternSource"

EVERY_BUILT_IN_NODE_CLASS: "list[type[BuiltInNode[Any]]]" = [
    exported
    for exported in vars(_built_in_nodes).values()
    if inspect.isclass(exported)
    and issubclass(exported, BuiltInNode)
    and exported is not BuiltInNode
]

VALUE_SINK_TYPE = "runtime_load_value_sink_nodes:ValueSink"

DESCRIBED_NODE_MODULE = "runtime_load_nodes"
DESCRIBED_NODE_TYPE = f"{DESCRIBED_NODE_MODULE}:LoadedFrameRelay"

# The graph document's parser refuses JSON nested past the depth it reads.
GRAPH_DOCUMENT_NESTED_PAST_THE_MAXIMUM = "recursion limit exceeded"
#: How the runtime names a graph document that is not JSON.
A_GRAPH_DOCUMENT_THAT_DOES_NOT_PARSE = "does not parse"
#: The deepest map a graph document's parser reads on a node, its `studio` map counted: 127
#: containers from the document's root, less the document, its `nodes` list and the node.
CONTAINERS_A_NODES_MAP_NESTS_AT_MOST_COUNTING_ITSELF = 124


def nesting_containers_deep(containers_counting_the_map: int) -> "dict[str, Any]":
    """`{"nested": [[...]]}`, `containers_counting_the_map` containers deep in all."""
    nested: "list[Any]" = []
    for _ in range(containers_counting_the_map - 2):
        nested = [nested]
    return {"nested": nested}


def a_value_sink_whose_studio_map_nests(containers_counting_the_map: int) -> "dict[str, Any]":
    """A project of one `ValueSink` whose `studio` map is `containers_counting_the_map` deep."""
    return {
        "comp": "deep",
        "nodes": [
            {
                "name": "valuesink",
                "type": VALUE_SINK_TYPE,
                "studio": nesting_containers_deep(containers_counting_the_map),
            }
        ],
    }

RunProjectOnTatolabdWithNoVulkanDriver = Callable[..., ProjectRunWithNoVulkanDriverOutcome]


def pattern_to_encoder_graph(*, comp_name: str = "pattern-to-encoder") -> "dict[str, Any]":
    """A test pattern into an H.264 encoder."""
    return {
        "comp": comp_name,
        "nodes": [
            {"name": "testpatternsource", "type": TEST_PATTERN_MODULE_TYPE, "config": {}},
            {
                "name": "h264encoder",
                "type": H264_ENCODER_MODULE_TYPE,
                "config": {"keyframe_interval_seconds": 2, "fps": 30},
            },
        ],
        "links": [
            {
                "source": {"node": "testpatternsource", "port": "video"},
                "target": {"node": "h264encoder", "port": "video"},
            }
        ],
    }


def empty_graph() -> "dict[str, Any]":
    """A graph of no node: what a comp whose function adds nothing compiles to."""
    return {"comp": "main", "nodes": [], "links": []}


def refused_naming(run_outcome: ProjectRunWithNoVulkanDriverOutcome) -> str:
    """Why the run refused the comp's graph: the refusal of a load the project itself failed,
    or, since a broken comp leaves the rest of its project running, the words of each diagnostic
    the open project holds for the comp, which then loads none of its nodes. Fails when the
    graph loaded."""
    if not run_outcome.loaded:
        assert run_outcome.failed_or_refused, run_outcome.tatolabd_stderr_text_during_the_run
        assert run_outcome.failed_or_refused_because is not None
        return run_outcome.failed_or_refused_because
    diagnostics = [
        diagnostic
        for graph in run_outcome.graphs_of_the_comps_it_took_in.values()
        for diagnostic in (graph.get("condition") or {}).get("diagnostics", [])
    ]
    assert diagnostics and run_outcome.loaded_node_count == 0, (
        f"the graph loaded; it should have been refused:\n"
        f"{run_outcome.tatolabd_stderr_text_during_the_run[-4000:]}"
    )
    return "\n".join(diagnostic["words"] for diagnostic in diagnostics)


def loaded_with(run_outcome: ProjectRunWithNoVulkanDriverOutcome) -> int:
    """How many of the project's nodes a load that succeeded loaded; fails if it was refused."""
    assert run_outcome.loaded, (
        f"the graph was refused: {run_outcome.failed_or_refused_because}\n"
        f"{run_outcome.tatolabd_stderr_text_during_the_run[-4000:]}"
    )
    assert run_outcome.loaded_node_count is not None, run_outcome.tatolabd_stderr_text_during_the_run
    return run_outcome.loaded_node_count


# ---- built-in types ---------------------------------------------------------


def test_a_graph_naming_every_compiled_built_in_by_its_type_with_no_config_loads(
    run_project_on_tatolabd_with_no_vulkan_driver: RunProjectOnTatolabdWithNoVulkanDriver,
):
    run_outcome = run_project_on_tatolabd_with_no_vulkan_driver(
        {
            "comp": "every-built-in",
            "nodes": [
                {
                    "name": built_in_node_class.__name__,
                    "type": built_in_node_class.type,
                    "config": {},
                }
                for built_in_node_class in EVERY_BUILT_IN_NODE_CLASS
            ],
        }
    )

    assert loaded_with(run_outcome) == len(EVERY_BUILT_IN_NODE_CLASS)


# ---- loading ----------------------------------------------------------------


def test_a_loaded_graphs_nodes_are_in_the_runtimes_graph(
    run_project_on_tatolabd_with_no_vulkan_driver: RunProjectOnTatolabdWithNoVulkanDriver,
):
    graph = pattern_to_encoder_graph()
    run_outcome = run_project_on_tatolabd_with_no_vulkan_driver(graph)

    assert loaded_with(run_outcome) == 2
    assert run_outcome.loaded_project_id == project_id_of_a_hand_written_graph(
        graph, project_directory=run_outcome.tatolab_run.working_directory
    )


def test_the_deepest_map_a_graph_document_reads_on_a_node_loads(
    run_project_on_tatolabd_with_no_vulkan_driver: RunProjectOnTatolabdWithNoVulkanDriver,
):
    run_outcome = run_project_on_tatolabd_with_no_vulkan_driver(
        a_value_sink_whose_studio_map_nests(CONTAINERS_A_NODES_MAP_NESTS_AT_MOST_COUNTING_ITSELF)
    )

    assert loaded_with(run_outcome) == 1


def test_a_map_one_container_deeper_than_a_graph_document_reads_is_refused_by_load(
    run_project_on_tatolabd_with_no_vulkan_driver: RunProjectOnTatolabdWithNoVulkanDriver,
):
    run_outcome = run_project_on_tatolabd_with_no_vulkan_driver(
        a_value_sink_whose_studio_map_nests(CONTAINERS_A_NODES_MAP_NESTS_AT_MOST_COUNTING_ITSELF + 1)
    )

    refusal = refused_naming(run_outcome)
    assert "graph document" in refusal
    assert GRAPH_DOCUMENT_NESTED_PAST_THE_MAXIMUM in refusal


@pytest.mark.parametrize("not_a_number", ["NaN", "Infinity"], ids=["nan", "infinity"])
def test_nan_and_infinity_in_a_compiled_graph_are_refused_as_not_json(
    run_project_on_tatolabd_with_no_vulkan_driver: RunProjectOnTatolabdWithNoVulkanDriver,
    not_a_number: str,
):
    """JSON carries neither, so a graph document holding one is not one; the
    builder refuses both before a document is written."""
    run_outcome = run_project_on_tatolabd_with_no_vulkan_driver(
        '{"nodes": [{"name": "valuesink", "type": "%s", "input_values": {"value": %s}}]}'
        % (VALUE_SINK_TYPE, not_a_number)
    )

    refusal = refused_naming(run_outcome)
    assert A_GRAPH_DOCUMENT_THAT_DOES_NOT_PARSE in refusal
    assert "expected value" in refusal


def test_a_compiled_graph_that_is_a_list_rather_than_a_graph_is_refused_naming_it(
    run_project_on_tatolabd_with_no_vulkan_driver: RunProjectOnTatolabdWithNoVulkanDriver,
):
    refusal = refused_naming(run_project_on_tatolabd_with_no_vulkan_driver('[{"name": "x", "type": "y"}]'))

    assert "names no comp asset" in refusal


def test_a_lone_surrogate_escape_in_a_compiled_graph_is_refused_naming_it(
    run_project_on_tatolabd_with_no_vulkan_driver: RunProjectOnTatolabdWithNoVulkanDriver,
):
    run_outcome = run_project_on_tatolabd_with_no_vulkan_driver(
        '{"nodes": [{"name": "valuesink", "type": "%s", '
        '"input_values": {"title": "\\udc80"}}]}' % VALUE_SINK_TYPE
    )

    refusal = refused_naming(run_outcome)
    assert A_GRAPH_DOCUMENT_THAT_DOES_NOT_PARSE in refusal
    assert "lone leading surrogate" in refusal


def test_an_integer_wider_than_64_bits_in_a_compiled_graph_is_refused_naming_it(
    run_project_on_tatolabd_with_no_vulkan_driver: RunProjectOnTatolabdWithNoVulkanDriver,
):
    """The builder refuses one before a document is written; a graph document
    written any other way must not reach a node carrying a different number."""
    run_outcome = run_project_on_tatolabd_with_no_vulkan_driver(
        '{"nodes": [{"name": "valuesink", "type": "%s", "input_values": {"value": %d}}]}'
        % (VALUE_SINK_TYPE, 2**64)
    )

    refusal = refused_naming(run_outcome)
    assert str(2**64) in refusal


def test_a_python_node_type_the_process_never_imported_loads_by_describing_it(
    run_project_on_tatolabd_with_no_vulkan_driver: RunProjectOnTatolabdWithNoVulkanDriver,
):
    assert DESCRIBED_NODE_MODULE not in sys.modules, "nothing in this process may import it"

    run_outcome = run_project_on_tatolabd_with_no_vulkan_driver(
        {
            "comp": "relayed",
            "nodes": [
                {"name": "testpatternsource", "type": TEST_PATTERN_MODULE_TYPE, "config": {}},
                {"name": "loadedframerelay", "type": DESCRIBED_NODE_TYPE, "config": {}},
                {"name": "h264encoder", "type": H264_ENCODER_MODULE_TYPE, "config": {}},
            ],
            "links": [
                {
                    "source": {"node": "testpatternsource", "port": "video"},
                    "target": {"node": "loadedframerelay", "port": "video_from_upstream"},
                },
                {
                    "source": {"node": "loadedframerelay", "port": "video_to_downstream"},
                    "target": {"node": "h264encoder", "port": "video"},
                },
            ],
        }
    )

    assert loaded_with(run_outcome) == 3
    assert DESCRIBED_NODE_MODULE not in sys.modules


def test_the_project_id_is_cast_from_its_project_and_never_from_a_comp_name(
    run_project_on_tatolabd_with_no_vulkan_driver: RunProjectOnTatolabdWithNoVulkanDriver,
):
    """The project is what runs, so its id is its own: a comp's name, here `Front Camera`, names
    the comp's graph document and never the id the project runs under."""
    graph = pattern_to_encoder_graph(comp_name="Front Camera")
    run_outcome = run_project_on_tatolabd_with_no_vulkan_driver(graph)

    assert loaded_with(run_outcome) == 2
    assert run_outcome.loaded_project_id == project_id_of_a_hand_written_graph(
        graph, project_directory=run_outcome.tatolab_run.working_directory
    )
    assert run_outcome.loaded_project_id is not None
    assert "-project-" in run_outcome.loaded_project_id
    assert "front-camera" not in run_outcome.loaded_project_id


@pytest.mark.skipif(sys.platform == "win32", reason="surrogate-escaped paths are POSIX's")
def test_a_project_directory_whose_name_is_not_utf8_is_refused_naming_it(
    run_project_on_tatolabd_with_no_vulkan_driver: RunProjectOnTatolabdWithNoVulkanDriver,
    tmp_path: Path,
):
    """`open_project` names its project directory in JSON, which carries UTF-8
    only, so `tatolab open` refuses a project it cannot name before the runtime
    is asked."""
    project_directory_not_utf8 = bytes(tmp_path) + b"/caf\xe9"
    try:
        os.mkdir(project_directory_not_utf8)
    except OSError as refused_name:
        if refused_name.errno != errno.EILSEQ:
            raise
        # APFS stores names as UTF-8 only, so no project there can carry one.
        pytest.skip("this filesystem refuses a file name that is not UTF-8")

    refusal = refused_naming(
        run_project_on_tatolabd_with_no_vulkan_driver(
            TatolabRunOfAProject(working_directory=Path(os.fsdecode(project_directory_not_utf8)))
        )
    )

    assert "the project directory" in refusal
    assert "caf" in refusal
    assert "is not UTF-8" in refusal


# ---- refusals ---------------------------------------------------------------


def test_an_empty_graph_loads_as_an_empty_comp(
    run_project_on_tatolabd_with_no_vulkan_driver: RunProjectOnTatolabdWithNoVulkanDriver,
):
    run_outcome = run_project_on_tatolabd_with_no_vulkan_driver(empty_graph())

    assert loaded_with(run_outcome) == 0


def test_a_graph_naming_no_comp_loads_as_the_main_comp_of_its_project(
    run_project_on_tatolabd_with_no_vulkan_driver: RunProjectOnTatolabdWithNoVulkanDriver,
):
    """A comp is named by its graph document's file name, so a graph may carry no `comp` of its
    own and loads as the project's `main` comp."""
    graph = pattern_to_encoder_graph()
    del graph["comp"]

    run_outcome = run_project_on_tatolabd_with_no_vulkan_driver(graph)

    assert loaded_with(run_outcome) == 2
    assert run_outcome.loaded_project_id == project_id_of_a_hand_written_graph(
        graph, project_directory=run_outcome.tatolab_run.working_directory
    )


def test_a_comp_name_casting_to_nothing_is_refused_naming_the_name(
    run_project_on_tatolabd_with_no_vulkan_driver: RunProjectOnTatolabdWithNoVulkanDriver,
):
    """A comp's name names its graph document and its place in the project, so one that casts
    to nothing, here `--`, is refused naming it."""
    refusal = refused_naming(
        run_project_on_tatolabd_with_no_vulkan_driver(pattern_to_encoder_graph(comp_name="--"))
    )

    assert "the name `--` casts to ``, which cannot name anything" in refusal


def test_a_graph_document_nested_far_past_the_maximum_is_refused_rather_than_crashing(
    run_project_on_tatolabd_with_no_vulkan_driver: RunProjectOnTatolabdWithNoVulkanDriver,
):
    nested_far_past_the_maximum = "[" * 100_000 + "]" * 100_000
    run_outcome = run_project_on_tatolabd_with_no_vulkan_driver(
        '{"nodes": [{"name": "valuesink", "type": "%s", '
        '"studio": {"nested": %s}}]}' % (VALUE_SINK_TYPE, nested_far_past_the_maximum)
    )

    refusal = refused_naming(run_outcome)
    assert "graph document" in refusal
    assert GRAPH_DOCUMENT_NESTED_PAST_THE_MAXIMUM in refusal


def test_a_setting_a_built_in_does_not_take_is_refused_at_load_naming_the_node_and_the_setting(
    run_project_on_tatolabd_with_no_vulkan_driver: RunProjectOnTatolabdWithNoVulkanDriver,
):
    refusal = refused_naming(
        run_project_on_tatolabd_with_no_vulkan_driver(
            {
                "comp": "pattern",
                "nodes": [
                    {
                        "name": "pattern",
                        "type": _built_in_nodes.TensorToAudio.type,
                        "config": {"channel_names": ["level"], "widht": 640},
                    }
                ],
            }
        )
    )

    assert "node `pattern/pattern`" in refusal
    assert "`tatolab.sdk:TensorToAudio`" in refusal
    assert "`widht`" in refusal


def test_a_graph_that_does_not_parse_is_refused_with_the_engines_text(
    run_project_on_tatolabd_with_no_vulkan_driver: RunProjectOnTatolabdWithNoVulkanDriver,
):
    refusal = refused_naming(
        run_project_on_tatolabd_with_no_vulkan_driver(
            {"comp": "unparsed", "nodes": [{"name": "nameless-type"}]}
        )
    )

    assert "the graph does not parse" in refusal


@pytest.mark.parametrize(
    ("unknown_type", "engine_refusal"),
    [
        ("tatolab.sdk:NoSuchNode", "has no node type"),
        (
            "no_such_module_for_runtime_load:NoSuchNode",
            "No module named 'no_such_module_for_runtime_load'",
        ),
        (f"{DESCRIBED_NODE_MODULE}:NoSuchNode", "has no attribute 'NoSuchNode'"),
    ],
    ids=["native-path", "python-path", "python-module-without-the-class"],
)
def test_a_graph_naming_an_unknown_type_is_refused(
    run_project_on_tatolabd_with_no_vulkan_driver: RunProjectOnTatolabdWithNoVulkanDriver,
    unknown_type: str,
    engine_refusal: str,
):
    refusal = refused_naming(
        run_project_on_tatolabd_with_no_vulkan_driver(
            {"comp": "unknown", "nodes": [{"name": "unknown", "type": unknown_type, "config": {}}]}
        )
    )

    assert engine_refusal in refusal
    assert unknown_type in refusal


# ---- links: a port no node has, and an end naming a project or a machine -----


def test_a_link_from_a_port_its_node_lacks_is_set_aside_by_load_naming_the_port(
    run_project_on_tatolabd_with_no_vulkan_driver: RunProjectOnTatolabdWithNoVulkanDriver,
):
    """A saved graph's link its validation refuses is held as drawn and never wired: the comp
    loads both nodes and plays without it, and its graph shows the link failed, naming the port."""
    run_outcome = run_project_on_tatolabd_with_no_vulkan_driver(
        pattern_linked_from_a_port_it_lacks_into_an_encoder
    )

    assert loaded_with(run_outcome) == 2
    (comp_graph_document,) = (run_outcome.tatolab_run.working_directory / "comps").glob(
        "*.comp.json"
    )
    comp_asset = comp_asset_held_at(comp_graph_document)
    assert comp_asset is not None
    served_graph = run_outcome.graphs_of_the_comps_it_took_in[comp_asset]
    links_from_the_port = [
        link for link in served_graph["links"] if link["source"]["port"] == "no_such_port"
    ]
    assert len(links_from_the_port) == 1, served_graph["links"]
    assert links_from_the_port[0]["state"] == "error", links_from_the_port[0]
    assert "`no_such_port`" in (links_from_the_port[0].get("error_reason") or ""), links_from_the_port[0]


@pytest.mark.parametrize("end", ["source", "target"])
@pytest.mark.parametrize(
    ("keys_naming_a_port_outside_the_project", "what_the_refusal_names"),
    [
        ({"machine": "studio-display"}, "names the machine `studio-display`"),
        ({"stream": "camera-rig"}, "names the stream `camera-rig`"),
        (
            {"machine": "studio-display", "stream": "camera-rig"},
            "names the machine `studio-display` and the stream `camera-rig`",
        ),
    ],
    ids=["machine", "stream", "machine-and-stream"],
)
def test_a_link_end_naming_a_project_or_a_machine_is_refused_by_load_naming_the_track_receive(
    run_project_on_tatolabd_with_no_vulkan_driver: RunProjectOnTatolabdWithNoVulkanDriver,
    end: str,
    keys_naming_a_port_outside_the_project: "dict[str, str]",
    what_the_refusal_names: str,
):
    """A link's ends are both in the project that loads it, so an end naming a
    project or a machine is refused naming how a project reads a port outside it."""
    graph = pattern_to_encoder_graph()
    graph["links"][0][end].update(keys_naming_a_port_outside_the_project)

    refusal = refused_naming(run_project_on_tatolabd_with_no_vulkan_driver(graph))

    assert f"the {end} end of the link" in refusal, refusal
    assert what_the_refusal_names in refusal, refusal
    assert (
        "a link's ends are both in this comp; read another project's track at a relay, on "
        "this machine or another, through a `MoqTrackReceive` node"
    ) in refusal, refusal


# ---- an interrupt during a load's describe ------------------------------------


def test_a_ctrl_c_during_a_loads_describe_ends_tatolabd_at_once(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]",
    held_node_module: NodeModuleWhoseDescribeHoldsTheLoad,
    tmp_path: Path,
):
    """The describe leads its own process group, so a terminal's Ctrl-C reaches
    only `tatolabd`; the load still has to give it up rather than wait the
    describe's bound out, and a project never started is a clean exit."""
    tatolabd = start_tatolabd_running_project(
        {
            "comp": "held",
            "nodes": [{"name": "held", "type": f"{held_node_module.name}:LoadedFrameRelay", "config": {}}],
        },
        project_directory=held_node_module.project_directory,
        extra_environment=environment_reaching_no_vulkan_driver(tmp_path),
    )
    assert held_node_module.wait_until_the_load_reaches_the_import(), (
        f"the load never reached the describe:\n{tatolabd.recent_stderr()}"
    )
    interrupted_at = time.monotonic()
    tatolabd.send_signal(signal.SIGINT)
    exit_status = tatolabd.await_exit(timeout=15)
    interrupt_honored_within_seconds = time.monotonic() - interrupted_at

    assert exit_status == 0, tatolabd.recent_stderr()
    assert COMP_NEVER_STARTED_LOG_LINE_FRAGMENT in tatolabd.stderr_text, tatolabd.recent_stderr()
    assert interrupt_honored_within_seconds < HELD_DESCRIBE_DEADLINE_SECONDS / 2
    (project_run,) = tatolabd.project_runs
    assert project_run.queued_action()


# ---- fragments ----------------------------------------------------------------


def test_a_fragment_inside_a_fragment_loads_as_the_nodes_it_holds(
    run_project_on_tatolabd_with_no_vulkan_driver: RunProjectOnTatolabdWithNoVulkanDriver,
):
    run_outcome = run_project_on_tatolabd_with_no_vulkan_driver(
        pattern_into_a_look_holding_a_fragment
    )

    assert loaded_with(run_outcome) == 2


def nodes_named(nodes: "list[dict[str, Any]]") -> "dict[str, dict[str, Any]]":
    """`nodes` by name."""
    return {node["name"]: node for node in nodes}


@pytest.mark.requires_gpu
def test_graph_renders_a_fragment_inside_a_fragment_as_a_container_inside_its_container(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]",
):
    tatolabd = start_tatolabd_running_project(pattern_into_a_look_holding_a_fragment)
    project_id = tatolabd.project_runs[-1].await_loaded()["project_id"]
    local_api = tatolabd.local_api_client()
    served_graph = local_api.await_every_node_running(
        project=project_id, expected_node_names=["pattern", "look/soft/sink"]
    )
    tatolabd.interrupt()
    tatolabd.await_clean_exit()

    top_level = nodes_named(served_graph["nodes"])
    assert list(top_level) == ["pattern", "look"], list(top_level)
    look = top_level["look"]
    assert look["kind"] == "fragment", look
    assert look["type"] == "graph_fragment_comps:look", look
    assert [port["name"] for port in look["ports"]["inputs"]] == ["video"], look["ports"]
    look_holds = nodes_named(look["fragment"]["nodes"])
    assert list(look_holds) == ["graphinput", "soft"], list(look_holds)
    soft = look_holds["soft"]
    assert soft["kind"] == "fragment", soft
    soft_holds = nodes_named(soft["fragment"]["nodes"])
    assert list(soft_holds) == ["graphinput", "sink"], list(soft_holds)
    assert soft_holds["sink"]["components"]["state"] == "Running", soft_holds["sink"]
    served_link_ends = [
        (link["source"]["node"], link["source"]["port"], link["target"]["node"], link["target"]["port"])
        for link in served_graph["links"]
    ]
    assert served_link_ends == [("pattern", "video", "look", "video")], served_link_ends


# ---- a loaded project, run and read back by name -----------------------------


@pytest.mark.requires_gpu
def test_a_loaded_projects_nodes_and_link_are_served_by_name_over_its_local_api(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]",
):
    tatolabd = start_tatolabd_running_project(named_pattern_into_a_named_sink)
    project_id = tatolabd.project_runs[-1].await_loaded()["project_id"]
    local_api = tatolabd.local_api_client()
    local_api.await_every_node_running(
        project=project_id, expected_node_names=["loaded-pattern", "loaded-sink"]
    )
    served_graph = local_api.graph(project_id)
    machine_wide_graph = local_api.graph()
    tatolabd.interrupt()
    tatolabd.await_clean_exit()

    assert served_graph["project_id"] == project_id_of_a_one_comp_project(
        tatolabd.project_runs[-1].working_directory, named_pattern_into_a_named_sink
    )
    assert served_graph["machine"], served_graph
    assert served_graph["machine"] == machine_wide_graph["machine"], machine_wide_graph
    served_node_names = [served_node["name"] for served_node in served_graph["nodes"]]
    assert "loaded-pattern" in served_node_names, served_node_names
    assert "loaded-sink" in served_node_names, served_node_names
    served_link_ends = [
        (
            served_link["source"]["node"],
            served_link["source"]["port"],
            served_link["target"]["node"],
            served_link["target"]["port"],
        )
        for served_link in served_graph["links"]
    ]
    assert (
        "loaded-pattern",
        "video",
        "loaded-sink",
        "video_from_upstream",
    ) in served_link_ends, served_link_ends
