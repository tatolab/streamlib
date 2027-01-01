# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A rect or disk light lights from its whole face: the fitted table and the shaders'
integration over a polygon, done here in numpy as the shader does it, against the light the
face sends found by brute force over the hemisphere."""

from __future__ import annotations

import math

import numpy
import pytest

from tatolab.scene.scene_render_area_lights import (
    AREA_LIGHT_TABLE_BINDING,
    DISK_POLYGON_REACH,
    AREA_LIGHT_TABLE_SIDE,
    DISK_CORNERS,
    AreaLightTable,
    area_light_table,
)
from tatolab.scene.scene_render_color_pass_bindings import AREA_LIGHT_TABLE_BINDING_NUMBER
from tatolab.scene.scene_render_materialx import BINDINGS

from scene_render_stand_ins import FullGpuStandIn, GpuStandIn


def edge_form_factor(start: numpy.ndarray, end: numpy.ndarray) -> numpy.ndarray:
    x = float(numpy.dot(start, end))
    y = abs(x)
    a = 0.8543985 + (0.4965155 + 0.0145206 * y) * y
    b = 3.4175940 + (4.1616724 + y) * y
    v = a / b
    arc_over_sine = v if x > 0.0 else 0.5 / math.sqrt(max(1.0 - x * x, 1e-7)) - v
    return numpy.cross(start, end) * arc_over_sine


def horizon_clipped(f: numpy.ndarray) -> float:
    length = float(numpy.linalg.norm(f))
    sin_sigma_squared = min(length, 0.9999)
    if sin_sigma_squared < 1e-7:
        return 0.0
    cos_theta = max(-1.0, min(1.0, f[2] / length))
    if cos_theta * cos_theta > sin_sigma_squared:
        return max(cos_theta, 0.0) * sin_sigma_squared
    sin_theta = math.sqrt(1.0 - cos_theta * cos_theta)
    cot_sigma = math.sqrt(1.0 / sin_sigma_squared - 1.0)
    y = -cot_sigma * cos_theta / sin_theta
    sin_theta_sqrt_y = sin_theta * math.sqrt(max(1.0 - y * y, 0.0))
    return max(
        ((cos_theta * math.acos(y) - cot_sigma * sin_theta_sqrt_y) * sin_sigma_squared
         + math.atan(sin_theta_sqrt_y / cot_sigma)) / math.pi,
        0.0,
    )


def transformed_form_factor(corners: "list[numpy.ndarray]", m: "tuple[float, float, float, float]") -> numpy.ndarray:
    taken = []
    for c in corners:
        point = numpy.array([m[0] * c[0] + m[1] * c[2], c[1], m[2] * c[0] + m[3] * c[2]])
        taken.append(point / numpy.linalg.norm(point))
    f = numpy.zeros(3)
    for index, start in enumerate(taken):
        f += edge_form_factor(start, taken[(index + 1) % len(taken)])
    return f


def table_entries(roughness: float, n_dot_v: float) -> "tuple[float, float, float, float]":
    """The table read bilinearly as the shader's sampler reads it."""
    table = area_light_table().astype(numpy.float64)
    side = AREA_LIGHT_TABLE_SIDE
    column = roughness * (side - 1)
    row = math.sqrt(1.0 - n_dot_v) * (side - 1)
    c0, r0 = min(int(column), side - 2), min(int(row), side - 2)
    fc, fr = column - c0, row - r0
    entries = (
        table[r0, c0] * (1 - fc) * (1 - fr)
        + table[r0, c0 + 1] * fc * (1 - fr)
        + table[r0 + 1, c0] * (1 - fc) * fr
        + table[r0 + 1, c0 + 1] * fc * fr
    )
    return tuple(float(entry) for entry in entries)  # pyright: ignore[reportReturnType]


def rect_corners(center, across, up) -> "list[numpy.ndarray]":
    center, across, up = (numpy.asarray(value, numpy.float64) for value in (center, across, up))
    return [center - across - up, center + across - up, center + across + up, center - across + up]


def disk_corners(center, across, up) -> "list[numpy.ndarray]":
    center, across, up = (numpy.asarray(value, numpy.float64) for value in (center, across, up))
    stretch = math.sqrt(2.0 * math.pi / (DISK_CORNERS * math.sin(2.0 * math.pi / DISK_CORNERS)))
    return [
        center + stretch * (math.cos(angle) * across + math.sin(angle) * up)
        for angle in (2.0 * math.pi * corner / DISK_CORNERS for corner in range(DISK_CORNERS))
    ]


def hemisphere(count: int = 900) -> "tuple[numpy.ndarray, float]":
    """Directions over the hemisphere about +Z, each standing for the same solid angle."""
    cosines = (numpy.arange(count) + 0.5) / count
    turns = (numpy.arange(2 * count) + 0.5) / (2 * count) * 2.0 * math.pi
    cosine, turn = numpy.meshgrid(cosines, turns)
    sine = numpy.sqrt(1.0 - cosine * cosine)
    directions = numpy.stack([sine * numpy.cos(turn), sine * numpy.sin(turn), cosine], -1).reshape(-1, 3)
    return directions, 2.0 * math.pi / (2 * count * count)


def seen_on_the_face(directions, center, across, up, disk: bool) -> numpy.ndarray:
    """Which of `directions` from the origin meet the face."""
    center, across, up = (numpy.asarray(value, numpy.float64) for value in (center, across, up))
    normal = numpy.cross(across, up)
    towards = directions @ normal
    with numpy.errstate(all="ignore"):
        reach = float(center @ normal) / towards
    hit = directions * reach[:, None] - center
    x = hit @ across / float(across @ across)
    y = hit @ up / float(up @ up)
    inside = (x * x + y * y <= 1.0) if disk else (numpy.abs(x) <= 1.0) & (numpy.abs(y) <= 1.0)
    return (reach > 0.0) & inside


def ggx_lobe(eye: numpy.ndarray, directions: numpy.ndarray, alpha: float) -> numpy.ndarray:
    """The GGX lobe with height-correlated masking, times the light's cosine."""
    alpha_squared = alpha * alpha

    def smith_lambda(cosine):
        cosine = numpy.clip(cosine, 1e-6, 1.0)
        return (-1.0 + numpy.sqrt(1.0 + alpha_squared * (1.0 - cosine**2) / cosine**2)) / 2.0

    half = directions + eye
    half /= numpy.linalg.norm(half, axis=-1, keepdims=True)
    spread = half[:, 2] ** 2 * (alpha_squared - 1.0) + 1.0
    distribution = alpha_squared / (math.pi * spread * spread)
    masking = 1.0 / (1.0 + smith_lambda(eye[2]) + smith_lambda(directions[:, 2]))
    return numpy.where(directions[:, 2] > 0.0, distribution * masking / (4.0 * eye[2]), 0.0)


#: Faces, each by its center and the halves of its sides along the light's +X and +Y, lighting
#: the origin, which faces +Z, from in front, along the light's -Z: square on, tilted, off to the
#: side, and one reaching below the horizon.
FACES = {
    "square on": ((0.0, 0.0, 2.0), (0.5, 0.0, 0.0), (0.0, 0.4, 0.0)),
    "tilted": ((0.8, 0.3, 1.5), (0.4, 0.0, 0.3), (0.0, 0.5, 0.0)),
    "off to the side": ((1.5, -0.5, 0.8), (0.0, 0.6, 0.0), (0.2, 0.0, 0.5)),
    "below the horizon": ((1.2, 0.0, 0.1), (0.0, 0.0, 0.5), (0.0, -0.7, 0.0)),
}


@pytest.mark.parametrize("face", FACES, ids=list(FACES))
@pytest.mark.parametrize("disk", [False, True], ids=["rect", "disk"])
def test_the_light_a_face_scatters_is_its_form_factor_with_what_is_below_the_horizon_left_out(
    face: str, disk: bool
) -> None:
    center, across, up = FACES[face]
    corners = (disk_corners if disk else rect_corners)(center, across, up)
    integrated = horizon_clipped(transformed_form_factor(corners, (1.0, 0.0, 0.0, 1.0)))
    directions, solid_angle = hemisphere()
    seen = seen_on_the_face(directions, center, across, up, disk)
    brute_force = float(numpy.sum(directions[seen, 2]) * solid_angle / math.pi)
    assert brute_force > 0.005
    # Past the horizon the part left out is the sphere's, which is near the polygon's.
    assert integrated == pytest.approx(brute_force, rel=0.15 if face == "below the horizon" else 0.02)


@pytest.mark.parametrize("face", ["square on", "tilted", "off to the side"])
@pytest.mark.parametrize("roughness", [0.35, 0.6, 1.0])
@pytest.mark.parametrize("n_dot_v", [1.0, 0.7, 0.35])
def test_the_light_a_face_reflects_is_the_ggx_lobe_over_it(face: str, roughness: float, n_dot_v: float) -> None:
    center, across, up = FACES[face]
    alpha = max(roughness * roughness, 0.002)
    eye = numpy.array([math.sqrt(1.0 - n_dot_v * n_dot_v), 0.0, n_dot_v])
    directions, solid_angle = hemisphere()
    lobe = ggx_lobe(eye, directions, alpha)
    albedo = float(numpy.sum(lobe) * solid_angle)
    seen = seen_on_the_face(directions, center, across, up, False)
    brute_force = float(numpy.sum(lobe[seen]) * solid_angle)
    share = horizon_clipped(transformed_form_factor(rect_corners(center, across, up), table_entries(roughness, n_dot_v)))
    assert share * albedo == pytest.approx(brute_force, rel=0.2, abs=0.01 * albedo)


def test_the_table_holds_a_plain_widened_cosine_where_the_eye_looks_square_on() -> None:
    table = area_light_table().astype(numpy.float64)
    assert table.shape == (AREA_LIGHT_TABLE_SIDE, AREA_LIGHT_TABLE_SIDE, 4)
    assert numpy.isfinite(table).all()
    m00, m02, m20, m22 = table[0, -1]
    # Square on the lobe is round about the normal: no shear, and as wide one way as the other,
    # which leaves its first entry 1 once the middle one is.
    assert abs(m02) < 1e-3 and abs(m20) < 1e-3
    assert m00 == pytest.approx(1.0, abs=1e-2)


def test_the_surfaces_read_the_table_at_its_own_binding() -> None:
    assert (
        f"[[vk::binding({AREA_LIGHT_TABLE_BINDING_NUMBER}, 0)]] Sampler2D {AREA_LIGHT_TABLE_BINDING};"
        in BINDINGS.area_lights_read
    )
    assert "THE_AREA_LIGHT" not in BINDINGS.area_lights_read


def test_the_table_is_drawn_once_and_kept() -> None:
    gpu = GpuStandIn()
    table = AreaLightTable(FullGpuStandIn())
    first = table.binding(gpu)[AREA_LIGHT_TABLE_BINDING]
    assert table.binding(gpu)[AREA_LIGHT_TABLE_BINDING] is first
    side = AREA_LIGHT_TABLE_SIDE
    assert numpy.array_equal(first.pixels[:side, :side], area_light_table())
    assert not first.pixels[side:].any(), "no live picture is marked yet"
    staged = [texture for texture in gpu.acquired if texture is not first]
    assert len(staged) == 1 and staged[0].closed and not first.closed


def test_a_refused_table_leaves_nothing_held_and_is_drawn_on_the_next_try() -> None:
    gpu = GpuStandIn()
    table = AreaLightTable(FullGpuStandIn())
    original = gpu.acquire_texture
    calls = []

    def refusing_the_staged_one(*arguments, **keywords):
        calls.append(arguments)
        if len(calls) == 2:
            raise RuntimeError("the GPU refused a rgba16_float texture")
        return original(*arguments, **keywords)

    gpu.acquire_texture = refusing_the_staged_one  # pyright: ignore[reportAttributeAccessIssue]
    with pytest.raises(RuntimeError):
        table.binding(gpu)
    assert all(texture.closed for texture in gpu.acquired)
    held = table.binding(gpu)[AREA_LIGHT_TABLE_BINDING]
    assert not held.closed


def face_cannot_land(center, across, up, disk: bool) -> bool:
    """`face_cannot_land` as the color pass reads it, for a surface at the origin facing +Z lit
    by a face shining toward the origin."""
    center, across, up = (numpy.asarray(value, numpy.float64) for value in (center, across, up))
    facing = numpy.cross(across, up)
    facing *= -1.0 if facing @ center > 0.0 else 1.0
    if -center @ facing <= 0.0:
        return True
    reach = DISK_POLYGON_REACH * math.hypot(across[2], up[2]) if disk else abs(across[2]) + abs(up[2])
    return center[2] + reach <= 0.0


@pytest.mark.parametrize("face", FACES, ids=list(FACES))
@pytest.mark.parametrize("disk", [False, True], ids=["rect", "disk"])
def test_a_face_that_lands_is_never_left_out(face: str, disk: bool) -> None:
    center, across, up = FACES[face]
    corners = (disk_corners if disk else rect_corners)(center, across, up)
    assert horizon_clipped(transformed_form_factor(corners, (1.0, 0.0, 0.0, 1.0))) > 0.0
    assert not face_cannot_land(center, across, up, disk)


@pytest.mark.parametrize("disk", [False, True], ids=["rect", "disk"])
def test_a_face_wholly_below_the_horizon_is_left_out(disk: bool) -> None:
    assert face_cannot_land((1.2, 0.0, -0.9), (0.0, 0.0, 0.5), (0.0, -0.7, 0.0), disk)


def test_a_disk_whose_polygon_reaches_past_its_radius_over_the_horizon_is_not_left_out() -> None:
    # The disk itself stays below the horizon, its polygon's corners do not.
    center, across, up = (1.2, 0.0, -0.51), (0.0, 0.0, 0.5), (0.0, -0.7, 0.0)
    assert horizon_clipped(transformed_form_factor(disk_corners(center, across, up), (1.0, 0.0, 0.0, 1.0))) > 0.0
    assert not face_cannot_land(center, across, up, disk=True)
