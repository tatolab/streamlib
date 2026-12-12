# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Each call of a Scene node's frame looks at all it holds, as a test calls it faster than a
look's interval; the tests of the interval itself step a clock of their own. The engine's
monotonic clock, which a test runs without, counts up by a millisecond each read."""

from __future__ import annotations

import itertools

import pytest

import tatolab.scene
import tatolab.scene.scene_render_frame_passes


@pytest.fixture(autouse=True)
def every_frame_looks(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(tatolab.scene, "SCENE_INTERVAL_BETWEEN_LOOKS_MS", 0)


@pytest.fixture(autouse=True)
def the_engines_monotonic_clock_counts_up(monkeypatch: pytest.MonkeyPatch) -> None:
    reads = itertools.count(start=1_000_000, step=1_000_000)
    monkeypatch.setattr(tatolab.scene.scene_render_frame_passes, "monotonic_now_ns", lambda: next(reads))
