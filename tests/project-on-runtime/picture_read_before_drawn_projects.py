# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The comp of the pictures read as they arrive: the frame-number source, read on the CPU,
redrawn by a GPU node in another helper and then read on the CPU, and read through a device
export."""

from tatolab.sdk import CompBuilder, graph_generator

from picture_read_before_drawn_probes import (
    ChecksFrameNumbersOnTheCpu,
    ChecksFrameNumbersThroughADeviceExport,
    FrameNumberBehindASlowPass,
    RedrawsFramesOnTheGpu,
)


@graph_generator
def pictures_read_in_other_processes_as_they_arrive(comp_builder: CompBuilder) -> None:
    source = comp_builder.add(FrameNumberBehindASlowPass)
    on_the_cpu = comp_builder.add(
        ChecksFrameNumbersOnTheCpu, name="on_the_cpu", input_values={"probe": "cpu readback"}
    )
    redrawing = comp_builder.add(RedrawsFramesOnTheGpu)
    after_the_redraw = comp_builder.add(
        ChecksFrameNumbersOnTheCpu, name="after_the_redraw", input_values={"probe": "gpu node in another helper"}
    )
    through_an_export = comp_builder.add(ChecksFrameNumbersThroughADeviceExport)
    comp_builder.connect(source.output("picture"), on_the_cpu.input("picture"))
    comp_builder.connect(source.output("picture"), redrawing.input("picture"))
    comp_builder.connect(redrawing.output("redrawn"), after_the_redraw.input("picture"))
    comp_builder.connect(source.output("picture"), through_an_export.input("picture"))
