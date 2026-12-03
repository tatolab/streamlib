# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`Label("…")` beside a port's `Description` sets what a person calls the port, on a function node, a node function's inputs, pins and pin group elements, and in the node types read from source; a port with none states none."""

from __future__ import annotations

from dataclasses import dataclass
from typing import Annotated, Any, NamedTuple

import pytest

from tatolab.stream import (
    Description,
    Input,
    InputPin,
    Label,
    NodeDeclarationRefusal,
    OutputPin,
    PinGroup,
    Texture,
    node,
)
from tatolab.stream._description import PortWords, port_words_and_annotation_without_them
from tatolab.stream._node_declaration import (
    NODE_DECLARATION_INPUT_PORTS_STAMP,
    NODE_DECLARATION_OUTPUT_PORTS_STAMP,
    NODE_DECLARATION_PIN_GROUPS_STAMP,
)
from tatolab.stream._node_type_source_reader import (
    read_node_types_and_graph_generators_from_module_sources,
)


def labels_of(ports: "list[dict[str, Any]]") -> "dict[str, str | None]":
    return {port["name"]: port.get("label") for port in ports}


class Bounds(NamedTuple):
    low: Annotated[float, Label("Lower bound")]
    high: float


@node
def bounds_of(
    x: Annotated[float, Description("The value."), Label("Value in")] = 0.0,
    spread_of_the_band: Annotated[float | None, Label("Spread")] = None,
    plain: float = 0.0,
) -> Bounds:
    return Bounds(low=x, high=x)


@node
def scaled(x: float = 0.0) -> Annotated[float, Label("Scaled value")]:
    return x


def test_a_function_nodes_inputs_and_outputs_carry_the_labels_their_author_sets():
    assert labels_of(getattr(bounds_of, NODE_DECLARATION_INPUT_PORTS_STAMP)) == {
        "x": "Value in",
        "spread_of_the_band": "Spread",
        "plain": None,
    }
    assert getattr(bounds_of, NODE_DECLARATION_INPUT_PORTS_STAMP)[0]["description"] == "The value."
    assert labels_of(getattr(bounds_of, NODE_DECLARATION_OUTPUT_PORTS_STAMP)) == {"low": "Lower bound", "high": None}
    assert labels_of(getattr(scaled, NODE_DECLARATION_OUTPUT_PORTS_STAMP)) == {"result": "Scaled value"}


@dataclass(frozen=True, slots=True)
class Layer:
    picture: InputPin[Annotated[Texture, Label("Layer picture")]]
    opacity: Annotated[float, Label("Layer opacity")] = 1.0


@node(execution="reactive")
def Stack(
    *,
    output_pool_rotation_depth: Annotated[Input[int], Label("Rotation depth")] = Input(4),
    video_in: Annotated[InputPin[Texture], Description("The pictures."), Label("Picture")],
    layers: PinGroup[Layer],
    halftone_frame_to_downstream: OutputPin[Annotated[Texture, Label("Halftone picture")]],
    result: OutputPin[Texture],
) -> None:
    return None


def test_a_node_functions_inputs_pins_and_pin_group_elements_carry_their_labels():
    assert labels_of(getattr(Stack, NODE_DECLARATION_INPUT_PORTS_STAMP)) == {
        "output_pool_rotation_depth": "Rotation depth",
        "video_in": "Picture",
    }
    assert labels_of(getattr(Stack, NODE_DECLARATION_OUTPUT_PORTS_STAMP)) == {
        "halftone_frame_to_downstream": "Halftone picture",
        "result": None,
    }
    (layers,) = getattr(Stack, NODE_DECLARATION_PIN_GROUPS_STAMP)
    assert labels_of(layers["inputs"]) == {"picture": "Layer picture", "opacity": "Layer opacity"}


def test_a_label_on_a_pin_group_is_refused_by_name():
    with pytest.raises(NodeDeclarationRefusal, match="pin group `layers` carries a `Label`"):

        @node(execution="reactive")
        def Labelled(*, layers: Annotated[PinGroup[Layer], Label("Layers")]) -> None:  # pyright: ignore[reportUnusedFunction]
            return None


@pytest.mark.parametrize("words", ["", "   "])
def test_a_label_of_no_words_is_refused(words: str):
    with pytest.raises(ValueError, match="got none"):
        Label(words)


def test_a_label_that_is_not_a_string_is_refused():
    with pytest.raises(TypeError, match="as a str"):
        Label(3)  # pyright: ignore[reportArgumentType]


def test_two_labels_on_one_port_are_refused():
    with pytest.raises(TypeError, match="input `x` carries 2 `Label`s"):
        port_words_and_annotation_without_them(Annotated[float, Label("A"), Label("B")], "input `x`")


def test_a_ports_words_come_off_its_annotation_and_leave_the_rest():
    words, annotation = port_words_and_annotation_without_them(
        Annotated[int, Description("Frames kept."), Label("Rotation depth"), "kept"], "input `depth`"
    )
    assert words == PortWords("Frames kept.", "Rotation depth")
    assert annotation == Annotated[int, "kept"]
    assert words.on_a_port() == {"description": "Frames kept.", "label": "Rotation depth"}
    assert PortWords(None, None).on_a_port() == {"description": ""}


def test_the_node_types_read_from_source_carry_each_ports_label():
    module_source = "\n".join(
        [
            "from typing import Annotated",
            "from tatolab.stream import Description, Input, InputPin, Label, OutputPin, Texture, node",
            "",
            "@node(execution='reactive')",
            "def Halftone(",
            "    *,",
            "    cell_size: Input[Annotated[int, Description('Pixels across one cell.'), Label('Cell size in pixels')]] = Input(8),",
            "    camera_frame_from_upstream: InputPin[Annotated[Texture, Label('Camera picture')]],",
            "    plain: InputPin[Texture],",
            "    halftone_frame_to_downstream: OutputPin[Annotated[Texture, Label('Halftone picture')]],",
            ") -> None: ...",
            'raise RuntimeError("this module ran")',
        ]
    )

    read = read_node_types_and_graph_generators_from_module_sources(
        [("nodes.halftone", "nodes/halftone.py", module_source)]
    )

    (halftone,) = read["node_types"]
    assert labels_of(halftone["inputs"]) == {
        "cell_size": "Cell size in pixels",
        "camera_frame_from_upstream": "Camera picture",
        "plain": None,
    }
    assert halftone["inputs"][0]["description"] == "Pixels across one cell."
    assert labels_of(halftone["outputs"]) == {"halftone_frame_to_downstream": "Halftone picture"}
