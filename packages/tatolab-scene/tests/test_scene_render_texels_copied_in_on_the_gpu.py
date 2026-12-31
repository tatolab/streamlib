# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A texture Scene Render fills from the CPU is filled through pixel buffers the GPU copies in,
never through the texture's own CPU door, which waits on the frames the GPU still runs."""

from __future__ import annotations

import numpy
import pytest
from scene_render_stand_ins import GpuStandIn

from tatolab.scene.scene_render_texels_copied_in_on_the_gpu import (
    COPIED_INTO_AND_SAMPLED_USAGE,
    CopiesSubmittedTogether,
    PIXEL_BUFFERS_FILLED_IN_TURN,
    TexelsCopiedInOnTheGpu,
)


def a_float_texture(gpu: GpuStandIn, width: int = 4, height: int = 2):
    return gpu.acquire_texture(width, height, "rgba32_float", COPIED_INTO_AND_SAMPLED_USAGE, stays_in_the_node=True)


class GpuHoldingSoManyPixelBuffers(GpuStandIn):
    """A GPU refusing a node more than `most` pixel buffers of one shape at once, as the engine does."""

    def __init__(self, most: int) -> None:
        super().__init__()
        self.most = most
        self.asked = 0

    def acquire_pixel_buffer(self, width: int, height: int, pixel_format: str = "bgra"):
        self.asked += 1
        held = [
            each for each in self.pixel_buffers.values()
            if not each.closed and (each.width, each.height, each.format) == (width, height, pixel_format)
        ]
        if len(held) == self.most:
            raise RuntimeError(f"the node holds {self.most} {pixel_format} pixel buffers")
        return super().acquire_pixel_buffer(width, height, pixel_format)


def texels_of(value: float, width: int = 4, height: int = 2) -> bytes:
    return numpy.full((height, width, 4), value, numpy.float32).tobytes()


def test_a_fill_lands_in_the_texture_through_a_pixel_buffer_the_gpu_copies_in():
    gpu = GpuStandIn()
    texture = a_float_texture(gpu)
    TexelsCopiedInOnTheGpu().fill(gpu, texture, texels_of(7.0), numpy.float32)

    assert gpu.fills == [[texture]], "one list copies the fill in"
    assert texture.copied_from in gpu.pixel_buffers
    assert not texture.locked and (texture.pixels == 7.0).all()
    assert gpu.batches == [], "no batch of draws is submitted for it"


def test_each_fill_takes_the_next_pixel_buffer_in_turn():
    gpu = GpuStandIn()
    texture = a_float_texture(gpu)
    filled = TexelsCopiedInOnTheGpu()
    sources = []
    for value in range(PIXEL_BUFFERS_FILLED_IN_TURN + 1):
        filled.fill(gpu, texture, texels_of(float(value)), numpy.float32)
        sources.append(texture.copied_from)

    assert len(set(sources[:PIXEL_BUFFERS_FILLED_IN_TURN])) == PIXEL_BUFFERS_FILLED_IN_TURN
    assert sources[PIXEL_BUFFERS_FILLED_IN_TURN] == sources[0], "the first comes round again"
    assert len(gpu.pixel_buffers) == PIXEL_BUFFERS_FILLED_IN_TURN
    assert (texture.pixels == float(PIXEL_BUFFERS_FILLED_IN_TURN)).all()


def test_a_texture_of_another_shape_is_filled_through_new_pixel_buffers_and_the_old_ones_let_go():
    gpu = GpuStandIn()
    filled = TexelsCopiedInOnTheGpu()
    for value in range(2):
        filled.fill(gpu, a_float_texture(gpu), texels_of(float(value)), numpy.float32)
    old = list(gpu.pixel_buffers.values())
    taller = a_float_texture(gpu, height=3)
    filled.fill(gpu, taller, texels_of(2.0, height=3), numpy.float32)

    assert len(old) == PIXEL_BUFFERS_FILLED_IN_TURN and all(pixel_buffer.closed for pixel_buffer in old)
    assert (taller.pixels == 2.0).all()


def test_a_refused_pixel_buffer_of_another_shape_keeps_the_ones_held():
    gpu = GpuStandIn()
    filled = TexelsCopiedInOnTheGpu()
    texture = a_float_texture(gpu)
    filled.fill(gpu, texture, texels_of(1.0), numpy.float32)
    held = list(gpu.pixel_buffers.values())
    gpu.refusing = "pixel buffer rgba32_float"

    with pytest.raises(RuntimeError, match="refused"):
        filled.fill(gpu, a_float_texture(gpu, height=3), texels_of(2.0, height=3), numpy.float32)

    assert not any(pixel_buffer.closed for pixel_buffer in held)
    filled.fill(gpu, texture, texels_of(3.0), numpy.float32)
    assert (texture.pixels == 3.0).all(), "the texture held before goes on being filled"


def test_a_texture_filled_once_holds_one_pixel_buffer():
    gpu = GpuHoldingSoManyPixelBuffers(16)
    for value in range(16):
        texture = a_float_texture(gpu)
        TexelsCopiedInOnTheGpu().fill(gpu, texture, texels_of(float(value)), numpy.float32)
        assert (texture.pixels == float(value)).all()


def test_a_texture_is_filled_through_the_pixel_buffers_it_holds_where_the_engine_gives_no_more():
    gpu, filled = GpuHoldingSoManyPixelBuffers(2), TexelsCopiedInOnTheGpu()
    texture, sources = a_float_texture(gpu), []
    for value in range(4):
        filled.fill(gpu, texture, texels_of(float(value)), numpy.float32)
        assert (texture.pixels == float(value)).all()
        sources.append(texture.copied_from)

    assert len(set(sources)) == 2
    assert gpu.asked == 3, "an engine that refused one is not asked again at each fill"


def test_a_texture_first_filled_after_the_others_grew_takes_over_one_they_hold_past_their_first():
    gpu, copies = GpuHoldingSoManyPixelBuffers(16), CopiesSubmittedTogether()
    earlier = [(a_float_texture(gpu), TexelsCopiedInOnTheGpu()) for _ in range(6)]
    for value in (1.0, 2.0):
        for texture, filled in earlier:
            filled.fill(gpu, texture, texels_of(value), numpy.float32, (copies, lambda: None))
    late, late_filled = a_float_texture(gpu), TexelsCopiedInOnTheGpu()
    late_filled.fill(gpu, late, texels_of(3.0), numpy.float32, (copies, lambda: None))
    copies.submit(gpu)

    assert (late.pixels == 3.0).all()
    assert len(gpu.pixel_buffers) == 16 and not any(each.closed for each in gpu.pixel_buffers.values())
    assert all((texture.pixels == 2.0).all() for texture, _ in earlier), "what waited to be submitted was kept"
    for texture, filled in earlier:
        filled.fill(gpu, texture, texels_of(4.0), numpy.float32)
        assert (texture.pixels == 4.0).all()


def test_the_fills_of_one_frame_reach_the_gpu_in_one_submission():
    gpu, copies = GpuStandIn(), CopiesSubmittedTogether()
    first, second = a_float_texture(gpu), a_float_texture(gpu)
    filled, never_copied = {id(each): TexelsCopiedInOnTheGpu() for each in (first, second)}, []

    def fill(texture, value: float, name: str) -> None:
        together = (copies, lambda: never_copied.append(name))
        filled[id(texture)].fill(gpu, texture, texels_of(value), numpy.float32, together)

    fill(first, 1.0, "first")
    fill(second, 2.0, "second")
    fill(first, 3.0, "first, again")
    assert gpu.fills == []
    copies.submit(gpu)
    assert gpu.fills == [[second, first]], "the later fill of a texture takes the place of the one before"
    assert (first.pixels == 3.0).all() and (second.pixels == 2.0).all() and never_copied == []
    copies.submit(gpu)
    assert len(gpu.fills) == 1, "nothing is left to copy"

    fill(first, 4.0, "first")
    fill(second, 5.0, "second")
    copies.let_go_of(first)
    assert never_copied == ["first"]
    gpu.refusing = "fill"
    with pytest.raises(RuntimeError):
        copies.submit(gpu)
    assert never_copied == ["first", "second"]
    copies.submit(gpu)
    assert len(gpu.fills) == 1, "one refused is written again by whom it was for"
