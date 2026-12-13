# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The projects `test_cast_claim.py` starts on `tatolabd`: one probe off one real source.

The camera is what the lifetime probes need — only a real capture pool
recycles a slot underneath a held frame. The native test pattern serves the
probes that only need a real surface published by a real producer, so they run
on any GPU rather than only on a rig with a camera.
"""

from tatolab.camera import CameraSource
from tatolab.sdk import NodeReference, CompBuilder, graph_generator
from tatolab.testpattern import TestPatternSource

import cast_claim_probes
from camera_under_test import camera_source_config


def _add_the_camera(comp_builder: CompBuilder) -> NodeReference:
    return comp_builder.add(CameraSource, input_values=camera_source_config())


def _add_the_test_pattern(comp_builder: CompBuilder) -> NodeReference:
    return comp_builder.add(
        TestPatternSource, input_values={"width": 640, "height": 480}
    )


def _add_the_probe_off(
    comp_builder: CompBuilder, source: NodeReference, probe_class: type
) -> None:
    probe = comp_builder.add(probe_class)
    comp_builder.connect(source.output("video"), probe.input("video_from_upstream"))


@graph_generator
def the_held_image_frame_keeps_its_slot_probe_off_the_camera(
    comp_builder: CompBuilder,
) -> None:
    _add_the_probe_off(
        comp_builder,
        _add_the_camera(comp_builder),
        cast_claim_probes.TheHeldImageFrameKeepsItsSlotProbe,
    )


@graph_generator
def a_dropped_image_frame_releases_its_slot_probe_off_the_camera(
    comp_builder: CompBuilder,
) -> None:
    _add_the_probe_off(
        comp_builder,
        _add_the_camera(comp_builder),
        cast_claim_probes.ADroppedImageFrameReleasesItsSlotProbe,
    )


@graph_generator
def the_image_frame_reaches_its_pixels_bare_probe_off_the_test_pattern(
    comp_builder: CompBuilder,
) -> None:
    _add_the_probe_off(
        comp_builder,
        _add_the_test_pattern(comp_builder),
        cast_claim_probes.TheImageFrameReachesItsPixelsBareProbe,
    )


@graph_generator
def the_image_frame_reaches_its_pixels_as_a_device_tensor_probe_off_the_camera(
    comp_builder: CompBuilder,
) -> None:
    _add_the_probe_off(
        comp_builder,
        _add_the_camera(comp_builder),
        cast_claim_probes.TheImageFrameReachesItsPixelsAsADeviceTensorProbe,
    )


@graph_generator
def the_gpu_write_door_edits_the_frame_probe_off_the_test_pattern(
    comp_builder: CompBuilder,
) -> None:
    _add_the_probe_off(
        comp_builder,
        _add_the_test_pattern(comp_builder),
        cast_claim_probes.TheGpuWriteDoorEditsTheFrameProbe,
    )


@graph_generator
def the_gpu_write_door_edits_the_frame_probe_off_the_camera(comp_builder: CompBuilder) -> None:
    _add_the_probe_off(
        comp_builder,
        _add_the_camera(comp_builder),
        cast_claim_probes.TheGpuWriteDoorEditsTheFrameProbe,
    )


@graph_generator
def a_raise_inside_the_gpu_write_door_discards_the_edit_probe_off_the_test_pattern(
    comp_builder: CompBuilder,
) -> None:
    _add_the_probe_off(
        comp_builder,
        _add_the_test_pattern(comp_builder),
        cast_claim_probes.ARaiseInsideTheGpuWriteDoorDiscardsTheEditProbe,
    )


@graph_generator
def the_cpu_write_door_edits_the_frame_probe_off_the_test_pattern(
    comp_builder: CompBuilder,
) -> None:
    _add_the_probe_off(
        comp_builder,
        _add_the_test_pattern(comp_builder),
        cast_claim_probes.TheCpuWriteDoorEditsTheFrameProbe,
    )


@graph_generator
def the_cpu_write_door_edits_the_frame_probe_off_the_camera(comp_builder: CompBuilder) -> None:
    _add_the_probe_off(
        comp_builder,
        _add_the_camera(comp_builder),
        cast_claim_probes.TheCpuWriteDoorEditsTheFrameProbe,
    )


@graph_generator
def a_raise_inside_the_cpu_write_door_propagates_probe_off_the_test_pattern(
    comp_builder: CompBuilder,
) -> None:
    _add_the_probe_off(
        comp_builder,
        _add_the_test_pattern(comp_builder),
        cast_claim_probes.ARaiseInsideTheCpuWriteDoorPropagatesProbe,
    )


@graph_generator
def an_inner_cpu_door_keeps_the_outer_edit_probe_off_the_test_pattern(
    comp_builder: CompBuilder,
) -> None:
    _add_the_probe_off(
        comp_builder,
        _add_the_test_pattern(comp_builder),
        cast_claim_probes.AnInnerCpuDoorKeepsTheOuterEditProbe,
    )


@graph_generator
def an_inner_gpu_write_door_keeps_the_outer_edit_probe_off_the_test_pattern(
    comp_builder: CompBuilder,
) -> None:
    _add_the_probe_off(
        comp_builder,
        _add_the_test_pattern(comp_builder),
        cast_claim_probes.AnInnerGpuWriteDoorKeepsTheOuterEditProbe,
    )


@graph_generator
def a_cpu_door_inside_a_gpu_write_door_keeps_the_outer_edit_probe_off_the_test_pattern(
    comp_builder: CompBuilder,
) -> None:
    _add_the_probe_off(
        comp_builder,
        _add_the_test_pattern(comp_builder),
        cast_claim_probes.ACpuDoorInsideAGpuWriteDoorKeepsTheOuterEditProbe,
    )
