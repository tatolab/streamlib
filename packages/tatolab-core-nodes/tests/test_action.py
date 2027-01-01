# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Action passes presses, releases and its amount on, each once, in the order they were made."""

from __future__ import annotations

from collections import deque
from types import SimpleNamespace
from typing import Any

from core_nodes.action import Action

BEAT_NS = 16_000_000


class ActionOnTicks:
    """An Action's per-tick function, its fires and amount given by a test and its writes recorded in order."""

    def __init__(self) -> None:
        self.writes: "list[tuple[str, Any, int]]" = []
        self.waiting: "dict[str, deque[int]]" = {"press": deque(), "release": deque()}
        self.amount = 0.0
        self.tick_index = 0
        self.each_tick = Action.__wrapped__(
            action=SimpleNamespace(get=lambda: "jump"),
            move_to=SimpleNamespace(get=lambda: self.amount),
            **{name: SimpleNamespace(read_message=lambda name=name: self._next_fire_of(name)) for name in self.waiting},
            **{
                name: SimpleNamespace(
                    write=lambda value, at_ns, name=name: self.writes.append((name, value, at_ns))
                )
                for name in ("pressed", "released", "held", "amount")
            },
        )

    def _next_fire_of(self, name: str) -> "SimpleNamespace | None":
        waiting = self.waiting[name]
        return SimpleNamespace(payload=True, timestamp_ns=waiting.popleft()) if waiting else None

    def written_on_the_next_tick(self) -> "list[tuple[str, Any, int]]":
        self.tick_index += 1
        self.writes.clear()
        now_ns = self.tick_index * BEAT_NS
        self.each_tick(SimpleNamespace(tick=SimpleNamespace(time_ns=now_ns), time=now_ns))
        return list(self.writes)


def test_it_starts_let_go_and_says_nothing_again_until_something_changes():
    action = ActionOnTicks()
    assert action.written_on_the_next_tick() == [("held", False, BEAT_NS), ("amount", 0.0, BEAT_NS)]
    assert action.written_on_the_next_tick() == []


def test_a_tap_shorter_than_a_tick_is_both_pressed_and_released_in_that_order():
    action = ActionOnTicks()
    action.written_on_the_next_tick()
    action.waiting["press"].append(100)
    action.waiting["release"].append(100)
    assert action.written_on_the_next_tick() == [
        ("pressed", True, 100),
        ("held", True, 100),
        ("released", True, 100),
        ("held", False, 100),
    ]


def test_a_second_press_while_held_fires_again_and_leaves_held_on():
    action = ActionOnTicks()
    action.written_on_the_next_tick()
    action.waiting["press"].extend([100, 200])
    assert action.written_on_the_next_tick() == [
        ("pressed", True, 100),
        ("held", True, 100),
        ("pressed", True, 200),
    ]


def test_each_new_amount_is_written_once():
    action = ActionOnTicks()
    action.written_on_the_next_tick()
    action.amount = 0.5
    assert action.written_on_the_next_tick() == [("amount", 0.5, 2 * BEAT_NS)]
    assert action.written_on_the_next_tick() == []
