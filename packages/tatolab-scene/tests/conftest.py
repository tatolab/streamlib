# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Each call of a Scene node's frame looks at all it holds, as a test calls it faster than a
look's interval; the tests of the interval itself step a clock of their own. What a Scene Render says of
each shader it generates is dropped, as no runtime takes a test's records."""

from __future__ import annotations

import pytest

import tatolab.scene
from tatolab.scene import scene_render_surfaces


@pytest.fixture(autouse=True)
def every_frame_looks(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(tatolab.scene, "SCENE_INTERVAL_BETWEEN_LOOKS_MS", 0)



@pytest.fixture(autouse=True)
def no_shader_is_said_to_be_generated(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(scene_render_surfaces.log, "info", lambda message, **attrs: None)
