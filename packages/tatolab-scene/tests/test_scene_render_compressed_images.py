# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A Scene Render node keeps an eight-bit image on the card in BC7 blocks, every mip level of it
copied in, and uploads its texels where the card samples no such blocks."""

from __future__ import annotations

import struct
import zlib
from pathlib import Path
from typing import Any

import pytest
from scene_render_stand_ins import ContextStandIn, a_scene_render, image_copy_draws, the_bound_images
from tatolab.scene import SceneState, _native, scene_render_compressed_images
from test_scene_render_float_textures import a_floor_reading


def a_png_of(width: int, height: int, blue: int = 0) -> bytes:
    """An opaque PNG whose red runs across and whose green runs down."""

    def chunk(kind: bytes, data: bytes) -> bytes:
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    rows = b"".join(
        b"\x00" + b"".join(bytes((x * 255 // width, y * 255 // height, blue)) for x in range(width))
        for y in range(height)
    )
    header = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b"")


def a_render_of(scene: Path, refusing: "str | None" = None) -> "tuple[Any, ContextStandIn, Any]":
    each_frame, ctx, states, _, _ = a_scene_render()
    ctx.gpu_limited_access.refusing = refusing
    states.waiting.append(SceneState(str(scene)))
    each_frame(ctx)
    return each_frame, ctx, states


def test_an_eight_bit_image_is_sampled_from_its_blocks_with_every_level_copied_in(tmp_path: Path):
    _, ctx, _ = a_render_of(a_floor_reading(tmp_path, "plain.png", a_png_of(101, 67)))

    assert not ctx.not_ready, ctx.not_ready
    (image,) = the_bound_images(ctx)
    assert (image.format, image.width, image.height, image.mip_level_count) == ("bc7_unorm", 101, 67, 7)
    assert (image.writes, image.fills) == (1, 0), "one copy fills the chain"
    assert any(image.blocks)
    assert not image_copy_draws(ctx), "nothing is drawn into it"
    (staged,) = [held for held in ctx.gpu_limited_access.pixel_buffers.values() if held.surface_id == image.copied_from]
    assert staged.closed, "what its blocks were written into is let go"


def test_a_small_image_is_uploaded_as_its_texels(tmp_path: Path):
    _, ctx, _ = a_render_of(a_floor_reading(tmp_path, "ramp.png", a_png_of(256, 32)))

    (image,) = the_bound_images(ctx)
    assert (image.format, image.fills) == ("rgba8_unorm", 1)


def test_a_card_that_samples_no_blocks_is_asked_once_and_draws_the_texels(tmp_path: Path):
    each_frame, ctx, states = a_render_of(
        a_floor_reading(tmp_path, "plain.png", a_png_of(64, 64)), refusing="bc7_unorm"
    )

    assert not ctx.not_ready, ctx.not_ready
    (image,) = the_bound_images(ctx)
    assert (image.format, image.fills) == ("rgba8_unorm", 1)
    assert not (tmp_path / "compressed-textures").exists(), "no time is spent compressing"

    states.waiting.append(SceneState(str(a_floor_reading(tmp_path, "other.png", a_png_of(64, 64, blue=9)))))
    each_frame(ctx)
    (image,) = the_bound_images(ctx)
    assert image.format == "rgba8_unorm"


def test_an_image_compressed_before_is_read_from_disk(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    scene = a_floor_reading(tmp_path, "plain.png", a_png_of(64, 64))
    _, ctx, _ = a_render_of(scene)
    (image,) = the_bound_images(ctx)

    (kept,) = (tmp_path / "compressed-textures").iterdir()
    held = bytearray(kept.read_bytes())
    held[-1] ^= 1
    kept.write_bytes(held)
    _, ctx, _ = a_render_of(scene)
    (again,) = the_bound_images(ctx)
    assert again.blocks[:-1] == image.blocks[:-1] and again.blocks != image.blocks


@pytest.mark.parametrize("refused", ["pixel buffer rgba32_float", "fill"])
def test_a_refused_upload_holds_nothing_of_the_image(tmp_path: Path, refused: str):
    each_frame, ctx, states = a_render_of(a_floor_reading(tmp_path, "plain.png", a_png_of(64, 64)))
    (drawn,) = the_bound_images(ctx)

    gpu = ctx.gpu_limited_access
    before = len(gpu.acquired)
    gpu.refusing = refused
    states.waiting.append(SceneState(str(a_floor_reading(tmp_path, "other.png", a_png_of(64, 64, blue=9)))))
    each_frame(ctx)

    assert gpu.refusing is None, "the upload was refused"
    refused_image = next(held for held in gpu.acquired[before:] if held.format == "bc7_unorm")
    assert refused_image.closed
    assert all(held.closed for held in gpu.pixel_buffers.values() if held.width == 16)
    assert not drawn.closed, "the image drawn last stays held"


def test_an_index_past_the_images_is_refused(tmp_path: Path):
    scene = a_floor_reading(tmp_path, "plain.png", a_png_of(64, 64))
    textures = _native.SceneStage(str(scene), "", tmp_path).drawing_textures()
    with pytest.raises(IndexError, match="no image 7"):
        _native.compressed_images(textures, [7], scene_render_compressed_images.KEPT_IN)
