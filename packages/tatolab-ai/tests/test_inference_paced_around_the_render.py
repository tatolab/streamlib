# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A model node's inference waits for the GPU to be free of the project's renders, and skips a
frame while they run behind, never two in a row."""

from __future__ import annotations

from dataclasses import dataclass, replace
from typing import Any

import pytest

from tatolab.ai import inference_paced_around_the_render as paced
from tatolab.ai.inference_paced_around_the_render import (
    InferencePacedAroundTheRender,
    InferenceTurn,
    the_inference_s_turn,
)

MS = 1_000_000


@dataclass(frozen=True)
class Renders:
    """A render submitting every 16 ms, its newest at 100 ms taking the GPU 6 ms."""

    submissions_published: int = 10
    newest_submitted_at_ns: int = 100 * MS
    newest_render_cadence_ns: int = 16 * MS
    newest_gpu_execution_ns: int = 6 * MS
    gpu_free_of_the_renders_at_ns: int = 106 * MS
    frames_in_flight_at_the_newest: int = 1


RENDERS = Renders()


@dataclass(frozen=True)
class Clock:
    """The project's clock, as far as an inference's wait reads it."""

    step_ns: "int | None" = None


def test_an_inference_runs_at_once_where_no_render_submits() -> None:
    assert the_inference_s_turn(None, 100 * MS, False).runs_now
    assert the_inference_s_turn(
        replace(RENDERS, submissions_published=0), 100 * MS, False
    ).runs_now


def test_an_inference_waits_while_the_gpu_runs_the_render_s_submission() -> None:
    """Fail-without-fix: the inference starts at once, and the GPU shares itself between the
    model and the render's frame."""
    assert the_inference_s_turn(RENDERS, 101 * MS, False) == InferenceTurn(
        wait_until_ns=106 * MS
    )


def test_an_inference_runs_once_the_gpu_is_free_of_the_render() -> None:
    assert the_inference_s_turn(RENDERS, 106 * MS, False).runs_now
    assert the_inference_s_turn(RENDERS, 107 * MS, False).runs_now


def test_with_too_little_of_the_render_s_frame_left_an_inference_waits_for_its_next_submission() -> None:
    assert the_inference_s_turn(RENDERS, 109 * MS, False) == InferenceTurn(
        wait_until_ns=(116 + 6) * MS
    )


def test_a_frame_is_skipped_while_the_render_s_frames_pile_up_on_the_gpu() -> None:
    piling_up = replace(RENDERS, frames_in_flight_at_the_newest=2)
    assert the_inference_s_turn(piling_up, 107 * MS, False) == InferenceTurn(skip_the_frame=True)


def test_a_frame_is_skipped_while_the_gpu_takes_longer_than_the_render_s_frame() -> None:
    behind = replace(RENDERS, gpu_free_of_the_renders_at_ns=(100 + 17) * MS)
    assert the_inference_s_turn(behind, 101 * MS, False).skip_the_frame


def test_a_render_behind_never_skips_two_frames_in_a_row() -> None:
    piling_up = replace(RENDERS, frames_in_flight_at_the_newest=2)
    assert the_inference_s_turn(piling_up, 101 * MS, True) == InferenceTurn(
        wait_until_ns=106 * MS
    )


def test_an_inference_waits_for_no_render_that_stopped_submitting() -> None:
    assert the_inference_s_turn(RENDERS, (100 + 3 * 16 + 1) * MS, False).runs_now


class TheEngineAndItsClock:
    """A node's context reading the renders the engine publishes, and a clock that a wait moves
    on, publishing the render's next submission as the clock reaches it."""

    def __init__(self, published: "list[tuple[int, Renders]]", now_ns: int) -> None:
        self.published = published
        self.now_ns = now_ns
        self.waits_ns: "list[int]" = []
        self.project_clock = Clock()

    @property
    def render_submissions(self) -> Renders:
        return [renders for at_ns, renders in self.published if at_ns <= self.now_ns][-1]

    def monotonic_now_ns(self) -> int:
        return self.now_ns

    def sleep(self, seconds: float) -> None:
        waited_ns = round(seconds * 1e9)
        self.waits_ns.append(waited_ns)
        self.now_ns += waited_ns


@pytest.fixture
def records(monkeypatch: pytest.MonkeyPatch) -> "list[tuple[str, dict[str, Any]]]":
    written: "list[tuple[str, dict[str, Any]]]" = []
    monkeypatch.setattr(
        paced.log, "debug", lambda message, **attributes: written.append((message, attributes))
    )
    return written


def the_engine_at(
    monkeypatch: pytest.MonkeyPatch, published: "list[tuple[int, Renders]]", now_ns: int
) -> TheEngineAndItsClock:
    engine = TheEngineAndItsClock(published, now_ns)
    monkeypatch.setattr(paced, "monotonic_now_ns", engine.monotonic_now_ns)
    monkeypatch.setattr(paced.time, "sleep", engine.sleep)
    return engine


def test_a_held_inference_starts_once_the_render_s_next_submission_is_done(
    monkeypatch: pytest.MonkeyPatch, records: list
) -> None:
    next_submission = replace(
        RENDERS, newest_submitted_at_ns=116 * MS, gpu_free_of_the_renders_at_ns=122 * MS
    )
    engine = the_engine_at(monkeypatch, [(0, RENDERS), (116 * MS, next_submission)], 109 * MS)

    assert InferencePacedAroundTheRender("estimate depth").wait_for_the_turn_of_an_inference(
        engine, True
    )
    assert engine.now_ns == 122 * MS
    assert records == []


def test_an_inference_waits_no_longer_than_two_of_the_render_s_frames(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    never_free = replace(RENDERS, gpu_free_of_the_renders_at_ns=10_000 * MS)
    engine = the_engine_at(monkeypatch, [(0, never_free)], 101 * MS)
    inferences = InferencePacedAroundTheRender("estimate depth")
    inferences.skipped_the_frame_before = True

    assert inferences.wait_for_the_turn_of_an_inference(engine, False)
    assert engine.now_ns == (101 + 2 * 16) * MS


def test_a_frame_skipped_while_the_render_runs_behind_is_recorded_and_the_next_runs(
    monkeypatch: pytest.MonkeyPatch, records: list
) -> None:
    piling_up = replace(RENDERS, frames_in_flight_at_the_newest=2)
    engine = the_engine_at(monkeypatch, [(0, piling_up)], 107 * MS)
    inferences = InferencePacedAroundTheRender("segment body parts")

    assert not inferences.wait_for_the_turn_of_an_inference(engine, True)
    assert records == [
        (
            paced.FRAME_SKIPPED_RECORD_MESSAGE,
            {"model": "segment body parts", "at_ns": 107 * MS},
        )
    ]
    assert inferences.wait_for_the_turn_of_an_inference(engine, True)
    assert inferences.wait_for_the_turn_of_an_inference(engine, True) is False


def test_an_inference_held_for_a_submission_that_is_late_asks_again_a_moment_later() -> None:
    assert the_inference_s_turn(RENDERS, 123 * MS, False) == InferenceTurn(
        wait_until_ns=123 * MS + paced.MOMENT_AN_INFERENCE_WAITS_FOR_A_LATE_SUBMISSION_NS
    )


def test_a_held_inference_whose_next_submission_comes_late_waits_for_it_without_spinning(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """Fail-without-fix: once the turn it waited for has passed, the wait asks again at once,
    again and again, until the late submission comes."""
    late_submission = replace(
        RENDERS, newest_submitted_at_ns=125 * MS, gpu_free_of_the_renders_at_ns=131 * MS
    )
    engine = the_engine_at(monkeypatch, [(0, RENDERS), (125 * MS, late_submission)], 109 * MS)

    assert InferencePacedAroundTheRender("estimate depth").wait_for_the_turn_of_an_inference(
        engine, False
    )
    assert engine.now_ns == 131 * MS
    assert min(engine.waits_ns) > 0
    assert len(engine.waits_ns) < 10


def test_an_inference_waits_for_a_render_s_first_submission_to_free_the_gpu(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """A render's first submission carries no cadence and no GPU time yet, but can still queue
    behind another render's work. Fail-without-fix: the longest wait, taken from a cadence and a
    GPU time that are both zero, ends as it begins, and the inference runs beside that work."""
    first = replace(
        RENDERS,
        submissions_published=1,
        newest_render_cadence_ns=0,
        newest_gpu_execution_ns=0,
    )
    engine = the_engine_at(monkeypatch, [(0, first)], 101 * MS)

    assert InferencePacedAroundTheRender("estimate depth").wait_for_the_turn_of_an_inference(
        engine, False
    )
    assert engine.now_ns == 106 * MS


def test_an_inference_waits_no_longer_than_two_render_frames_when_the_render_is_gpu_bound(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """Fail-without-fix: with the render's GPU time longer than its frame, the longest wait is
    two of its GPU times rather than two of its frames."""
    gpu_bound = replace(
        RENDERS, newest_gpu_execution_ns=25 * MS, gpu_free_of_the_renders_at_ns=10_000 * MS
    )
    engine = the_engine_at(monkeypatch, [(0, gpu_bound)], 101 * MS)
    inferences = InferencePacedAroundTheRender("estimate depth")
    inferences.skipped_the_frame_before = True

    assert inferences.wait_for_the_turn_of_an_inference(engine, False)
    assert engine.now_ns == (101 + 2 * 16) * MS


def test_on_a_clock_that_steps_no_frame_is_skipped_or_waits_for_the_render(
    monkeypatch: pytest.MonkeyPatch, records: list
) -> None:
    """Fail-without-fix: a step's frame is skipped or held by how busy the GPU was, so two runs
    of one stepped project differ."""
    piling_up = replace(RENDERS, frames_in_flight_at_the_newest=2)
    for renders in (piling_up, RENDERS):
        engine = the_engine_at(monkeypatch, [(0, renders)], 101 * MS)
        engine.project_clock = Clock(step_ns=16 * MS)
        inferences = InferencePacedAroundTheRender("estimate depth")

        assert inferences.wait_for_the_turn_of_an_inference(engine, True)
        assert inferences.wait_for_the_turn_of_an_inference(engine, True)
        assert engine.waits_ns == []
    assert records == []
