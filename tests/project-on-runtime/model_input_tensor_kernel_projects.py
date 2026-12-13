# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""One project per `ModelInputTensorKernel` scenario: a test-pattern frame fed to
one probe, which runs in a node interpreter of its own.

The matrix probe runs one fit per project — each kernel keeps one landing
texture of the frame's extent, and the engine's texture pool holds 16 of one
extent — so every fit case has a project of its own.
"""

from typing import Any

from tatolab.sdk import CompBuilder, graph_generator
from tatolab.testpattern import TestPatternSource

import model_input_tensor_kernel_probes


def _wire_a_test_pattern_into_probe(
    comp_builder: CompBuilder, probe_class: type, probe_input_values: "dict[str, Any] | None"
) -> None:
    pattern = comp_builder.add(
        TestPatternSource,
        input_values={
            "width": model_input_tensor_kernel_probes.FRAME_WIDTH,
            "height": model_input_tensor_kernel_probes.FRAME_HEIGHT,
        },
    )
    probe = comp_builder.add(probe_class, input_values=probe_input_values)
    comp_builder.connect(pattern.output("video"), probe.input("video_from_upstream"))


def _wire_a_test_pattern_into_the_matrix_probe(
    comp_builder: CompBuilder, fit_case_name: str, compile_with_the_wrong_mean: bool = False
) -> None:
    matrix_probe_input_values: "dict[str, Any]" = {"fit_case_name": fit_case_name}
    if compile_with_the_wrong_mean:
        matrix_probe_input_values["compile_with_the_wrong_mean"] = True
    _wire_a_test_pattern_into_probe(
        comp_builder,
        model_input_tensor_kernel_probes.ModelInputTensorMatrixProbe,
        matrix_probe_input_values,
    )


@graph_generator
def a_test_pattern_into_the_stretch_matrix_probe(comp_builder: CompBuilder) -> None:
    _wire_a_test_pattern_into_the_matrix_probe(comp_builder, "stretch")


@graph_generator
def a_test_pattern_into_the_letterbox_matrix_probe(comp_builder: CompBuilder) -> None:
    _wire_a_test_pattern_into_the_matrix_probe(comp_builder, "letterbox")


@graph_generator
def a_test_pattern_into_the_pad_bottom_right_matrix_probe(comp_builder: CompBuilder) -> None:
    _wire_a_test_pattern_into_the_matrix_probe(comp_builder, "pad_bottom_right")


@graph_generator
def a_test_pattern_into_the_pad_bottom_right_to_multiple_of_16_matrix_probe(
    comp_builder: CompBuilder,
) -> None:
    _wire_a_test_pattern_into_the_matrix_probe(
        comp_builder, "pad_bottom_right_to_multiple_of_16"
    )


@graph_generator
def a_test_pattern_into_the_letterbox_matrix_probe_with_the_wrong_mean(
    comp_builder: CompBuilder,
) -> None:
    """The comparison's negative control: the letterbox kernels compiled with a mean a tenth off."""
    _wire_a_test_pattern_into_the_matrix_probe(
        comp_builder, "letterbox", compile_with_the_wrong_mean=True
    )


@graph_generator
def a_test_pattern_into_the_non_rgba_source_refusal_probe(comp_builder: CompBuilder) -> None:
    _wire_a_test_pattern_into_probe(
        comp_builder, model_input_tensor_kernel_probes.NonRgbaSourceRefusalProbe, None
    )


@graph_generator
def a_test_pattern_into_the_pad_bottom_right_extent_change_probe(
    comp_builder: CompBuilder,
) -> None:
    _wire_a_test_pattern_into_probe(
        comp_builder, model_input_tensor_kernel_probes.PadBottomRightExtentChangeProbe, None
    )


MATRIX_COMP_BY_FIT_CASE_NAME = {
    "stretch": a_test_pattern_into_the_stretch_matrix_probe,
    "letterbox": a_test_pattern_into_the_letterbox_matrix_probe,
    "pad_bottom_right": a_test_pattern_into_the_pad_bottom_right_matrix_probe,
    "pad_bottom_right_to_multiple_of_16": (
        a_test_pattern_into_the_pad_bottom_right_to_multiple_of_16_matrix_probe
    ),
}
