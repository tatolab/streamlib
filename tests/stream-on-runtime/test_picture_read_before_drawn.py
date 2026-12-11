# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""No reader in another process sees a GPU node's picture before the GPU has finished drawing
it: each frame a reader receives holds, in every pixel, the frame number its timestamp names.

Lavapipe runs each submission as it is made, so it shows no overlap of the CPU and the GPU; on
the rig the source's slow pass is still running when a picture that was handed on too early is
read.
"""

import pytest

import picture_read_before_drawn_streams
from picture_read_before_drawn_probes import FRAMES_CHECKED

PROBES = ("cpu readback", "gpu node in another helper", "device export")


@pytest.mark.requires_gpu
def test_every_reader_sees_each_picture_fully_drawn(start_tatolabd_running_stream):
    tatolabd = start_tatolabd_running_stream(
        picture_read_before_drawn_streams.pictures_read_in_other_processes_as_they_arrive
    )
    for report_number in range(1, len(PROBES) + 1):
        tatolabd.await_marker("PROBE_RESULT", occurrence=report_number)
    tatolabd.interrupt()
    tatolabd.await_clean_exit()

    reports = {report["probe"]: report for report in tatolabd.marker_payloads("PROBE_RESULT")}
    assert set(reports) == set(PROBES), f"{reports}\n{tatolabd.stderr_text}"
    for probe, report in reports.items():
        if "failure" in report:
            pytest.fail(f"{probe} raised in its node interpreter:\n{report['failure']}")
        if "skipped" in report:
            assert probe == "device export", report
            continue
        assert report["frames_checked"] == FRAMES_CHECKED, report
        assert report["frames_holding_another_frame"] == [], (
            f"{probe} saw a picture before the GPU finished drawing it: {report['first_wrong']}"
        )
