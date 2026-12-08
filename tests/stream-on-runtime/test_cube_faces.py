# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A cube texture drawn face by face, filled and sampled by direction from
Python.

Each face is drawn its own colour, and a shader sampling straight along each
axis reads that face's colour back, from the faces as drawn and from a level
the fill made. Each probe runs in its own node interpreter and reports one
`MARKER:PROBE_RESULT` JSON line.
"""

import pytest

import cube_faces_streams
from cube_faces_probes import FACE_COLOURS, SAMPLED_LEVELS
from test_mip_chain_floor import run_probe

AXIS_NAMES = ["+X", "-X", "+Y", "-Y", "+Z", "-Z"]


@pytest.mark.requires_gpu
def test_each_axis_samples_its_own_face_at_level_zero_and_at_a_filled_level(
    start_tatolabd_running_stream,
):
    observed = run_probe(
        start_tatolabd_running_stream,
        cube_faces_streams.cube_axes_read_downstream,
    )

    assert observed["shape"][:2] == [32, 96], observed["shape"]
    for level, colours in zip(SAMPLED_LEVELS, observed["colour_by_level_and_face"]):
        for axis, expected, sampled in zip(AXIS_NAMES, FACE_COLOURS, colours):
            assert all(abs(got - want) <= 1 for got, want in zip(sampled, expected)), (
                f"{axis} at level {level} sampled {sampled}; its face is {list(expected)}"
            )


@pytest.mark.requires_gpu
def test_a_cube_or_face_draw_that_cannot_be_is_refused_by_name(
    start_tatolabd_running_stream,
):
    observed = run_probe(
        start_tatolabd_running_stream,
        cube_faces_streams.cube_refusal_probe_alone,
    )

    refusal = observed["faces_not_square"]
    assert "a cube's faces are square" in refusal, refusal
    refusal = observed["faces_for_fewer_targets"]
    assert "names 2 faces for 1 colour targets" in refusal, refusal
    refusal = observed["a_seventh_face"]
    assert "names array layer 6" in refusal, refusal
