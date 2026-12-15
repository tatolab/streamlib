# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""One project per frame program probe: the probe alone, or the importing reader behind the
producer of two rendered halves."""

from tatolab.sdk import CompBuilder, graph_generator

from graphics_kernel_probes import RenderedTextureFrameProducer

from frame_program_reading_probes import (
    HistoryFallbackFrameProgramProbe,
    ImportingFrameProgramReader,
    TensorWrittenBeforeAFrameProgramProbe,
)
from frame_program_probes import (
    HundredFramesOfAProgramProbe,
    RefusedFrameProgramDeclarationProbe,
    ResizedFrameProgramProbe,
)


@graph_generator
def hundred_frames_of_a_program_probe_alone(comp_builder: CompBuilder) -> None:
    comp_builder.add(HundredFramesOfAProgramProbe)


@graph_generator
def refused_frame_program_declaration_probe_alone(comp_builder: CompBuilder) -> None:
    comp_builder.add(RefusedFrameProgramDeclarationProbe)


@graph_generator
def resized_frame_program_probe_alone(comp_builder: CompBuilder) -> None:
    comp_builder.add(ResizedFrameProgramProbe)


@graph_generator
def an_upstream_frame_imported_into_a_frame_program(comp_builder: CompBuilder) -> None:
    producer = comp_builder.add(RenderedTextureFrameProducer)
    reader = comp_builder.add(ImportingFrameProgramReader)
    comp_builder.connect(producer.output("video_to_downstream"), reader.input("video_from_upstream"))


@graph_generator
def history_fallback_frame_program_probe_alone(comp_builder: CompBuilder) -> None:
    comp_builder.add(HistoryFallbackFrameProgramProbe)


@graph_generator
def tensor_written_before_a_frame_program_probe_alone(comp_builder: CompBuilder) -> None:
    comp_builder.add(TensorWrittenBeforeAFrameProgramProbe)
