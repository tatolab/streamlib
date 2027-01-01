# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A Particles node adds rain, steam or sparks to the scene wire, and Scene Render draws them over its
finished light from the time alone."""

from __future__ import annotations

import shutil
import struct
import subprocess
from dataclasses import replace
from pathlib import Path
from typing import Any

import pytest
from scene_render_stand_ins import ValueInput, a_scene_render, kernel_labeled, the_room
from tatolab.scene import SceneState, scene_render_particles
from tatolab.scene.particles import Particles
from tatolab.scene.scene_render_particles_covered import (
    COVERED_PUSH_CONSTANT_FORMAT,
    COVERED_RAYS_SCENE_BINDING,
    COVERED_SLANG,
    COVERED_WRITTEN_BINDING,
)
from tatolab.scene.scene_render_particles_numbers import MOST_CLOUDS, SPLASH_SECONDS, drawn_for, falls_in_the_open, ripples_alive, splashes_alive
from tatolab.scene.scene_render_particles_shaders import (
    PARTICLES_BINDING,
    PARTICLES_COVERED_BINDING,
    PARTICLES_FRAGMENT_SLANG,
    PARTICLES_OWN_FORMAT,
    PARTICLES_VERTEX_SLANG,
    RIPPLES_FRAGMENT_SLANG,
    RIPPLES_VERTEX_SLANG,
    SPLASHES_FRAGMENT_SLANG,
    SPLASHES_VERTEX_SLANG,
    leaving_out_the_covered,
)
from tatolab.scene.scene_state import AddedLight, AddedParticles
from tatolab.sdk import Color, Vector3
from test_model_node import MOVED, ArrivingScenes, NamedProjectContext
from test_scene_node import RecordingOutputPin
from test_scene_render_traced_shadows import a_room

RAIN, SPLASHES, RIPPLES = "scene-render-particles", "scene-render-splashes", "scene-render-ripples"
INPUTS: "dict[str, Any]" = {
    "place_at": None, "area": Vector3(16.0, 8.0, 16.0), "around_the_camera": True, "count": 6000, "lifetime": 1.0,
    "velocity": Vector3(0.3, -8.0, 0.0), "spread": 0.4, "pull": Vector3(0.0, 0.0, 0.0), "swirl": 0.0, "size": 0.004,
    "size_at_end": None, "stretch": 0.02, "softness": 0.0, "color": Color(1.0, 1.0, 1.0), "opacity": 0.35, "glow": 0.0,
    "onward": 0.6, "splashes": 40.0, "splash_size": 0.05, "ripples": 0.5, "stopped_by_roofs": True, "visible": True,
}  # fmt: skip


def a_particles_node(*arriving: "SceneState | None", **inputs: Any) -> "tuple[Any, dict[str, ValueInput], RecordingOutputPin]":
    pins = {name: ValueInput(value) for name, value in {**INPUTS, **inputs}.items()}
    stage = RecordingOutputPin()
    return Particles.__wrapped__(scene=ArrivingScenes(*arriving), stage=stage, **pins), pins, stage


def test_particles_join_the_newest_scene_and_follow_their_inputs():
    lit = SceneState("/scenes/set.usda", lights=(AddedLight("Key", "spot"),), particles=(AddedParticles("Steam", count=20),))
    each_look, pins, stage = a_particles_node(lit, None, place_at=MOVED)
    ctx = NamedProjectContext({}, "Rain")

    each_look(ctx)
    pins["visible"].value = False
    each_look(ctx)

    first, second = stage.writes
    assert first.lights == lit.lights and [each.name for each in first.particles] == ["Steam", "Rain"]
    rain = first.particles[1]
    assert (rain.count, rain.velocity, rain.size_at_end) == (6000, (0.3, -8.0, 0.0), 0.004)
    assert rain.placement == tuple(MOVED.numbers)
    assert (second.particles[1].count, second.particles[1].splashes) == (0, 0.0)
    assert first == second == lit, "Scene Render never lays the stage out again for them"


def test_the_scene_wire_carries_particles():
    scene = SceneState("a.usda", particles=(AddedParticles("Rain", placement=tuple(map(float, range(16))), count=5, color=(0.1, 0.2, 0.3)),))
    assert SceneState.from_bytes(scene.to_bytes()).particles == scene.particles


def drawn_with(tmp_path: Path, *particles: AddedParticles, **inputs: Any) -> "tuple[Any, Any, Any]":
    each_frame, ctx, states, _, _ = a_scene_render(**inputs)
    states.waiting.append(SceneState(str(the_room(tmp_path)), particles=particles))
    return each_frame, ctx, states


def built(ctx: Any) -> "dict[str, Any]":
    """The particles' kernels, asked for by the frame before, now built."""
    asked = [each for each in ctx.gpu_limited_access.requested if each.arguments["label"] in (RAIN, SPLASHES, RIPPLES)]
    return {each.arguments["label"]: each.build() for each in asked}


def own_numbers(draw: "dict[str, Any]") -> "tuple[Any, ...]":
    return struct.unpack_from("<" + PARTICLES_OWN_FORMAT, draw["bindings"][PARTICLES_BINDING], 128)


def test_rain_is_drawn_over_the_anti_aliased_light_at_the_pictures_size(tmp_path: Path):
    rain = AddedParticles("Rain", count=1000, lifetime=0.5, splashes=10.0, area=(8.0, 4.0, 8.0))
    each_frame, ctx, _ = drawn_with(tmp_path, rain, anti_aliasing=ValueInput(True), drawn_size=ValueInput(0.5), haze=ValueInput(0.05))
    each_frame(ctx)
    kernels = built(ctx)
    each_frame(ctx)

    drops, splashes = kernels[RAIN], kernels[SPLASHES]
    order = ctx.gpu_limited_access.batches[-1]
    places = [order.index(each) for each in (kernel_labeled(ctx, "scene-render-sharpening"), splashes, drops)]
    assert places == sorted(places)
    draw = drops.draws[-1]
    assert draw["extent"] == (64, 32) and draw["keep"] == draw["color_targets"]
    assert draw["vertex_count"] == 1024 * 6
    numbers = own_numbers(draw)
    assert numbers[16:20] == (8.0, 4.0, 8.0, 0.5)
    assert numbers[38] == pytest.approx(0.05), "the haze takes its part of their light"
    assert numbers[48] == 1000 and numbers[51] == 1
    assert numbers[52] == splashes_alive(rain, False) == -(-10 * 64 * SPLASH_SECONDS // 1)


def test_ripples_lean_the_normals_before_the_reflections_are_found_by_them(tmp_path: Path):
    rain = AddedParticles("Rain", splashes=10.0, splash_size=0.04, ripples=0.3, area=(8.0, 4.0, 8.0))
    each_frame, ctx, _ = drawn_with(tmp_path, rain, drawn_size=ValueInput(0.5))
    each_frame(ctx)
    ripples = built(ctx)[RIPPLES]
    each_frame(ctx)

    order = ctx.gpu_limited_access.batches[-1]
    assert order.index(ripples) < order.index(kernel_labeled(ctx, "scene-render-reflections"))
    asked = next(each for each in ctx.gpu_limited_access.requested if each.arguments["label"] == RIPPLES)
    assert asked.arguments["samplers"] == {}, "the engine refuses a sampler for a binding its shaders do not declare"
    draw = ripples.draws[-1]
    assert draw["keep"] == draw["color_targets"], "over the normals the surfaces drew"
    numbers = own_numbers(draw)
    assert numbers[45:47] == pytest.approx((0.3, 0.32))
    assert numbers[54] == ripples_alive(rain, False) > 0
    assert ripples_alive(AddedParticles("Snow", splashes=10.0), False) == 0


def test_a_scene_without_particles_builds_and_draws_nothing_of_them(tmp_path: Path):
    each_frame, ctx, states = drawn_with(tmp_path)
    each_frame(ctx)
    assert not built(ctx)


def test_only_so_many_nodes_particles_are_drawn(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    warned: "list[str]" = []
    monkeypatch.setattr(scene_render_particles.log, "warning", lambda message, **_: warned.append(message))
    each_frame, ctx, _ = drawn_with(tmp_path, *(AddedParticles(f"Cloud {n}", count=3) for n in range(MOST_CLOUDS + 2)))
    each_frame(ctx)
    draws = built(ctx)[RAIN].draws
    each_frame(ctx)
    assert warned == ["Scene Render draws the particles of 8 nodes, and leaves out 2"]
    assert len(draws) == MOST_CLOUDS
    assert len({own_numbers(draw)[53] for draw in draws}) == MOST_CLOUDS, "no two clouds alike"


def finding_the_covered(ctx: Any) -> "list[Any]":
    return [each for each in ctx.gpu_limited_access.compute_kernels if each.arguments["source"] == COVERED_SLANG]


def test_what_falls_under_a_roof_is_found_before_any_of_it_is_drawn(tmp_path: Path):
    rain = AddedParticles("Rain", count=1000, velocity=(0.0, -8.0, 0.0), splashes=10.0, ripples=0.3, area=(8.0, 4.0, 8.0), stopped_by_roofs=True)
    each_frame, ctx, states, _, _ = a_scene_render(shadows=ValueInput(False), traces_rays=True)
    steam = replace(rain, name="Steam", velocity=(0.0, 1.0, 0.0), splashes=0.0)
    states.waiting.append(SceneState(str(a_room(tmp_path)), particles=(steam, rain, replace(rain, name="Hail"))))
    each_frame(ctx)
    asked = [each for each in ctx.gpu_limited_access.requested if each.arguments["label"] in (RAIN, SPLASHES, RIPPLES)]
    told = {each.arguments["label"]: each.build() for each in asked if PARTICLES_COVERED_BINDING in each.arguments["vertex_source"]}
    assert len(told) == 3 and len(asked) == 4, "the steam's own draws it under roofs too"
    each_frame(ctx)

    (covering,) = finding_the_covered(ctx)
    (program,) = ctx.gpu_limited_access.frame_programs.values()
    named = {kernel: name for _, kernel, _, name, _ in program.declarations[-1].entries}
    assert named[covering] == "particles covered", "a recording tells it from what draws them"
    assert {label: named[kernel] for label, kernel in told.items()} == {RAIN: "particles", SPLASHES: "particles", RIPPLES: "ripples"}
    order = ctx.gpu_limited_access.batches[-1]
    assert max(at for at, each in enumerate(order) if each is covering) < min(order.index(each) for each in told.values())
    of_the_rain, of_the_hail = covering.dispatches[-2:]
    assert of_the_rain["bindings"][COVERED_RAYS_SCENE_BINDING] is not None
    held = 1000 + splashes_alive(rain, False) + ripples_alive(rain, False)
    assert of_the_rain["group_count"] == (-(-held // 64), 1, 1)
    pushed = [struct.unpack(COVERED_PUSH_CONSTANT_FORMAT, each["push_constants"]) for each in (of_the_rain, of_the_hail)]
    assert [each[27] for each in pushed] == [0, held], "each told apart from the others"
    assert [each[31] & 0xFF for each in pushed] == [0, 1], "each reads its own node's numbers"
    for kernel in told.values():
        draws = kernel.draws[-2:]
        assert [own_numbers(draw)[47] for draw in draws] == [0, held]
        # The rays go from where each is drawn: at the same time, for the same view.
        assert [own_numbers(draw)[at] for draw in draws for at in (40, 41, 44)] == [each[at] for each in pushed for at in (24, 25, 26)]
        assert struct.unpack_from("<19f", draws[0]["push_constants"]) == pushed[0][:19]
        assert all(draw["bindings"][PARTICLES_COVERED_BINDING] is of_the_rain["bindings"][COVERED_WRITTEN_BINDING] for draw in draws)


def test_a_gpu_without_rays_draws_them_under_roofs_too(tmp_path: Path):
    each_frame, ctx, _ = drawn_with(tmp_path, AddedParticles("Rain", count=10, velocity=(0.0, -8.0, 0.0), stopped_by_roofs=True))
    each_frame(ctx)
    drops = built(ctx)[RAIN]
    each_frame(ctx)
    assert drops.draws and PARTICLES_COVERED_BINDING not in drops.arguments["vertex_source"]
    assert not finding_the_covered(ctx)


def test_only_what_falls_is_stopped_by_a_roof():
    rain = AddedParticles("Rain", count=1, velocity=(0.0, -8.0, 0.0), stopped_by_roofs=True)
    assert falls_in_the_open(rain, False)
    assert not falls_in_the_open(replace(rain, stopped_by_roofs=False), False)
    assert not falls_in_the_open(rain, True), "its way is level where Z is up"
    # Thrown up, but falling for most of its life; and falling once its box is turned over.
    assert falls_in_the_open(replace(rain, velocity=(0.0, 2.0, 0.0), pull=(0.0, -9.8, 0.0)), False)
    over = (1.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0)
    assert not falls_in_the_open(replace(rain, placement=over), False)


def test_how_many_are_drawn_changes_only_by_doubling():
    assert [drawn_for(count) for count in (1, 2, 3, 1000, 1024, 1025)] == [1, 2, 4, 1024, 1024, 2048]


@pytest.mark.skipif(shutil.which("slangc") is None, reason="needs the Slang compiler")
@pytest.mark.parametrize(
    ("stage", "source"),
    [("vertex", PARTICLES_VERTEX_SLANG), ("fragment", PARTICLES_FRAGMENT_SLANG), ("vertex", SPLASHES_VERTEX_SLANG), ("fragment", SPLASHES_FRAGMENT_SLANG), ("vertex", RIPPLES_VERTEX_SLANG), ("fragment", RIPPLES_FRAGMENT_SLANG),
     ("compute", COVERED_SLANG), *(("vertex", leaving_out_the_covered(each)) for each in (PARTICLES_VERTEX_SLANG, SPLASHES_VERTEX_SLANG, RIPPLES_VERTEX_SLANG))],
    ids=["particles placed", "particles", "splashes placed", "splashes", "ripples placed", "ripples", "covered found", "open particles", "open splashes", "open ripples"],
)
def test_the_shaders_compile(tmp_path: Path, stage: str, source: str):
    written = tmp_path / "particles.slang"
    written.write_text(source)
    compiled = subprocess.run(
        ["slangc", str(written), "-target", "spirv", "-stage", stage, "-entry", "main", "-o", str(tmp_path / "particles.spv")],
        capture_output=True, text=True,
    )
    assert compiled.returncode == 0, compiled.stderr
