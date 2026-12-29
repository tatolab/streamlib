# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Scene Render draws each picture as passes submitted together: the scene's depth and normals,
its light into a 16-bit float target, and a tone map by exposure into the 8-bit sRGB picture
handed on; each pass reports the GPU's time under its name."""

from __future__ import annotations

import math
import struct
from pathlib import Path
from types import SimpleNamespace
from typing import Any

import pytest
from scene_render_stand_ins import (
    ContextStandIn,
    EditorViewInputs,
    PassListStandIn,
    TextureStandIn,
    a_camera_at,
    a_scene_render,
    kernel_labeled,
    matte_kernel,
    the_room,
)
from tatolab.scene import SceneState
from tatolab.scene.scene_render_frame_passes import (
    BACKDROP_BINDING,
    FLOAT32_LARGEST,
    GPU_WAIT_TIMING,
    HDR_COLOR_BINDING,
    LIGHT_WRAP_BINDING,
    SHOWN_AS_IT_ARRIVES_BINDING,
    VIDEO_LIGHT_BINDING,
    TONE_MAP_PUSH_CONSTANT_FORMAT,
    Backdrop,
    FramePass,
    PassTargets,
    PassTimesArrivingLater,
    draw_the_passes,
    tone_map_push_constants,
)


def handed_on(ctx: ContextStandIn, texture: TextureStandIn) -> bool:
    """Whether `texture` is one of the node's output pools', which its pictures are handed on in."""
    return any(
        texture is pooled
        for _, textures, _ in ctx.gpu_limited_access.pools.values()
        for pooled in textures
    )


def test_the_color_pass_draws_light_the_tone_map_turns_into_the_picture(tmp_path: Path):
    each_frame, ctx, states, render, depth = a_scene_render(exposure=2.0)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)

    color_kernel, depth_kernel, _, tone_map_kernel = ctx.gpu_full_access.kernels[:4]
    assert tone_map_kernel.arguments["color_attachment_formats"] == ["rgba8_unorm"]
    (prepass,) = depth_kernel.draws
    (color,) = color_kernel.draws
    (tone_map,) = tone_map_kernel.draws
    nearness, normals, motion = prepass["color_targets"]
    assert (nearness.format, normals.format, motion.format) == ("r32_float", "rgba16_float", "rgba16_float")
    light, shown_as_it_arrives, video = color["color_targets"]
    assert (light.format, shown_as_it_arrives.format, video.format) == ("rgba16_float", "rgba8_unorm", "rgba16_float")
    assert prepass["depth_target"] is color["depth_target"], "one depth attachment, cleared by each"
    backdrop = tone_map["bindings"].pop(BACKDROP_BINDING)
    assert tone_map["bindings"] == {
        HDR_COLOR_BINDING: light,
        SHOWN_AS_IT_ARRIVES_BINDING: shown_as_it_arrives,
        VIDEO_LIGHT_BINDING: video,
        LIGHT_WRAP_BINDING: light,
    }, "without light wrap the tone map binds a texture it holds and adds nothing, at a strength of 0"
    assert backdrop.cube, "a room without a dome's image binds the placeholder cube"
    (picture,) = tone_map["color_targets"]
    assert picture.format == "rgba8_unorm" and handed_on(ctx, picture)
    assert len(render.writes) == 1
    assert tone_map["vertex_count"] == 3 and tone_map["extent"] == (64, 32)
    numbers = struct.unpack(TONE_MAP_PUSH_CONSTANT_FORMAT, tone_map["push_constants"])
    assert numbers[:3] == (2.0, 0.0, 0.0)
    assert numbers[4:7] == (0.0, 0.0, 0.0), "no dome's image, so nothing is laid behind the room"
    assert numbers[1] == 0.0, "unfinished, the video's share is the red of the share shown as it arrives"
    assert ctx.gpu_limited_access.copies[-1][0] == nearness.surface_id, "depth is the prepass's"
    assert len(depth.writes) == 1


def test_an_exposure_past_what_a_float_holds_tone_maps_as_the_brightest(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render(exposure=1e40)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)

    (tone_map,) = ctx.gpu_full_access.kernels[3].draws
    exposure = struct.unpack(TONE_MAP_PUSH_CONSTANT_FORMAT, tone_map["push_constants"])[0]
    assert math.isclose(exposure, FLOAT32_LARGEST, rel_tol=1e-6)


def test_the_tone_map_lays_a_backdrop_behind_by_its_radiance_and_rays():
    rays = ((0.0, 0.0, -1.0), (0.5, 0.0, 0.0), (0.0, 0.25, 0.0))
    backdrop = Backdrop(cube=None, radiance=(2.0, 1.0, 1e40), rays=rays)
    numbers = struct.unpack(TONE_MAP_PUSH_CONSTANT_FORMAT, tone_map_push_constants(1.0, backdrop=backdrop))

    assert numbers[4:6] == (2.0, 1.0)
    assert numbers[6] == 60000.0, "a radiance past the brightest a 16-bit float holds is held to it"
    assert numbers[8:20] == (0.0, 0.0, -1.0, 0.0, 0.5, 0.0, 0.0, 0.0, 0.0, 0.25, 0.0, 0.0)
    nothing_behind = struct.unpack(TONE_MAP_PUSH_CONSTANT_FORMAT, tone_map_push_constants(1.0))
    assert nothing_behind[4:20] == (0.0,) * 16, "without a dome nothing is laid behind"


def test_each_pass_reports_the_gpus_time_under_its_name_once_a_later_frame_carries_it(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    assert not any(name in ("depth and normals", "color") for name, _ in ctx.timings), (
        "a frame's GPU times arrive with a later frame's submission"
    )
    each_frame(ctx)

    timed = dict(ctx.timings)
    assert timed["color"] == PassListStandIn.DRAW_MS
    assert timed["depth and normals"] == 2 * PassListStandIn.DRAW_MS, "the surfaces', then the whole picture's motion"
    assert timed["tone map"] == 2 * PassListStandIn.DRAW_MS, "the tone map and its scene-linear twin"


def test_each_frame_reports_how_long_its_submission_waited_on_the_gpu(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)

    assert dict(ctx.timings)[GPU_WAIT_TIMING] == PassListStandIn.GPU_WAIT_MS


def test_the_editor_view_is_tone_mapped_into_its_own_picture_and_reports_no_pass_times(tmp_path: Path):
    editor = EditorViewInputs()
    editor.camera.value = a_camera_at((0.0, 3.0, 3.0), (0.0, 0.0, 0.0))
    each_frame, ctx, states, _, _ = a_scene_render(editor=editor)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)

    color_kernel, depth_kernel, _, tone_map_kernel = ctx.gpu_full_access.kernels[:4]
    scan_kernel = kernel_labeled(ctx, "scene-render-occlusion-scan")
    smoothing_kernel = kernel_labeled(ctx, "scene-render-occlusion-smoothing")
    assert ctx.gpu_limited_access.batches == [
        [
            depth_kernel,
            kernel_labeled(ctx, "scene-render-motion"),
            scan_kernel,
            smoothing_kernel,
            color_kernel,
            matte_kernel(ctx),
            tone_map_kernel,
            kernel_labeled(ctx, "scene-render-scene-linear"),
        ],
        [color_kernel, matte_kernel(ctx), tone_map_kernel],
    ]
    editor_light, _, _ = color_kernel.draws[-1]["color_targets"]
    assert (editor_light.width, editor_light.height) == (48, 36)
    (picture,) = tone_map_kernel.draws[-1]["color_targets"]
    assert handed_on(ctx, picture) and (picture.width, picture.height) == (48, 36)
    assert len(editor.editor_view.writes) == 1
    each_frame(ctx)
    names = [name for name, _ in ctx.timings]
    assert names.count("color") == 1, (
        "the stage camera's first picture alone reports its passes, its times carried by the "
        "editor view's submission after it"
    )


class RefusingGpu:
    """A GPU that hands out textures of each format but `refused`."""

    def __init__(self, refused: str) -> None:
        self.refused = refused
        self.handed_out: "list[HeldTexture]" = []

    def acquire_texture(
        self, width: int, height: int, texture_format: str, usage: "list[str]", stays_in_the_node: bool = False
    ) -> "HeldTexture":
        if texture_format == self.refused:
            raise RuntimeError(f"the GPU refused a {texture_format} texture")
        texture = HeldTexture(width, height)
        self.handed_out.append(texture)
        return texture


class HeldTexture:
    def __init__(self, width: int, height: int) -> None:
        self.width, self.height, self.closed = width, height, False

    def close(self) -> None:
        self.closed = True


def test_pass_targets_refused_at_a_new_size_keep_what_they_held():
    targets = PassTargets({"a": ("rgba8_unorm", []), "b": ("rgba16_float", [])})
    gpu = RefusingGpu(refused="none")
    targets.fit(gpu, 8, 4)
    held = dict(targets.held)
    targets.fit(gpu, 8, 4)
    assert targets.held == held, "the same size acquires nothing"

    gpu.refused = "rgba16_float"
    try:
        targets.fit(gpu, 16, 4)
    except RuntimeError:
        pass
    else:
        raise AssertionError("a refusal raises")
    assert targets.held == held and targets.size == (8, 4)
    assert gpu.handed_out[-1].closed, "the texture acquired before the refusal is let go"
    assert not any(texture.closed for texture in held.values())


def test_a_batch_whose_queue_writes_no_timestamps_reports_no_pass_times():
    class UntimedBatch(PassListStandIn):
        def gpu_time_of_each_pass(self, names: "list[str]") -> "list[tuple[str, float]] | None":
            return None

    class UntimedGpu:
        batches: "list[list[object]]" = []
        times_no_reply_carried: "list[object]" = []
        refusing = None

        def pass_list(self) -> UntimedBatch:
            return UntimedBatch(self)

    class Kernel:
        def draw(self, **arguments: object) -> None:
            pass

    gpu = UntimedGpu()
    pass_times = PassTimesArrivingLater()
    draw_the_passes(gpu, [FramePass("one", Kernel(), {"bindings": {}})], pass_times=pass_times)
    drawn = draw_the_passes(gpu, [FramePass("one", Kernel(), {"bindings": {}})], pass_times=pass_times)
    assert drawn.gpu_time_of_each_pass == []
    assert drawn.gpu_execution_ms == PassListStandIn.GPU_EXECUTION_MS, "the batch's times did arrive"
    assert drawn.gpu_wait_ms == PassListStandIn.GPU_WAIT_MS, "the wait is the engine's own clock's"



def test_a_batch_the_engine_waited_on_reports_its_own_times_and_awaits_none_after():
    """A batch the engine waited on, as one binding a storage buffer another process may import
    is, carries its own GPU times, by its passes' names, in its own reply, and no batch is
    awaited once times of a batch after it arrived."""

    class WaitedOnBatch(PassListStandIn):
        def __exit__(self, *raised: object) -> None:
            super().__exit__(*raised)
            self.gpu_times_of_completed_batches = [
                *self.gpu_times_of_completed_batches,
                *self.gpu.times_no_reply_carried,
            ]
            self.gpu.times_no_reply_carried = []

    class WaitingGpu:
        batches: "list[list[object]]" = []
        times_no_reply_carried: "list[object]" = []
        refusing = None

        def pass_list(self) -> WaitedOnBatch:
            return WaitedOnBatch(self)

    class Kernel:
        def draw(self, **arguments: object) -> None:
            pass

    gpu = WaitingGpu()
    pass_times = PassTimesArrivingLater()
    drawn = draw_the_passes(gpu, [FramePass("one", Kernel(), {"bindings": {}})], pass_times=pass_times)
    assert drawn.gpu_time_of_each_pass == [("one", PassListStandIn.DRAW_MS)], (
        "a batch waited on is timed in its own reply"
    )
    for _ in range(10):
        draw_the_passes(gpu, [FramePass("unreported", Kernel(), {"bindings": {}})], pass_times=pass_times, times_reported=False)
        draw_the_passes(gpu, [FramePass("one", Kernel(), {"bindings": {}})], pass_times=pass_times)
    assert pass_times._awaiting == set(), "batches already timed are no longer awaited"


def test_a_submission_handed_off_then_one_waited_on_are_each_timed_whichever_reply_carries_them():
    """Submission 0 is handed off and still running when submission 1 is waited on: whether 0's
    times come with 1's reply or with a later one, each is timed by its own passes' names."""
    def a_frame(batch_number: int, completed: "list[tuple[int, list[tuple[str, float]]]]") -> SimpleNamespace:
        return SimpleNamespace(
            batch_number=batch_number,
            gpu_times_of_completed_batches=[
                SimpleNamespace(
                    batch_number=number,
                    gpu_time_of_each_pass=times,
                    gpu_execution_ms=sum(milliseconds for _, milliseconds in times),
                )
                for number, times in completed
            ],
        )

    pass_times = PassTimesArrivingLater()
    pass_times.hand_over(a_frame(0, []), True)
    pass_times.hand_over(a_frame(1, [(1, [("waited on", 2.0)])]), True)
    assert pass_times.take_the_arrived() == ([("waited on", 2.0)], 2.0)
    pass_times.hand_over(a_frame(2, [(0, [("handed off", 0.5)])]), False)
    assert pass_times.take_the_arrived() == ([("handed off", 0.5)], 0.5), (
        "the submission handed off before one waited on is still timed"
    )


def test_each_frame_also_hands_on_its_picture_scene_linear_named_as_linear_rec_709(tmp_path: Path):
    each_frame, ctx, states, render, _ = a_scene_render(exposure=2.0)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)

    scene_linear = kernel_labeled(ctx, "scene-render-scene-linear")
    tone_map = kernel_labeled(ctx, "scene-render-tone-map")
    assert scene_linear.arguments["color_attachment_formats"] == ["rgba16_float", "r8_unorm"]
    assert "static const bool SCENE_LINEAR = true;" in scene_linear.arguments["fragment_source"]
    assert "static const bool SCENE_LINEAR = false;" in tone_map.arguments["fragment_source"]
    (linear_draw,) = scene_linear.draws
    (mapped_draw,) = tone_map.draws
    card_light = linear_draw["bindings"].pop("card_light")
    assert linear_draw["bindings"] == mapped_draw["bindings"], "the same light, backdrop and light wrap"
    assert card_light is mapped_draw["bindings"]["hdr_color"], "bound, and unread, while no card light is drawn"
    assert linear_draw["push_constants"] == mapped_draw["push_constants"], "at the same exposure"
    (written,) = ctx.scene_linear.writes
    picture, video_mask = linear_draw["color_targets"]
    assert written.surface_id == picture.surface_id and picture.format == "rgba16_float"
    assert written.color.space == "Linear Rec.709 (sRGB)" and written.color.transfer == "linear"
    assert len(render.writes) == 1, "the display picture is handed on as before"
    (mask_written,) = ctx.video_mask.writes
    assert mask_written.surface_id == video_mask.surface_id and video_mask.format == "r8_unorm"


def test_a_frame_is_stamped_with_the_time_of_its_tick_however_late_its_run_started(tmp_path: Path):
    each_frame, ctx, states, render, _ = a_scene_render()
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    ctx.time, ctx.tick = 104, SimpleNamespace(time_ns=100)
    each_frame(ctx)
    ctx.time, ctx.tick = 121, None
    each_frame(ctx)

    assert render.stamps == [100, 121], "outside a tick, the time it is read at"
    assert ctx.scene_linear.stamps == ctx.video_mask.stamps == render.stamps


@pytest.mark.parametrize("scene_linear", [False, True], ids=["tone mapped", "scene linear"])
def test_the_scene_linear_variant_leaves_the_light_neither_tone_mapped_nor_encoded_and_both_compile(
    tmp_path: Path, scene_linear: bool
):
    import shutil
    import subprocess

    from tatolab.scene.scene_render_frame_passes import create_tone_map_kernel

    made: "list[dict[str, Any]]" = []
    create_tone_map_kernel(
        type("Gpu", (), {"create_graphics_kernel": lambda self, **arguments: made.append(arguments)})(),
        "rgba16_float",
        scene_linear=scene_linear,
    )
    (fragment,) = [arguments["fragment_source"] for arguments in made]
    assert "    if (SCENE_LINEAR) return color;\n" in fragment, "the curve leaves the light"
    assert "    if (SCENE_LINEAR) return c;\n" in fragment, "the encoding leaves the light, negative channels too"
    assert f"static const bool SCENE_LINEAR = {'true' if scene_linear else 'false'};" in fragment
    slangc = shutil.which("slangc")
    if slangc is None:
        pytest.skip("slangc is not on PATH to compile the fragment with")
    (tmp_path / "fragment.slang").write_text(fragment)
    compiled = subprocess.run(
        [slangc, "fragment.slang", "-entry", "main", "-stage", "fragment", "-target", "spirv", "-o", "fragment.spv"],
        cwd=tmp_path,
        capture_output=True,
        text=True,
    )
    assert compiled.returncode == 0, compiled.stderr

