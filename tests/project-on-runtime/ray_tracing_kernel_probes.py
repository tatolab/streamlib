# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Probes for named-binding ray tracing, from where a kernel really runs.

A probe builds its own scene — a bottom-level structure over triangle
geometry, a top-level one placing it — and its own kernel in its body where
the capability is Full, then traces into a storage image it acquired. Every
probe runs in a node interpreter of its own and reports one `MARKER:PROBE_RESULT`
JSON line.

What is worth breaking a build over is that a Python node can trace at
all — no application-supplied bridge, no acceleration-structure id string, the
handle a build returned being the whole way to name it — and that every way of
getting the bindings wrong is refused by name, the stage ones before a kernel
exists.

A device without `VK_KHR_ray_tracing_pipeline` can build neither structures nor
pipelines, so a probe that meets that refusal reports it rather than failing:
it is a capability the `requires_gpu` marker does not cover.
"""

import json
import os
import struct
import traceback
from collections.abc import Sequence

from tatolab.sdk import (
    AccelerationStructureHandle,
    GpuContextFullAccess,
    GpuSurfaceHandle,
    RayTracingKernel,
    RuntimeContextFullAccess,
    log,
    node,
)

SURFACE_WIDTH = 64
SURFACE_HEIGHT = 64

TRACED_OUTPUT_FORMAT = "rgba8_unorm"
TRACED_OUTPUT_TEXTURE_USAGE = [
    "storage_binding",
    "texture_binding",
    "copy_src",
    "copy_dst",
]

RESULT_MARKER = "MARKER:PROBE_RESULT "

# What the escalate handler says when the device has no ray-tracing chain. A
# probe that sees it reports it, and the test skips on it.
RAY_TRACING_UNAVAILABLE = "VK_KHR_ray_tracing_pipeline"

# The ray-gen stage's own names for the two resources it binds. One takes the
# handle `build_tlas` returned; the other takes a surface.
SCENE_BINDING = "scene_structure"
TRACED_OUTPUT_BINDING = "traced_output_image"

RAY_GENERATION_SLANG = """\
[[vk::binding(0, 0)]] RaytracingAccelerationStructure scene_structure;
[[vk::binding(1, 0)]] [format("rgba8")] RWTexture2D<float4> traced_output_image;
struct RayPayload { float3 color; };
void main() {
    float2 in_view =
        (float2(DispatchRaysIndex().xy) + float2(0.5)) / float2(DispatchRaysDimensions().xy) * 2.0 - 1.0;
    RayDesc ray;
    ray.Origin = float3(in_view, 0.0);
    ray.TMin = 0.001;
    ray.Direction = float3(0.0, 0.0, 1.0);
    ray.TMax = 10.0;
    RayPayload payload;
    payload.color = float3(0.0);
    TraceRay(scene_structure, RAY_FLAG_FORCE_OPAQUE, 0xff, 0, 0, 0, ray, payload);
    traced_output_image[DispatchRaysIndex().xy] = float4(payload.color, 1.0);
}
"""

MISS_SLANG = """\
struct RayPayload { float3 color; };
void main(inout RayPayload payload) { payload.color = float3(0.0, 0.0, 1.0); }
"""

CLOSEST_HIT_SLANG = """\
struct RayPayload { float3 color; };
void main(inout RayPayload payload, BuiltInTriangleIntersectionAttributes hit) {
    payload.color = float3(0.0, 1.0, 0.0);
}
"""

# A third binding no trace can name a surface for: no escalate op mints a
# uniform buffer, so nothing resolves one by surface id.
RAY_GENERATION_WITH_A_UNIFORM_BUFFER_SLANG = """\
[[vk::binding(0, 0)]] RaytracingAccelerationStructure scene_structure;
[[vk::binding(1, 0)]] [format("rgba8")] RWTexture2D<float4> traced_output_image;
struct TintBlock { float4 tint; };
[[vk::binding(2, 0)]] ConstantBuffer<TintBlock> tint_block;
struct RayPayload { float3 color; };
void main() {
    float2 in_view =
        (float2(DispatchRaysIndex().xy) + float2(0.5)) / float2(DispatchRaysDimensions().xy) * 2.0 - 1.0;
    RayDesc ray;
    ray.Origin = float3(in_view, 0.0);
    ray.TMin = 0.001;
    ray.Direction = float3(0.0, 0.0, 1.0);
    ray.TMax = 10.0;
    RayPayload payload;
    payload.color = float3(0.0);
    TraceRay(scene_structure, RAY_FLAG_FORCE_OPAQUE, 0xff, 0, 0, 0, ray, payload);
    traced_output_image[DispatchRaysIndex().xy] = float4(payload.color * tint_block.tint.rgb, 1.0);
}
"""

# One triangle in front of every ray the grid casts.
TRIANGLE_VERTICES = [-1.0, -1.0, 0.5, 3.0, -1.0, 0.5, -1.0, 3.0, 0.5]
TRIANGLE_INDICES = [0, 1, 2]

# Two general groups — ray-gen and miss — and one triangles hit group, in the
# order the shader binding table is laid out. A group names its modules by
# index into `stages`, because two modules can fill the same stage.
RAY_TRACING_STAGES = [
    {"stage": "ray_gen", "source": RAY_GENERATION_SLANG},
    {"stage": "miss", "source": MISS_SLANG},
    {"stage": "closest_hit", "source": CLOSEST_HIT_SLANG},
]
RAY_TRACING_GROUPS = [
    {"kind": "general", "general_stage": 0},
    {"kind": "general", "general_stage": 1},
    {"kind": "triangles_hit", "closest_hit_stage": 2},
]

# Only the ray-gen module reads either binding, and this kernel has no any-hit
# module at all — which is the stage claim no trace could ever make true.
# Spelled out because a dict's value type is invariant: the shape has to be the
# parameter's own, not the narrower one this literal would otherwise infer.
DECLARED_BINDINGS: dict[str, str | tuple[str, Sequence[str]]] = {
    SCENE_BINDING: ("acceleration_structure", ["ray_gen"]),
    TRACED_OUTPUT_BINDING: ("storage_image", ["ray_gen"]),
}


def _report(probe_body) -> None:
    """One result line per probe, success or failure — the failure carries the
    traceback so the test fails on the cause rather than a missing marker."""
    try:
        observation = probe_body()
    except BaseException:  # noqa: BLE001 — re-raised by the asserting test
        observation = {"failure": traceback.format_exc()}
    log.info(RESULT_MARKER + json.dumps({"pid": os.getpid(), **observation}))


def _refusal_of(refused_call) -> str:
    """The message a wrong call raises, or a failure if it did not raise."""
    try:
        refused_call()
    except Exception as refusal:  # noqa: BLE001 — the refusal is the subject
        return str(refusal)
    raise AssertionError("the call was accepted; it should have been refused")


def _refusal_traceback_of(refused_call) -> str:
    """The traceback a wrong call raises, so a test can assert *which line*
    refused — construction or dispatch — rather than only what it said."""
    try:
        refused_call()
    except Exception:  # noqa: BLE001 — the refusal is the subject
        return traceback.format_exc()
    raise AssertionError("the call was accepted; it should have been refused")


def _traced_triangle_kernel(
    gpu: GpuContextFullAccess,
    bindings: dict[str, str | tuple[str, Sequence[str]]],
):
    """The conformance kernel: ray-gen, miss and closest-hit over one scene."""
    return gpu.create_ray_tracing_kernel(
        stages=RAY_TRACING_STAGES,
        groups=RAY_TRACING_GROUPS,
        bindings=bindings,
        label="python-traced-triangle",
    )


class _RayTracingKernelProbeBase:
    """Builds the scene, the kernel and the traced output, and reports, from the
    node's body.

    Nothing upstream is needed: the probe acquires its own storage image, which
    is the point — a trace's output is an engine-owned texture the node
    names, not something handed to it.
    """

    # Declared, not merely assigned: `report_from` assigns them inside a nested
    # closure, which a type checker does not walk for attribute inference.
    _gpu_full_access: GpuContextFullAccess
    _kernel: RayTracingKernel
    _bottom_level_structure: AccelerationStructureHandle
    _top_level_structure: AccelerationStructureHandle
    _traced_output: GpuSurfaceHandle

    def report_from(self, ctx: RuntimeContextFullAccess) -> None:
        def observe() -> dict:
            gpu = ctx.gpu_full_access
            self._gpu_full_access = gpu
            try:
                self._bottom_level_structure = gpu.build_triangles_blas(
                    vertices=TRIANGLE_VERTICES,
                    indices=TRIANGLE_INDICES,
                    label="python-triangle-blas",
                )
                self._top_level_structure = gpu.build_tlas(
                    instances=[{"blas": self._bottom_level_structure}],
                    label="python-triangle-tlas",
                )
                self._kernel = _traced_triangle_kernel(gpu, DECLARED_BINDINGS)
            except Exception as refusal:  # noqa: BLE001 — reported, then skipped on
                if RAY_TRACING_UNAVAILABLE in str(refusal):
                    return {"ray_tracing_unavailable": str(refusal)}
                raise
            self._traced_output = gpu.acquire_texture(
                SURFACE_WIDTH,
                SURFACE_HEIGHT,
                TRACED_OUTPUT_FORMAT,
                TRACED_OUTPUT_TEXTURE_USAGE,
            )
            return self.observe()

        _report(observe)

    def trace_the_conformance_grid(self) -> None:
        """The one trace every probe here spells the same way."""
        self._kernel.trace(
            bindings={
                SCENE_BINDING: self._top_level_structure,
                TRACED_OUTPUT_BINDING: self._traced_output,
            },
            grid=(SURFACE_WIDTH, SURFACE_HEIGHT, 1),
        )

    def observe(self) -> dict:
        raise NotImplementedError


class _TracedTriangleProbe(_RayTracingKernelProbeBase):
    def observe(self) -> dict:
        self.trace_the_conformance_grid()
        # Twice, over the same scene: the kernel keeps no binding state, so a
        # second trace that needed the first one's descriptors would fail here
        # rather than in whatever runs next.
        self.trace_the_conformance_grid()
        return {
            "traced": True,
            "binding_names": list(self._kernel.binding_names),
            "bottom_level_label": self._bottom_level_structure.label,
            "top_level_label": self._top_level_structure.label,
            "traced_output_surface_id": self._traced_output.surface_id,
        }


@node.meta(description="Builds a BLAS and a TLAS and traces them into a storage image")
@node(execution="manual")
def TracedTriangleProbe(*, ctx: RuntimeContextFullAccess) -> None:
    """The demo: a Python node builds a scene and traces it.

    No bridge is installed anywhere, and no acceleration-structure id string
    reaches Python — the handle each build returned is the whole way to name
    it.
    """
    _TracedTriangleProbe().report_from(ctx)


class _RayTracingBindingRefusalProbe(_RayTracingKernelProbeBase):
    def observe(self) -> dict:
        gpu = self._gpu_full_access
        grid = (SURFACE_WIDTH, SURFACE_HEIGHT, 1)

        unknown_at_construction = _refusal_of(
            lambda: _traced_triangle_kernel(
                gpu,
                {
                    **DECLARED_BINDINGS,
                    "ambient_occlusion_radius": ("storage_image", ["ray_gen"]),
                },
            )
        )
        kind_mismatch_at_construction = _refusal_of(
            lambda: _traced_triangle_kernel(
                gpu,
                {
                    SCENE_BINDING: ("storage_image", ["ray_gen"]),
                    TRACED_OUTPUT_BINDING: ("storage_image", ["ray_gen"]),
                },
            )
        )

        unknown_at_trace = _refusal_of(
            lambda: self._kernel.trace(
                bindings={
                    SCENE_BINDING: self._top_level_structure,
                    TRACED_OUTPUT_BINDING: self._traced_output,
                    "ambient_occlusion_radius": self._traced_output,
                },
                grid=grid,
            )
        )
        missing_output_at_trace = _refusal_of(
            lambda: self._kernel.trace(
                bindings={SCENE_BINDING: self._top_level_structure},
                grid=grid,
            )
        )
        missing_scene_at_trace = _refusal_of(
            lambda: self._kernel.trace(
                bindings={TRACED_OUTPUT_BINDING: self._traced_output},
                grid=grid,
            )
        )

        # The kernel still traces: every refusal above raised before anything
        # was submitted, so none of them left it holding half a trace's state.
        self.trace_the_conformance_grid()
        return {
            "unknown_at_construction": unknown_at_construction,
            "kind_mismatch_at_construction": kind_mismatch_at_construction,
            "unknown_at_trace": unknown_at_trace,
            "missing_output_at_trace": missing_output_at_trace,
            "missing_scene_at_trace": missing_scene_at_trace,
            "traced_after_the_refusals": True,
            "binding_names": list(self._kernel.binding_names),
        }


@node.meta(description="Every way of getting a trace's bindings wrong, refused by name")
@node(execution="manual")
def RayTracingBindingRefusalProbe(*, ctx: RuntimeContextFullAccess) -> None:
    """Unknown, missing and kind-mismatched, each raising with a message naming
    what the shaders actually declare."""
    _RayTracingBindingRefusalProbe().report_from(ctx)


class _RayTracingStageMismatchProbe(_RayTracingKernelProbeBase):
    def observe(self) -> dict:
        gpu = self._gpu_full_access

        def declare_the_scene_for_a_stage_this_kernel_has_no_module_for() -> None:
            _traced_triangle_kernel(
                gpu,
                {
                    SCENE_BINDING: ("acceleration_structure", ["any_hit"]),
                    TRACED_OUTPUT_BINDING: ("storage_image", ["ray_gen"]),
                },
            )

        stage_mismatch = _refusal_of(
            declare_the_scene_for_a_stage_this_kernel_has_no_module_for
        )
        stage_mismatch_traceback = _refusal_traceback_of(
            declare_the_scene_for_a_stage_this_kernel_has_no_module_for
        )

        # The same modules with the stage claim corrected build and trace, so
        # what the refusal rejected is the declaration and not the scene.
        self.trace_the_conformance_grid()
        return {
            "stage_mismatch": stage_mismatch,
            "stage_mismatch_traceback": stage_mismatch_traceback,
            "the_corrected_declaration_traced": True,
        }


@node.meta(description="A binding declared for a stage this kernel has no module for")
@node(execution="manual")
def RayTracingStageMismatchProbe(*, ctx: RuntimeContextFullAccess) -> None:
    """The ticket's named validation case, at the line it belongs to.

    This kernel is built from ray-gen, miss and closest-hit modules and no
    other, so declaring a binding for `any_hit` is a claim no trace could ever
    make true — and a trace never revisits which stage reads what. The
    traceback proves the `create_ray_tracing_kernel` line raised: there is no
    kernel object to trace with afterwards.
    """
    _RayTracingStageMismatchProbe().report_from(ctx)


class _RayTracingBufferBindingRefusalProbe(_RayTracingKernelProbeBase):
    def observe(self) -> dict:
        tinted = self._gpu_full_access.create_ray_tracing_kernel(
            stages=[
                {"stage": "ray_gen", "source": RAY_GENERATION_WITH_A_UNIFORM_BUFFER_SLANG},
                {"stage": "miss", "source": MISS_SLANG},
                {"stage": "closest_hit", "source": CLOSEST_HIT_SLANG},
            ],
            groups=RAY_TRACING_GROUPS,
            label="python-tinted-traced-triangle",
        )
        binding_names = list(tinted.binding_names)
        buffer_binding = binding_names[2]
        buffer_kind_binding = _refusal_of(
            lambda: tinted.trace(
                bindings={
                    SCENE_BINDING: self._top_level_structure,
                    TRACED_OUTPUT_BINDING: self._traced_output,
                    buffer_binding: self._traced_output,
                },
                grid=(SURFACE_WIDTH, SURFACE_HEIGHT, 1),
            )
        )
        return {
            "binding_names": binding_names,
            "buffer_binding": buffer_binding,
            "buffer_kind_binding": buffer_kind_binding,
        }


@node.meta(description="A uniform-buffer binding a trace cannot name a surface for")
@node(execution="manual")
def RayTracingBufferBindingRefusalProbe(*, ctx: RuntimeContextFullAccess) -> None:
    """A uniform-buffer binding is reflected, and refused at the trace.

    The name is read back off the kernel rather than spelled here — how
    reflection names a uniform block is the shader's business, and the refusal
    has to name whatever it named.
    """
    _RayTracingBufferBindingRefusalProbe().report_from(ctx)


class _AccelerationStructureHandleRefusalProbe(_RayTracingKernelProbeBase):
    def observe(self) -> dict:
        gpu = self._gpu_full_access
        grid = (SURFACE_WIDTH, SURFACE_HEIGHT, 1)

        a_surface_where_a_structure_belongs = _refusal_of(
            lambda: self._kernel.trace(
                bindings={
                    SCENE_BINDING: self._traced_output,
                    TRACED_OUTPUT_BINDING: self._traced_output,
                },
                grid=grid,
            )
        )
        a_bottom_level_structure_at_the_trace = _refusal_of(
            lambda: self._kernel.trace(
                bindings={
                    SCENE_BINDING: self._bottom_level_structure,
                    TRACED_OUTPUT_BINDING: self._traced_output,
                },
                grid=grid,
            )
        )
        a_top_level_structure_as_an_instance = _refusal_of(
            lambda: gpu.build_tlas(instances=[{"blas": self._top_level_structure}])
        )
        vertices_that_are_not_triangles = _refusal_of(
            lambda: gpu.build_triangles_blas(
                vertices=[0.0, 1.0, 2.0, 3.0], indices=TRIANGLE_INDICES
            )
        )
        indices_that_are_not_triangles = _refusal_of(
            lambda: gpu.build_triangles_blas(
                vertices=TRIANGLE_VERTICES, indices=[0, 1]
            )
        )
        an_index_past_the_last_vertex = _refusal_of(
            lambda: gpu.build_triangles_blas(
                vertices=TRIANGLE_VERTICES, indices=[0, 1, 3]
            )
        )
        return {
            "a_surface_where_a_structure_belongs": a_surface_where_a_structure_belongs,
            "a_bottom_level_structure_at_the_trace": a_bottom_level_structure_at_the_trace,
            "a_top_level_structure_as_an_instance": a_top_level_structure_as_an_instance,
            "vertices_that_are_not_triangles": vertices_that_are_not_triangles,
            "indices_that_are_not_triangles": indices_that_are_not_triangles,
            "an_index_past_the_last_vertex": an_index_past_the_last_vertex,
        }


@node.meta(description="An acceleration structure is named by its handle, or not at all")
@node(execution="manual")
def AccelerationStructureHandleRefusalProbe(*, ctx: RuntimeContextFullAccess) -> None:
    """Nothing publishes an acceleration structure for another node to
    resolve, so a surface id is not a spelling for one — and the structure a
    trace binds is the top-level one, which is what holds the instances."""
    _AccelerationStructureHandleRefusalProbe().report_from(ctx)


# What every ray-tracing constructor says on a device without the tier.
RAY_TRACING_TIER_ABSENT = "the ray-tracing tier is absent"


@node.meta(description="Ray-tracing constructors refuse in a node's body naming the absent tier")
@node(execution="manual")
def RayTracingTierAbsentRefusalProbe(
    *,
    ctx: RuntimeContextFullAccess,
) -> None:
    """Each ray-tracing constructor called from the node's body, answered or refused.

    Reports `tier_present` when the device builds both, so the asserting test
    can say the device is out of its scope rather than pass on it.
    """

    def observe() -> dict:
        gpu = ctx.gpu_full_access
        refusals: dict[str, str] = {}
        try:
            gpu.build_triangles_blas(
                vertices=TRIANGLE_VERTICES,
                indices=TRIANGLE_INDICES,
                label="python-triangle-blas",
            )
        except Exception as refusal:  # noqa: BLE001 — the refusal is the subject
            refusals["build_triangles_blas"] = str(refusal)
        try:
            _traced_triangle_kernel(gpu, DECLARED_BINDINGS)
        except Exception as refusal:  # noqa: BLE001 — the refusal is the subject
            refusals["create_ray_tracing_kernel"] = str(refusal)
        if not refusals:
            return {"tier_present": True}
        return {"refusals": refusals}

    _report(observe)


# One ray per element of the tensor, side by side across a square that covers
# the left half of them: 1 where the ray hit, 0 where it missed.
RAYS_FROM_A_DISPATCH_SHAPE = [64]
RAYS_FROM_A_DISPATCH_BINDINGS = {
    SCENE_BINDING: "acceleration_structure",
    "rays_that_hit": "storage_buffer",
}
RAYS_FROM_A_DISPATCH_SLANG = """\
[[vk::binding(0, 0)]] RaytracingAccelerationStructure scene_structure;
[[vk::binding(1, 0)]] RWStructuredBuffer<float> rays_that_hit;
[numthreads(64, 1, 1)]
void main(uint3 invocation : SV_DispatchThreadID) {
    RayDesc ray;
    ray.Origin = float3((float(invocation.x) + 0.5) / 32.0 - 1.0, 0.0, 1.0);
    ray.TMin = 0.001;
    ray.Direction = float3(0.0, 0.0, -1.0);
    ray.TMax = 10.0;
    RayQuery<RAY_FLAG_FORCE_OPAQUE | RAY_FLAG_ACCEPT_FIRST_HIT_AND_END_SEARCH> query;
    query.TraceRayInline(scene_structure, RAY_FLAG_NONE, 0xff, ray);
    query.Proceed();
    rays_that_hit[invocation.x] = query.CommittedStatus() == COMMITTED_TRIANGLE_HIT ? 1.0 : 0.0;
}
"""
LEFT_HALF_VERTICES = [-1.0, -1.0, 0.0, 0.0, -1.0, 0.0, 0.0, 1.0, 0.0, -1.0, 1.0, 0.0]
LEFT_HALF_INDICES = [0, 1, 2, 0, 2, 3]

# What a device without ray queries says of a shader tracing rays inline.
RAY_QUERIES_UNAVAILABLE = "RayQueryKHR"


def _read_back(hits) -> list[float]:
    """What the shader wrote into the storage buffer `hits`."""
    hits.lock(read_only=True)
    try:
        return hits.as_numpy().tolist()
    finally:
        hits.unlock()


@node.meta(description="A dispatch, alone, in a pass list and in a frame program, traces rays inline")
@node(execution="manual")
def RaysTracedFromADispatchProbe(*, ctx: RuntimeContextFullAccess) -> None:
    """Traces one row of rays through a scene from an ordinary compute kernel,
    each of the three ways a node runs one, and reports which rays hit."""

    def observe() -> dict:
        gpu = ctx.gpu_full_access
        try:
            left_half = gpu.build_triangles_blas(
                vertices=LEFT_HALF_VERTICES, indices=LEFT_HALF_INDICES
            )
            scene = gpu.build_tlas(instances=[{"blas": left_half}])
            kernel = ctx.gpu_limited_access.create_compute_kernel(
                source=RAYS_FROM_A_DISPATCH_SLANG, bindings=RAYS_FROM_A_DISPATCH_BINDINGS
            )
        except Exception as refusal:  # noqa: BLE001 — reported, then skipped on
            if RAY_TRACING_UNAVAILABLE in str(refusal) or RAY_QUERIES_UNAVAILABLE in str(refusal):
                return {"ray_tracing_unavailable": str(refusal)}
            raise

        def rays_that_hit(run_the_dispatch) -> list[float]:
            with gpu.acquire_storage_buffer(RAYS_FROM_A_DISPATCH_SHAPE, "float32") as hits:
                run_the_dispatch({SCENE_BINDING: scene, "rays_that_hit": hits})
                return _read_back(hits)

        def in_a_pass_list(bindings) -> None:
            with gpu.pass_list() as frame:
                frame.dispatch(kernel, bindings, group_count=(1, 1, 1))

        def in_a_frame_program(bindings) -> None:
            program = gpu.frame_program("rays-from-a-dispatch")
            with program.declare() as declaration:
                declaration.dispatch(kernel, bindings, group_count=(1, 1, 1))
            for _ in range(3):
                with program.frame():
                    pass

        return {
            "alone": rays_that_hit(
                lambda bindings: kernel.dispatch(bindings, group_count=(1, 1, 1))
            ),
            "in_a_pass_list": rays_that_hit(in_a_pass_list),
            "in_a_frame_program": rays_that_hit(in_a_frame_program),
            "a_bottom_level_structure": _refusal_of(
                lambda: rays_that_hit(
                    lambda bindings: kernel.dispatch(
                        {**bindings, SCENE_BINDING: left_half}, group_count=(1, 1, 1)
                    )
                )
            ),
        }

    _report(observe)


# The left half's two triangles as corners of six floats, the position in the
# last three, which is what a geometry buffer of a drawing looks like.
CORNER_FLOATS = 6
CORNERS_OF_THE_LEFT_HALF = [
    value
    for index in LEFT_HALF_INDICES
    for value in (0.0, 0.0, 1.0, *LEFT_HALF_VERTICES[3 * index : 3 * index + 3])
]


def _the_left_half_moved(across: float) -> bytes:
    transform = [1.0, 0.0, 0.0, across, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0]
    return struct.pack("<12f2I", *transform, 0, 0xFF)


@node.meta(description="A scene of a geometry buffer's meshes, moved between a frame program's frames")
@node(execution="manual")
def SceneOfMeshesMovedProbe(*, ctx: RuntimeContextFullAccess) -> None:
    """Builds a scene over a geometry buffer, and moves
    its one mesh between the frames of a program that never names it again."""

    def observe() -> dict:
        gpu = ctx.gpu_full_access
        corners = struct.pack(f"<{len(CORNERS_OF_THE_LEFT_HALF)}f", *CORNERS_OF_THE_LEFT_HALF)
        try:
            vertices = gpu.create_geometry_buffer(corners, ["vertex", "acceleration_structure_input"])
            kernel = ctx.gpu_limited_access.create_compute_kernel(
                source=RAYS_FROM_A_DISPATCH_SLANG, bindings=RAYS_FROM_A_DISPATCH_BINDINGS
            )
        except Exception as refusal:  # noqa: BLE001 — reported, then skipped on
            if RAY_TRACING_UNAVAILABLE in str(refusal) or RAY_QUERIES_UNAVAILABLE in str(refusal):
                return {"ray_tracing_unavailable": str(refusal)}
            raise
        scene = gpu.build_scene_of_triangle_meshes(
            vertices, 4 * CORNER_FLOATS, [(0, 6)], _the_left_half_moved(0.0), position_offset=12,
            boxes=struct.pack("<6f", -1.0, -1.0, 0.0, 0.0, 1.0, 0.0),
        )
        a_corner_alone = _refusal_of(
            lambda: gpu.build_scene_of_triangle_meshes(
                vertices, 4 * CORNER_FLOATS, [(0, 6)], _the_left_half_moved(0.0), position_offset=12, boxes=bytes(12)
            )
        )
        vertices = None
        hit_in_each_frame = []
        with gpu.acquire_storage_buffer(RAYS_FROM_A_DISPATCH_SHAPE, "float32") as hits:
            program = gpu.frame_program("a-scene-moved")
            with program.declare() as declaration:
                declaration.dispatch(
                    kernel, {SCENE_BINDING: scene, "rays_that_hit": hits}, group_count=(1, 1, 1)
                )
            for across in (0.0, 0.5, 1.0):
                scene.place(_the_left_half_moved(across))
                with program.frame():
                    pass
                hit = [place for place, value in enumerate(_read_back(hits)) if value == 1.0]
                hit_in_each_frame.append([hit[0], hit[-1], len(hit)] if hit else [])
        return {
            "hit_in_each_frame": hit_in_each_frame,
            "more_than_it_holds": _refusal_of(lambda: scene.place(2 * _the_left_half_moved(0.0))),
            "half_a_record": _refusal_of(lambda: scene.place(b"half")),
            "a_corner_alone": a_corner_alone,
        }

    _report(observe)
