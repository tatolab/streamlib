# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The stress projects' mask node writes about 15 masks a second of project time, whatever runs it,
and a mask the output pool refuses is dropped rather than failing the node."""

from __future__ import annotations

import importlib.util
import struct
from pathlib import Path
from types import ModuleType, SimpleNamespace
from typing import Any

import pytest

NODE_FILE = Path(__file__).resolve().parent / "stress-projects/nodes/mask_at_15_hertz.py"


@pytest.fixture
def mask_module(monkeypatch: pytest.MonkeyPatch) -> ModuleType:
    specification = importlib.util.spec_from_file_location("mask_at_15_hertz_under_test", NODE_FILE)
    assert specification is not None and specification.loader is not None
    module = importlib.util.module_from_spec(specification)
    specification.loader.exec_module(module)
    monkeypatch.setattr(module.TextureToWrite, "of_texture", staticmethod(lambda texture, color: texture))
    return module


class RunningMaskNode:
    """The node's per-run function with a recording output, kernel and ring."""

    def __init__(self, mask_module: ModuleType, monkeypatch: pytest.MonkeyPatch) -> None:
        self.timestamps_ns: "list[int | None]" = []
        self.disc_places: "list[float]" = []
        self.warnings: "list[str]" = []
        self.pool_refuses = False
        monkeypatch.setattr(mask_module, "NodeOutputTextureRing", lambda *_: self)
        monkeypatch.setattr(mask_module, "log", SimpleNamespace(warn=self.warnings.append))
        self._each_mask = mask_module.MaskAt15Hertz.__wrapped__(
            ctx=SimpleNamespace(gpu_limited_access=SimpleNamespace(create_compute_kernel=lambda **_: self)),
            width=SimpleNamespace(get=lambda: 64),
            height=SimpleNamespace(get=lambda: 36),
            mask=self,
        )

    def next_texture_for_this_frame(self, gpu: Any, width: int, height: int) -> str:
        del gpu
        if self.pool_refuses:
            raise RuntimeError("every slot is still read")
        return f"mask-{width}x{height}"

    def dispatch(self, *, push_constants: bytes, **_: Any) -> None:
        self.disc_places.append(struct.unpack("<f", push_constants)[0])

    def write(self, texture: str, timestamp_ns: "int | None" = None) -> None:
        del texture
        self.timestamps_ns.append(timestamp_ns)

    def run_at(self, time_ns: int) -> None:
        self._each_mask(SimpleNamespace(gpu_limited_access=None, time=time_ns))


@pytest.fixture
def mask_node(mask_module: ModuleType, monkeypatch: pytest.MonkeyPatch) -> RunningMaskNode:
    return RunningMaskNode(mask_module, monkeypatch)


def test_a_clock_stepped_a_60_hertz_picture_at_a_time_gets_a_mask_every_fourth_step(mask_node: RunningMaskNode):
    """Mental-revert: write a mask in every run, and all 240 steps of four seconds write one."""
    began_ns, step_ns = 5_000_000_000, 16_666_667
    for step in range(240):
        mask_node.run_at(began_ns + step * step_ns)

    assert 60 <= len(mask_node.timestamps_ns) <= 61
    steps = [(timestamp - began_ns) // step_ns for timestamp in mask_node.timestamps_ns if timestamp is not None]
    assert {later - earlier for earlier, later in zip(steps[1:], steps[2:])} <= {3, 4}


def test_every_run_of_a_real_clock_writes_a_mask_though_it_comes_a_little_early_or_late(mask_node: RunningMaskNode):
    """Mental-revert: call a run due only once the whole interval has passed, and each one that
    comes early writes none."""
    interval_ns = 66_000_000
    for run in range(100):
        mask_node.run_at(run * interval_ns + (4_000_000 if run % 2 else -4_000_000))

    assert len(mask_node.timestamps_ns) == 100


def test_a_mask_the_output_pool_refuses_is_dropped_and_the_disc_goes_on_from_where_it_was(mask_node: RunningMaskNode):
    """Mental-revert: let the ring's refusal out of the node, and the second run raises."""
    mask_node.run_at(0)
    mask_node.pool_refuses = True
    mask_node.run_at(66_000_000)
    mask_node.run_at(132_000_000)
    mask_node.pool_refuses = False
    mask_node.run_at(198_000_000)

    assert mask_node.timestamps_ns == [0, 198_000_000]
    assert mask_node.disc_places == pytest.approx([0.0, 1 / 60])
    assert mask_node.warnings == ["MaskAt15Hertz: dropped mask 1: every slot is still read"]
