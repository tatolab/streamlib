# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The stream of the pictures read as they arrive: the frame-number source, read on the CPU,
redrawn by a GPU node in another helper and then read on the CPU, and read through a device
export."""

from tatolab.stream import StreamBuilder, graph_generator

from picture_read_before_drawn_probes import (
    ChecksFrameNumbersOnTheCpu,
    ChecksFrameNumbersThroughADeviceExport,
    FrameNumberBehindASlowPass,
    RedrawsFramesOnTheGpu,
)


@graph_generator
def pictures_read_in_other_processes_as_they_arrive(stream_builder: StreamBuilder) -> None:
    source = stream_builder.add(FrameNumberBehindASlowPass)
    on_the_cpu = stream_builder.add(
        ChecksFrameNumbersOnTheCpu, name="on_the_cpu", input_values={"probe": "cpu readback"}
    )
    redrawing = stream_builder.add(RedrawsFramesOnTheGpu)
    after_the_redraw = stream_builder.add(
        ChecksFrameNumbersOnTheCpu, name="after_the_redraw", input_values={"probe": "gpu node in another helper"}
    )
    through_an_export = stream_builder.add(ChecksFrameNumbersThroughADeviceExport)
    stream_builder.connect(source.output("picture"), on_the_cpu.input("picture"))
    stream_builder.connect(source.output("picture"), redrawing.input("picture"))
    stream_builder.connect(redrawing.output("redrawn"), after_the_redraw.input("picture"))
    stream_builder.connect(source.output("picture"), through_an_export.input("picture"))
