# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The Slang of the light a scene's rect and disk lights send off a surface, each in its shadow."""

from .scene_render_reflections import ROUGHNESS_FADED_BY, ROUGHNESS_FADING_FROM
from .scene_render_shadows import SHADOW_VIEWS_BINDING
from .scene_render_traced_shadows_read import TRACED_SHADOWS_READ_SLANG

#: The light the scene's rect and disk lights land on the fragment and send the eye off it, each in
#: its shadow: MaterialX's environment lighting adds it to the dome's,
#: so every closure lights from a whole face as it does from the whole sky. It reads
#: A measurement's: "as built", "few" where no surface ever adds up every light, and "none" where
#: none is added up at all with every line of the code in place, "few from the texture" where the few
#: are read from the lights' texture, and "landed" where a pass over the picture adds up the few and
#: the surfaces read what it found, by the surface's own normal without its bumps. Never merged.
TRIAL_LIGHTS = "as built"

#: `AREA_LIGHT_FACES_SLANG` and `shadow_reaching`. The entry point calls `area_lights_reach` first.
AREA_LIGHTS_REACHING_SLANG = """
// How many rect and disk lights keep how much of them their shadow leaves between the closures that
// read it, a shadow being the most of what a light costs; each past them is read again by every
// closure. Which of them have been read is a bit for each.
static const uint AREA_LIGHTS_KEPT = 32u;
static float area_lights_left_by_their_shadow[AREA_LIGHTS_KEPT];
static uint area_light_shadows_read;
// What the last closure that mirrors was sent, the normal and roughness it mirrored by and the way
// it was seen along, which one that sends light back where it came from turns: the metal of a
// surface and what of it is not metal are as rough as each other.
static float3 last_mirrored;
static float4 last_mirrored_by;
static float3 last_mirrored_along;
// The share of what the surface reflects that the scene's reflections found, and how much of it the
// closure being lit shows: a light standing on an image that glows gives way to it, as they show
// the image itself.
static float reflections_found;
static float images_shown;
// Whether the closure being lit mirrors, and so is sent as much of each light as the light says.
static bool it_mirrors;
// What the last closure that scatters was sent, and the normal it scattered by with 1 after it, or 0
// before any did: a surface and the fuzz on it scatter by one normal.
static float3 last_scattered;
static float4 last_scattered_by;
// Which rect and disk lights' shadows rays found, those of `traced_shares`: none, those without a
// view in the shadow atlas, or every one of them.
static const uint NO_FACE_TRACED = 0u;
static const uint THE_REST_TRACED = 1u;
static const uint EVERY_FACE_TRACED = 2u;
static uint traced_faces;
// Whether the shadow of a rect or disk light may be in the shadow atlas: not where rays found every one.
static const bool A_FACES_SHADOW_IS_IN_THE_ATLAS = true;
// How much of the light of those lights, scattered and mirrored, arrives.
static float3 traced_shares[2];
// The lights at hand that send the surface most of what it scatters, then mirrors, a bit for each,
// and what the rest of them send it; and the roughness that was found for, below 0 where none was.
static uint2 worth[2];
static float3 rest_of_the_light[2];
static float worth_at_the_roughness;

THE_TRACED_SHADOWS_READ
// The share of what has landed so far that lights not worth their shadow add up to at most: each
// lands whole.
static const float WORTH_ITS_SHADOW = 0.002;
static float3 lit_position;
static float3 lit_surface_normal;

// Whether a closure facing `n` that mirrors by `roughness`, or scatters where that is below 0, is
// sent most of its light by the lights found for the flat surface: one bent or polished away from
// it may be lit by any other.
static const bool TRIAL_NEVER_ALL = TRIAL_X;
static const bool TRIAL_NONE_RUN = TRIAL_Y;

bool lit_by_those_worth_it(float3 n, float roughness) {
    if (TRIAL_NEVER_ALL) return true;
    if (worth_at_the_roughness < 0.0) return false;
    float off = length(n - (dot(n, lit_surface_normal) < 0.0 ? -lit_surface_normal : lit_surface_normal));
    if (roughness < 0.0) return off < 0.5;
    return off < 0.1 + 0.4 * roughness && abs(roughness - worth_at_the_roughness) < 0.15;
}

// Whether a rect or disk light of these numbers is a disk.
bool is_a_disk(float4 kind_intensity_cone_size) {
    return DISK_LIGHTS && kind_intensity_cone_size.x > 2.5;
}

bool shines_from_a_face(float4 kind_intensity_cone_size) {
    return kind_intensity_cone_size.x > 1.5 && kind_intensity_cone_size.x < 3.5;
}

// The way to the middle of the rect or disk light `light`.
float3 way_to_the_face<Records : LightRecords>(uint light) {
    return normalize(Records::texel(light, 2u).xyz - lit_position);
}

// The radiance the rect or disk light `light` sends the fragment from every
// point of its face, in its cone and before its shadow. Whether the face can land on a closure's
// own normal is the closure's to tell, as a normal map may bend it to a face the flat surface's
// horizon hides.
float3 radiance_of_a_face<Records : LightRecords>(uint light, float4 kind_intensity_cone_size) {
    float3 radiance = face_radiance<Records>(light);
    if (kind_intensity_cone_size.z > -1.5) {
        float fade = max((1.0 - kind_intensity_cone_size.z) * Records::texel(light, 2u).w, 1e-4);
        radiance *= smoothstep(kind_intensity_cone_size.z, kind_intensity_cone_size.z + fade,
                               dot(-way_to_the_face<Records>(light), Records::texel(light, 3u).xyz));
    }
    return radiance;
}

// Whether rays found the shadow of the rect or disk light `light`, which casts one.
bool is_traced<Records : LightRecords>(uint light) {
    if (Records::texel(light, 3u).w < 0.0) return false;
    if (!A_FACES_SHADOW_IS_IN_THE_ATLAS) return true;
    if (traced_faces == NO_FACE_TRACED) return false;
    return traced_faces == EVERY_FACE_TRACED || texel_of(THE_SHADOW_VIEWS, light).x < 0.0;
}

// Whether the surface shadows itself beyond what its triangles do, so a light whose
// shadow rays found is still to be read in that.
static const bool SHADOWS_ITSELF = false;

// How much of the rect or disk light `light` its shadow leaves, all of it where rays found that.
float left_by_the_shadow_of_a_face<Records : LightRecords>(uint light) {
    float3 l = way_to_the_face<Records>(light);
    float left = !A_FACES_SHADOW_IS_IN_THE_ATLAS || is_traced<Records>(light) ? 1.0
               : shadow_reaching(light, lit_position, lit_surface_normal, l, Records::texel(light, 2u).xyz);
    return left;
}

void area_lights_reach(float3 position, float3 surface_normal) {
    lit_position = position;
    lit_surface_normal = surface_normal;
    area_light_shadows_read = 0u;
    traced_faces = NO_FACE_TRACED;
    // Read where no shadow was traced too, times no light at all.
    traced_shares[0] = traced_shares[1] = float3(1.0, 1.0, 1.0);
    landing_on = float3(0.0, 0.0, 0.0);
    worth[0] = worth[1] = uint2(0xffffffffu, 0xffffffffu);
    rest_of_the_light[0] = rest_of_the_light[1] = float3(0.0, 0.0, 0.0);
    worth_at_the_roughness = -1.0;
    landing_of_all = false;
    find_the_live_lights();
    reflections_found = images_shown = 0.0;
    it_mirrors = false;
    last_mirrored = float3(0.0, 0.0, 0.0);
    last_mirrored_by = float4(0.0, 0.0, 0.0, -1.0);
    last_mirrored_along = float3(0.0, 0.0, 0.0);
    last_scattered = float3(0.0, 0.0, 0.0);
    last_scattered_by = float4(0.0, 0.0, 0.0, 0.0);
}

// The rect and disk lights at hand, a bit for each light, and those of them that land on a surface
// facing `landing_on`: closures of one normal, a surface's scattering and its mirroring, find them
// once.
static const uint WORDS_AT_HAND = (MOST_LIGHTS_AT_HAND + 31u) / 32u;
static uint faces_at_hand[WORDS_AT_HAND];
static uint landing_at_hand[WORDS_AT_HAND];
static float3 landing_on;
// Whether those are of all the lights and not only of the ones worth adding up.
static bool landing_of_all;

void find_the_faces_landing_on(float3 n, bool of_all = true) {
    landing_of_all = of_all;
    uint past = min(view.light_count, MOST_LIGHTS_AT_HAND);
    for (uint word = 0u; word < WORDS_AT_HAND; word++) {
        uint faces = 0u;
        uint landing = 0u;
        uint worth_it = of_all ? 0xffffffffu : worth[0][word] | worth[1][word];
        if (TRIAL_NONE_RUN && view.light_count < 1000u) worth_it = 0u;
        if (past < word * 32u + 32u) worth_it &= past > word * 32u ? (1u << (past - word * 32u)) - 1u : 0u;
        while (worth_it != 0u) {
            uint light = word * 32u + firstbitlow(worth_it);
            worth_it &= worth_it - 1u;
            float4 kind_intensity_cone_size = LightsAtHand::texel(light, 0u);
            if (!shines_from_a_face(kind_intensity_cone_size)) continue;
            uint its_bit = 1u << (light & 31u);
            faces |= its_bit;
            if (!face_cannot_land<LightsAtHand>(light, is_a_disk(kind_intensity_cone_size), lit_position, n)) landing |= its_bit;
        }
        faces_at_hand[word] = faces;
        landing_at_hand[word] = landing;
    }
    landing_on = n;
}

// Adds to `reaching` what the rect or disk light `light`, read from `Records`, sends a closure as
// `area_lights_reaching` says, `kept_at` the rect and disk lights before it and `without_shadows`
// what those not worth their shadow add up to, `to_the_cosine` taking a way to the cosine's space; to `traced` instead where rays found its shadow.
void add_area_light<Records : LightRecords>(uint light, uint kept_at, float3x3 to_the_cosine,
                                            inout float3 without_shadows, inout float3 reaching, inout float3 traced) {
    float4 kind_intensity_cone_size = Records::texel(light, 0u);
    float3 light_sent = radiance_of_a_face<Records>(light, kind_intensity_cone_size);
    if (images_shown > 0.0) {
        float4 stood_on = Records::texel(light, 6u);
        if (stood_on.z < 0.5 && stood_on.x > 0.5) light_sent *= 1.0 - images_shown;
    }
    if (it_mirrors) light_sent *= Records::texel(light, 5u).w;
    if (all(light_sent <= 0.0)) return;
    light_sent *= light_off(face_seen<Records>(light, is_a_disk(kind_intensity_cone_size), lit_position,
                                                to_the_cosine[0], to_the_cosine[1], to_the_cosine[2]), SCATTERED);
    bool its_shadow_is_traced = is_traced<Records>(light);
    if (its_shadow_is_traced && !SHADOWS_ITSELF) {
        traced += light_sent;
        return;
    }
    if (!A_FACES_SHADOW_IS_IN_THE_ATLAS && !SHADOWS_ITSELF) {
        // One that casts no shadow.
        reaching += light_sent;
        return;
    }
    if (all(without_shadows + light_sent <= WORTH_ITS_SHADOW * (reaching + traced))) {
        without_shadows += light_sent;
        return;
    }
    uint its_bit = kept_at < AREA_LIGHTS_KEPT ? 1u << kept_at : 0u;
    float left;
    if ((area_light_shadows_read & its_bit) != 0u) {
        left = area_lights_left_by_their_shadow[kept_at & (AREA_LIGHTS_KEPT - 1u)];
    } else {
        left = left_by_the_shadow_of_a_face<Records>(light);
        if (its_bit != 0u) area_lights_left_by_their_shadow[kept_at & (AREA_LIGHTS_KEPT - 1u)] = left;
        area_light_shadows_read |= its_bit;
    }
    if (its_shadow_is_traced) traced += light_sent * left;
    else reaching += light_sent * left;
}

// What every rect and disk light lands on the fragment facing `n`, over pi, where `roughness` is
// below 0, and what it sends the eye along `v` off a GGX surface of `roughness` that reflects all
// of it otherwise. The lights at hand and those in the texture have a loop each, as one loop that
// might read either is as slow as one that reads the texture alone.
static const bool TRIAL_LANDED = TRIAL_Z;
float3 area_lights_reaching(float3 n, float3 v, float roughness) {
    if (!THE_LIGHTS_LIGHT) return float3(0.0, 0.0, 0.0);
    if (TRIAL_LANDED && traced_faces != NO_FACE_TRACED) return traced_shares[roughness < 0.0 ? 0 : 1];
    if (roughness < 0.0 && all(float4(n, 1.0) == last_scattered_by)) return last_scattered;
    float4 mirrored_by_now = float4(n, roughness);
    if (roughness >= 0.0 && all(mirrored_by_now == last_mirrored_by) && all(v == last_mirrored_along)) return last_mirrored;
    images_shown = roughness < 0.0 ? 0.0 : reflections_found * (1.0 - smoothstep(FADING_FROM, FADED_BY, roughness));
    it_mirrors = roughness >= 0.0;
    float3 reaching = float3(0.0, 0.0, 0.0);
    uint faces = 0u;
    float3 without_shadows = float3(0.0, 0.0, 0.0);
    float3 traced = float3(0.0, 0.0, 0.0);
    float4 fitted = roughness < 0.0 ? SCATTERED : mirrored_by(roughness, saturate(dot(n, v)));
    float3 t1, t2;
    fitted_frame(n, v, t1, t2);
    // The turn into the fitted frame and what the table does there, as one matrix for every face.
    float3x3 to_the_cosine = float3x3(fitted.x * t1 + fitted.y * n, t2, fitted.z * t1 + fitted.w * n);
    bool of_all = !lit_by_those_worth_it(n, roughness);
    if (any(landing_on != n) || (of_all && !landing_of_all)) find_the_faces_landing_on(n, of_all);
    uint which = roughness < 0.0 ? 0u : 1u;
    uint2 worth_it = uint2(0xffffffffu, 0xffffffffu);
    if (!of_all) {
        traced += rest_of_the_light[which];
        worth_it = worth[which];
    }
    for (uint word = 0u; word < WORDS_AT_HAND; word++) {
        uint to_add = landing_at_hand[word] & worth_it[word];
        while (to_add != 0u) {
            uint place = firstbitlow(to_add);
            to_add &= to_add - 1u;
            uint kept_at = faces + countbits(faces_at_hand[word] & ((1u << place) - 1u));
            add_area_light<LightsAtHand>(word * 32u + place, kept_at, to_the_cosine, without_shadows, reaching, traced);
        }
        faces += countbits(faces_at_hand[word]);
    }
    [branch]
    if (LIGHTS_PAST_THOSE_AT_HAND && view.light_count > MOST_LIGHTS_AT_HAND) {
        for (uint light = MOST_LIGHTS_AT_HAND; light < view.light_count; light++) {
            float4 kind_intensity_cone_size = LightsInTheTexture::texel(light, 0u);
            if (!shines_from_a_face(kind_intensity_cone_size)) continue;
            uint kept_at = faces++;
            if (face_cannot_land<LightsInTheTexture>(light, is_a_disk(kind_intensity_cone_size), lit_position, n)) continue;
            add_area_light<LightsInTheTexture>(light, kept_at, to_the_cosine, without_shadows, reaching, traced);
        }
    }
    reaching += without_shadows + traced * traced_shares[roughness < 0.0 ? 0 : 1];
    if (roughness >= 0.0) {
        last_mirrored = reaching;
        last_mirrored_by = mirrored_by_now;
        last_mirrored_along = v;
    } else {
        last_scattered = reaching;
        last_scattered_by = float4(n, 1.0);
    }
    return reaching;
}
""".replace("THE_TRACED_SHADOWS_READ", TRACED_SHADOWS_READ_SLANG).replace("THE_SHADOW_VIEWS", SHADOW_VIEWS_BINDING).replace(
    "FADING_FROM", repr(ROUGHNESS_FADING_FROM)
).replace("FADED_BY", repr(ROUGHNESS_FADED_BY)).replace("TRIAL_X", str(TRIAL_LIGHTS in ("few", "few from the texture", "none")).lower()).replace("TRIAL_Y", str(TRIAL_LIGHTS == "none").lower()).replace("TRIAL_Z", str(TRIAL_LIGHTS == "landed").lower())
if TRIAL_LIGHTS == "few from the texture":
    _LOOPS = AREA_LIGHTS_REACHING_SLANG.index("void find_the_faces_landing_on")
    AREA_LIGHTS_REACHING_SLANG = AREA_LIGHTS_REACHING_SLANG[:_LOOPS] + AREA_LIGHTS_REACHING_SLANG[_LOOPS:].replace(
        "LightsAtHand", "LightsInTheTexture"
    )
