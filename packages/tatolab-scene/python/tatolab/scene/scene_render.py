# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`SceneRender`: a Scene node's stage drawn from its camera, with its lights and materials, into
a colour picture and a depth picture.

The node opens the same stage the Scene node linked to it holds, from the `SceneState` it sends,
in its own process: a change of the override layer is made on the open stage without reading the
scene file again, and each attribute a wire drives is driven the same way. Each change lays the
stage's drawing out again as the textures its shaders read, and every frame draws the whole
scene in one draw for each picture.
"""

from __future__ import annotations

import shutil
import struct
import tempfile
import weakref
from typing import Annotated, Any, Callable

import numpy

from tatolab.stream import (
    ColorInfo,
    Description,
    Input,
    InputPin,
    Label,
    NodeOutputTextureRing,
    NumberRange,
    OutputPin,
    RuntimeContextFullAccess,
    RuntimeContextLimitedAccess,
    StreamDelivery,
    Texture,
    TexturePixelFormats,
    TextureToWrite,
    log,
    node,
)

from . import _native
from .scene_render_shaders import (
    FLAG_ORTHOGRAPHIC,
    FLAG_Z_UP,
    SCENE_RENDER_COLOUR_FRAGMENT_SLANG,
    SCENE_RENDER_DEPTH_FRAGMENT_SLANG,
    SCENE_RENDER_PUSH_CONSTANT_FORMAT,
    SCENE_RENDER_PUSH_CONSTANT_SIZE,
    SCENE_RENDER_VERTEX_SLANG,
)
from .scene_state import SceneState

__all__ = ["SceneRender"]

RENDER_TEXTURE_FORMAT = "rgba8_unorm"
DEPTH_TEXTURE_FORMAT = "r32_float"
#: The corners and records textures: four floats a texel.
DATA_TEXTURE_FORMAT = "rgba32_float"
ATLAS_TEXTURE_FORMAT = "rgba8_unorm"
#: Drawn into, then read by the next node in its own process.
DRAWN_AND_SAMPLED_USAGE = ["render_attachment", "texture_binding"]
#: The depth picture is drawn into a target of this node's own, since a device may have no
#: render-target layout another process can import for `r32_float`, then copied into a texture
#: of the usage a depth picture crosses processes with, as Estimate depth hands its own on.
DEPTH_DRAWN_USAGE = ["render_attachment", "texture_binding"]
DEPTH_HANDED_ON_USAGE = ["storage_binding", "texture_binding"]
SAMPLED_USAGE = ["texture_binding"]
DEPTH_ATTACHMENT_FORMAT = "depth32_float"
DEPTH_ATTACHMENT_USAGE = ["depth_attachment"]

#: The colour picture: the shader writes sRGB-encoded values into a unorm texture.
SCENE_RENDER_COLOUR = ColorInfo(primaries="bt709", transfer="srgb", range="full")

#: The largest finite 32-bit float.
FLOAT32_LARGEST = float(numpy.finfo(numpy.float32).max)

#: How often a Scene Render draws a frame.
SCENE_RENDER_INTERVAL_MS = 16


class _OpenedStage:
    """A stage the node opened from a `SceneState`, and the scratch folder it reads its layers
    from, removed once the stage is dropped."""

    def __init__(self, state: SceneState) -> None:
        folder = tempfile.mkdtemp(prefix="tatolab-scene-render-")
        self._remove_the_folder = weakref.finalize(self, shutil.rmtree, folder, True)
        try:
            self.stage = _native.SceneStage(state.source, state.overrides, folder)
        except BaseException:
            self._remove_the_folder()
            raise
        self.state = SceneState(state.source, state.overrides)
        # The box a stage without a camera is framed around: its first drawing's, kept while
        # the stage is open so a moved prim shows moved instead of the camera following it.
        self.framed: Any = None

    def follow(self, state: SceneState) -> None:
        """Make the open stage what `state` says: its override layer replaced and each attribute
        driven, or let go of, as `state` drives it. Raises `ValueError` for an override layer
        that does not open, keeping the one it had.

        A new override layer lets go of every driven value first, so each is driven again over
        what the new layer holds, as the Scene node drives it over a stage it opens again."""
        wanted = {(prim, attribute): value for prim, attribute, value in state.driven}
        if state.overrides != self.state.overrides:
            self.stage.replace_overrides(state.overrides)
            let_go = [(prim, attribute) for prim, attribute, _ in self.state.driven]
        else:
            let_go = [
                (prim, attribute)
                for prim, attribute, _ in self.state.driven
                if (prim, attribute) not in wanted
            ]
        for prim, attribute in let_go:
            self.stage.stop_driving(prim, attribute)
        driven: "list[tuple[str, str, float]]" = []
        for (prim, attribute), value in wanted.items():
            try:
                self.stage.drive(prim, attribute, value)
            except ValueError:
                # The Scene node warns about an attribute no number drives.
                continue
            driven.append((prim, attribute, value))
        self.state = SceneState(state.source, state.overrides, tuple(driven))


def push_constants(
    textures: Any, width: int, height: int, exposure: float, framed: Any = None
) -> bytes:
    """The block both passes read for a picture `width` by `height` of `textures`, a stage
    without a camera framed around `framed` when it is given."""
    clip_columns, eye, forward, near, far, orthographic = textures.view(width, height, framed)
    # A 32-bit float holds the exposure the shaders scale by; a larger one is as bright as any.
    exposure = min(max(exposure, 0.0), FLOAT32_LARGEST)
    flags = (FLAG_ORTHOGRAPHIC if orthographic else 0) | (FLAG_Z_UP if textures.z_up else 0)
    return struct.pack(
        SCENE_RENDER_PUSH_CONSTANT_FORMAT,
        *clip_columns,
        *eye,
        textures.light_count,
        *forward,
        textures.first_material_texel,
        textures.first_light_texel,
        near,
        far,
        flags,
        exposure,
        textures.corner_count,
        0,
        0,
    )


def write_texels_into(handle: Any, data: bytes, width: int, rows: int, dtype: Any) -> None:
    """Write `data`, `rows` rows of `width` four-component texels of `dtype`, into `handle`."""
    handle.lock(read_only=False)
    try:
        handle.as_numpy()[:rows, :width] = numpy.frombuffer(data, dtype=dtype).reshape(
            rows, width, 4
        )
    finally:
        handle.unlock()


class _UploadedTextures:
    """The corners, records and atlas textures one drawing is uploaded into, each kept while
    the next drawing's fits the same size, and written again only when what it holds changed:
    a moved prim writes the records alone."""

    def __init__(self) -> None:
        self._held: "dict[str, Any]" = {}
        # What each held texture was last written with: the texels, or the atlas's generation.
        self._written: "dict[str, Any]" = {}

    def _texture(self, gpu: Any, name: str, width: int, height: int, texture_format: str) -> Any:
        held = self._held.get(name)
        if held is not None and (held.width, held.height) == (width, height):
            return held
        if held is not None:
            # Forgotten before it is closed, so an acquisition that is refused leaves no closed
            # texture behind to be handed out again.
            del self._held[name]
            self._written.pop(name, None)
            held.close()
        held = gpu.acquire_texture(width, height, texture_format, SAMPLED_USAGE)
        self._held[name] = held
        self._written.pop(name, None)
        return held

    def forget_what_was_written(self) -> None:
        """Write every texture again at the next upload, as after one that failed part way
        through writing over what the drawing before reads."""
        self._written.clear()

    def _float_texture(self, gpu: Any, name: str, texels: bytes, rows: int) -> Any:
        width = _native.DrawingTextures.DATA_TEXTURE_WIDTH
        held = self._texture(gpu, name, width, rows, DATA_TEXTURE_FORMAT)
        if self._written.get(name) != texels:
            write_texels_into(held, texels, width, rows, numpy.float32)
            self._written[name] = texels
        return held

    def upload(self, gpu: Any, textures: Any) -> "dict[str, Any]":
        """`textures` uploaded, as the bindings a draw takes."""
        corners = self._float_texture(gpu, "corners", textures.corners, textures.corner_rows)
        records = self._float_texture(gpu, "records", textures.records, textures.record_rows)
        width, height = textures.atlas_width, textures.atlas_height
        atlas = self._texture(gpu, "atlas", width, height, ATLAS_TEXTURE_FORMAT)
        if self._written.get("atlas") != textures.atlas_generation:
            write_texels_into(atlas, textures.atlas, width, height, numpy.uint8)
            self._written["atlas"] = textures.atlas_generation
        return {"corners": corners, "records": records, "atlas": atlas}


@node.meta(
    category="3D",
    description=(
        "Draw a Scene node's stage into a picture, from the stage's camera, with its lights and "
        "its USD Preview Surface or glTF materials and their textures. Link a Scene node's "
        "`stage` to its `scene`.\n\n"
        "A stage without a camera is framed whole, from its front; one without lights is lit "
        "softly all around, with a key light from above the camera, and stays framed where it "
        "first opened, so moving a prim of the Scene node shows it moved in the next frame.\n\n"
        "`depth` is how near each pixel is, 1 at the near side of the box around the scene "
        "and 0 at its far side, linear in inverse distance as Estimate depth writes it; the "
        "background is 0."
    ),
)
@node(execution="continuous", interval_ms=SCENE_RENDER_INTERVAL_MS)
def SceneRender(
    *,
    scene: InputPin[
        Annotated[
            SceneState,
            StreamDelivery("newest"),
            Description("The stage of the Scene node to draw"),
        ]
    ],
    width: Input[
        Annotated[int, NumberRange(minimum=1), Description("The picture's width in pixels.")]
    ] = Input(1280),
    height: Input[
        Annotated[int, NumberRange(minimum=1), Description("The picture's height in pixels.")]
    ] = Input(720),
    exposure: Input[
        Annotated[
            float,
            NumberRange(minimum=0.0),
            Description("How much the light reaching the camera is scaled by; 1 leaves it."),
        ]
    ] = Input(1.0),
    render: OutputPin[
        Annotated[
            Texture,
            TexturePixelFormats(RENDER_TEXTURE_FORMAT),
            Description("The scene drawn from its camera, over transparent black"),
            Label("Render"),
        ]
    ],
    depth: OutputPin[
        Annotated[
            Texture,
            TexturePixelFormats(DEPTH_TEXTURE_FORMAT),
            Description(
                "How near each pixel is, 1 at the near side of the box around the scene, 0 at its far side"
            ),
            Label("Depth"),
        ]
    ],
    ctx: RuntimeContextFullAccess,
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Opens the stage each `SceneState` names, follows each change of its override layer and
    driven attributes on the open stage, and draws it every frame into `render` and `depth`.

    Until a state arrives the node reports itself not ready and draws nothing. While the one
    that arrived cannot be opened or followed, it reports itself not ready, saying why, and
    draws on the last stage it could follow, if it had one.
    """
    kernel_arguments: "dict[str, Any]" = {
        "vertex_source": SCENE_RENDER_VERTEX_SLANG,
        "push_constant_size": SCENE_RENDER_PUSH_CONSTANT_SIZE,
        "depth_test": "less",
        "cull_mode": "none",
    }
    colour_kernel = ctx.gpu_full_access.create_graphics_kernel(
        color_attachment_formats=[RENDER_TEXTURE_FORMAT],
        fragment_source=SCENE_RENDER_COLOUR_FRAGMENT_SLANG,
        label="scene-render-colour",
        **kernel_arguments,
    )
    depth_kernel = ctx.gpu_full_access.create_graphics_kernel(
        color_attachment_formats=[DEPTH_TEXTURE_FORMAT],
        fragment_source=SCENE_RENDER_DEPTH_FRAGMENT_SLANG,
        label="scene-render-depth",
        **kernel_arguments,
    )
    render_ring = NodeOutputTextureRing(RENDER_TEXTURE_FORMAT, DRAWN_AND_SAMPLED_USAGE)
    depth_ring = NodeOutputTextureRing(DEPTH_TEXTURE_FORMAT, DEPTH_HANDED_ON_USAGE)
    uploaded = _UploadedTextures()
    opened: "_OpenedStage | None" = None
    drawing_textures: Any = None
    bindings: "dict[str, Any]" = {}
    depth_attachment: Any = None
    drawn_depth: Any = None
    # Whether the GPU refused the depth targets at the frame's size, which the node reported.
    depth_targets_refused = False
    # The newest state that arrived, and the last one that could not open, which is not tried
    # again until another arrives.
    newest: "SceneState | None" = None
    refused: "SceneState | None" = None
    # The last state drawn whole.
    drawn: "SceneState | None" = None
    warned_unreadable: "set[str]" = set()

    def take_up(ctx: RuntimeContextLimitedAccess, state: SceneState) -> None:
        """Draw `state` from now on, or raise and keep drawing what was drawn before."""
        nonlocal opened, drawing_textures, bindings
        if opened is None or opened.state.source != state.source:
            following = _OpenedStage(state)
        else:
            following = opened
        following.follow(state)
        textures = following.stage.drawing_textures()
        framed = following.framed if following.framed is not None else textures.bounds
        try:
            uploaded_bindings = uploaded.upload(ctx.gpu_limited_access, textures)
        except Exception:
            # The upload may have written part of the new drawing over the textures the last
            # one reads, so they are written again from the last one.
            uploaded.forget_what_was_written()
            if drawing_textures is not None:
                try:
                    bindings = uploaded.upload(ctx.gpu_limited_access, drawing_textures)
                except RuntimeError:
                    drawing_textures = None
            raise
        # Everything is in hand: the stage, its drawing and its bindings change together.
        opened, drawing_textures, bindings = following, textures, uploaded_bindings
        opened.framed = framed
        for texture in textures.unreadable_textures:
            if texture not in warned_unreadable:
                warned_unreadable.add(texture)
                log.warning(f"Scene Render draws without the texture it cannot read: {texture}")

    def acquire_the_depth_targets(gpu: Any, frame_width: int, frame_height: int) -> "tuple[Any, Any]":
        """The depth attachment and the target depth is drawn into, at the frame's size; raises
        `RuntimeError`, holding neither, when the GPU refuses either."""
        attachment = gpu.acquire_texture(
            frame_width, frame_height, DEPTH_ATTACHMENT_FORMAT, DEPTH_ATTACHMENT_USAGE
        )
        try:
            return attachment, gpu.acquire_texture(
                frame_width, frame_height, DEPTH_TEXTURE_FORMAT, DEPTH_DRAWN_USAGE
            )
        except BaseException:
            attachment.close()
            raise

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal newest, opened, refused, drawn, depth_attachment, drawn_depth
        nonlocal depth_targets_refused
        arrived = scene.read()
        if isinstance(arrived, SceneState):
            newest = arrived
        if newest is None:
            ctx.report_not_ready(
                "Scene Render has no scene to draw. To fix: link a Scene node's `stage` to its "
                "`scene`"
            )
            return
        if newest != refused and (opened is None or newest != opened.state):
            try:
                take_up(ctx, newest)
            except (ValueError, LookupError, RuntimeError) as failure:
                # A RuntimeError is the GPU refusing a texture the drawing needs.
                refused = newest
                ctx.report_not_ready(f"Scene Render cannot open its scene: {failure}")
            else:
                refused, drawn = None, newest
                ctx.report_ready()
        elif refused is not None and newest == drawn:
            # Back to the state drawn last, which the open stage still draws.
            refused = None
            ctx.report_ready()
        if opened is None or drawing_textures is None:
            return
        frame_width, frame_height = width.get(), height.get()
        gpu = ctx.gpu_limited_access
        if depth_attachment is None or (depth_attachment.width, depth_attachment.height) != (
            frame_width,
            frame_height,
        ):
            # Both are acquired before either is replaced, so a refusal leaves the pair as it
            # was, skips this frame, and the next frame tries again.
            try:
                new_attachment, new_drawn_depth = acquire_the_depth_targets(
                    gpu, frame_width, frame_height
                )
            except RuntimeError as refusal:
                depth_targets_refused = True
                ctx.report_not_ready(f"Scene Render cannot draw at {frame_width}x{frame_height}: {refusal}")
                return
            if depth_targets_refused:
                depth_targets_refused = False
                if refused is None:
                    ctx.report_ready()
            for replaced in (depth_attachment, drawn_depth):
                if replaced is not None:
                    replaced.close()
            depth_attachment, drawn_depth = new_attachment, new_drawn_depth
        constants = push_constants(
            drawing_textures, frame_width, frame_height, exposure.get(), opened.framed
        )
        # A draw of no corners would read none, so an empty scene draws one triangle the vertex
        # stage puts behind the camera.
        vertex_count = max(drawing_textures.corner_count, 3)
        render_texture = render_ring.next_texture_for_this_frame(gpu, frame_width, frame_height)
        depth_texture = depth_ring.next_texture_for_this_frame(gpu, frame_width, frame_height)
        for kernel, target in ((colour_kernel, render_texture), (depth_kernel, drawn_depth)):
            kernel.draw(
                bindings=bindings,
                color_targets=[target],
                extent=(frame_width, frame_height),
                vertex_count=vertex_count,
                push_constants=constants,
                depth_target=depth_attachment,
            )
        gpu.copy_surface_to_surface(drawn_depth.surface_id, depth_texture)
        render.write(TextureToWrite.of_texture(render_texture, SCENE_RENDER_COLOUR), timestamp_ns=ctx.time)
        depth.write(TextureToWrite.of_texture(depth_texture, ColorInfo()), timestamp_ns=ctx.time)

    return each_frame
