# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A model node asked to record each inference writes one debug record of it, from its start to
its end on the engine's monotonic clock; unasked, or for a frame that raises, none."""

from __future__ import annotations

import itertools
from typing import Any

import pytest

from tatolab.ai import each_inference_recorded as recorded


@pytest.fixture
def records(monkeypatch: pytest.MonkeyPatch) -> "list[tuple[str, dict[str, Any]]]":
    written: "list[tuple[str, dict[str, Any]]]" = []
    reads = itertools.count(start=5_000, step=1_000)
    monkeypatch.setattr(recorded, "monotonic_now_ns", lambda: next(reads))
    monkeypatch.setattr(
        recorded.log, "debug", lambda message, **attributes: written.append((message, attributes))
    )
    return written


def test_an_inference_asked_for_is_recorded_from_its_start_to_its_end(records):
    with recorded.each_inference_recorded("estimate depth", True):
        pass
    assert records == [
        (
            recorded.INFERENCE_RECORD_MESSAGE,
            {"model": "estimate depth", "began_ns": 5_000, "ended_ns": 6_000},
        )
    ]


def test_an_inference_not_asked_for_is_not_recorded(records):
    with recorded.each_inference_recorded("estimate depth", False):
        pass
    assert records == []


def test_an_inference_that_raises_is_not_recorded(records):
    with pytest.raises(RuntimeError):
        with recorded.each_inference_recorded("segment body parts", True):
            raise RuntimeError("the model refused the frame")
    assert records == []
