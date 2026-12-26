# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""An Instances node adds many copies of one shape to the scene on the scene wire: the shape once,
marked to be drawn as copies, and the copies' places, sizes and colors beside it, one value per
copy or one for all, the count following the positions unless it is set."""

from __future__ import annotations

from pathlib import Path
from typing import Any, cast

import numpy
import pytest

from tatolab.scene.instances import Instances, copies_numbers, scene_with_the_copies, values_of
from tatolab.scene.scene_state import NUMBERS_PER_COPY, AddedObject, ObjectCopies, SceneState
from tatolab.sdk import Asset, Tensor
from test_model_node import SHARD, ArrivingScenes, NamedProjectContext
from test_scene_node import RecordingOutputPin, ValueInput

SHARD_ASSET = Asset("5d0c2b1a-3e4f-4a6b-8c7d-9e0f1a2b3c4d")


def a_tensor(values: "list[Any]") -> Tensor:
    # A numpy array speaks DLPack, as a CPU attribute does.
    return Tensor({"values": cast(Any, numpy.array(values, dtype=numpy.float32))}, 0)


def numbers_of(copies: ObjectCopies) -> "numpy.ndarray":
    return numpy.frombuffer(copies.numbers, dtype="<f4").reshape(copies.count, NUMBERS_PER_COPY)


class ArrivingValues:
    """A per-copy input: each read takes the next Tensor to arrive, or nothing once none is left."""

    def __init__(self, *tensors: "Tensor | None") -> None:
        self.tensors = list(tensors)

    def read(self) -> "Tensor | None":
        return self.tensors.pop(0) if self.tensors else None


def an_instances_node(
    tmp_path: Path, positions: ArrivingValues, sizes: "ArrivingValues | None" = None, count: "int | None" = None
) -> "tuple[Any, NamedProjectContext, RecordingOutputPin, ValueInput]":
    shard = tmp_path / "shard.usda"
    shard.write_text(SHARD)
    ctx = NamedProjectContext({SHARD_ASSET.asset: shard}, "Dots")
    stage, counted = RecordingOutputPin(), ValueInput(count)
    each_look = Instances.__wrapped__(
        scene=ArrivingScenes(SceneState("/scenes/set.usda"), None),
        shape=ValueInput(SHARD_ASSET),
        positions=positions,
        sizes=sizes or ArrivingValues(),
        colors=ArrivingValues(),
        count=counted,
        material=ValueInput(None), visible=ValueInput(True),
        stage=stage,
    )
    return each_look, ctx, stage, counted


def test_each_copy_takes_its_own_value_or_the_one_for_all_and_a_default_with_nothing_wired():
    positions = numpy.array([[0, 0, 0], [1, 2, 3], [4, 5, 6]], dtype=numpy.float32)
    one_size = numpy.array([[2]], dtype=numpy.float32)
    colors = numpy.array([[1, 0, 0, 0.5], [0, 1, 0, 1], [0, 0, 1, 1]], dtype=numpy.float32)

    numbers, count, why = copies_numbers(3, positions, one_size, colors)

    assert (count, why) == (3, None)
    laid_out = numpy.frombuffer(numbers, dtype="<f4").reshape(3, NUMBERS_PER_COPY)
    assert laid_out[1].tolist() == [1, 2, 3, 2, 2, 2, 0, 1, 0], "a size for every axis, the color's alpha ignored"
    numbers, count, _ = copies_numbers(2, None, None, None)
    assert numpy.frombuffer(numbers, dtype="<f4").tolist() == [0, 0, 0, 1, 1, 1, 1, 1, 1] * 2


def test_an_input_with_fewer_values_than_copies_draws_as_many_copies_as_it_has_and_says_why():
    positions = numpy.zeros((5, 3), dtype=numpy.float32)
    sizes = numpy.ones((2, 3), dtype=numpy.float32)

    _, count, why = copies_numbers(5, positions, sizes, None)

    assert count == 2
    assert why == "its `sizes` holds 2 values for 5 copies"


def test_a_tensor_of_one_value_reads_as_one_value_for_all_and_one_of_the_wrong_width_is_refused():
    assert values_of(a_tensor([1, 2, 3]), (3,)).tolist() == [[1, 2, 3]]
    with pytest.raises(ValueError, match=r"its `values` is \[2, 2\], not \[n, 3\]"):
        values_of(a_tensor([[1, 2], [3, 4]]), (3,))
    with pytest.raises(ValueError, match="not finite"):
        values_of(a_tensor([[1, 2, float("nan")]]), (3,))


def test_the_shape_is_added_to_be_drawn_as_copies_their_count_following_the_positions(tmp_path: Path):
    positions = ArrivingValues(a_tensor([[0, 0, 0], [1, 0, 0], [2, 0, 0]]), None, a_tensor([[5, 5, 5]]))
    each_look, ctx, stage, _ = an_instances_node(tmp_path, positions)

    each_look(ctx)
    each_look(ctx)
    each_look(ctx)

    first = stage.writes[0]
    assert first.added == (AddedObject("Dots", str(tmp_path / "shard.usda"), None, True, None, instanced=True),)
    (copies,) = first.copies
    assert copies.name == "Dots" and copies.count == 3
    assert numbers_of(copies)[:, 0].tolist() == [0, 1, 2]
    assert stage.writes[1].copies == first.copies, "between arrivals the newest positions are kept"
    assert stage.writes[2].copies[0].count == 1, "the count changes with the positions"
    assert ctx.contents_reports == [
        [{"path": "/ObjectCopies", "kind": "Instances", "properties": {"count": 3}}],
        [{"path": "/ObjectCopies", "kind": "Instances", "properties": {"count": 1}}],
    ], "the live count is reported each time it changes"


def test_a_count_set_draws_that_many_copies_whatever_the_positions_hold(tmp_path: Path):
    positions = ArrivingValues(a_tensor([[1, 2, 3]]))
    each_look, ctx, stage, counted = an_instances_node(tmp_path, positions, count=4)

    each_look(ctx)
    counted.value = 0
    each_look(ctx)

    assert stage.writes[0].copies[0].count == 4
    assert numbers_of(stage.writes[0].copies[0])[3, :3].tolist() == [1, 2, 3], "one position for all"
    assert stage.writes[1].copies[0].count == 0


def test_values_it_cannot_read_are_said_and_leave_the_values_before(tmp_path: Path):
    positions = ArrivingValues(a_tensor([[0, 0, 0], [1, 1, 1]]), a_tensor([[1, 2]]))
    each_look, ctx, stage, _ = an_instances_node(tmp_path, positions)

    each_look(ctx)
    each_look(ctx)

    assert stage.writes[1].copies == stage.writes[0].copies
    assert ctx.not_ready == ["Instances draws what it can: `positions` keeps its last values: its `values` is [1, 2], not [n, 3]"]


def test_the_copies_travel_on_the_wire_and_two_scenes_differing_in_them_alone_are_equal():
    dots = AddedObject("Dots", "/shapes/dot.usda", None, instanced=True)
    numbers, _, _ = copies_numbers(2, numpy.array([[0, 0, 0], [1, 1, 1]], dtype=numpy.float32), None, None)
    with_copies = scene_with_the_copies(SceneState("/scenes/set.usda"), dots, ObjectCopies("Dots", numbers))

    arrived = SceneState.from_bytes(with_copies.to_bytes())

    assert arrived.added == (dots,)
    assert arrived.copies == (ObjectCopies("Dots", numbers),)
    moved, _, _ = copies_numbers(2, None, None, None)
    assert scene_with_the_copies(with_copies, dots, ObjectCopies("Dots", moved)) == with_copies, (
        "only where the copies are changed, so a renderer lays nothing out again"
    )
    assert scene_with_the_copies(with_copies, dots, ObjectCopies("Dots", moved)).copies == (ObjectCopies("Dots", moved),)
    assert SceneState.from_bytes(b'{"source": "/scenes/set.usda"}').copies == ()
    with pytest.raises(ValueError, match="not a whole number of copies"):
        ObjectCopies("Dots", b"\0" * 8)
