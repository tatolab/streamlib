# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What a measurement changes of the surfaces' lights. Never merged."""

#: The share of its light a light must send a tile to matter; 1000.0 leaves every light out.
SHARE = 0.01
#: Whether the pixels shaded together walk the same lights in step.
IN_STEP = False
#: Whether the shaders know that no face shines an image, a live picture or within a cone.
PLAIN_FACES = False


def of_the_reaching(source: str) -> str:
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
