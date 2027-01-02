# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Event passes each fire it is sent on once, at the time the fire was made."""

from __future__ import annotations

from collections import deque
from types import SimpleNamespace
from typing import Any

from core_nodes.event import Event


class WaitingFires:
    """A Trigger input pin holding fires not yet read, by their stamps."""

    def __init__(self) -> None:
        self.stamps: "deque[int]" = deque()

    def read_message(self) -> "SimpleNamespace | None":
        return SimpleNamespace(payload=True, timestamp_ns=self.stamps.popleft()) if self.stamps else None


class RecordingOutputPin:
    """An output pin that records each value written, by its stamp."""

    def __init__(self) -> None:
        self.writes: "list[tuple[Any, int | None]]" = []

    def write(self, value: Any, timestamp_ns: "int | None" = None) -> None:
        self.writes.append((value, timestamp_ns))


def test_each_fire_waiting_at_a_wake_is_passed_on_once_at_its_own_time():
    fire, fired = WaitingFires(), RecordingOutputPin()
    each_wake = Event.__wrapped__(fire=fire, fired=fired)

    fire.stamps.extend([100, 250])
    each_wake(SimpleNamespace())
    each_wake(SimpleNamespace())
    assert fired.writes == [(True, 100), (True, 250)]

    fire.stamps.append(400)
    each_wake(SimpleNamespace())
    assert fired.writes[2:] == [(True, 400)]
