# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What a measurement changes of the surfaces' lights. Never merged."""

#: The share of its light a light must send a tile to matter; 1000.0 leaves every light out.
SHARE = 0.01
#: Whether the pixels shaded together walk the same lights in step.
IN_STEP = False
#: Whether the shaders know that no face shines an image, a live picture or within a cone.
PLAIN_FACES = False
#: Whether the shaders know the lights that shine from a point, and those that shine from a face.
POINTS = True
FACES = True
#: Whether the shaders know that rays found every face's shadow, so no face's is read from the atlas.
ALL_TRACED = False
#: Whether what a face's shadow leaves is kept between closures, in an array of 32.
KEPT = True


def of_the_reaching(source: str) -> str:
    if not FACES:
        told = "if (!THE_LIGHTS_LIGHT) return float3(0.0, 0.0, 0.0);"
        assert source.count(told) == 1
        source = source.replace(told, "return float3(0.0, 0.0, 0.0);")
    if ALL_TRACED:
        told = "if (its_shadow_is_traced && !SHADOWS_ITSELF) {"
        assert source.count(told) == 1
        source = source.replace(told, "if (true) {")
    if not KEPT:
        told = "uint its_bit = kept_at < AREA_LIGHTS_KEPT ? 1u << kept_at : 0u;"
        assert source.count(told) == 1
        source = source.replace(told, "uint its_bit = 0u;")
        for told, instead in (
            ("static float area_lights_left_by_their_shadow[AREA_LIGHTS_KEPT];", ""),
            ("left = area_lights_left_by_their_shadow[kept_at & (AREA_LIGHTS_KEPT - 1u)];", "left = 1.0;"),
            ("if (its_bit != 0u) area_lights_left_by_their_shadow[kept_at & (AREA_LIGHTS_KEPT - 1u)] = left;", ""),
        ):
            assert source.count(told) == 1, told
            source = source.replace(told, instead)
    if IN_STEP:
        for name, first, body in (
            ("to_look_at", "uint light = word * 32u + firstbitlow(to_look_at);", "uint light = word * 32u + firstbitlow(every);"),
            ("to_add", "uint place = firstbitlow(to_add);", "uint place = firstbitlow(every);"),
        ):
            loop = f"while ({name} != 0u) {{"
            step = f"{name} &= {name} - 1u;"
            assert source.count(loop) == source.count(first) == source.count(step) == 1, name
            source = source.replace(loop, f"for (uint every = WaveActiveBitOr({name}); every != 0u; every &= every - 1u) {{")
            source = source.replace(first, body).replace(step, f"if (({name} & (every & (~every + 1u))) == 0u) continue;")
    if PLAIN_FACES:
        cone = "if (kind_intensity_cone_size.z > -1.5) {"
        assert source.count(cone) == 1
        source = source.replace(cone, "if (false) {")
    return source


def of_the_faces(source: str) -> str:
    if PLAIN_FACES:
        for known, plain in (
            ("live_light_of(image.w) >= 0", "false"),
            ("disk ? -1 : live_light_of(image.w)", "-1"),
            ("!disk && image.z > 0.0", "false"),
        ):
            assert source.count(known) == 1, known
            source = source.replace(known, plain)
    return source


def of_the_points(source: str) -> str:
    if not POINTS:
        told = "if (!THE_LIGHTS_LIGHT) return 0;"
        assert source.count(told) == 1
        source = source.replace(told, "return 0;")
    return source
