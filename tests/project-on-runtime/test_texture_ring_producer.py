# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A Python node in its own node interpreter producing texture-backed frames.

`NodeOutputTextureRing` is the surface a Python source publishes frames
from, and its unit tests stand the capability in — they own the slot
bookkeeping and cannot reach the engine that allocates. What is proven here is
the half a stand-in cannot: the engine hands back slots that stay registered
for the producer's whole life, rotate as the ring says they do, and carry
pixels a *different* process can resolve by surface id and read.

Each scenario runs the producer in a node interpreter beneath `tatolabd`
and asserts on the `MARKER:PROBE_RESULT` lines it forwards to `tatolabd`'s
stderr.
"""

from collections.abc import Callable

import pytest

import texture_ring_producer_projects
from runtime_process_under_test import RuntimeProcessUnderTest
from texture_ring_producer_probes import (
    FRAMES_PUBLISHED_WHILE_THE_FIRST_IS_HELD,
    FRAME_HEIGHT,
    FRAME_WIDTH,
    RING_DEPTH,
    SLOTS_THE_RING_ROTATES_THROUGH_FOR_ONE_ORDERED_LINK,
    pixel_value_of_frame,
)

pytestmark = pytest.mark.requires_gpu


def run_scenario(
    start_tatolabd_running_project: "Callable[..., RuntimeProcessUnderTest]",
    scenario: str,
    awaited_reports: "int | None" = None,
    *,
    awaited_probe: "str | None" = None,
) -> dict:
    """Run one scenario to completion, and return its reports by probe name.

    It is complete after `awaited_reports` reports, or at the first report from
    `awaited_probe`.
    """
    tatolabd = start_tatolabd_running_project(texture_ring_producer_projects.PROJECT_BY_SCENARIO[scenario])
    report_number = 0
    while awaited_reports is None or report_number < awaited_reports:
        report_number += 1
        report = tatolabd.await_marker("PROBE_RESULT", occurrence=report_number)
        if isinstance(report, dict) and "failure" in report:
            break
        if isinstance(report, dict) and report.get("probe") == awaited_probe:
            break
    tatolabd.interrupt()
    tatolabd.await_clean_exit()

    reports_by_probe: "dict[str, list[dict]]" = {}
    for report in tatolabd.marker_payloads("PROBE_RESULT"):
        assert isinstance(report, dict), f"no parseable probe result:\n{tatolabd.stderr_text}"
        if "failure" in report:
            pytest.fail(
                f"{report['probe']} raised in its node interpreter:\n{report['failure']}"
            )
        reports_by_probe.setdefault(report["probe"], []).append(report)
    return reports_by_probe


def slot_of(surface_id: str) -> str:
    """The pool slot a published `<slot>#<generation>` id names."""
    return surface_id.rsplit("#", 1)[0]


def test_a_python_source_publishes_frames_from_the_slots_its_ring_rotates(
    start_tatolabd_running_project,
):
    """What its link's mailbox and borrow quota keep and the frame being written, or
    the ring's depth where that is more, in distinct slots, and the frame past them reuses the first slot under a new
    frame id.

    Against a live engine rather than a stand-in, which is what makes the
    reuse meaningful: a pool that minted a fresh texture per acquire would
    publish from one more distinct slot here.
    """
    rotated_slots = SLOTS_THE_RING_ROTATES_THROUGH_FOR_ONE_ORDERED_LINK
    # Done when the producer reports at its quota. Its sink reads in another
    # node interpreter that may subscribe after the first publishes, and a
    # channel keeps no history for a late reader, so the sink's count of frames
    # read is no measure of the run.
    reports = run_scenario(
        start_tatolabd_running_project,
        "ring_rotation",
        awaited_probe="TextureRingPublishingVideoSource",
    )
    published = reports["TextureRingPublishingVideoSource"][0][
        "surface_ids_published"
    ]

    assert len(published) == rotated_slots + 1
    assert len(set(published)) == rotated_slots + 1, (
        f"every publish names its own frame: {published}"
    )
    slots = [slot_of(surface_id) for surface_id in published]
    assert len(set(slots)) == rotated_slots, (
        f"a ring rotating through {rotated_slots} slots published from "
        f"{len(set(slots))} distinct slots: {published}"
    )
    assert slots[rotated_slots] == slots[0], (
        f"the frame past the ring's rotation published from {published[rotated_slots]!r} "
        f"rather than wrapping onto {published[0]!r}'s slot"
    )


def test_a_frame_a_consumer_holds_keeps_its_pixels_while_the_producer_produces(
    start_tatolabd_running_project,
):
    """The consumer claims the first frame with a typed read and re-reads it as
    the producer publishes past the ring's whole rotation: the pixels are still
    frame 0's, and the held slot is never published from again."""
    later_frames = FRAMES_PUBLISHED_WHILE_THE_FIRST_IS_HELD
    reports = run_scenario(
        start_tatolabd_running_project,
        "a_claimed_frame_holds_still",
        later_frames + 1,  # one report per later frame, plus the producer's
    )
    published = reports["TextureRingPublishingVideoSource"][0][
        "surface_ids_published"
    ]
    rereads = reports["ClaimedFrameHoldingSink"]

    assert len(rereads) == later_frames
    for reread in rereads:
        assert reread["held_surface_id"] == published[0]
        assert reread["held_top_left_pixel"] == [pixel_value_of_frame(0)] * 4, (
            f"after {reread['later_frames_seen']} later frames the held frame read "
            f"{reread['held_top_left_pixel']} rather than frame 0's pixels"
        )
    assert all(
        slot_of(surface_id) != slot_of(published[0]) for surface_id in published[1:]
    ), f"the held frame's slot was published from again: {published}"


def test_the_same_schedule_with_no_claim_recycles_the_first_frame(
    start_tatolabd_running_project,
):
    """The negative control: nothing holds the first frame, so the producer
    republishes its slot, and the old id is refused as recycled — never read
    back as a newer frame's pixels."""
    later_frames = FRAMES_PUBLISHED_WHILE_THE_FIRST_IS_HELD
    reports = run_scenario(
        start_tatolabd_running_project,
        "an_unclaimed_frame_is_recycled",
        later_frames + 1,
    )
    published = reports["TextureRingPublishingVideoSource"][0][
        "surface_ids_published"
    ]
    attempts = reports["UnclaimedFrameHoldingSink"]

    assert any(
        slot_of(surface_id) == slot_of(published[0]) for surface_id in published[1:]
    ), f"with no claim the first frame's slot was never republished: {published}"
    refusals = [attempt["refusal"] for attempt in attempts if "refusal" in attempt]
    assert refusals, f"the recycled first frame still resolved: {attempts}"
    assert all("recycl" in refusal for refusal in refusals), refusals
    for attempt in attempts:
        if "held_top_left_pixel" in attempt:
            assert attempt["held_top_left_pixel"] == [pixel_value_of_frame(0)] * 4


def test_the_pixels_a_python_source_writes_are_read_by_another_process(
    start_tatolabd_running_project,
):
    """The producer writes in a node interpreter of its own; the consumer resolves
    the published id in a second one and sees those bytes.

    That the resolve succeeds at all is half the assertion: the slot is
    registered because the ring still holds it. A producer that let its
    texture go at the end of `process()` would unregister the id one line
    after publishing it, and this would fail on the refusal rather than on
    the pixels.
    """
    reports = run_scenario(
        start_tatolabd_running_project,
        "published_frames_reach_a_downstream_consumer",
        RING_DEPTH + 1,  # one report per frame read, plus the producer's
    )
    published = reports["TextureRingPublishingVideoSource"][0][
        "surface_ids_published"
    ]
    frames_read = reports["PublishedFramePixelReadingSink"]

    assert len(frames_read) == RING_DEPTH
    assert [frame["surface_id"] for frame in frames_read] == published
    for frame in frames_read:
        expected = pixel_value_of_frame(frame["frame_index"])
        assert frame["extent"] == [FRAME_WIDTH, FRAME_HEIGHT]
        assert frame["top_left_pixel"] == [expected] * 4, (
            f"frame {frame['frame_index']} read back "
            f"{frame['top_left_pixel']} rather than the {expected} its producer wrote"
        )


def test_the_producer_and_its_consumer_run_in_different_processes(
    start_tatolabd_running_project,
):
    """The premise the two assertions above rest on — one Python node per
    node interpreter, so the surface id really did cross a boundary."""
    reports = run_scenario(
        start_tatolabd_running_project,
        "published_frames_reach_a_downstream_consumer",
        RING_DEPTH + 1,  # one report per frame read, plus the producer's
    )
    producer_pid = reports["TextureRingPublishingVideoSource"][0]["pid"]
    consumer_pids = {frame["pid"] for frame in reports["PublishedFramePixelReadingSink"]}

    assert len(consumer_pids) == 1, f"the consumer reported from {consumer_pids}"
    assert producer_pid not in consumer_pids
