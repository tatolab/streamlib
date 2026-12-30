# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""How long shadow rays take in the studio set: a measurement, not a test.

`STUDIO_TRIANGLES` names the file `studio_triangles.py` wrote. Every pixel sends one ray from the
camera, and from what it hits some shadow rays to points on the panels. What the shadow rays add is
a run's time less that of the run with none.
"""

import json
import os
import statistics
import struct
import time

import numpy

from tatolab.sdk import CompBuilder, RuntimeContextFullAccess, graph_generator, log, node

SHADERS = """
[[vk::binding(0, 0)]] RaytracingAccelerationStructure scene_structure;
[[vk::binding(1, 0)]] [format("rgba8")] RWTexture2D<float4> traced;
struct Ask { uint rays; uint spread; uint frame; };
[[vk::push_constant]] ConstantBuffer<Ask> ask;
struct Payload { float t; };
static const float3 PANELS[] = { THE_PANELS };
static const uint PANEL_COUNT = THE_COUNT;

float hash(uint2 p, uint k) {
    uint h = p.x * 1973u + p.y * 9277u + k * 26699u + ask.frame * 7919u;
    h = (h ^ (h >> 15u)) * 2246822519u; h = (h ^ (h >> 13u)) * 3266489917u; h ^= h >> 16u;
    return float(h & 0xffffffu) / 16777216.0;
}
void main() {
    uint2 pixel = DispatchRaysIndex().xy;
    float2 at = (float2(pixel) + 0.5) / float2(DispatchRaysDimensions().xy) * 2.0 - 1.0;
    // The set's camera: 32 mm on a 36 by 20.25 mm film, 9 degrees down and 2.5 to the left.
    float3 d = normalize(float3(at.x * 18.0 / 32.0, -at.y * 10.125 / 32.0, -1.0));
    float cx = 0.98768834, sx = -0.15643447, cy = 0.99904822, sy = 0.04361939;
    d = float3(d.x, cx * d.y - sx * d.z, sx * d.y + cx * d.z);
    d = float3(cy * d.x + sy * d.z, d.y, -sy * d.x + cy * d.z);
    RayDesc ray;
    ray.Origin = float3(0.2, 1.95, 4.4); ray.TMin = 0.01; ray.Direction = d; ray.TMax = 100.0;
    Payload hit; hit.t = -1.0;
    TraceRay(scene_structure, RAY_FLAG_FORCE_OPAQUE, 0xff, 0, 0, 0, ray, hit);
    float lit = 0.0, sent = 0.0;
    if (hit.t > 0.0) {
        float3 p = ray.Origin + d * (hit.t - 0.005);
        uint first = ask.spread != 0u ? uint(hash(pixel, 0u) * float(PANEL_COUNT)) : ask.frame;
        for (uint k = 0u; k < PANEL_COUNT && sent < float(ask.rays); k++) {
            uint panel = (first + k) % PANEL_COUNT;
            float3 to = PANELS[panel * 4u] + (hash(pixel, k * 2u + 1u) * 2.0 - 1.0) * PANELS[panel * 4u + 1u]
                      + (hash(pixel, k * 2u + 2u) * 2.0 - 1.0) * PANELS[panel * 4u + 2u] - p;
            if (dot(to, PANELS[panel * 4u + 3u]) >= 0.0) continue;
            RayDesc shadow;
            shadow.Origin = p; shadow.TMin = 0.001; shadow.Direction = to; shadow.TMax = 0.98;
            Payload reached; reached.t = 1.0;
            TraceRay(scene_structure, RAY_FLAG_FORCE_OPAQUE | RAY_FLAG_ACCEPT_FIRST_HIT_AND_END_SEARCH
                     | RAY_FLAG_SKIP_CLOSEST_HIT_SHADER, 0xff, 0, 0, 0, shadow, reached);
            lit += reached.t < 0.0 ? 1.0 : 0.0;
            sent += 1.0;
        }
    }
    traced[pixel] = float4(sent > 0.0 ? lit / sent : 0.0, sent / float(PANEL_COUNT), hit.t / 10.0, 1.0);
}
"""
MISS = "struct Payload { float t; };\nvoid main(inout Payload hit) { hit.t = -1.0; }\n"
HIT = "struct Payload { float t; };\nvoid main(inout Payload hit, BuiltInTriangleIntersectionAttributes at) { hit.t = RayTCurrent(); }\n"
#: Shadow rays a pixel, and whether each pixel starts at a panel of its own.
RUNS = [(0, 0), (1, 0), (1, 1), (2, 1), (4, 1), (99, 0)]
FRAMES = 40


def measured(ctx: RuntimeContextFullAccess) -> dict:
    gpu = ctx.gpu_full_access
    studio = numpy.load(os.environ["STUDIO_TRIANGLES"])
    structure = gpu.build_triangles_blas(
        vertices=studio["points"].ravel().tolist(), indices=studio["corners"].ravel().tolist(), label="studio"
    )
    scene = gpu.build_tlas(instances=[{"blas": structure}], label="studio")
    panels = studio["panels"].reshape(-1, 3)
    source = SHADERS.replace("THE_PANELS", ", ".join(f"float3({x!r}, {y!r}, {z!r})" for x, y, z in panels.tolist()))
    kernel = gpu.create_ray_tracing_kernel(
        stages=[
            {"stage": "ray_gen", "source": source.replace("THE_COUNT", f"{len(panels) // 4}u")},
            {"stage": "miss", "source": MISS},
            {"stage": "closest_hit", "source": HIT},
        ],
        groups=[
            {"kind": "general", "general_stage": 0},
            {"kind": "general", "general_stage": 1},
            {"kind": "triangles_hit", "closest_hit_stage": 2},
        ],
        push_constant_size=12,
        bindings={"scene_structure": ("acceleration_structure", ["ray_gen"]), "traced": ("storage_image", ["ray_gen"])},
        label="traced-shadow-speed",
    )
    said = {}
    for width, height in ((1920, 1080), (3840, 2160)):
        traced = gpu.acquire_texture(width, height, "rgba8_unorm", ["storage_binding", "texture_binding", "copy_src"])
        for rays, spread in RUNS:
            took = []
            for frame in range(FRAMES):
                began = time.perf_counter()
                kernel.trace(
                    bindings={"scene_structure": scene, "traced": traced},
                    grid=(width, height, 1),
                    push_constants=struct.pack("<III", rays, spread, frame),
                )
                took.append((time.perf_counter() - began) * 1000.0)
                # Leaves the card time to cool, and the desktop its turns.
                time.sleep(0.02)
            said[f"{width}x{height} rays {rays} spread {spread}"] = [round(statistics.median(took), 3), round(min(took), 3)]
    return said


@node.meta(description="Times shadow rays in the studio set")
@node(execution="manual")
def TracedShadowSpeedProbe(*, ctx: RuntimeContextFullAccess) -> None:
    try:
        said = measured(ctx)
    except Exception as refusal:  # noqa: BLE001 - reported as the result
        said = {"failure": repr(refusal)}
    log.info("MARKER:PROBE_RESULT " + json.dumps(said))


@graph_generator
def traced_shadow_speed_probe_alone(comp_builder: CompBuilder) -> None:
    comp_builder.add(TracedShadowSpeedProbe)
