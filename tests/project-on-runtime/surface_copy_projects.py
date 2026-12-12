# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""One project per surface-copy scenario: a test-pattern frame fed to one probe,
which runs in a node interpreter of its own."""

from typing import Any

from tatolab.sdk import CompBuilder, graph_generator
from tatolab.testpattern import TestPatternSource

import surface_copy_probes


def _wire_a_test_pattern_into_probe(
    comp_builder: CompBuilder, probe_class: type, probe_input_values: dict[str, Any]
) -> None:
    pattern = comp_builder.add(
        TestPatternSource,
        input_values={
            "width": surface_copy_probes.FRAME_WIDTH,
            "height": surface_copy_probes.FRAME_HEIGHT,
        },
    )
    probe = comp_builder.add(probe_class, input_values=probe_input_values)
    comp_builder.connect(pattern.output("video"), probe.input("video_from_upstream"))


@graph_generator
def a_test_pattern_into_the_frame_landing_probe(comp_builder: CompBuilder) -> None:
    _wire_a_test_pattern_into_probe(comp_builder, surface_copy_probes.FrameLandingProbe, {})


@graph_generator
def a_test_pattern_into_a_frame_landing_probe_skipping_the_copy(comp_builder: CompBuilder) -> None:
    """The landing check's negative control: the kernel reads a texture nothing copied into."""
    _wire_a_test_pattern_into_probe(
        comp_builder, surface_copy_probes.FrameLandingProbe, {"skip_copy": True}
    )


@graph_generator
def a_test_pattern_into_the_copy_refusal_probe(comp_builder: CompBuilder) -> None:
    _wire_a_test_pattern_into_probe(comp_builder, surface_copy_probes.CopyRefusalProbe, {})


PROJECT_BY_SCENARIO = {
    "frame_landing": a_test_pattern_into_the_frame_landing_probe,
    "frame_landing_negative_control": (
        a_test_pattern_into_a_frame_landing_probe_skipping_the_copy
    ),
    "CopyRefusalProbe": a_test_pattern_into_the_copy_refusal_probe,
}

