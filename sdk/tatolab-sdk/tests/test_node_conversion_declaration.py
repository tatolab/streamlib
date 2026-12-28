# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`@node.meta(conversion=True)` states that a node converts the pin type of its one input that takes a wire into that of its one output, and every other shape is refused at decoration."""

from __future__ import annotations

import re
from collections import UserList
from dataclasses import dataclass
from typing import Annotated, Any, TypeVar, get_type_hints

import pytest

from tatolab.sdk import (
    EncodedVideo,
    Input,
    Texture,
    InputPin,
    NodeDeclarationRefusal,
    OutputPin,
    PinGroup,
    Tensor,
    node,
)
from tatolab.sdk._node_declaration import (
    NODE_DECLARATION_CONVERSION_STAMP,
    NODE_DECLARATION_DECLARED_BY_STAMP,
    NodeDeclarationDecorator,
)


def _slang_passing_the_image_on(function_name: str) -> str:
    return f"float4 {function_name}(ImageInput image) {{ return image.pixel; }}"


@node.meta(description="Encodes pictures as H.264.", conversion=True)
@node(execution="manual")
def H264EncoderStatingItsMetaAbove(
    *,
    bitrate_bps: Input[int] = Input(4_000_000),
    video: InputPin[Texture],
    encoded_video: OutputPin[EncodedVideo],
) -> None:
    return None


@node(execution="manual")
@node.meta(conversion=True)
def H264EncoderStatingItsMetaBelow(
    *,
    bitrate_bps: Input[int] = Input(4_000_000),
    video: InputPin[Texture],
    encoded_video: OutputPin[EncodedVideo],
) -> None:
    return None


@node.meta(conversion=True)
@node
def level_as_text_stating_its_meta_above(level: float = 0.0) -> str:
    return f"{level:.2f}"


@node
@node.meta(conversion=True)
def level_as_text_stating_its_meta_below(level: float = 0.0) -> str:
    return f"{level:.2f}"


@node.meta(conversion=True)
@node.shader(_slang_passing_the_image_on("picture_passed_on_stating_its_meta_above"))
def picture_passed_on_stating_its_meta_above(image: Texture) -> Texture: ...


@node.shader(_slang_passing_the_image_on("picture_passed_on_stating_its_meta_below"))
@node.meta(conversion=True)
def picture_passed_on_stating_its_meta_below(image: Texture) -> Texture: ...


# Mental-revert: count a node function's value inputs as inputs it converts, and this is refused
# at import for its three inputs that take a wire.
@node.meta(conversion=True)
@node(execution="manual")
def H264EncoderAsOneFunction(
    *,
    bitrate_bps: Input[int] = Input(4_000_000),
    video: InputPin[Texture],
    fps: Input[int] = Input(60),
    encoded_video: OutputPin[EncodedVideo],
) -> None: ...


@node
def level_doubled(level: float = 0.0) -> float:
    return level * 2.0


# Functions a test declares, each at module scope as a function node must be.


def LevelAsText(level: float = 0.0, places: int = 2) -> str:
    return f"{level:.{places}f}"


def Brighten(image: Texture, amount: float = 0.0) -> Texture: ...


def LevelOfAnyType(level: object) -> float:
    return 0.0


def LevelOfAnIntegerOrAFloat(level: int | float) -> str:
    return str(level)


_Passed = TypeVar("_Passed", int, float)


def PassedOn(value: _Passed) -> _Passed:
    return value


@pytest.mark.parametrize(
    "declared",
    [
        H264EncoderStatingItsMetaAbove,
        H264EncoderStatingItsMetaBelow,
        level_as_text_stating_its_meta_above,
        level_as_text_stating_its_meta_below,
        picture_passed_on_stating_its_meta_above,
        picture_passed_on_stating_its_meta_below,
        H264EncoderAsOneFunction,
    ],
)
def test_a_class_function_or_shader_stating_a_conversion_is_stamped_as_one(declared: Any):
    assert getattr(declared, NODE_DECLARATION_CONVERSION_STAMP) is True


def test_a_node_that_states_no_conversion_is_stamped_as_none():
    assert getattr(level_doubled, NODE_DECLARATION_CONVERSION_STAMP) is False


def test_a_conversion_keeps_its_category_and_description_beside_it():
    assert H264EncoderStatingItsMetaAbove.__tatolab_node_description__ == (  # pyright: ignore[reportAttributeAccessIssue]
        "Encodes pictures as H.264."
    )


def test_the_outputs_a_pair_converts_into_may_be_any_sequence():
    stamped = node.meta(conversion={"detections": UserList(["positions", "sizes"])})
    assert callable(stamped)
    assert "conversion" in get_type_hints(NodeDeclarationDecorator.meta)


@pytest.mark.parametrize("not_true", [False, 1, "yes"])
def test_conversion_takes_only_true_or_pins(not_true: object):
    with pytest.raises(TypeError, match="takes `conversion` as `True` or as"):
        node.meta(conversion=not_true)  # type: ignore[arg-type]


def test_a_node_function_with_two_streams_in_is_refused():
    with pytest.raises(NodeDeclarationRefusal, match="two inputs that take a wire, `video` and `overlay`"):

        @node.meta(conversion=True)
        @node(execution="manual")
        def Mixer(
            *,
            video: InputPin[Texture],
            overlay: InputPin[Texture],
            opacity: Input[float] = Input(1.0),
            result: OutputPin[Texture],
        ) -> None: ...


def test_a_value_input_beside_the_stream_is_not_counted():
    """Mental-revert: count a value input as an input taking a wire, and an encoder with a bitrate
    is no conversion."""
    assert getattr(H264EncoderStatingItsMetaAbove, NODE_DECLARATION_CONVERSION_STAMP) is True


@pytest.mark.parametrize(
    ("function", "pin", "typed"),
    [
        (LevelOfAnyType, "level", "any type"),
        (LevelOfAnIntegerOrAFloat, "level", "one of several types"),
        (PassedOn, "value", "one of several types"),
    ],
)
def test_a_conversion_whose_wired_input_states_no_one_pin_type_is_refused(
    function: Any, pin: str, typed: str
):
    with pytest.raises(NodeDeclarationRefusal) as refused:
        node.meta(conversion=True)(node(function))

    assert str(refused.value) == (
        f"`{function.__name__}` states a `conversion`, and its input `{pin}` takes {typed}, "
        f"and a conversion is judged by the one pin type each end states. To fix: type "
        f"`{pin}` by exactly one pin type, or leave `conversion` out."
    )
    assert refused.value.finding_code == "conversion_end_states_no_one_pin_type"
    assert refused.value.pin == pin


@pytest.mark.parametrize(
    ("declared", "declared_by"),
    [
        (H264EncoderStatingItsMetaAbove, "@node"),
        (level_as_text_stating_its_meta_above, "@node"),
        (picture_passed_on_stating_its_meta_above, "@node.shader"),
    ],
)
def test_each_kind_stamps_the_decorator_that_read_its_ports(declared: Any, declared_by: str):
    assert getattr(declared, NODE_DECLARATION_DECLARED_BY_STAMP) == declared_by


def test_a_node_function_with_two_streams_in_is_refused_keeping_one():
    with pytest.raises(NodeDeclarationRefusal, match="keep one input that takes a wire"):

        @node.meta(conversion=True)
        @node(execution="manual")
        def Mixer(
            *,
            video: InputPin[Texture],
            overlay: InputPin[Texture],
            result: OutputPin[Texture],
        ) -> None:
            return None


def test_a_function_with_two_inputs_is_refused_saying_each_takes_a_wire():
    with pytest.raises(NodeDeclarationRefusal) as refused:
        node.meta(conversion=True)(node(LevelAsText))

    assert str(refused.value) == (
        "`LevelAsText` states `conversion=True` and has two inputs that take a wire, `level` and "
        "`places`. To fix: drop `places`, as every input of a function node takes a wire, or "
        "write it as one function under `@node(...)`, whose value inputs beside its stream a "
        "conversion does not count, or leave `conversion=True` out."
    )


def test_a_shader_with_a_value_beside_its_picture_is_refused():
    shader = node.shader(
        "float4 Brighten(ImageInput image, float amount) { return image.pixel + amount; }"
    )
    with pytest.raises(NodeDeclarationRefusal, match="every input of a shader node takes a wire"):
        shader(node.meta(conversion=True)(Brighten))


def test_a_node_with_no_input_taking_a_wire_is_refused():
    with pytest.raises(NodeDeclarationRefusal, match="has no input that takes a wire"):

        @node.meta(conversion=True)
        @node(execution="continuous", interval_ms=33)
        def Bars(
            *,
            bars: OutputPin[Texture],
        ) -> None:
            return None


def test_a_node_with_two_outputs_is_refused_naming_them():
    with pytest.raises(NodeDeclarationRefusal) as refused:

        @node.meta(conversion=True)
        @node(execution="reactive")
        def Split(
            *,
            video: InputPin[Texture],
            left: OutputPin[Texture],
            right: OutputPin[Texture],
        ) -> None:
            return None

    assert str(refused.value) == (
        "`Split` states `conversion=True` and has two outputs, `left` and `right`. To fix: keep "
        "only the output it converts to, or leave `conversion=True` out."
    )
    assert refused.value.pin == "right"


@dataclass(frozen=True)
class Driven:
    picture: InputPin[Texture]
    name: str = ""


@node.meta(conversion={"detections": ["positions", "sizes"], "driven.picture": "positions"})
@node(execution="reactive")
def BoxesOfDetections(
    *,
    detections: InputPin[list[float]],
    driven: PinGroup[Driven],
    distance: Input[float] = Input(1.0),
    positions: OutputPin[Tensor],
    sizes: OutputPin[Tensor],
) -> None:
    return None


def test_a_node_of_more_pins_states_each_pair_it_converts_between():
    assert getattr(BoxesOfDetections, NODE_DECLARATION_CONVERSION_STAMP) == [
        {"input": "detections", "output": "positions"},
        {"input": "detections", "output": "sizes"},
        {"input": "driven.picture", "output": "positions"},
    ]


@pytest.mark.parametrize(
    "conversion, direction, pin",
    [
        ({"detection": "positions"}, "input", "detection"),
        ({"detections": "position"}, "output", "position"),
        ({"driven.pictures": "positions"}, "input", "driven.pictures"),
        ({"positions": "positions"}, "input", "positions"),
    ],
)
def test_a_pair_naming_a_pin_the_node_has_not_is_refused(
    conversion: "dict[str, str]", direction: str, pin: str
):
    with pytest.raises(NodeDeclarationRefusal, match=f"it converts the {direction} `{re.escape(pin)}`"):
        node.meta(conversion=conversion)(BoxesOfDetections)


@pytest.mark.parametrize("not_pins", [{}, {"detections": []}, {"detections": 1}, {"": "positions"}, {"a": [""]}])
def test_pins_no_names_are_refused(not_pins: object):
    with pytest.raises(TypeError, match="or outputs it converts into"):
        node.meta(conversion=not_pins)  # type: ignore[arg-type]
