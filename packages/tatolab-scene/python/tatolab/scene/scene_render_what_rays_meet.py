# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The Slang telling what a ray traced through the scene meets, for the bounced light and the
reflections the rays find: the surface's color and glow, the light the picture shows of it, and one
of the scene's lights reaching it, whose shadow a second ray finds."""

from __future__ import annotations

from .materialx_shaders import SCENE_LIGHT_SLANG
from .scene_render_area_lights_reaching import AREA_LIGHTS_REACHING_SLANG
from .scene_render_area_lights import AREA_LIGHT_FACES_SLANG
from .scene_render_color_pass_bindings import (
    AREA_LIGHT_TABLE_BINDING_NUMBER,
    ENVIRONMENT_FIRST_BINDING,
    SUNS_SPECULAR_BINDING_NUMBER,
    SHADOW_VIEWS_BINDING_NUMBER,
)
from .scene_render_dome_suns import MOST_DOME_SUNS, SUNS_IRRADIANCE_BINDING, SUNS_SPECULAR_BINDING
from .scene_render_environment import IRRADIANCE_BINDING, SPECULAR_BINDING
from .scene_render_frame_passes import SURFACE_ALPHA_SLANG
from .scene_render_lights_at_hand import LIGHT_RECORDS_SLANG
from .scene_render_shaders import A_LIGHT_STANDS_ON_IT_SLANG, SCENE_RENDER_SHARED_SLANG
from .scene_render_shadows import SHADOW_VIEWS_BINDING, TEXELS_PER_DOME_SUN
from .scene_render_traced_shadow_shaders import FIRST_BINDING_PAST_THE_SURFACES, PICKING_A_LIGHT_SLANG
from .scene_render_traced_shadows_read import TRACED_SHADOWS_READ_SLANG

RAYS_SCENE_BINDING = "rays_scene"
RAYS_VIEW_BINDING = "rays_view"
RAYS_NEARNESS_BINDING = "rays_nearness"
RAYS_NORMALS_BINDING = "rays_normals"
#: The light the frame before shows.
RAYS_LIGHT_SEEN_BINDING = "rays_light_seen"
#: What each pixel's ray meets: how far along it, 0 where nothing is met and below 0 where the pixel
#: has no ray; which placed mesh; which triangle of it; and where on that triangle.
RAYS_MET_BINDING = "rays_met"
#: The way from there to the light picked, none where the light sent is known without a ray, and the
#: light sent back along the first ray where that light arrives.
RAYS_WAY_BINDING = "rays_way_to_a_light"
RAYS_SENT_BINDING = "rays_light_sent"
#: The light each ray brings back, with in alpha what was told with the light sent.
RAYS_BROUGHT_BACK_BINDING = "rays_brought_back"
#: The surfaces the rays meet, as `scene_render_traced_surfaces` writes them.
RAYS_TRIANGLES_BINDING = "rays_triangles"
RAYS_PLACED_BINDING = "rays_placed"
#: Where the corners of the bent meshes are, as `scene_render_bent_meshes_posed` writes them.
RAYS_POSED_BINDING = "rays_posed"

#: The pixels each way one group of a dispatch traces.
RAYS_GROUP = 8
#: How many steps each number packed two to a float takes from 0 to 1.
PACKED_STEPS = 4095
#: The same of a triangle's normal, whose third number, up to `MOST_DOUBLINGS`, tells how large the part
#: of its image the triangle covers is: 1 doubled so many times, less `LEAST_DOUBLINGS`.
NORMAL_STEPS = 1023
MOST_DOUBLINGS = 15
LEAST_DOUBLINGS = 8

#: `float4 origin, origin_x, origin_y, direction, direction_x, direction_y; float2 picture_size;
#: float pixels_each_way; float frame; float near_reciprocal; float far_reciprocal; float
#: march_offset_phase; float checkered;`: each pixel's ray from the eye as the traced shadows' passes
#: read it, how many pixels of the picture each way one of those traced stands for, the frame's
#: number, the reflections' phase, and where only every other pixel of the picture is traced, as a
#: checkerboard's squares of one color, 1 or 2 for which of the colors: those of a row are traced beside
#: each other, in the left half. Else 0.
RAYS_VIEW_FORMAT = "<32f"
#: The same, then the frame before's clip matrix, row by row; this frame's rows for x, y and w; and
#: the most light a surface sends in its brightest color, and 1 where the lights cast shadows or 0,
#: with two floats unused.
MET_VIEW_FORMAT = "<68f"

RAYS_VIEW_FIELDS = """
    float4 ray_origin;
    float4 ray_origin_x;
    float4 ray_origin_y;
    float4 ray_direction;
    float4 ray_direction_x;
    float4 ray_direction_y;
    float2 picture_size;
    float pixels_each_way;
    float frame;
    float near_reciprocal;
    float far_reciprocal;
    float march_offset_phase;
    float checkered;
"""

#: The surface each traced pixel stands for, the same in every pass.
SURFACE_OF_A_PIXEL_SLANG = """
// The pixel of the picture whose surface a pixel traced stands for, as the averages after take it.
int2 stands_for(int2 traced) {
    if (checkered > 0.5) return int2(2 * traced.x + ((traced.y + int(checkered)) & 1), traced.y);
    return min(traced * int(pixels_each_way), int2(picture_size) - 1);
}

// The pixel traced for the picture's `pixel` where they are `checkered`, or for the one beside it.
int2 traced_near(int2 pixel) {
    return int2(pixel.x >> 1, pixel.y);
}

// Whether `traced` stands for a pixel: where they are `checkered` only the left half do.
bool is_traced(int2 traced) {
    return checkered < 0.5 || stands_for(traced).x < int(picture_size.x);
}

float depth_of(float nearness) {
    return 1.0 / (nearness * (near_reciprocal - far_reciprocal) + far_reciprocal);
}

float3 point_at(int2 pixel, float depth) {
    float2 at = (float2(pixel) + 0.5) / picture_size * 2.0 - 1.0;
    float3 starts = ray_origin.xyz + at.x * ray_origin_x.xyz + at.y * ray_origin_y.xyz;
    float3 runs = ray_direction.xyz + at.x * ray_direction_x.xyz + at.y * ray_direction_y.xyz;
    return starts + depth * runs;
}

// Where on a triangle a ray meets it, two numbers from 0 to 1 in one a float holds exactly.
float packed_place(float2 place) {
    uint2 steps = uint2(round(saturate(place) * PACKED_STEPS_EACH));
    return float(steps.x + (steps.y << 12u));
}
""".replace("PACKED_STEPS_EACH", f"{PACKED_STEPS}.0")


def of_the_push_constants(slang: str) -> str:
    """`slang` reading its numbers from the block `seen` the dispatches are pushed."""
    for name in ("picture_size", "pixels_each_way", "near_reciprocal", "far_reciprocal", "ray_origin", "ray_direction", "march_offset_phase", "checkered"):
        slang = slang.replace(name, f"seen.{name}")
    return slang.replace("frame * float2(", "seen.frame * float2(")


_DISPATCH_SLANG = f"""
struct RaysView {{{RAYS_VIEW_FIELDS}}};
[[vk::push_constant]] ConstantBuffer<RaysView> seen;
[[vk::binding(0, 0)]] RaytracingAccelerationStructure {RAYS_SCENE_BINDING};
[[vk::binding(1, 0)]] Sampler2D {RAYS_NEARNESS_BINDING};
[[vk::binding(2, 0)]] Sampler2D {RAYS_NORMALS_BINDING};
"""


def rays_slang(leaves: str, declared: str = "", no_ray: str = "false") -> str:
    """The dispatch tracing each pixel's ray to the first surface it meets. `leaves` declares
    `RAYS_START_AT`, how far along itself a ray looks from, by the depth it leaves at, and
    `leaves(traced, pixel, depth, normal_and_roughness, from, way)`, the ray and whether there is one;
    what else it reads is `declared`, from the binding numbered 4 on, and a pixel has `no_ray` where
    that says."""
    return _DISPATCH_SLANG + leaves + f"""
[[vk::binding(3, 0)]] [format("rgba32f")] RWTexture2D<float4> {RAYS_MET_BINDING};
{declared}
[shader("compute")]
[numthreads({RAYS_GROUP}, {RAYS_GROUP}, 1)]
void main(uint3 invocation : SV_DispatchThreadID) {{
    int2 traced = int2(invocation.xy);
    uint width, height;
    {RAYS_MET_BINDING}.GetDimensions(width, height);
    if (any(invocation.xy >= uint2(width, height))) return;
    if (!is_traced(traced)) return;
    int2 pixel = stands_for(traced);
    float nearness = {RAYS_NEARNESS_BINDING}.Load(int3(pixel, 0)).r;
    float4 met = float4(-1.0, 0.0, 0.0, 0.0);
    if (nearness > 0.0 && !({no_ray})) {{
        float depth = depth_of(nearness);
        RayDesc ray;
        if (leaves(traced, pixel, depth, {RAYS_NORMALS_BINDING}.Load(int3(pixel, 0)), ray.Origin, ray.Direction)) {{
            ray.TMin = RAYS_START_AT * depth;
            ray.TMax = 1e30;
            RayQuery<RAY_FLAG_FORCE_OPAQUE> query;
            query.TraceRayInline({RAYS_SCENE_BINDING}, RAY_FLAG_NONE, 0xff, ray);
            query.Proceed();
            met.x = 0.0;
            if (query.CommittedStatus() == COMMITTED_TRIANGLE_HIT) {{
                met = float4(max(query.CommittedRayT(), 1e-6), float(query.CommittedInstanceID()),
                             float(query.CommittedPrimitiveIndex()), packed_place(query.CommittedTriangleBarycentrics()));
            }}
        }}
    }}
    {RAYS_MET_BINDING}[traced] = met;
}}
"""


def light_rays_slang(leaves: str) -> str:
    """The dispatch tracing the ray from what each pixel's met, which left as `leaves` says, to the light
    picked there."""
    return _DISPATCH_SLANG + leaves + f"""
[[vk::binding(3, 0)]] Sampler2D {RAYS_MET_BINDING};
[[vk::binding(4, 0)]] Sampler2D {RAYS_WAY_BINDING};
[[vk::binding(5, 0)]] Sampler2D {RAYS_SENT_BINDING};
[[vk::binding(6, 0)]] [format("rgba16f")] RWTexture2D<float4> {RAYS_BROUGHT_BACK_BINDING};

// How much of the way to the light a ray looks along: what the light stands on, or in, hides none of it.
static const float SHORT_OF_THE_LIGHT = 0.985;

[shader("compute")]
[numthreads({RAYS_GROUP}, {RAYS_GROUP}, 1)]
void main(uint3 invocation : SV_DispatchThreadID) {{
    int2 traced = int2(invocation.xy);
    uint width, height;
    {RAYS_BROUGHT_BACK_BINDING}.GetDimensions(width, height);
    if (any(invocation.xy >= uint2(width, height))) return;
    float4 sent = {RAYS_SENT_BINDING}.Load(int3(traced, 0));
    float3 way = {RAYS_WAY_BINDING}.Load(int3(traced, 0)).xyz;
    if (any(way != 0.0)) {{
        int2 pixel = stands_for(traced);
        float depth = depth_of({RAYS_NEARNESS_BINDING}.Load(int3(pixel, 0)).r);
        float along = {RAYS_MET_BINDING}.Load(int3(traced, 0)).x;
        float3 from, left;
        leaves(traced, pixel, depth, {RAYS_NORMALS_BINDING}.Load(int3(pixel, 0)), from, left);
        // Back along the first ray, which leaves the surface met on the side it was met from.
        float back = min(0.05 * along, 1e-3 * (depth + along));
        RayDesc ray;
        ray.Origin = from + left * (along - back);
        ray.Direction = way;
        ray.TMin = 0.0;
        ray.TMax = SHORT_OF_THE_LIGHT;
        RayQuery<RAY_FLAG_FORCE_OPAQUE | RAY_FLAG_ACCEPT_FIRST_HIT_AND_END_SEARCH> query;
        query.TraceRayInline({RAYS_SCENE_BINDING}, RAY_FLAG_NONE, 0xff, ray);
        query.Proceed();
        if (query.CommittedStatus() == COMMITTED_TRIANGLE_HIT) sent.rgb = float3(0.0, 0.0, 0.0);
    }}
    {RAYS_BROUGHT_BACK_BINDING}[traced] = sent;
}}
"""


_FIRST = FIRST_BINDING_PAST_THE_SURFACES

#: What a fragment stage finds the light of what the rays met with, up to the way its own rays leave.
WHAT_RAYS_MEET_SLANG = (
    SCENE_RENDER_SHARED_SLANG
    + f"""
[[vk::binding({_FIRST}, 0)]] cbuffer {RAYS_VIEW_BINDING} {{{RAYS_VIEW_FIELDS}
    float4 before_row[4];
    float4 now_x;
    float4 now_y;
    float4 now_w;
    float most_sent;
    float lights_cast;
    float unused_4;
    float unused_5;
    float4 haze_and_density;
}};
[[vk::binding({_FIRST + 1}, 0)]] Sampler2D {RAYS_NEARNESS_BINDING};
[[vk::binding({_FIRST + 2}, 0)]] Sampler2D {RAYS_NORMALS_BINDING};
[[vk::binding({_FIRST + 3}, 0)]] Sampler2D {RAYS_LIGHT_SEEN_BINDING};
[[vk::binding({_FIRST + 4}, 0)]] Sampler2D {RAYS_MET_BINDING};
[[vk::binding({_FIRST + 5}, 0)]] Sampler2D {RAYS_TRIANGLES_BINDING};
[[vk::binding({_FIRST + 6}, 0)]] Sampler2D {RAYS_PLACED_BINDING};
[[vk::binding({_FIRST + 7}, 0)]] StructuredBuffer<float> {RAYS_POSED_BINDING};
[[vk::binding({SHADOW_VIEWS_BINDING_NUMBER}, 0)]] Sampler2D {SHADOW_VIEWS_BINDING};
[[vk::binding({ENVIRONMENT_FIRST_BINDING}, 0)]] SamplerCube {SPECULAR_BINDING};
[[vk::binding({ENVIRONMENT_FIRST_BINDING + 1}, 0)]] SamplerCube {IRRADIANCE_BINDING};
[[vk::binding({SUNS_SPECULAR_BINDING_NUMBER}, 0)]] SamplerCube {SUNS_SPECULAR_BINDING};
[[vk::binding({SUNS_SPECULAR_BINDING_NUMBER + 1}, 0)]] SamplerCube {SUNS_IRRADIANCE_BINDING};
{LIGHT_RECORDS_SLANG}
{SURFACE_ALPHA_SLANG}
{SURFACE_OF_A_PIXEL_SLANG}
// The ray to the light finds its shadow.
float shadow_reaching(uint light, float3 world, float3 n, float3 towards_the_light, float3 light_position) {{
    return 1.0;
}}
struct lightshader {{
    float3 intensity;
    float3 direction;
}};
"""
    + SCENE_LIGHT_SLANG
    + AREA_LIGHT_FACES_SLANG.replace("THE_AREA_LIGHT_TABLE_NUMBER", str(AREA_LIGHT_TABLE_BINDING_NUMBER))
    + AREA_LIGHTS_REACHING_SLANG.replace(TRACED_SHADOWS_READ_SLANG, "")
    + PICKING_A_LIGHT_SLANG
    + A_LIGHT_STANDS_ON_IT_SLANG
    + f"""
// `light` no brighter than `most` in its brightest color.
float3 no_brighter_than(float3 light, float most) {{
    return max(light, 0.0) * min(1.0, most / max(max(light.r, max(light.g, light.b)), 1e-6));
}}

// Where on the picture, from 0 to 1, the point `q` of a surface facing `n` is, and whether the picture
// shows it.
bool the_picture_shows(float3 q, float3 n, out float2 at) {{
    float4 q1 = float4(q, 1.0);
    float w = dot(now_w, q1);
    at = float2(0.0, 0.0);
    if (w <= 1e-6) return false;
    at = float2(dot(now_x, q1), dot(now_y, q1)) / w * 0.5 + 0.5;
    if (any(at < 0.0) || any(at >= 1.0)) return false;
    int3 pixel = int3(int2(at * picture_size), 0);
    float nearness = {RAYS_NEARNESS_BINDING}.Load(pixel).r;
    if (nearness <= 0.0) return false;
    float3 shown = point_at(pixel.xy, depth_of(nearness));
    // The same surface, met from the side the picture shows: within its plane as far as the eye
    // tells depths apart.
    float depth = dot(q - ray_origin.xyz, normalize(ray_direction.xyz));
    return dot({RAYS_NORMALS_BINDING}.Load(pixel).xyz, n) >= 0.5 && abs(dot(shown - q, n)) <= 0.005 * depth
        && length(shown - q) <= 0.05 * depth;
}}

// Whether the frame before shows the point `q`, and the light it sent then.
bool light_the_frame_before(float3 q, out float3 light) {{
    light = float3(0.0, 0.0, 0.0);
    float4 q1 = float4(q, 1.0);
    float4 before = float4(dot(before_row[0], q1), dot(before_row[1], q1), dot(before_row[2], q1), dot(before_row[3], q1));
    if (before.w <= 1e-6) return false;
    float2 was_at = before.xy / before.w * 0.5 + 0.5;
    if (any(was_at < 0.0) || any(was_at > 1.0)) return false;
    float4 seen = {RAYS_LIGHT_SEEN_BINDING}.SampleLevel(was_at, 0.0);
    if (seen.a <= 0.0) return false;
    light = max(seen.rgb / seen.a, 0.0);
    return true;
}}

struct SurfaceMet {{
    // The way it faces, on the side the ray meets.
    float3 n;
    float3 color;
    float3 glow;
    // Whether its glow is worked out from the object itself.
    bool told_apart;
    // The number of its material, below 0 for none.
    int material;
}};

float2 unpacked(float two) {{
    uint packed = uint(two);
    return float2(packed & {PACKED_STEPS}u, packed >> 12u) / {PACKED_STEPS}.0;
}}

// Where the corner `corner` of the bent meshes is, in its mesh's own space.
float3 posed_corner(uint corner) {{
    return float3({RAYS_POSED_BINDING}[3u * corner], {RAYS_POSED_BINDING}[3u * corner + 1u], {RAYS_POSED_BINDING}[3u * corner + 2u]);
}}

// The surface a ray running `along` met where `met` says, its images read `slope` of them across.
SurfaceMet surface_met(float4 met, float3 along, float slope) {{
    SurfaceMet surface;
    uint placed = 3u * uint(met.y + 0.5);
    float4 mesh_and_smaller = texel_of({RAYS_PLACED_BINDING}, placed);
    float4 first_and_tint = texel_of({RAYS_PLACED_BINDING}, placed + 1u);
    uint mesh = uint(mesh_and_smaller.x + 0.5) * TEXELS_PER_MESH;
    float4 told = texel_of({RAYS_TRIANGLES_BINDING}, uint(first_and_tint.x + 0.5) + uint(met.z + 0.5));
    uint packed = uint(told.x);
    float2 octahedral = float2(packed & {NORMAL_STEPS}u, (packed >> 10u) & {NORMAL_STEPS}u) / {NORMAL_STEPS}.0 * 2.0 - 1.0;
    float3 own = float3(octahedral, 1.0 - abs(octahedral.x) - abs(octahedral.y));
    if (own.z < 0.0) own.xy = (1.0 - abs(own.yx)) * float2(own.x >= 0.0 ? 1.0 : -1.0, own.y >= 0.0 ? 1.0 : -1.0);
    // A bent mesh's triangles stand as they were posed, counted from 1.
    uint first_posed = uint(texel_of({RAYS_PLACED_BINDING}, placed + 2u).x + 0.5);
    if (first_posed > 0u) {{
        uint corner = 3u * (first_posed - 1u + uint(met.z + 0.5));
        float3 at = posed_corner(corner);
        own = cross(posed_corner(corner + 1u) - at, posed_corner(corner + 2u) - at);
    }}
    float3 n = float3(dot(texel_of(records, mesh + 4u).xyz, own), dot(texel_of(records, mesh + 5u).xyz, own),
                      dot(texel_of(records, mesh + 6u).xyz, own)) * mesh_and_smaller.yzw;
    n = normalize(n);
    surface.n = dot(n, along) > 0.0 ? -n : n;
    // The second and third corner's shares of the point, and with the first's what the corners' places on
    // the image come to.
    float2 share = unpacked(met.w);
    float2 st = unpacked(told.y) * (1.0 - share.x - share.y) + unpacked(told.z) * share.x + unpacked(told.w) * share.y;
    st *= exp2(float(packed >> 20u) - {LEAST_DOUBLINGS}.0);
    st_slopes = second_st_slopes = float4(slope, 0.0, 0.0, slope);
    second_st = float2(0.0, 0.0);
    float second_laid_out = texel_of(records, mesh + 12u).z;
    if (second_laid_out > 0.0) {{
        second_st = second_coordinates_inside(uint(second_laid_out) - 1u, uint(met.z + 0.5), share);
    }}
    int material = int(round(texel_of(records, mesh + 7u).x));
    surface.material = material;
    surface.color = texel_of(records, mesh + 8u).xyz;
    surface.glow = float3(0.0, 0.0, 0.0);
    if (material >= 0) {{
        uint record = material_record(material);
        surface.color = material_input(input_texel(record, 0u), st).rgb;
        surface.glow = max(material_input(input_texel(record, 4u), st).rgb, 0.0);
    }}
    surface.color = saturate(surface.color * first_and_tint.yzw);
    surface.told_apart = texel_of(records, mesh + 12u).y > 0.5;
    return surface;
}}

void meet_scattered<Records : LightRecords>(uint light, float3 p, float3 n, float3 t1, float3 t2, inout PickedLight picked) {{
    float4 kind_intensity_cone_size = Records::texel(light, 0u);
    if (shines_from_a_face(kind_intensity_cone_size)) {{
        bool disk = kind_intensity_cone_size.x > 2.5;
        if (face_cannot_land<Records>(light, disk, p, n)) return;
        float3 radiance = radiance_of_a_face<Records>(light, kind_intensity_cone_size);
        if (all(radiance <= 0.0)) return;
        meet(picked, light, radiance * light_off(face_seen<Records>(light, disk, p, t1, t2, n), SCATTERED));
        return;
    }}
    if (kind_intensity_cone_size.x > 1.5) return;
    lightshader reaching;
    scene_light<Records>(int(light), p, n, p + n, reaching);
    meet(picked, light, reaching.intensity * saturate(dot(n, reaching.direction)) / PI);
}}

// The dome's light, among the lights picked from, and its suns', each before the one ahead of it.
static const uint THE_DOME = 0xffffffffu;
static const uint THE_DOMES_FIRST_SUN = THE_DOME - 1u;
// Longer than any scene, for a light that is nowhere in it.
static const float FAR_AWAY = 1e6;

// How many times what the dome sends on average one ray to it may bring, or a pixel would glitter.
static const float MOST_OVER_THE_AVERAGE = 8.0;
// How blurred the dome's image is read along one ray, which stands for the ways around it.
static const float LEVEL_A_RAY_SEES = 2.0;

uint dome_sun_told_at(uint sun) {{
    return view.light_count + sun * {TEXELS_PER_DOME_SUN}u;
}}

// The light of the dome's suns, each one's brightness in its own channel of `suns`.
float3 light_of_the_suns(float4 suns) {{
    float3 light = float3(0.0, 0.0, 0.0);
    for (uint sun = 0u; sun < {MOST_DOME_SUNS}u; sun++) {{
        if (texel_of({SHADOW_VIEWS_BINDING}, dome_sun_told_at(sun)).w < 0.5) continue;
        float3 irradiance = texel_of({SHADOW_VIEWS_BINDING}, dome_sun_told_at(sun) + 2u).rgb;
        light += suns[sun] * irradiance / max(dot(irradiance, float3(0.2126, 0.7152, 0.0722)), 1e-12);
    }}
    return light;
}}

// What the dome's image sends from the `way`, and over the hemisphere about `n`, before its color and
// intensity, without its suns, whose light arrives by their shadows.
float3 image_seen_along(float3 way) {{
    return max({SPECULAR_BINDING}.SampleLevel(way, LEVEL_A_RAY_SEES).rgb
        - light_of_the_suns({SUNS_SPECULAR_BINDING}.SampleLevel(way, LEVEL_A_RAY_SEES)), 0.0);
}}
float3 image_over(float3 n) {{
    return max({IRRADIANCE_BINDING}.SampleLevel(n, 0.0).rgb
        - light_of_the_suns({SUNS_IRRADIANCE_BINDING}.SampleLevel(n, 0.0)), 0.0);
}}

// One of the lights reaching the point `p` of a surface facing `n`, picked by what each sends it, and
// the `way` to a point of it, none where nothing in its way hides it.
PickedLight a_light_of(float3 p, float3 n, uint2 traced, out float3 way) {{
    way = float3(0.0, 0.0, 0.0);
    area_lights_reach(p, n);
    float3 t1, t2;
    fitted_frame(n, n, t1, t2);
    float4 numbers = numbers_of_this_frame(traced);
    PickedLight picked;
    picked.sent = picked.color = float3(0.0, 0.0, 0.0);
    picked.weight = 0.0;
    picked.number = numbers.x;
    picked.light = 0u;
    for (uint light = 0u; light < min(view.light_count, MOST_LIGHTS_AT_HAND); light++) {{
        meet_scattered<LightsAtHand>(light, p, n, t1, t2, picked);
    }}
    for (uint light = MOST_LIGHTS_AT_HAND; light < view.light_count; light++) {{
        meet_scattered<LightsInTheTexture>(light, p, n, t1, t2, picked);
    }}
    bool holds_an_image = any(from_the_domes_images.rgb > 0.0);
    for (uint sun = 0u; sun < (holds_an_image ? {MOST_DOME_SUNS}u : 0u); sun++) {{
        if (texel_of({SHADOW_VIEWS_BINDING}, dome_sun_told_at(sun)).w < 0.5) continue;
        float3 towards = texel_of({SHADOW_VIEWS_BINDING}, dome_sun_told_at(sun) + 1u).xyz;
        float3 irradiance = from_the_domes_images.rgb * texel_of({SHADOW_VIEWS_BINDING}, dome_sun_told_at(sun) + 2u).rgb;
        meet(picked, THE_DOMES_FIRST_SUN - sun, irradiance * saturate(dot(n, towards)) / PI);
    }}
    float3 dome = from_every_way.rgb;
    if (holds_an_image) dome += from_the_domes_images.rgb * image_over(n);
    meet(picked, THE_DOME, dome);
    if (picked.weight <= 0.0) return picked;
    if (picked.light == THE_DOME) {{
        float across = sqrt(numbers.z);
        float around = 2.0 * PI * numbers.w;
        way = FAR_AWAY * (t1 * (across * cos(around)) + t2 * (across * sin(around)) + n * sqrt(max(1.0 - numbers.z, 1e-4)));
        if (holds_an_image) picked.color *= min((from_every_way.rgb + from_the_domes_images.rgb * image_seen_along(normalize(way))) / max(dome, 1e-6), MOST_OVER_THE_AVERAGE);
        return picked;
    }}
    if (picked.light >= view.light_count) {{
        way = FAR_AWAY * texel_of({SHADOW_VIEWS_BINDING}, dome_sun_told_at(THE_DOMES_FIRST_SUN - picked.light) + 1u).xyz;
        return picked;
    }}
    float4 kind_intensity_cone_size = LightsInTheTexture::texel(picked.light, 0u);
    float4 facing_and_softness = LightsInTheTexture::texel(picked.light, 3u);
    // One that casts no shadow arrives through whatever is in its way.
    if (facing_and_softness.w < 0.0 || lights_cast < 0.5) return picked;
    if (shines_from_a_face(kind_intensity_cone_size)) {{
        float2 at = numbers.zw * 2.0 - 1.0;
        way = way_to(picked.light, at);
        if (dot(way, n) <= 0.0) way = way_to(picked.light, -at);
    }} else if (kind_intensity_cone_size.x > 0.5) {{
        way = LightsInTheTexture::texel(picked.light, 2u).xyz - p;
        // Short of a ball's own surface, which a mesh may stand around it to show.
        float apart = length(way);
        way *= max(apart - kind_intensity_cone_size.w, 0.0) / max(apart, 1e-6);
    }} else {{
        way = -facing_and_softness.xyz * FAR_AWAY;
    }}
    return picked;
}}
"""
)
