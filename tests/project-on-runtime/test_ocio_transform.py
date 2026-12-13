# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A volume texture drawn slice by slice and sampled in three dimensions from
Python, and an OCIO transform run on the GPU matching OCIO's own CPU result.

Each probe runs in its own node interpreter and reports one
`MARKER:PROBE_RESULT` JSON line.
"""

import pytest

import ocio_transform_projects
from test_mip_chain_floor import run_probe


@pytest.mark.requires_gpu
def test_each_slice_of_a_volume_is_drawn_and_read_back_in_three_dimensions(start_tatolabd_running_project):
    observed = run_probe(start_tatolabd_running_project, ocio_transform_projects.volume_slice_probe_alone)

    assert observed["red_by_slice"] == [slice_index * 40 for slice_index in range(6)], observed


@pytest.mark.requires_gpu
def test_an_ocio_transform_on_the_gpu_matches_ocios_cpu_result_as_its_live_values_change(
    start_tatolabd_running_project,
):
    observed = run_probe(start_tatolabd_running_project, ocio_transform_projects.ocio_match_probe_alone)

    aces, cube = observed["aces_display"], observed["grade_then_cube"]
    assert aces["lookup_tables"] > 0 and cube["volumes"] == 1, observed
    for name, transform in (("aces_display", aces), ("grade_then_cube", cube)):
        assert all(difference <= 1 for difference in transform["largest_difference_by_frame"]), (
            f"{name} strays from OCIO's CPU result: {transform}"
        )
        assert transform["frames_differ"], f"{name}'s live value changed nothing on the next frame"
