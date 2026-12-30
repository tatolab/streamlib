# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""One project per ray-tracing-kernel probe, each the probe alone.

A kernel probe needs no upstream: it builds its own acceleration structures,
acquires its own storage image and reports from `setup`, so its project is one
node.
"""

from tatolab.sdk import CompBuilder, graph_generator

from ray_tracing_kernel_probes import (
    AccelerationStructureHandleRefusalProbe,
    RayTracingBindingRefusalProbe,
    RaysTracedFromADispatchProbe,
    SceneOfMeshesMovedProbe,
    RayTracingBufferBindingRefusalProbe,
    RayTracingStageMismatchProbe,
    RayTracingTierAbsentRefusalProbe,
    TracedTriangleProbe,
)


@graph_generator
def traced_triangle_probe_alone(comp_builder: CompBuilder) -> None:
    comp_builder.add(TracedTriangleProbe)


@graph_generator
def ray_tracing_binding_refusal_probe_alone(comp_builder: CompBuilder) -> None:
    comp_builder.add(RayTracingBindingRefusalProbe)


@graph_generator
def ray_tracing_stage_mismatch_probe_alone(comp_builder: CompBuilder) -> None:
    comp_builder.add(RayTracingStageMismatchProbe)


@graph_generator
def ray_tracing_buffer_binding_refusal_probe_alone(comp_builder: CompBuilder) -> None:
    comp_builder.add(RayTracingBufferBindingRefusalProbe)


@graph_generator
def acceleration_structure_handle_refusal_probe_alone(comp_builder: CompBuilder) -> None:
    comp_builder.add(AccelerationStructureHandleRefusalProbe)


@graph_generator
def rays_traced_from_a_dispatch_probe_alone(comp_builder: CompBuilder) -> None:
    comp_builder.add(RaysTracedFromADispatchProbe)


@graph_generator
def scene_of_meshes_moved_probe_alone(comp_builder: CompBuilder) -> None:
    comp_builder.add(SceneOfMeshesMovedProbe)


@graph_generator
def ray_tracing_tier_absent_refusal_probe_alone(comp_builder: CompBuilder) -> None:
    comp_builder.add(RayTracingTierAbsentRefusalProbe)
