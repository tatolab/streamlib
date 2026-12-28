# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""An Instances node adds many copies of one shape to the scene on the scene wire: the shape once,
marked to be drawn as copies, and the copies' places, sizes, colors and labels beside it, one value per
copy or one for all, the count following the positions unless it is set."""

from __future__ import annotations

import random
from pathlib import Path
from types import SimpleNamespace
from typing import Any, Literal, cast

import numpy
import pytest

from tatolab.scene.instances import Instances, copies_numbers, scene_with_the_copies, values_of
from tatolab.scene.scene_state import NUMBERS_PER_COPY, AddedObject, ObjectCopies, SceneState
from tatolab.scene.spawned_copies import NANOSECONDS_PER_SECOND
from tatolab.sdk import Asset, Message, Tensor
from test_model_node import SHARD, ArrivingScenes, NamedProjectContext
from test_scene_node import RecordingOutputPin, ValueInput

SHARD_ASSET = Asset("5d0c2b1a-3e4f-4a6b-8c7d-9e0f1a2b3c4d")


def a_tensor(values: "list[Any]", stamped_ns: int = 0) -> Tensor:
    # A numpy array speaks DLPack, as a CPU attribute does.
    return Tensor({"values": cast(Any, numpy.array(values, dtype=numpy.float32))}, stamped_ns)


def numbers_of(copies: ObjectCopies) -> "numpy.ndarray":
    return numpy.frombuffer(copies.numbers, dtype="<f4").reshape(copies.count, NUMBERS_PER_COPY)


class ArrivingValues:
    """A per-copy input: each read takes the next value to arrive, or nothing once none is left."""

    def __init__(self, *values: "Tensor | list[str] | None") -> None:
        self.values = list(values)

    def read(self) -> "Tensor | list[str] | None":
        return self.values.pop(0) if self.values else None


class ArrivingTriggers:
    """The `spawn` input: `waiting` triggers, stamped `stamped_ns`, are read one at a time."""

    def __init__(self, waiting: int = 0) -> None:
        self.waiting = waiting
        self.stamped_ns = 0

    def read_message(self) -> "Message[Literal[True]] | None":
        if not self.waiting:
            return None
        self.waiting -= 1
        return Message(
            payload=True, timestamp_ns=self.stamped_ns, starts_group=True, lost_since_last_read=0, inbound_link="every"
        )


def an_instances_node(
    tmp_path: Path, positions: ArrivingValues, sizes: "ArrivingValues | None" = None, count: "int | None" = None,
    spawn: "ArrivingTriggers | None" = None, lifetime: "float | None" = None,
    labels: "ArrivingValues | None" = None,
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
        labels=labels or ArrivingValues(),
        label_size=ValueInput(0.5),
        count=counted,
        spawn=spawn or ArrivingTriggers(),
        lifetime=ValueInput(lifetime),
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
    positions = ArrivingValues(a_tensor([[0, 0, 0], [1, 0, 0], [2, 0, 0]]), None, None, a_tensor([[5, 5, 5]]))
    each_look, ctx, stage, _ = an_instances_node(tmp_path, positions)

    each_look(ctx)
    each_look(ctx)
    each_look(ctx)

    first = stage.writes[0]
    assert first.added == (AddedObject("Dots", str(tmp_path / "shard.usda"), None, True, None, instanced=True, node="the-uuid-of-Dots"),)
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
    positions = ArrivingValues(a_tensor([[0, 0, 0], [1, 1, 1]]), None, a_tensor([[1, 2]]))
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


def look_at(each_look: Any, ctx: NamedProjectContext, seconds: float) -> None:
    ctx.time = round(seconds * 1_000_000_000)
    each_look(ctx)


def test_spawned_on_a_steady_trigger_the_count_alive_settles_at_the_rate_times_the_lifetime(tmp_path: Path):
    triggers = ArrivingTriggers()
    each_look, ctx, stage, _ = an_instances_node(tmp_path, ArrivingValues(), spawn=triggers, lifetime=1.5)
    alive = []
    for frame in range(60 * 5):
        # Ten a second, on every sixth look of sixty a second.
        triggers.waiting = 1 if frame % 6 == 0 else 0
        look_at(each_look, ctx, frame / 60)
        alive.append(stage.writes[-1].copies[0].count)

    assert alive[0] == 1 and alive[30] == 6, "each trigger adds one"
    assert set(alive[90:]) == {15}, "10 a second, each for 1.5 seconds"
    assert ctx.contents_reports[-1][0]["properties"] == {"count": 15, "last_spawned_at_seconds": 4.9}


def test_a_spawned_copy_keeps_the_values_it_was_added_with_and_the_oldest_leaves_first(tmp_path: Path):
    triggers = ArrivingTriggers(1)
    positions = ArrivingValues(
        a_tensor([[1, 0, 0]]), None, a_tensor([[2, 0, 0], [3, 0, 0]]), None, a_tensor([[9, 9, 9]])
    )
    each_look, ctx, stage, most = an_instances_node(tmp_path, positions, spawn=triggers, lifetime=10.0)

    look_at(each_look, ctx, 0)
    triggers.waiting = 1
    look_at(each_look, ctx, 1)
    look_at(each_look, ctx, 2)
    after_two = stage.writes[-1].copies[0]
    assert numbers_of(after_two)[:, 0].tolist() == [1, 2, 3], "a copy for each row, none moved by later positions"
    assert after_two.left == 0

    look_at(each_look, ctx, 10)
    after_the_first_left = stage.writes[-1].copies[0]
    assert numbers_of(after_the_first_left)[:, 0].tolist() == [2, 3] and after_the_first_left.left == 1

    most.value = 1
    look_at(each_look, ctx, 10.5)
    assert numbers_of(stage.writes[-1].copies[0])[:, 0].tolist() == [3], "`count` is the most alive at once"
    look_at(each_look, ctx, 11)
    assert stage.writes[-1].copies[0].count == 0
    assert SceneState.from_bytes(stage.writes[-1].to_bytes()).copies[0].left == 3


def test_each_copy_takes_its_own_label_or_the_one_for_all_and_keeps_it_until_others_arrive(tmp_path: Path):
    positions = ArrivingValues(a_tensor([[1, 0, 0], [2, 0, 0], [3, 0, 0]]))
    labels = ArrivingValues(["car 0.97", ""], None, ["dot"], [])
    each_look, ctx, stage, _ = an_instances_node(tmp_path, positions, labels=labels)
    for second in range(4):
        look_at(each_look, ctx, second)

    assert [written.copies[0].labels for written in stage.writes] == [
        ("car 0.97", ""), ("car 0.97", ""), ("dot", "dot", "dot"), ()
    ]
    assert stage.writes[0].copies[0].label_size == 0.5


def test_a_spawned_copy_keeps_the_label_it_was_added_with(tmp_path: Path):
    triggers = ArrivingTriggers(1)
    positions = ArrivingValues(a_tensor([[1, 0, 0], [2, 0, 0]]), None, a_tensor([[3, 0, 0]]))
    labels = ArrivingValues(["first"], ["second"])
    each_look, ctx, stage, most = an_instances_node(tmp_path, positions, spawn=triggers, labels=labels)
    look_at(each_look, ctx, 0)
    assert stage.writes[-1].copies[0].labels == ("first", "first")

    triggers.waiting, most.value = 1, 2
    look_at(each_look, ctx, 1)
    copies = stage.writes[-1].copies[0]
    assert copies.labels == ("first", "second") and numbers_of(copies)[:, 0].tolist() == [2, 3]


TICKS_A_SECOND = 30


def the_tick(index: int) -> int:
    return round(index * NANOSECONDS_PER_SECOND / TICKS_A_SECOND)


def test_copies_spawn_evenly_whatever_order_the_nodes_run_in_within_a_tick(tmp_path: Path):
    order = random.Random(1003)
    positions, triggers = ArrivingValues(), ArrivingTriggers()
    each_look, ctx, stage, _ = an_instances_node(tmp_path, positions, spawn=triggers, lifetime=1.0)
    late: "list[Tensor | list[str] | None]" = []
    fired_late = False
    alive = []
    for tick in range(300):
        now_ns = the_tick(tick)
        # A point that moves one along each tick, stamped a little after the tick's own time.
        moved = a_tensor([[tick, 0, 0]], now_ns + order.randrange(3_000_000))
        fires = tick % 3 == 0
        runs_before_the_point, runs_before_the_trigger = order.random() < 0.4, order.random() < 0.4
        positions.values = late if runs_before_the_point else [*late, moved]
        late = [moved] if runs_before_the_point else []
        triggers.waiting = int(fired_late) + int(fires and not runs_before_the_trigger)
        triggers.stamped_ns = the_tick(tick - 1) if fired_late else now_ns
        fired_late = fires and runs_before_the_trigger
        ctx.tick = SimpleNamespace(time_ns=now_ns, dt_ns=the_tick(1), ticks_skipped=0)
        each_look(ctx)
        alive.append(numbers_of(stage.writes[-1].copies[0])[:, 0].tolist())

    for tick, places in enumerate(alive):
        assert all(place % 3 == 0 for place in places), "each copy stands where the point was on its trigger's tick"
        assert places == list(range(int(places[0]), int(places[0]) + 3 * len(places), 3)) if places else tick < 3
        assert tick < 40 or len(places) in (9, 10), "a trigger is taken up at most one tick late"


def test_a_trigger_stamped_by_another_clock_spawns_now_at_the_newest_place(tmp_path: Path):
    triggers = ArrivingTriggers(1)
    triggers.stamped_ns = 5
    each_look, ctx, stage, _ = an_instances_node(
        tmp_path, ArrivingValues(a_tensor([[1, 0, 0]], 1), a_tensor([[2, 0, 0]], 2)), spawn=triggers, lifetime=1.0
    )
    ctx.tick = SimpleNamespace(time_ns=the_tick(900), dt_ns=the_tick(1), ticks_skipped=0)
    each_look(ctx)

    assert numbers_of(stage.writes[-1].copies[0])[:, 0].tolist() == [2]
    assert ctx.contents_reports[-1][0]["properties"]["last_spawned_at_seconds"] == 30


def test_with_a_lifetime_set_no_copy_is_drawn_before_the_first_trigger(tmp_path: Path):
    each_look, ctx, stage, _ = an_instances_node(tmp_path, ArrivingValues(a_tensor([[1, 0, 0]])), lifetime=1.0)
    look_at(each_look, ctx, 0)
    assert stage.writes[0].copies[0].count == 0
