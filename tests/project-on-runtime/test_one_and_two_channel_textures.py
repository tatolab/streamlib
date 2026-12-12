# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""One- and two-channel textures flow from node to node on `tatolabd`: a Python node writes an
`r32_float` texture of its own, the Rust `TensorToTexture` turns a one-channel float32 tensor
into an `r32_float` texture and a two-channel float16 tensor into an `rg16_float` one, and a
downstream node reads the same values back out of each.
"""

from __future__ import annotations

from collections.abc import Callable

import pytest

from conftest import TatolabdUnderTest
from one_and_two_channel_texture_nodes import (
    FRAMES_TO_READ,
    PICTURE_HEIGHT,
    PICTURE_WIDTH,
)
from one_and_two_channel_texture_projects import (
    one_and_two_channel_textures_from_a_python_and_a_rust_node,
)

pytestmark = pytest.mark.requires_gpu

VALUES_READ_TIMEOUT_SECONDS = 180.0


def test_a_python_and_a_rust_node_each_publish_values_a_downstream_node_reads_back(
    start_tatolabd_running_project: Callable[..., TatolabdUnderTest],
):
    """Each of `FRAMES_TO_READ` frames of each texture reads back exactly the values written:
    the Python node's `r32_float` texture and `TensorToTexture`'s `r32_float` one as `[h, w]`
    float32, its `rg16_float` one as `[h, w, 2]` float16.

    Fail-without-fix: `r32_float` is no format a texture is acquired in, so the writer's ring
    refuses it, and `TensorToTexture` refuses the `[h, w, 1]` and `[h, w, 2]` tensors by their
    shape, so the reader reads nothing.
    """
    tatolabd = start_tatolabd_running_project(
        one_and_two_channel_textures_from_a_python_and_a_rust_node
    )
    read = tatolabd.await_marker(
        "ONE_AND_TWO_CHANNEL_VALUES_READ", timeout=VALUES_READ_TIMEOUT_SECONDS
    )
    tatolabd.interrupt()
    tatolabd.await_clean_exit()

    for name, (format, shape, dtype) in {
        "from_python": ("r32_float", [PICTURE_HEIGHT, PICTURE_WIDTH], "float32"),
        "from_rust": ("r32_float", [PICTURE_HEIGHT, PICTURE_WIDTH], "float32"),
        "from_rust_two_channel": (
            "rg16_float",
            [PICTURE_HEIGHT, PICTURE_WIDTH, 2],
            "float16",
        ),
    }.items():
        tally = read[name]
        assert tally["frames_read"] >= FRAMES_TO_READ, (name, tally)
        assert tally["frames_differing"] == 0, (name, tally)
        assert (tally["format"], tally["shape"], tally["dtype"]) == (format, shape, dtype), (
            name,
            tally,
        )
