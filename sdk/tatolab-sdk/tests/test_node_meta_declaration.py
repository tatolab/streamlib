# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`@node.meta` declares a node type's category and description, above or below the decorator that says its kind."""

from __future__ import annotations

from dataclasses import dataclass
from typing import Annotated, Any

import pytest
from tatolab.sdk import (
    Input,
    InputPin,
    PinGroup,
    StreamDelivery,
    Texture,
    node,
)
from tatolab.sdk._node_declaration import (
    NODE_DECLARATION_CATEGORY_STAMP,
    NODE_DECLARATION_DESCRIPTION_STAMP,
    NODE_DECLARATION_REMOVED_INPUTS_STAMP,
)
from tatolab.sdk._node_meta_declaration import (
    NODE_META_HELD_FOR_THE_KIND_DECORATOR_ATTRIBUTE,
)
from tatolab.sdk._pin_declaration import NodeDeclarationRefusal

HALFTONE_DESCRIPTION = "Turns what a drifting lens covers into dots."


def _slang_passing_the_image_on(function_name: str) -> str:
    return f"float4 {function_name}(ImageInput image) {{ return image.pixel; }}"


@node.meta(category="Effects/Stylize", description=HALFTONE_DESCRIPTION)
@node(execution="reactive")
def HalftoneWithItsMetaAbove(
    *,
    video: InputPin[Annotated[Texture, StreamDelivery("newest")]],
) -> None:
    return None


@node(execution="reactive")
@node.meta(category="Effects/Stylize", description=HALFTONE_DESCRIPTION)
def HalftoneWithItsMetaBelow(
    *,
    video: InputPin[Annotated[Texture, StreamDelivery("newest")]],
) -> None:
    return None


@node.meta(category="Effects/Stylize", description=HALFTONE_DESCRIPTION)
@node
def halftone_level_with_its_meta_above(level: float = 0.0) -> float:
    return level


@node
@node.meta(category="Effects/Stylize", description=HALFTONE_DESCRIPTION)
def halftone_level_with_its_meta_below(level: float = 0.0) -> float:
    return level


@node.meta(category="Effects/Stylize", description=HALFTONE_DESCRIPTION)
@node.shader(_slang_passing_the_image_on("halftone_shader_with_its_meta_above"))
def halftone_shader_with_its_meta_above(image: Texture) -> Texture: ...


@node.shader(_slang_passing_the_image_on("halftone_shader_with_its_meta_below"))
@node.meta(category="Effects/Stylize", description=HALFTONE_DESCRIPTION)
def halftone_shader_with_its_meta_below(image: Texture) -> Texture: ...


@pytest.mark.parametrize(
    "declared",
    [
        HalftoneWithItsMetaAbove,
        HalftoneWithItsMetaBelow,
        halftone_level_with_its_meta_above,
        halftone_level_with_its_meta_below,
        halftone_shader_with_its_meta_above,
        halftone_shader_with_its_meta_below,
    ],
)
def test_every_kind_carries_its_meta_whether_written_above_or_below_its_kind_decorator(
    declared: Any,
):
    assert getattr(declared, NODE_DECLARATION_CATEGORY_STAMP) == "Effects/Stylize"
    assert getattr(declared, NODE_DECLARATION_DESCRIPTION_STAMP) == HALFTONE_DESCRIPTION
    assert not hasattr(declared, NODE_META_HELD_FOR_THE_KIND_DECORATOR_ATTRIBUTE)


def test_a_node_that_declares_only_a_description_has_no_category():
    @node.meta(description="Passes frames on.")
    @node(execution="reactive")
    def DescribedOnly(
        *,
        video: InputPin[Annotated[Texture, StreamDelivery("newest")]],
    ) -> None:
        return None

    assert getattr(DescribedOnly, NODE_DECLARATION_CATEGORY_STAMP) is None
    assert getattr(DescribedOnly, NODE_DECLARATION_DESCRIPTION_STAMP) == "Passes frames on."


def test_a_node_that_declares_only_a_category_is_described_by_the_empty_string():
    @node(execution="reactive")
    @node.meta(category="Effects")
    def CategorizedOnly(
        *,
        video: InputPin[Annotated[Texture, StreamDelivery("newest")]],
    ) -> None:
        return None

    assert getattr(CategorizedOnly, NODE_DECLARATION_CATEGORY_STAMP) == "Effects"
    assert getattr(CategorizedOnly, NODE_DECLARATION_DESCRIPTION_STAMP) == ""


def test_two_metas_on_one_node_join_and_the_one_written_above_wins_a_key_both_declare():
    @node.meta(category="Effects/Stylize")
    @node(execution="reactive")
    @node.meta(description="Dots.")
    @node.meta(category="Effects")
    def DeclaredInThreeMetas(
        *,
        video: InputPin[Annotated[Texture, StreamDelivery("newest")]],
    ) -> None:
        return None

    assert getattr(DeclaredInThreeMetas, NODE_DECLARATION_CATEGORY_STAMP) == "Effects/Stylize"
    assert getattr(DeclaredInThreeMetas, NODE_DECLARATION_DESCRIPTION_STAMP) == "Dots."


def test_a_key_meta_does_not_take_is_refused_naming_it():
    with pytest.raises(TypeError, match="color"):
        node.meta(color="red")  # type: ignore[call-arg]


def test_meta_with_no_key_is_refused():
    with pytest.raises(TypeError, match="declares nothing"):
        node.meta()


@pytest.mark.parametrize("not_a_path", ["", "  ", "Effects/", "/Stylize", "Effects//Stylize"])
def test_a_category_with_a_level_that_has_no_name_is_refused(not_a_path: str):
    with pytest.raises(ValueError, match="names a group with no name"):
        node.meta(category=not_a_path)


def test_a_category_that_is_not_a_string_is_refused():
    with pytest.raises(TypeError, match="takes its category as a str"):
        node.meta(category=7)  # type: ignore[arg-type]


@pytest.mark.parametrize("meta_key", ["description", "category"])
def test_a_kind_decorator_refuses_a_meta_key_naming_it(meta_key: str):
    with pytest.raises(TypeError, match=meta_key):
        node(**{meta_key: "Effects"})  # type: ignore[call-overload]
    with pytest.raises(TypeError, match=meta_key):
        node.shader(_slang_passing_the_image_on("tint"), **{meta_key: "Effects"})  # type: ignore[call-arg]


GLOW_REMOVED = {"glow": "Add a Glow node after this one."}


def test_the_removed_inputs_a_node_function_states_are_stamped_above_or_below_its_kind():
    @node.meta(removed_inputs=GLOW_REMOVED)
    @node(execution="reactive")
    def StatedAbove(*, level: Input[float] = Input(0.0)) -> None:
        return None

    @node(execution="reactive")
    @node.meta(removed_inputs=GLOW_REMOVED)
    def StatedBelow(*, level: Input[float] = Input(0.0)) -> None:
        return None

    assert getattr(StatedAbove, NODE_DECLARATION_REMOVED_INPUTS_STAMP) == GLOW_REMOVED
    assert getattr(StatedBelow, NODE_DECLARATION_REMOVED_INPUTS_STAMP) == GLOW_REMOVED


def test_a_removed_input_the_node_still_has_is_refused_naming_it():
    with pytest.raises(NodeDeclarationRefusal, match="`level`") as refused:

        @node.meta(removed_inputs={"level": "Set nothing."})
        @node(execution="reactive")
        def StillHasItsLevel(*, level: Input[float] = Input(0.0)) -> None:
            return None

    assert refused.value.finding_code == "removed_input_still_an_input"
    assert refused.value.pin == "level"


@dataclass(frozen=True)
class _Layer:
    image: InputPin[Annotated[Texture, StreamDelivery("newest")]]


@pytest.mark.parametrize("stated_above", [True, False])
def test_a_removed_input_named_as_a_pin_groups_count_is_refused(stated_above: bool):
    meta: Any = node.meta(removed_inputs={"layers": "Set nothing."})
    kind: Any = node(execution="reactive")

    def StillHasItsLayers(*, layers: PinGroup[_Layer]) -> None:
        return None

    with pytest.raises(NodeDeclarationRefusal, match="`layers`") as refused:
        if stated_above:
            meta(kind(StillHasItsLayers))
        else:
            kind(meta(StillHasItsLayers))
    assert refused.value.finding_code == "removed_input_still_an_input"


def test_a_removed_input_is_stamped_under_the_name_its_values_are_saved_under():
    @node.meta(removed_inputs={"Glow": "Add a Glow node."})
    @node(execution="reactive")
    def HadAGlow(*, level: Input[float] = Input(0.0)) -> None:
        return None

    assert getattr(HadAGlow, NODE_DECLARATION_REMOVED_INPUTS_STAMP) == {"glow": "Add a Glow node."}


def test_two_removed_inputs_cast_to_one_name_are_refused():
    with pytest.raises(TypeError, match="names the input `glow` twice"):
        node.meta(removed_inputs={"Glow": "Add a Glow node.", "glow": "Set nothing."})


def _a_level(level: float = 0.0) -> float:
    return level


@pytest.mark.parametrize("stated_above", [True, False])
def test_removed_inputs_on_a_pure_function_node_are_refused(stated_above: bool):
    meta: Any = node.meta(removed_inputs=GLOW_REMOVED)
    with pytest.raises(NodeDeclarationRefusal, match="only a node written as one function") as refused:
        if stated_above:
            meta(node(_a_level))
        else:
            node(meta(_a_level))
    assert refused.value.finding_code == "removed_inputs_on_no_node_function"


@pytest.mark.parametrize(
    "not_removed_inputs", [{}, ["glow"], {"glow": ""}, {"two words": "Add a node."}, {"glow": 1}]
)
def test_removed_inputs_not_each_said_in_words_are_refused(not_removed_inputs: Any):
    with pytest.raises(TypeError, match="takes `removed_inputs` as the name of each input"):
        node.meta(removed_inputs=not_removed_inputs)
