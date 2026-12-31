# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The Slang that finds the light the scene's surfaces bounce onto a pixel with rays, whether the
picture shows those surfaces or not.

From every other pixel each way one ray a frame leaves its surface, the more of them the straighter
they leave it, so what they find is on average the light the surface scatters. The 64 pixels of an
8x8 block share the hemisphere out between them, turned the same for all by the frame, and the
averages after it run over as many, so little noise is left to average over the frames.

Where a ray meets a surface the picture shows, that surface sends the light the frame before shows
of it, which holds what bounced onto it by then. Where it meets one the picture does not show, one
of the scene's lights is picked by what each sends that point, the dome among them, and a second ray
finds whether it arrives there. What meets nothing leaves its share of the hemisphere to the dome.
"""

from __future__ import annotations

from .materialx_shaders import AREA_LIGHTS_REACHING_SLANG, SCENE_LIGHT_SLANG
from .scene_render_area_lights import AREA_LIGHT_FACES_SLANG
from .scene_render_bounce import (
    BOUNCE_NEARNESS_BINDING,
    BOUNCE_NORMALS_BINDING,
    BRIGHTEST_BOUNCED,
    BRIGHTEST_GLOW,
    GLOWING_OBJECTS_READ_SLANG,
    ORDER_IN_ITS_BLOCK_SLANG,
    bounce_shared_slang,
)
from .scene_render_color_pass_bindings import (
    AREA_LIGHT_TABLE_BINDING_NUMBER,
    ENVIRONMENT_FIRST_BINDING,
    SHADOW_VIEWS_BINDING_NUMBER,
)
from .scene_render_environment import IRRADIANCE_BINDING
from .scene_render_frame_passes import HDR_BRIGHTEST, SURFACE_ALPHA_SLANG
from .scene_render_lights_at_hand import LIGHT_RECORDS_SLANG
from .scene_render_shaders import A_LIGHT_STANDS_ON_IT_SLANG, SCENE_RENDER_SHARED_SLANG
from .scene_render_shadows import SHADOW_VIEWS_BINDING
from .scene_render_traced_shadow_shaders import FIRST_BINDING_PAST_THE_SURFACES, PICKING_A_LIGHT_SLANG
from .scene_render_traced_shadows_read import TRACED_SHADOWS_READ_SLANG

BOUNCE_SCENE_BINDING = "bounce_scene"
BOUNCE_RAYS_VIEW_BINDING = "bounce_rays_view"
BOUNCE_RAYS_NEARNESS_BINDING = "bounce_rays_nearness"
BOUNCE_RAYS_NORMALS_BINDING = "bounce_rays_normals"
BOUNCE_LIGHT_SEEN_BINDING = "bounce_light_seen"
#: What each pixel's ray meets: how far along it, 0 where nothing is met and below 0 where the pixel
#: shows no surface; which placed mesh; and which triangle of it.
BOUNCE_MET_BINDING = "bounce_met"
#: The way from there to the light picked, none where the light sent is known without a ray, and the
#: light sent back along the first ray where that light arrives, with the dome's share in alpha.
BOUNCE_WAY_BINDING = "bounce_way_to_a_light"
BOUNCE_SENT_BINDING = "bounce_light_sent"
#: The light each ray brings back, with the share of it left to the dome in alpha.
BOUNCE_BROUGHT_BACK_BINDING = "bounce_brought_back"
#: The surfaces the rays meet, as `scene_render_traced_bounce` writes them.
BOUNCE_TRIANGLES_BINDING = "bounce_triangles"
BOUNCE_PLACED_BINDING = "bounce_placed"
#: Where the corners of the bent meshes are, as `scene_render_bent_meshes_posed` writes them.
BOUNCE_POSED_BINDING = "bounce_posed"

#: The pixels each way one group of a dispatch traces.
BOUNCE_RAYS_GROUP = 8
#: How many steps each number packed two to a float takes from 0 to 1.
PACKED_STEPS = 4095

#: `float4 origin, origin_x, origin_y, direction, direction_x, direction_y; float2 picture_size;
#: float pixels_each_way; float frame; float near_reciprocal; float far_reciprocal;` and two floats
#: unused: each pixel's ray from the eye as the traced shadows' passes read it, how many pixels of
#: the picture each way one of those traced stands for, and the frame's number.
BOUNCE_RAYS_VIEW_FORMAT = "<32f"
#: The same, then the frame before's clip matrix, row by row; this frame's rows for x, y and w; and
#: the most light a surface sends in its brightest color, with three floats unused.
BOUNCE_MET_VIEW_FORMAT = "<64f"

_RAYS_VIEW_FIELDS = """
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
    float unused_1;
    float unused_2;
"""

#: The surface each traced pixel stands for and the ray that leaves it, the same in every pass.
_RAY_OF_A_PIXEL_SLANG = ORDER_IN_ITS_BLOCK_SLANG + """
// The pixel of the picture whose surface a pixel traced stands for, as the averages after take it.
int2 stands_for(int2 traced) {
    return min(traced * int(pixels_each_way), int2(picture_size) - 1);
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

// The way out of a surface facing `n` that the pixel traced takes this frame, each way as likely as
// its cosine with `n`: the 64 of a block lie on Hammersley's points, all shifted alike by the frame.
float3 way_out(uint2 traced, float3 n) {
    uint order = order_in_its_block(traced);
    float2 at = float2((float(order) + 0.5) / 64.0, float(reversebits(order) >> 26u) / 64.0);
    at = frac(at + frame * float2(0.7548776662466927, 0.5698402909980532));
    float across = sqrt(at.x);
    float around = 6.28318530717959 * at.y;
    // A frame about `n` without a seam but at one pole (Duff et al., "Building an Orthonormal Basis,
    // Revisited", 2017).
    float side = n.z >= 0.0 ? 1.0 : -1.0;
    float a = -1.0 / (side + n.z);
    float b = n.x * n.y * a;
    float3 t1 = float3(1.0 + side * n.x * n.x * a, side * b, -side * n.x);
    float3 t2 = float3(b, side + n.y * n.y * a, -n.y);
    return normalize(t1 * (across * cos(around)) + t2 * (across * sin(around)) + n * sqrt(max(1.0 - at.x, 1e-4)));
}
"""


def _of_the_push_constants(slang: str) -> str:
    """`slang` reading its numbers from the block `seen` the dispatches are pushed."""
    for name in ("picture_size", "pixels_each_way", "near_reciprocal", "far_reciprocal", "ray_origin", "ray_direction"):
        slang = slang.replace(name, f"seen.{name}")
    return slang.replace("frame * float2(", "seen.frame * float2(")


_DISPATCH_SLANG = (
    f"""
struct RaysView {{{_RAYS_VIEW_FIELDS}}};
[[vk::push_constant]] ConstantBuffer<RaysView> seen;
[[vk::binding(0, 0)]] RaytracingAccelerationStructure {BOUNCE_SCENE_BINDING};
[[vk::binding(1, 0)]] Sampler2D {BOUNCE_RAYS_NEARNESS_BINDING};
[[vk::binding(2, 0)]] Sampler2D {BOUNCE_RAYS_NORMALS_BINDING};
"""
    + _of_the_push_constants(_RAY_OF_A_PIXEL_SLANG)
)

#: Traces each pixel's ray to the first surface it meets.
BOUNCE_RAYS_SLANG = (
    _DISPATCH_SLANG
    + f"""
[[vk::binding(3, 0)]] [format("rgba32f")] RWTexture2D<float4> {BOUNCE_MET_BINDING};

[shader("compute")]
[numthreads({BOUNCE_RAYS_GROUP}, {BOUNCE_RAYS_GROUP}, 1)]
void main(uint3 invocation : SV_DispatchThreadID) {{
    int2 traced = int2(invocation.xy);
    uint width, height;
    {BOUNCE_MET_BINDING}.GetDimensions(width, height);
    if (any(invocation.xy >= uint2(width, height))) return;
    int2 pixel = stands_for(traced);
    float nearness = {BOUNCE_RAYS_NEARNESS_BINDING}.Load(int3(pixel, 0)).r;
    if (nearness <= 0.0) {{
        {BOUNCE_MET_BINDING}[traced] = float4(-1.0, 0.0, 0.0, 0.0);
        return;
    }}
    float depth = depth_of(nearness);
    float3 n = normalize({BOUNCE_RAYS_NORMALS_BINDING}.Load(int3(pixel, 0)).xyz);
    RayDesc ray;
    // Off the surface, so it does not meet itself.
    ray.Origin = point_at(pixel, depth) + n * depth * 7e-4;
    ray.Direction = way_out(invocation.xy, n);
    ray.TMin = 0.0;
    ray.TMax = 1e30;
    RayQuery<RAY_FLAG_FORCE_OPAQUE> query;
    query.TraceRayInline({BOUNCE_SCENE_BINDING}, RAY_FLAG_NONE, 0xff, ray);
    query.Proceed();
    float4 met = float4(0.0, 0.0, 0.0, 0.0);
    if (query.CommittedStatus() == COMMITTED_TRIANGLE_HIT) {{
        met = float4(max(query.CommittedRayT(), 1e-6), float(query.CommittedInstanceID()), float(query.CommittedPrimitiveIndex()), 0.0);
    }}
    {BOUNCE_MET_BINDING}[traced] = met;
}}
"""
)

#: Traces the ray from what each pixel's met to the light picked there.
BOUNCE_LIGHT_RAYS_SLANG = (
    _DISPATCH_SLANG
    + f"""
[[vk::binding(3, 0)]] Sampler2D {BOUNCE_MET_BINDING};
[[vk::binding(4, 0)]] Sampler2D {BOUNCE_WAY_BINDING};
[[vk::binding(5, 0)]] Sampler2D {BOUNCE_SENT_BINDING};
[[vk::binding(6, 0)]] [format("rgba16f")] RWTexture2D<float4> {BOUNCE_BROUGHT_BACK_BINDING};

// How much of the way to the light a ray looks along: what the light stands on, or in, hides none of it.
static const float SHORT_OF_THE_LIGHT = 0.985;

[shader("compute")]
[numthreads({BOUNCE_RAYS_GROUP}, {BOUNCE_RAYS_GROUP}, 1)]
void main(uint3 invocation : SV_DispatchThreadID) {{
    int2 traced = int2(invocation.xy);
    uint width, height;
    {BOUNCE_BROUGHT_BACK_BINDING}.GetDimensions(width, height);
    if (any(invocation.xy >= uint2(width, height))) return;
    float4 sent = {BOUNCE_SENT_BINDING}.Load(int3(traced, 0));
    float3 way = {BOUNCE_WAY_BINDING}.Load(int3(traced, 0)).xyz;
    if (any(way != 0.0)) {{
        int2 pixel = stands_for(traced);
        float depth = depth_of({BOUNCE_RAYS_NEARNESS_BINDING}.Load(int3(pixel, 0)).r);
        float3 n = normalize({BOUNCE_RAYS_NORMALS_BINDING}.Load(int3(pixel, 0)).xyz);
        float along = {BOUNCE_MET_BINDING}.Load(int3(traced, 0)).x;
        // Back along the first ray, which leaves the surface met on the side it was met from.
        float back = min(0.05 * along, 1e-3 * (depth + along));
        RayDesc ray;
        ray.Origin = point_at(pixel, depth) + n * depth * 7e-4 + way_out(invocation.xy, n) * (along - back);
        ray.Direction = way;
        ray.TMin = 0.0;
        ray.TMax = SHORT_OF_THE_LIGHT;
        RayQuery<RAY_FLAG_FORCE_OPAQUE | RAY_FLAG_ACCEPT_FIRST_HIT_AND_END_SEARCH> query;
        query.TraceRayInline({BOUNCE_SCENE_BINDING}, RAY_FLAG_NONE, 0xff, ray);
        query.Proceed();
        if (query.CommittedStatus() == COMMITTED_TRIANGLE_HIT) sent.rgb = float3(0.0, 0.0, 0.0);
    }}
    {BOUNCE_BROUGHT_BACK_BINDING}[traced] = sent;
}}
"""
)

_FIRST = FIRST_BINDING_PAST_THE_SURFACES

#: Finds the light what each pixel's ray met sends back along it, and the way to the light it is of.
BOUNCE_MET_FRAGMENT_SLANG = (
    SCENE_RENDER_SHARED_SLANG
    + f"""
[[vk::binding({_FIRST}, 0)]] cbuffer {BOUNCE_RAYS_VIEW_BINDING} {{{_RAYS_VIEW_FIELDS}
    float4 before_row[4];
    float4 now_x;
    float4 now_y;
    float4 now_w;
    float most_sent;
    float unused_3;
    float unused_4;
    float unused_5;
}};
[[vk::binding({_FIRST + 1}, 0)]] Sampler2D {BOUNCE_RAYS_NEARNESS_BINDING};
[[vk::binding({_FIRST + 2}, 0)]] Sampler2D {BOUNCE_RAYS_NORMALS_BINDING};
[[vk::binding({_FIRST + 3}, 0)]] Sampler2D {BOUNCE_LIGHT_SEEN_BINDING};
[[vk::binding({_FIRST + 4}, 0)]] Sampler2D {BOUNCE_MET_BINDING};
[[vk::binding({_FIRST + 5}, 0)]] Sampler2D {BOUNCE_TRIANGLES_BINDING};
[[vk::binding({_FIRST + 6}, 0)]] Sampler2D {BOUNCE_PLACED_BINDING};
[[vk::binding({_FIRST + 7}, 0)]] StructuredBuffer<float> {BOUNCE_POSED_BINDING};
[[vk::binding({SHADOW_VIEWS_BINDING_NUMBER}, 0)]] Sampler2D {SHADOW_VIEWS_BINDING};
[[vk::binding({ENVIRONMENT_FIRST_BINDING + 1}, 0)]] SamplerCube {IRRADIANCE_BINDING};
{LIGHT_RECORDS_SLANG}
{SURFACE_ALPHA_SLANG}
{_RAY_OF_A_PIXEL_SLANG}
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
struct Met {{
    float4 way : SV_Target0;
    float4 sent : SV_Target1;
}};

// `light` no brighter than `most` in its brightest color.
float3 no_brighter_than(float3 light, float most) {{
    return max(light, 0.0) * min(1.0, most / max(max(light.r, max(light.g, light.b)), 1e-6));
}}

// The most light a point of a surface with `surface_alpha` among the normals sends.
float brightest_sent(float surface_alpha) {{
    if (is_lit_for(surface_alpha) || is_told_apart(surface_alpha)) return 0.0;
    return min(glows(surface_alpha) ? most_sent * {BRIGHTEST_GLOW / BRIGHTEST_BOUNCED!r} : most_sent, {HDR_BRIGHTEST!r});
}}

// Where the corner `corner` of the bent meshes is, in its mesh's own space.
float3 posed_corner(uint corner) {{
    return float3({BOUNCE_POSED_BINDING}[3u * corner], {BOUNCE_POSED_BINDING}[3u * corner + 1u], {BOUNCE_POSED_BINDING}[3u * corner + 2u]);
}}

// Whether the picture shows the point `q` of a surface facing `n`, and the light it then sends, as the
// frame before shows it.
bool light_the_picture_shows(float3 q, float3 n, out float3 light) {{
    light = float3(0.0, 0.0, 0.0);
    float4 q1 = float4(q, 1.0);
    float w = dot(now_w, q1);
    if (w <= 1e-6) return false;
    float2 at = float2(dot(now_x, q1), dot(now_y, q1)) / w * 0.5 + 0.5;
    if (any(at < 0.0) || any(at >= 1.0)) return false;
    int3 pixel = int3(int2(at * picture_size), 0);
    float nearness = {BOUNCE_RAYS_NEARNESS_BINDING}.Load(pixel).r;
    if (nearness <= 0.0) return false;
    float3 shown = point_at(pixel.xy, depth_of(nearness));
    float4 normal_there = {BOUNCE_RAYS_NORMALS_BINDING}.Load(pixel);
    // The same surface, met from the side the picture shows: within its plane as far as the eye
    // tells depths apart.
    float depth = dot(q - ray_origin.xyz, normalize(ray_direction.xyz));
    if (dot(normal_there.xyz, n) < 0.5 || abs(dot(shown - q, n)) > 0.005 * depth || length(shown - q) > 0.05 * depth) return false;
    float most = brightest_sent(normal_there.w);
    if (most <= 0.0) return true;
    // Beside a surface that sends none, the light seen is partly that surface's.
    float4 beside = {BOUNCE_RAYS_NORMALS_BINDING}.GatherAlpha(at);
    for (int corner = 0; corner < 4; corner++) {{
        if (brightest_sent(beside[corner]) <= 0.0) return false;
    }}
    float4 before = float4(dot(before_row[0], q1), dot(before_row[1], q1), dot(before_row[2], q1), dot(before_row[3], q1));
    if (before.w <= 1e-6) return false;
    float2 was_at = before.xy / before.w * 0.5 + 0.5;
    if (any(was_at < 0.0) || any(was_at > 1.0)) return false;
    float4 seen = {BOUNCE_LIGHT_SEEN_BINDING}.SampleLevel(was_at, 0.0);
    if (seen.a <= 0.0) return false;
    light = no_brighter_than(seen.rgb / seen.a, most);
    return true;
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

// The dome's light, among the lights picked from.
static const uint THE_DOME = 0xffffffffu;
// Longer than any scene, for a light that is nowhere in it.
static const float FAR_AWAY = 1e6;

Met main(float4 position : SV_Position) {{
    Met result;
    result.way = float4(0.0, 0.0, 0.0, 0.0);
    result.sent = float4(0.0, 0.0, 0.0, 1.0);
    int2 traced = int2(position.xy);
    float4 met = {BOUNCE_MET_BINDING}.Load(int3(traced, 0));
    if (met.x <= 0.0) return result;
    result.sent.a = 0.0;
    int2 pixel = stands_for(traced);
    float depth = depth_of({BOUNCE_RAYS_NEARNESS_BINDING}.Load(int3(pixel, 0)).r);
    float3 leaves = normalize({BOUNCE_RAYS_NORMALS_BINDING}.Load(int3(pixel, 0)).xyz);
    float3 along = way_out(uint2(traced), leaves);
    float3 p = point_at(pixel, depth) + leaves * depth * 7e-4 + along * met.x;

    uint placed = 3u * uint(met.y + 0.5);
    float4 mesh_and_smaller = texel_of({BOUNCE_PLACED_BINDING}, placed);
    float4 first_and_tint = texel_of({BOUNCE_PLACED_BINDING}, placed + 1u);
    uint mesh = uint(mesh_and_smaller.x + 0.5) * TEXELS_PER_MESH;
    uint triangle_met = uint(first_and_tint.x + 0.5) + uint(met.z + 0.5);
    float4 two = texel_of({BOUNCE_TRIANGLES_BINDING}, triangle_met / 2u);
    uint2 packed = uint2((triangle_met & 1u) == 0u ? two.xy : two.zw);
    float2 octahedral = float2(packed.x & {PACKED_STEPS}u, packed.x >> 12u) / {PACKED_STEPS}.0 * 2.0 - 1.0;
    float2 st = float2(packed.y & {PACKED_STEPS}u, packed.y >> 12u) / {PACKED_STEPS}.0;
    float3 own = float3(octahedral, 1.0 - abs(octahedral.x) - abs(octahedral.y));
    if (own.z < 0.0) own.xy = (1.0 - abs(own.yx)) * float2(own.x >= 0.0 ? 1.0 : -1.0, own.y >= 0.0 ? 1.0 : -1.0);
    // A bent mesh's triangles stand as they were posed, counted from 1.
    uint first_posed = uint(texel_of({BOUNCE_PLACED_BINDING}, placed + 2u).x + 0.5);
    if (first_posed > 0u) {{
        uint corner = 3u * (first_posed - 1u + uint(met.z + 0.5));
        float3 at = posed_corner(corner);
        own = cross(posed_corner(corner + 1u) - at, posed_corner(corner + 2u) - at);
    }}
    float3 n = float3(dot(texel_of(records, mesh + 4u).xyz, own), dot(texel_of(records, mesh + 5u).xyz, own),
                      dot(texel_of(records, mesh + 6u).xyz, own)) * mesh_and_smaller.yzw;
    n = normalize(n);
    if (dot(n, along) > 0.0) n = -n;

    // A thirty-second of an image across: its color around the triangle met, without its grain.
    st_slopes = float4(1.0 / 32.0, 0.0, 0.0, 1.0 / 32.0);
    int material = int(round(texel_of(records, mesh + 7u).x));
    float3 glow = float3(0.0, 0.0, 0.0);
    if (material >= 0) glow = max(material_input(input_texel(material_record(material), 4u), st).rgb, 0.0);
    // One whose light is worked out from the object itself, which the bounce adds apart, sends none,
    // nor does one a rect or disk light stands in for, which lights the scene for all its sides.
    if (any(glow > 0.0) && (texel_of(records, mesh + 12u).y > 0.5 || a_light_stands_in_for(p))) return result;
    float3 light;
    if (light_the_picture_shows(p, n, light)) {{
        result.sent.rgb = light;
        return result;
    }}
    if (any(glow > 0.0)) {{
        result.sent.rgb = no_brighter_than(glow, most_sent * {BRIGHTEST_GLOW / BRIGHTEST_BOUNCED!r});
        return result;
    }}
    float3 color = texel_of(records, mesh + 8u).xyz;
    if (material >= 0) color = material_input(input_texel(material_record(material), 0u), st).rgb;
    color = saturate(color * first_and_tint.yzw);

    area_lights_reach(p, n);
    float3 t1, t2;
    fitted_frame(n, n, t1, t2);
    float4 numbers = numbers_of_this_frame(uint2(traced));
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
    float3 dome = from_every_way.rgb + from_the_domes_images.rgb * {IRRADIANCE_BINDING}.SampleLevel(n, 0.0).rgb;
    meet(picked, THE_DOME, max(dome, 0.0));
    if (picked.weight <= 0.0) return result;
    result.sent.rgb = no_brighter_than(color * picked.color * picked.weight, most_sent);
    if (picked.light == THE_DOME) {{
        float across = sqrt(numbers.z);
        float around = 2.0 * PI * numbers.w;
        result.way.xyz = FAR_AWAY * (t1 * (across * cos(around)) + t2 * (across * sin(around)) + n * sqrt(max(1.0 - numbers.z, 1e-4)));
        return result;
    }}
    float4 kind_intensity_cone_size = LightsInTheTexture::texel(picked.light, 0u);
    float4 facing_and_softness = LightsInTheTexture::texel(picked.light, 3u);
    // One that casts no shadow arrives through whatever is in its way.
    if (facing_and_softness.w < 0.0) return result;
    if (shines_from_a_face(kind_intensity_cone_size)) {{
        float2 at = numbers.zw * 2.0 - 1.0;
        result.way.xyz = way_to(picked.light, at);
        if (dot(result.way.xyz, n) <= 0.0) result.way.xyz = way_to(picked.light, -at);
    }} else if (kind_intensity_cone_size.x > 0.5) {{
        result.way.xyz = LightsInTheTexture::texel(picked.light, 2u).xyz - p;
        // Short of a ball's own surface, which a mesh may stand around it to show.
        float apart = length(result.way.xyz);
        result.way.xyz *= max(apart - kind_intensity_cone_size.w, 0.0) / max(apart, 1e-6);
    }} else {{
        result.way.xyz = -facing_and_softness.xyz * FAR_AWAY;
    }}
    return result;
}}
"""
)

#: The light the rays brought back over the frames so far, and in the second how many they are and the
#: depth of the surface it was found for.
BOUNCE_SO_FAR_BINDINGS = ("bounce_so_far", "bounce_frames_so_far")
BOUNCE_MOTION_BINDING = "bounce_motion"
#: The most frames the light is averaged over: few, as a lamp may move and a video light a room.
MOST_FRAMES_AVERAGED = 8

#: Averages what the rays bring back this frame into what those of the frames before did for the same
#: surface, and adds the light of the glowing objects, as the scan of the picture does.
BOUNCE_OVER_THE_FRAMES_FRAGMENT_SLANG = (
    bounce_shared_slang()
    + f"""
[[vk::binding(3, 0)]] Sampler2D {BOUNCE_BROUGHT_BACK_BINDING};
[[vk::binding(5, 0)]] Sampler2D {BOUNCE_MOTION_BINDING};
[[vk::binding(6, 0)]] Sampler2D {BOUNCE_SO_FAR_BINDINGS[0]};
[[vk::binding(7, 0)]] Sampler2D {BOUNCE_SO_FAR_BINDINGS[1]};
{GLOWING_OBJECTS_READ_SLANG}
{ORDER_IN_ITS_BLOCK_SLANG}
struct OverTheFrames {{
    float4 bounced : SV_Target0;
    float4 shine : SV_Target1;
    float4 so_far : SV_Target2;
    float4 frames_so_far : SV_Target3;
}};

OverTheFrames main(float4 position : SV_Position) {{
    OverTheFrames found;
    found.bounced = found.so_far = float4(0.0, 0.0, 0.0, 1.0);
    found.shine = float4(0.0, 0.0, 0.0, 1.0);
    found.frames_so_far = float4(0.0, 0.0, 0.0, 0.0);
    int2 at_half = int2(position.xy);
    int2 pixel = stands_for(at_half);
    float nearness_here = {BOUNCE_NEARNESS_BINDING}.Load(int3(pixel, 0)).r;
    if (nearness_here <= 0.0) return found;
    float depth = depth_of(nearness_here);
    float3 p = point_at(float2(pixel), depth);
    float4 normal_and_roughness = {BOUNCE_NORMALS_BINDING}.Load(int3(pixel, 0));
    float3 n = normalize(normal_and_roughness.xyz);

    uint width, height;
    {BOUNCE_BROUGHT_BACK_BINDING}.GetDimensions(width, height);
    int2 size = int2(int(width), int(height));
    int each_way = 2 * pixels_each_way();
    float2 from = float2(at_half) - {BOUNCE_MOTION_BINDING}.Load(int3(min(at_half * each_way, int2(picture_size) - 1), 0)).xy / float(each_way);
    int2 first = int2(floor(from));
    float2 past = from - float2(first);
    // How far the surface's depth goes from one of these pixels to the next.
    float2 next = float2(depth_of({BOUNCE_NEARNESS_BINDING}.Load(int3(stands_for(at_half + int2(1, 0)), 0)).r),
                         depth_of({BOUNCE_NEARNESS_BINDING}.Load(int3(stands_for(at_half + int2(0, 1)), 0)).r));
    float2 last = float2(depth_of({BOUNCE_NEARNESS_BINDING}.Load(int3(stands_for(max(at_half - int2(1, 0), 0)), 0)).r),
                         depth_of({BOUNCE_NEARNESS_BINDING}.Load(int3(stands_for(max(at_half - int2(0, 1), 0)), 0)).r));
    float2 steps = min(abs(next - depth), abs(last - depth));
    float allowed = 0.015 * depth + 2.0 * max(steps.x, steps.y);
    float4 so_far = float4(0.0, 0.0, 0.0, 0.0);
    float frames = 0.0;
    float weights = 0.0;
    for (int corner = 0; corner < (direction_y.w > 0.5 ? 4 : 0); corner++) {{
        int2 across = int2(corner & 1, corner >> 1);
        int2 at = first + across;
        if (any(at < 0) || any(at >= size)) continue;
        float2 told = {BOUNCE_SO_FAR_BINDINGS[1]}.Load(int3(at, 0)).xy;
        if (told.x <= 0.0 || abs(told.y - depth) > allowed) continue;
        float2 share = lerp(1.0 - past, past, float2(across));
        float weight = share.x * share.y;
        so_far += {BOUNCE_SO_FAR_BINDINGS[0]}.Load(int3(at, 0)) * weight;
        frames += told.x * weight;
        weights += weight;
    }}
    if (weights > 0.05) {{
        so_far /= weights;
        frames = min(frames / weights, {MOST_FRAMES_AVERAGED - 1}.0);
    }} else {{
        frames = 0.0;
    }}
    float4 brought_back = {BOUNCE_BROUGHT_BACK_BINDING}.Load(int3(at_half, 0));
    found.so_far = lerp(so_far, brought_back, 1.0 / (frames + 1.0));
    found.frames_so_far = float4(frames + 1.0, depth, 0.0, 0.0);

    float3 v = direction.w > 0.5 ? normalize(origin.xyz - p) : -normalize(direction.xyz);
    float3 shine;
    float3 glow = light_of_the_glowing_objects(p, n, v, roughness_held(normal_and_roughness.w), depth,
                                               order_in_its_block(uint2(at_half)), shine);
    found.bounced = float4(min(found.so_far.rgb + glow, {HDR_BRIGHTEST!r}), found.so_far.a);
    found.shine.rgb = min(shine, {HDR_BRIGHTEST!r});
    return found;
}}
"""
)
