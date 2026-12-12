# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Each call of a Scene node's frame looks at all it holds, as a test calls it faster than a
look's interval; the tests of the interval itself step a clock of their own."""

from __future__ import annotations

import pytest

import tatolab.scene


@pytest.fixture(autouse=True)
def every_frame_looks(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(tatolab.scene, "SCENE_INTERVAL_BETWEEN_LOOKS_MS", 0)

