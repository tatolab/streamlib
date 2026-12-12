# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A `@graph_generator` placed by another one is stored inside its graph as a fragment."""

from __future__ import annotations

from typing import Any

import pytest

from comp_graph_builder_nodes import BrightnessReader, FrameInverter
from tatolab.sdk import (
    GraphFragmentReference,
    GraphInput,
    GraphOutput,
    CompBuilder,
    graph_generator,
    run_graph_generator,
)
from tatolab.sdk._comp_graph_builder import place_graph_generator

FRAME_INVERTER_TYPE = "comp_graph_builder_nodes:FrameInverter"
BRIGHTNESS_READER_TYPE = "comp_graph_builder_nodes:BrightnessReader"
GRAPH_INPUT_TYPE = "tatolab.sdk:GraphInput"
GRAPH_OUTPUT_TYPE = "tatolab.sdk:GraphOutput"
CAMERA_NAMES = ["front", "back"]


@graph_generator
def invert_twice(comp_builder: CompBuilder, strength: int = 4) -> None:
    """Two inverters between one Input and one Output."""
    source = comp_builder.add(GraphInput, input_values={"port": "video"})
    first = comp_builder.add(FrameInverter, name="first", input_values={"strength": strength})
    second = comp_builder.add(FrameInverter, name="second")
    comp_builder.connect(source.output("value"), first.input("video_from_upstream"))
    comp_builder.connect(
        first.output("video_to_downstream"), second.input("video_from_upstream")
    )
    sink = comp_builder.add(GraphOutput, input_values={"port": "video"})
    comp_builder.connect(second.output("video_to_downstream"), sink.input("value"))


@graph_generator
def look(comp_builder: CompBuilder) -> None:
    source = comp_builder.add(GraphInput, input_values={"port": "video"})
    soft = comp_builder.add(invert_twice, name="soft", strength=8)
    comp_builder.connect(source.output("value"), soft.input("video"))
    sink = comp_builder.add(GraphOutput, input_values={"port": "video"})
    comp_builder.connect(soft.output("video"), sink.input("value"))


def place_one_look_per_camera(comp_builder: CompBuilder, camera_names: list[str]) -> None:
    for camera_name in camera_names:
        placed = comp_builder.add(look, name=f"{camera_name}-look")
        reader = comp_builder.add(BrightnessReader, name=f"{camera_name}-reader")
        comp_builder.connect(placed.output("video"), reader.input("video_from_upstream"))


@graph_generator
def front_rig(comp_builder: CompBuilder) -> None:
    place_one_look_per_camera(comp_builder, CAMERA_NAMES[:1])


@graph_generator
def back_rig(comp_builder: CompBuilder) -> None:
    place_one_look_per_camera(comp_builder, CAMERA_NAMES[1:])


@graph_generator
def places_its_caller(comp_builder: CompBuilder) -> None:
    comp_builder.add(places_itself_through_another)


@graph_generator
def places_itself_through_another(comp_builder: CompBuilder) -> None:
    comp_builder.add(places_its_caller)


INVERT_TWICE_FRAGMENT: dict[str, Any] = {
    "nodes": [
        {"name": "graphinput", "type": GRAPH_INPUT_TYPE,
         "input_values": {"port": "video"}},
        {"name": "first", "type": FRAME_INVERTER_TYPE, "input_values": {"strength": 8}},
        {"name": "second", "type": FRAME_INVERTER_TYPE, "input_values": {}},
        {"name": "graphoutput", "type": GRAPH_OUTPUT_TYPE,
         "input_values": {"port": "video"}},
    ],
    "links": [
        {"source": {"node": "graphinput", "port": "value"},
         "target": {"node": "first", "port": "video_from_upstream"}},
        {"source": {"node": "first", "port": "video_to_downstream"},
         "target": {"node": "second", "port": "video_from_upstream"}},
        {"source": {"node": "second", "port": "video_to_downstream"},
         "target": {"node": "graphoutput", "port": "value"}},
    ],
    "settings": [
        {"name": "strength", "description": "",
         "pin_declaration": {"pin_type": {"kind": "is", "pin_type": {"type": "integer"}},
                             "flow": "value"},
         "input_mode": {"mode": "handed_to_its_node"},
         "pin_default": 4},
    ],
}


def look_placed_as(name: str) -> dict[str, Any]:
    return {
        "name": name,
        "type": "test_graph_generator_fragments:look",
        "input_values": {},
        "fragment": {
            "nodes": [
                {"name": "graphinput", "type": GRAPH_INPUT_TYPE,
                 "input_values": {"port": "video"}},
                {"name": "soft", "type": "test_graph_generator_fragments:invert_twice",
                 "input_values": {"strength": 8}, "fragment": INVERT_TWICE_FRAGMENT},
                {"name": "graphoutput", "type": GRAPH_OUTPUT_TYPE,
                 "input_values": {"port": "video"}},
            ],
            "links": [
                {"source": {"node": "graphinput", "port": "value"},
                 "target": {"node": "soft", "port": "video"}},
                {"source": {"node": "soft", "port": "video"},
                 "target": {"node": "graphoutput", "port": "value"}},
            ],
        },
    }


def test_a_generator_looping_over_a_list_places_one_fragment_in_each_stream() -> None:
    for rig, camera_name in [(front_rig, "front"), (back_rig, "back")]:
        assert run_graph_generator(rig)["nodes"] == [
            look_placed_as(f"{camera_name}-look"),
            {"name": f"{camera_name}-reader", "type": BRIGHTNESS_READER_TYPE, "input_values": {}},
        ]
        assert run_graph_generator(rig)["links"] == [
            {"source": {"node": f"{camera_name}-look", "port": "video"},
             "target": {"node": f"{camera_name}-reader", "port": "video_from_upstream"}},
        ]


def test_a_placed_generator_answers_its_interface_ports() -> None:
    comp_builder = CompBuilder("rig")
    placed = comp_builder.add(invert_twice)

    assert isinstance(placed, GraphFragmentReference)
    assert placed.name == "invert_twice"
    assert (placed.input_port_names, placed.output_port_names) == (("video",), ("video",))


def test_a_port_the_fragment_does_not_declare_is_refused_naming_those_it_does() -> None:
    placed = CompBuilder("rig").add(invert_twice)

    with pytest.raises(ValueError) as refusal:
        placed.input("audio")

    assert str(refusal.value) == (
        "fragment `invert_twice` declares no Input `audio`; its graph generator's Inputs "
        "are: `video`"
    )


def test_a_generator_that_places_itself_is_refused_naming_the_chain() -> None:
    with pytest.raises(ValueError) as refusal:
        run_graph_generator(places_its_caller)

    assert str(refusal.value).startswith(
        "graph generator `test_graph_generator_fragments:places_its_caller` places itself: "
        "places_its_caller → places_itself_through_another → places_its_caller."
    )


def test_a_comp_names_no_clock_since_its_project_names_the_one_every_comp_runs_on() -> None:
    assert not hasattr(CompBuilder, "run_on_clock")
    assert set(run_graph_generator(invert_twice)) == {"nodes", "links"}


def test_an_input_the_generator_does_not_promote_is_refused_naming_those_it_does() -> None:
    with pytest.raises(TypeError) as refusal:
        CompBuilder("rig").add(invert_twice, radius=3)

    assert str(refusal.value) == (
        "graph generator `test_graph_generator_fragments:invert_twice`: it promotes no "
        "`radius`. The inputs it promotes are: `strength`"
    )


def test_a_node_class_given_promoted_inputs_is_refused_naming_input_values() -> None:
    with pytest.raises(TypeError, match=r"pass its values as `input_values=\{\.\.\.\}`"):
        CompBuilder("rig").add(FrameInverter, strength=3)  # pyright: ignore[reportArgumentType]


def test_a_generator_given_input_values_is_refused_naming_keyword_inputs() -> None:
    with pytest.raises(TypeError, match="takes its promoted inputs as keyword arguments"):
        CompBuilder("rig").add(invert_twice, input_values={"strength": 3})  # pyright: ignore[reportCallIssue, reportArgumentType]


def test_a_fragment_nested_deeper_than_a_graph_document_reads_is_refused_naming_it() -> None:
    namespace: dict[str, Any] = {"__name__": "deep_rig", "graph_generator": graph_generator}
    generator_count = 45
    for index in range(generator_count):
        places_the_next = (
            f"    comp_builder.add(level_{index + 1}, name='l{index + 1}')\n"
            if index + 1 < generator_count
            else "    pass\n"
        )
        exec(
            f"@graph_generator\ndef level_{index}(comp_builder):\n{places_the_next}",
            namespace,
        )

    with pytest.raises(ValueError) as refusal:
        run_graph_generator(namespace["level_0"])

    message = str(refusal.value)
    assert message.startswith("fragment `l1/l2/l3/")
    assert "containers deep from the graph's root, and a graph document nests at most 126" in (
        message
    )


@pytest.mark.parametrize("reserved_setting", ["name", "input_values"])
def test_a_generator_promoting_a_keyword_add_takes_itself_is_refused(
    reserved_setting: str,
) -> None:
    namespace: dict[str, Any] = {"__name__": "rig_streams"}
    exec(f"def main(comp_builder, {reserved_setting}=None):\n    pass\n", namespace)

    with pytest.raises(TypeError) as refusal:
        graph_generator(namespace["main"])

    assert f"promotes `{reserved_setting}`, which `comp_builder.add` takes itself" in str(
        refusal.value
    )


@graph_generator
def invert_twice_grouped(comp_builder: CompBuilder) -> None:
    first = comp_builder.add(FrameInverter, name="first")
    second = comp_builder.add(FrameInverter, name="second")
    comp_builder.connect(
        first.output("video_to_downstream"), second.input("video_from_upstream")
    )
    comp_builder.group(
        "invert", [first, second], description="inverts twice", color="#f97316"
    )


@graph_generator
def groups_a_node_twice(comp_builder: CompBuilder) -> None:
    first = comp_builder.add(FrameInverter, name="first")
    comp_builder.group("invert", [first])
    comp_builder.group("again", [first])


def test_a_generator_groups_nodes_of_its_fragment_by_name_under_a_title() -> None:
    placed = place_graph_generator(invert_twice_grouped)

    assert placed["fragment"]["groups"] == [
        {
            "title": "invert",
            "description": "inverts twice",
            "color": "#f97316",
            "nodes": ["first", "second"],
        }
    ]


def test_a_node_grouped_twice_is_refused_naming_the_group_it_belongs_to() -> None:
    with pytest.raises(ValueError) as refusal:
        place_graph_generator(groups_a_node_twice)

    assert str(refusal.value) == (
        "node `first` already belongs to group 'invert' of fragment `groups_a_node_twice`; "
        "a node belongs to one group"
    )


def test_a_comp_groups_no_node_of_its_own() -> None:
    with pytest.raises(ValueError, match="a comp's own groups are made with `add_group`"):
        run_graph_generator(invert_twice_grouped)


def test_a_member_named_on_a_fragment_s_port_is_refused_naming_the_port() -> None:
    soft = CompBuilder("rig").add(invert_twice, name="soft")

    with pytest.raises(
        ValueError,
        match=r"fragment `soft`'s Output `video` is wired whole, and is named member `level`",
    ):
        soft.output("video", member="level")
    with pytest.raises(ValueError, match=r"fragment `soft`'s Input `video` is wired whole"):
        soft.input("video", member="level")
