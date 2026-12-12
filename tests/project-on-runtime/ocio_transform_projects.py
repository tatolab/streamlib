# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""One project per volume and OCIO probe."""

from tatolab.sdk import CompBuilder, graph_generator

from ocio_transform_probes import OcioMatchProbe, VolumeSliceProbe


@graph_generator
def volume_slice_probe_alone(comp_builder: CompBuilder) -> None:
    comp_builder.add(VolumeSliceProbe)


@graph_generator
def ocio_match_probe_alone(comp_builder: CompBuilder) -> None:
    comp_builder.add(OcioMatchProbe)
