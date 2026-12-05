# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""One stream per mesh-draw probe: each acquires its own targets and reports
from its body, so its stream is the probe alone."""

from tatolab.stream import StreamBuilder, graph_generator

from mesh_draw_probes import DepthTestedCubeDrawProbe, TensorDeformedCubeDrawProbe


@graph_generator
def depth_tested_cube_draw_probe_alone(stream_builder: StreamBuilder) -> None:
    stream_builder.add(DepthTestedCubeDrawProbe)


@graph_generator
def tensor_deformed_cube_draw_probe_alone(stream_builder: StreamBuilder) -> None:
    stream_builder.add(TensorDeformedCubeDrawProbe)
