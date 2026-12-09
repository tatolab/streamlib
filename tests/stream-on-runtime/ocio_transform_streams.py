# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""One stream per volume and OCIO probe."""

from tatolab.stream import StreamBuilder, graph_generator

from ocio_transform_probes import OcioMatchProbe, VolumeSliceProbe


@graph_generator
def volume_slice_probe_alone(stream_builder: StreamBuilder) -> None:
    stream_builder.add(VolumeSliceProbe)


@graph_generator
def ocio_match_probe_alone(stream_builder: StreamBuilder) -> None:
    stream_builder.add(OcioMatchProbe)
