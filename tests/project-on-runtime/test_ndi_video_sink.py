# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`NdiVideoSink` on a runtime, sending through a stand-in for NDI's library built here.

NDI's own library is proprietary and never part of this repository, so these tests prove what
the node hands it: every byte of each picture, its extent, its rate and its color.
"""

import shutil
import subprocess
import sys
import time
from collections.abc import Callable
from pathlib import Path

import numpy
import pytest

from ndi_video_sink_probes import HIGH_DEFINITION, STANDARD_DEFINITION
from ndi_video_sink_projects import (
    high_definition_ramps_sent_over_ndi,
    standard_definition_ramps_sent_over_ndi,
)
from runtime_process_under_test import RuntimeProcessUnderTest

A_LATE_PICTURE = 30
PICTURES_TIMEOUT_SECONDS = 60.0


def uyvy_of_the_ramps(width: int, height: int, frames_before: int) -> numpy.ndarray:
    """The ramps `frames_before` frames moved them on to, as limited-range BT.709 UYVY, chroma sited on each pair's left pixel."""
    y, x = numpy.mgrid[0:height, 0:width]
    red, green = (x * 7 % 256) / 255, (y * 3 % 256) / 255
    blue = ((x * 5 + y + frames_before) % 256) / 255
    luma = 0.2126 * red + 0.7152 * green + 0.0722 * blue
    picture = numpy.empty((height, width * 2))
    picture[:, 1::2] = 16 + 219 * luma
    blue_difference = (blue - luma) / 1.8556
    red_difference = (red - luma) / 1.5748
    for byte, difference in ((0, blue_difference), (2, red_difference)):
        before = numpy.concatenate([difference[:, :1], difference[:, :-1]], axis=1)
        sited = 0.25 * before[:, 0::2] + 0.5 * difference[:, 0::2] + 0.25 * difference[:, 1::2]
        picture[:, byte::4] = 128 + 224 * sited
    return picture


def farthest_byte_apart(sent: numpy.ndarray, expected: numpy.ndarray) -> float:
    return numpy.abs(sent - expected).max()


def frames_before_the_picture(sent: numpy.ndarray) -> int:
    """How far on, from 0 to 255, the picture's first row says its blue ramp is."""
    width = sent.shape[1] // 2
    return min(
        range(256),
        key=lambda frames_before: farthest_byte_apart(
            sent[:1], uyvy_of_the_ramps(width, 1, frames_before)
        ),
    )


def await_file(path: Path) -> None:
    deadline = time.monotonic() + PICTURES_TIMEOUT_SECONDS
    while not path.exists():
        assert time.monotonic() < deadline, f"{path.name} never appeared"
        time.sleep(0.05)


@pytest.fixture
def ndi_stand_in(tmp_path: Path) -> "dict[str, str | None]":
    """The environment naming a stand-in library and the directory it writes pictures in."""
    compiler = shutil.which("cc")
    if compiler is None:
        pytest.skip("the stand-in for NDI's library is built with `cc`, which is not here")
    library = tmp_path / ("libndi.dylib" if sys.platform == "darwin" else "libndi.so.6")
    source = Path(__file__).with_name("ndi_library_stand_in.c")
    subprocess.run([compiler, "-shared", "-fPIC", "-o", library, source], check=True)
    return {"NDI_RUNTIME_DIR_V6": str(tmp_path), "NDI_STAND_IN_DIRECTORY": str(tmp_path)}


@pytest.mark.requires_gpu
@pytest.mark.parametrize(
    ("project", "extent"),
    [
        (standard_definition_ramps_sent_over_ndi, STANDARD_DEFINITION),
        (high_definition_ramps_sent_over_ndi, HIGH_DEFINITION),
    ],
)
def test_each_picture_reaches_ndi_as_uyvy_at_its_extent_and_rate(
    start_tatolabd_running_project: "Callable[..., RuntimeProcessUnderTest]",
    ndi_stand_in: "dict[str, str | None]",
    tmp_path: Path,
    project: "Callable[..., None]",
    extent: "tuple[int, int]",
):
    tatolabd = start_tatolabd_running_project(project, extra_environment=ndi_stand_in)
    await_file(tmp_path / f"picture-{A_LATE_PICTURE + 1}.uyvy")
    tatolabd.interrupt()
    tatolabd.await_clean_exit()

    sent_width = extent[0] - 1
    moments = []
    for index in (0, 1, 2, A_LATE_PICTURE):
        sent = numpy.fromfile(tmp_path / f"picture-{index}.uyvy", numpy.uint8)
        sent = sent.reshape(extent[1], sent_width * 2)
        moments.append(frames_before_the_picture(sent))
        apart = farthest_byte_apart(sent, uyvy_of_the_ramps(sent_width, extent[1], moments[-1]))
        assert apart <= 1.0, f"picture {index} differs by up to {apart}"
    assert len(set(moments)) == len(moments), f"a picture was sent twice: {moments}"
    facts, metadata = (tmp_path / f"picture-{A_LATE_PICTURE}.txt").read_text().split("\n")
    width, height, rate, pixel_format = facts.split()
    assert (int(width), int(height), pixel_format) == (sent_width, extent[1], "UYVY")
    assert metadata == '<ndi_color_info primaries="bt_709" transfer="bt_709" matrix="bt_709" />'
    numerator, denominator = map(int, rate.split("/"))
    assert 10 < numerator / denominator < 26
    assert (tmp_path / "destroyed").exists(), "the source is taken off the network at the stop"
