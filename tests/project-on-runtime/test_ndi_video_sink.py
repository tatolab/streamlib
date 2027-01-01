# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`NdiVideoSink` on a runtime, sending through a stand-in for NDI's library built here.

NDI's own library is proprietary and never part of this repository, so these tests prove what
the node hands it: every byte of each picture, its extent and its rate.
"""

import shutil
import subprocess
import sys
import time
from collections.abc import Callable
from pathlib import Path

import numpy
import pytest

from ndi_video_sink_probes import PICTURE_HEIGHT, PICTURE_WIDTH
from ndi_video_sink_projects import the_ramps_sent_over_ndi
from runtime_process_under_test import RuntimeProcessUnderTest

SENT_WIDTH = PICTURE_WIDTH - 1
A_LATE_PICTURE = 30
PICTURES_TIMEOUT_SECONDS = 60.0


def uyvy_of_the_ramps() -> numpy.ndarray:
    """The ramps as limited-range BT.601 UYVY, chroma sited on each pair's left pixel."""
    y, x = numpy.mgrid[0:PICTURE_HEIGHT, 0:SENT_WIDTH]
    red, green, blue = (x * 7 % 256) / 255, (y * 3 % 256) / 255, ((x * 5 + y) % 256) / 255
    luma = 0.299 * red + 0.587 * green + 0.114 * blue
    picture = numpy.empty((PICTURE_HEIGHT, SENT_WIDTH * 2))
    picture[:, 1::2] = 16 + 219 * luma
    for byte, difference in ((0, (blue - luma) / 1.772), (2, (red - luma) / 1.402)):
        before = numpy.concatenate([difference[:, :1], difference[:, :-1]], axis=1)
        sited = 0.25 * before[:, 0::2] + 0.5 * difference[:, 0::2] + 0.25 * difference[:, 1::2]
        picture[:, byte::4] = 128 + 224 * sited
    return picture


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
def test_each_picture_reaches_ndi_as_uyvy_at_its_extent_and_rate(
    start_tatolabd_running_project: "Callable[..., RuntimeProcessUnderTest]",
    ndi_stand_in: "dict[str, str | None]",
    tmp_path: Path,
):
    tatolabd = start_tatolabd_running_project(
        the_ramps_sent_over_ndi, extra_environment=ndi_stand_in
    )
    await_file(tmp_path / f"picture-{A_LATE_PICTURE + 1}.uyvy")
    tatolabd.interrupt()
    tatolabd.await_clean_exit()

    expected = uyvy_of_the_ramps()
    for index in (0, 1, A_LATE_PICTURE):
        sent = numpy.fromfile(tmp_path / f"picture-{index}.uyvy", numpy.uint8)
        difference = numpy.abs(sent.reshape(expected.shape) - expected)
        assert difference.max() <= 1.0, f"picture {index} differs by up to {difference.max()}"
    width, height, rate, pixel_format = (
        (tmp_path / f"picture-{A_LATE_PICTURE}.txt").read_text().split()
    )
    assert (int(width), int(height), pixel_format) == (SENT_WIDTH, PICTURE_HEIGHT, "UYVY")
    numerator, denominator = map(int, rate.split("/"))
    assert 10 < numerator / denominator < 26
    assert (tmp_path / "destroyed").exists(), "the source is taken off the network at the stop"
