# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Named-binding ray tracing, from Python.

Ray tracing is an always-present capability of `GpuContext` on a device whose
extension chain carries `VK_KHR_ray_tracing_pipeline`; a device without it
refuses by name. Building a scene and tracing it — a bottom-level structure
over triangle geometry, a top-level one placing it, a trace into an acquired
storage image — needs nothing from the application but the node itself.

The acceleration structures are objects, not ids: nothing publishes one for
another node to resolve, so the handle a build returned is the whole way
to name it, and a trace binds the top-level one because that is what holds the
instances.

The stage claim is the case the plan singles out. A ray-tracing kernel's stage
set varies per kernel, so a binding declared for a stage this kernel has no
module for is a claim no trace could ever make true — and it is refused at the
`create_ray_tracing_kernel` line, where the multi-stage declaration is built.

`requires_gpu` does not cover the extension chain, so a device without
`VK_KHR_ray_tracing_pipeline` reports that refusal and the test skips on it
rather than failing on a capability the machine does not have.
"""

from collections.abc import Callable

import pytest

import ray_tracing_kernel_projects
from ray_tracing_kernel_probes import SCENE_BINDING, TRACED_OUTPUT_BINDING
from runtime_process_under_test import RuntimeProcessUnderTest

pytestmark = [
    pytest.mark.requires_gpu,
    pytest.mark.missing_on_macos_capability(reason="MoltenVK has no VK_KHR_ray_tracing_pipeline"),
]

PROBE_PROJECTS = {
    "TracedTriangleProbe": ray_tracing_kernel_projects.traced_triangle_probe_alone,
    "RayTracingBindingRefusalProbe": (
        ray_tracing_kernel_projects.ray_tracing_binding_refusal_probe_alone
    ),
    "RayTracingStageMismatchProbe": (
        ray_tracing_kernel_projects.ray_tracing_stage_mismatch_probe_alone
    ),
    "RayTracingBufferBindingRefusalProbe": (
        ray_tracing_kernel_projects.ray_tracing_buffer_binding_refusal_probe_alone
    ),
    "AccelerationStructureHandleRefusalProbe": (
        ray_tracing_kernel_projects.acceleration_structure_handle_refusal_probe_alone
    ),
    "RaysTracedFromADispatchProbe": (
        ray_tracing_kernel_projects.rays_traced_from_a_dispatch_probe_alone
    ),
    "SceneOfMeshesMovedProbe": ray_tracing_kernel_projects.scene_of_meshes_moved_probe_alone,
}


def run_probe(
    start_tatolabd_running_project: "Callable[..., RuntimeProcessUnderTest]", probe_class_name: str
) -> dict:
    """One probe, one observation dict — or a failure carrying the probe's own
    traceback, which names the cause better than a missing marker.

    A device with no ray-tracing chain skips: the probe reports the engine's
    own refusal, which is a capability statement rather than a defect.
    """
    tatolabd = start_tatolabd_running_project(PROBE_PROJECTS[probe_class_name])
    observation = tatolabd.await_marker("PROBE_RESULT")
    tatolabd.interrupt()
    tatolabd.await_clean_exit()
    assert isinstance(observation, dict), f"no parseable probe result:\n{tatolabd.stderr_text}"
    if "ray_tracing_unavailable" in observation:
        pytest.skip(observation["ray_tracing_unavailable"])
    if "failure" in observation:
        pytest.fail(f"the probe raised in its node interpreter:\n{observation['failure']}")
    return observation


def spelled_the_same_way(message: str) -> str:
    """A message with the two spellings of a binding kind — the wire's
    `storage_image` and the engine type's `StorageImage` — made comparable."""
    return message.lower().replace("_", "")


def test_a_python_node_builds_a_scene_and_traces_it(start_tatolabd_running_project):
    """The demo: a BLAS, a TLAS placing it, and a trace into a storage image,
    all from a node interpreter with no application-supplied bridge."""
    observed = run_probe(start_tatolabd_running_project, "TracedTriangleProbe")

    assert observed["traced"] is True
    assert observed["binding_names"] == [SCENE_BINDING, TRACED_OUTPUT_BINDING], (
        "the kernel reports the shaders' own binding names, which is what a "
        "trace resolves against"
    )
    assert observed["bottom_level_label"] == "python-triangle-blas"
    assert observed["top_level_label"] == "python-triangle-tlas", (
        "the label is all a structure hands back — no id string reaches Python"
    )
    assert observed["traced_output_surface_id"], (
        "the traced output is a surface this node acquired for itself"
    )


def test_a_binding_declared_for_a_stage_this_kernel_has_no_module_for_is_refused_at_construction(
    start_tatolabd_running_project,
):
    """The ticket's named validation case.

    A trace never revisits which stage reads what — the descriptor set layout
    is built once — so the mistake has to refuse where the multi-stage
    declaration is built. The traceback is asserted on, not just the message:
    "at construction" means the `create_ray_tracing_kernel` line raised and no
    kernel object was ever handed back to trace with.
    """
    observed = run_probe(start_tatolabd_running_project, "RayTracingStageMismatchProbe")

    stage_mismatch = observed["stage_mismatch"]
    assert SCENE_BINDING in stage_mismatch, stage_mismatch
    assert "any_hit" in stage_mismatch, (
        f"must name the stage that was claimed: {stage_mismatch}"
    )
    assert "no shader module" in stage_mismatch, (
        f"must say why the claim can never come true: {stage_mismatch}"
    )
    assert "ray_gen" in stage_mismatch, (
        f"must name the stages the kernel was built from: {stage_mismatch}"
    )

    raised_at = observed["stage_mismatch_traceback"]
    assert "create_ray_tracing_kernel" in raised_at, (
        f"the refusal must come from the construction line: {raised_at}"
    )
    assert ".trace(" not in raised_at, (
        f"a stage mismatch caught at the trace is caught too late: {raised_at}"
    )
    assert observed["the_corrected_declaration_traced"] is True, (
        "the same modules with the stage claim corrected must still trace, or "
        "the refusal rejected the scene rather than the declaration"
    )


def test_a_binding_the_shaders_do_not_declare_is_refused_at_construction(
    start_tatolabd_running_project,
):
    observed = run_probe(start_tatolabd_running_project, "RayTracingBindingRefusalProbe")

    unknown = observed["unknown_at_construction"]
    assert "ambient_occlusion_radius" in unknown, (
        f"must name the unknown binding: {unknown}"
    )
    assert SCENE_BINDING in unknown and TRACED_OUTPUT_BINDING in unknown, (
        f"must name what the shaders do declare: {unknown}"
    )


def test_a_binding_declared_as_the_wrong_kind_is_refused_at_construction(
    start_tatolabd_running_project,
):
    observed = run_probe(start_tatolabd_running_project, "RayTracingBindingRefusalProbe")

    mismatch = observed["kind_mismatch_at_construction"]
    assert SCENE_BINDING in mismatch, mismatch
    assert "storageimage" in spelled_the_same_way(mismatch), (
        f"must name the kind claimed: {mismatch}"
    )
    assert "accelerationstructure" in spelled_the_same_way(mismatch), (
        f"must name the kind the shaders declare: {mismatch}"
    )


def test_a_binding_the_shaders_do_not_declare_is_refused_at_the_trace(
    start_tatolabd_running_project,
):
    observed = run_probe(start_tatolabd_running_project, "RayTracingBindingRefusalProbe")

    unknown = observed["unknown_at_trace"]
    assert "ambient_occlusion_radius" in unknown, (
        f"must name the unknown binding: {unknown}"
    )
    assert SCENE_BINDING in unknown and TRACED_OUTPUT_BINDING in unknown, (
        f"must name what the shaders do declare: {unknown}"
    )


def test_an_unsupplied_binding_is_refused_naming_the_shaders_bindings(
    start_tatolabd_running_project,
):
    """No implicit default and no carried-over value — for the surface-bound
    binding and for the acceleration structure alike, which resolve through
    different registries and so are two separate refusals."""
    observed = run_probe(start_tatolabd_running_project, "RayTracingBindingRefusalProbe")

    missing_output = observed["missing_output_at_trace"]
    assert TRACED_OUTPUT_BINDING in missing_output, missing_output
    assert "not supplied" in missing_output, missing_output
    assert "do not persist between traces" in missing_output, (
        f"must say why there is no fallback: {missing_output}"
    )

    missing_scene = observed["missing_scene_at_trace"]
    assert SCENE_BINDING in missing_scene, missing_scene
    assert "not supplied" in missing_scene, missing_scene


def test_a_refused_trace_leaves_the_kernel_traceable(start_tatolabd_running_project):
    """Every refusal above raises before anything is submitted, so none of them
    strands the kernel holding half a trace's bindings."""
    observed = run_probe(start_tatolabd_running_project, "RayTracingBindingRefusalProbe")
    assert observed["traced_after_the_refusals"] is True


def test_a_uniform_buffer_binding_is_refused_naming_its_kind(
    start_tatolabd_running_project,
):
    """No escalate op mints a uniform buffer, so a uniform-buffer binding is
    refused by name rather than pointed at whatever the descriptor last held."""
    observed = run_probe(start_tatolabd_running_project, "RayTracingBufferBindingRefusalProbe")

    refusal = observed["buffer_kind_binding"]
    assert observed["buffer_binding"] in refusal, (
        f"must name the binding it cannot resolve: {refusal}"
    )
    assert "is uniform_buffer, which a trace cannot bind by surface id" in refusal, (
        refusal
    )


def test_an_acceleration_structure_binding_takes_a_handle_not_a_surface(
    start_tatolabd_running_project,
):
    """It is the one binding kind that cannot be spelled as an id string:
    nothing publishes an acceleration structure for another node to
    resolve."""
    observed = run_probe(
        start_tatolabd_running_project, "AccelerationStructureHandleRefusalProbe"
    )

    refusal = observed["a_surface_where_a_structure_belongs"]
    assert SCENE_BINDING in refusal, refusal
    assert "build_tlas" in refusal, (
        f"must name the builder whose handle it wants: {refusal}"
    )


def test_a_trace_binds_the_top_level_structure_not_a_bottom_level_one(
    start_tatolabd_running_project,
):
    """The top-level structure is what holds the instances, so binding the
    bottom-level one traces an empty scene — refused instead."""
    observed = run_probe(
        start_tatolabd_running_project, "AccelerationStructureHandleRefusalProbe"
    )

    refusal = observed["a_bottom_level_structure_at_the_trace"]
    assert SCENE_BINDING in refusal, refusal
    assert "bottom-level" in refusal and "top-level" in refusal, refusal


def test_an_instance_places_a_bottom_level_structure(start_tatolabd_running_project):
    """The other direction of the same discipline: a scene is built out of
    bottom-level structures, so a top-level one is not an instance."""
    observed = run_probe(
        start_tatolabd_running_project, "AccelerationStructureHandleRefusalProbe"
    )

    refusal = observed["a_top_level_structure_as_an_instance"]
    assert "top-level" in refusal, refusal
    assert "instance 0" in refusal, (
        f"must name which instance was wrong: {refusal}"
    )


def test_geometry_that_is_not_whole_triangles_is_refused(start_tatolabd_running_project):
    """A vertex is three floats and a triangle is three indices; a blob that is
    neither would build a structure over misread memory."""
    observed = run_probe(
        start_tatolabd_running_project, "AccelerationStructureHandleRefusalProbe"
    )

    vertices = observed["vertices_that_are_not_triangles"]
    assert "vertex" in vertices and "three" in vertices, vertices

    indices = observed["indices_that_are_not_triangles"]
    assert "triangle" in indices and "three" in indices, indices


def test_an_index_past_the_last_vertex_is_refused(start_tatolabd_running_project):
    """The build reads the vertex buffer through a device address no robustness
    guarantee bounds, so an index naming a vertex the caller did not supply
    reads out of bounds — and no validation layer can see it, because the index
    values live in device memory."""
    observed = run_probe(
        start_tatolabd_running_project, "AccelerationStructureHandleRefusalProbe"
    )

    refusal = observed["an_index_past_the_last_vertex"]
    assert "index 3" in refusal and "outside the 3 supplied" in refusal, refusal


def test_a_compute_kernel_traces_rays_inline_however_a_node_runs_it(start_tatolabd_running_project):
    """A shader's own ray query, over the handle `build_tlas` returned: the
    rays over the square hit it and the rest miss, whether the kernel is
    dispatched alone, in a pass list or by a retained frame program."""
    observed = run_probe(start_tatolabd_running_project, "RaysTracedFromADispatchProbe")

    the_left_half_hits = [1.0] * 32 + [0.0] * 32
    assert observed["alone"] == the_left_half_hits
    assert observed["in_a_pass_list"] == the_left_half_hits
    assert observed["in_a_frame_program"] == the_left_half_hits
    assert "top-level" in observed["a_bottom_level_structure"], observed


def test_a_scene_of_meshes_moves_between_frames_without_being_named_again(
    start_tatolabd_running_project,
):
    """The program is declared once over the scene's handle, and each frame's
    rays hit the mesh where it was last placed."""
    observed = run_probe(start_tatolabd_running_project, "SceneOfMeshesMovedProbe")

    assert observed["hit_in_each_frame"] == [[0, 31, 32], [16, 47, 32], [32, 63, 32]]
    assert "holds from 1 to 1" in observed["more_than_it_holds"], observed
    assert "56" in observed["half_a_record"], observed
    assert "24 each" in observed["a_corner_alone"], observed
