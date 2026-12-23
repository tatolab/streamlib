# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`AlphaOverCompositor`: video layers stacked back to front, in premultiplied alpha, on the GPU.

Its layers are a pin group that grows as it is wired and shrinks as its last layer is
unwired, while the project plays, each layer a picture with its place on the canvas and its
opacity. Its kernels are a computed value of how many layers it holds, so a layer added or
taken out builds them again off the frame thread, and a place or an opacity set builds
nothing. Each frame of the backmost layer runs the composite: one compute dispatch over the
canvas for up to eight layers, and for more, each further dispatch laying up to seven more over
the composite so far, so any number of layers fits Vulkan's guaranteed push-constant block.

The dispatches are frame programs, declared once for the kernels: a frame names each layer's
newest picture, its place and its opacity, and the kernels sample the pictures as their producers
wrote them. A picture of a node on another rate that the GPU still writes is not waited for: the
composite reads that layer's picture before it.
"""

from __future__ import annotations

import struct
from collections.abc import Callable, Sequence
from dataclasses import dataclass
from typing import Annotated, Any

from tatolab.sdk import (
    ComputeKernel,
    Description,
    GpuContextLimitedAccess,
    Input,
    InputPin,
    NodeOutputTextureRing,
    NumberRange,
    OutputPin,
    PinGroup,
    RuntimeContextFullAccess,
    RuntimeContextLimitedAccess,
    StreamDelivery,
    Texture,
    TexturePixelFormats,
    TextureToWrite,
    computed,
    node,
)

from ._pictures_named_for_one_import import FrameProgramRefused, PictureRead, PicturesNamedForOneImport

_COMPOSITE_TEXTURE_FORMAT = "rgba8_unorm"
_COMPOSITE_TEXTURE_USAGE = ["storage_binding", "texture_binding"]
_LAYER_PICTURE_FORMAT = "rgba8_unorm"
_LAYER_PICTURE_USAGE = ["texture_binding"]

_WORKGROUP_TILE_SIZE_IN_PIXELS = 8

_COMPOSITE_OUTPUT_BINDING_NAME = "composite_output"

# One std430 `LayerPlacement`: `int2 offset`, `float opacity`, `int present`.
_LAYER_PLACEMENT_STRUCT = struct.Struct("<iifi")

MOST_TEXTURES_ONE_DISPATCH_LAYERS = 8
"""How many textures one dispatch lays over one another: eight placements fill Vulkan's
guaranteed 128-byte `maxPushConstantsSize` exactly."""

_MOST_DISPATCHES_OF_ONE_PROGRAM = 2
"""How many dispatches one frame program runs: a kernel runs in at most two of one program, and two
read fifteen textures between them, within the sixteen imports a program names."""

# A dispatch after the first lays the composite so far first, at the canvas's origin.
_COMPOSITE_SO_FAR_PLACEMENT = (0, 0, 1.0)


def _texture_binding_name(texture_index: int) -> str:
    return f"layer_{texture_index}_texture"


def alpha_over_compute_kernel_slang(texture_count: int) -> str:
    """The compute kernel laying `texture_count` textures over one another onto transparent black."""
    if not 1 <= texture_count <= MOST_TEXTURES_ONE_DISPATCH_LAYERS:
        raise ValueError(
            f"AlphaOverCompositor: one dispatch lays 1 to {MOST_TEXTURES_ONE_DISPATCH_LAYERS} "
            f"textures, not {texture_count}"
        )
    texture_declarations = "".join(
        f"[[vk::binding({index}, 0)]] Sampler2D {_texture_binding_name(index)};\n"
        for index in range(texture_count)
    )
    texture_applications = "".join(
        f"    composite = layer_over(composite, {_texture_binding_name(index)}, "
        f"placements.layers[{index}], at);\n"
        for index in range(texture_count)
    )
    return (
        f"{texture_declarations}"
        f"[[vk::binding({texture_count}, 0)]] [format(\"rgba8\")] RWTexture2D<float4> "
        f"{_COMPOSITE_OUTPUT_BINDING_NAME};\n"
        "struct LayerPlacement {\n"
        "    int2 offset;\n"
        "    float opacity;\n"
        "    int present;\n"
        "};\n"
        "struct AlphaOverLayerPlacements {\n"
        f"    LayerPlacement layers[{texture_count}];\n"
        "};\n"
        "[[vk::push_constant]] ConstantBuffer<AlphaOverLayerPlacements> placements;\n"
        "float4 layer_over(float4 below, Sampler2D layer_texture, LayerPlacement placement, int2 at) {\n"
        "    if (placement.present == 0) {\n"
        "        return below;\n"
        "    }\n"
        "    int2 within_layer = at - placement.offset;\n"
        "    uint layer_width;\n"
        "    uint layer_height;\n"
        "    layer_texture.GetDimensions(layer_width, layer_height);\n"
        "    if (any(within_layer < int2(0))\n"
        "            || any(within_layer >= int2(int(layer_width), int(layer_height)))) {\n"
        "        return below;\n"
        "    }\n"
        "    float4 above = layer_texture.Load(int3(within_layer, 0)) * placement.opacity;\n"
        "    return above + below * (1.0 - above.a);\n"
        "}\n"
        f"[numthreads({_WORKGROUP_TILE_SIZE_IN_PIXELS}, {_WORKGROUP_TILE_SIZE_IN_PIXELS}, 1)]\n"
        "void main(uint3 invocation : SV_DispatchThreadID) {\n"
        "    int2 at = int2(invocation.xy);\n"
        "    uint canvas_width;\n"
        "    uint canvas_height;\n"
        f"    {_COMPOSITE_OUTPUT_BINDING_NAME}.GetDimensions(canvas_width, canvas_height);\n"
        "    if (at.x >= int(canvas_width) || at.y >= int(canvas_height)) {\n"
        "        return;\n"
        "    }\n"
        "    float4 composite = float4(0.0);\n"
        f"{texture_applications}"
        f"    {_COMPOSITE_OUTPUT_BINDING_NAME}[at] = composite;\n"
        "}\n"
    )


def layers_of_each_dispatch(layer_count: int) -> "list[range]":
    """The layers each dispatch of a composite of `layer_count` layers lays, back to front: up to
    eight in the first, then up to seven over the composite so far in each one after it."""
    dispatches: "list[range]" = []
    first_layer = 0
    while first_layer < layer_count:
        room = MOST_TEXTURES_ONE_DISPATCH_LAYERS - (1 if dispatches else 0)
        dispatches.append(range(first_layer, min(first_layer + room, layer_count)))
        first_layer = dispatches[-1].stop
    return dispatches


def texture_count_of_a_dispatch(dispatch_index: int, layers: range) -> int:
    """How many textures a dispatch binds: its layers, and the composite so far after the first."""
    return len(layers) + (1 if dispatch_index else 0)


@dataclass(frozen=True)
class AlphaOverLayer:
    """One layer: its picture, where it sits on the canvas and how much of it shows."""

    picture: InputPin[
        Annotated[
            Texture,
            StreamDelivery("newest"),
            Description(
                "The layer's picture, read as premultiplied RGBA; the backmost layer's frames "
                "set the composite's cadence, and every other layer's newest frame is held"
            ),
        ]
    ]
    x: Annotated[int, Description("Canvas column of the layer's left edge; negative clips it.")] = 0
    y: Annotated[int, Description("Canvas row of the layer's top edge; negative clips it.")] = 0
    opacity: Annotated[
        float,
        NumberRange(minimum=0.0, maximum=1.0),
        Description("0.0 hides the layer, 1.0 shows it as it arrives."),
    ] = 1.0


def pack_layer_placements(
    placements: "list[tuple[int, int, float, bool]]",
) -> bytes:
    """One dispatch's push-constant block: each texture's `x`, `y`, `opacity` and whether it has a frame."""
    return b"".join(
        _LAYER_PLACEMENT_STRUCT.pack(x, y, opacity, int(has_a_frame))
        for x, y, opacity, has_a_frame in placements
    )


def _workgroups_covering(pixels: int) -> int:
    return (pixels + _WORKGROUP_TILE_SIZE_IN_PIXELS - 1) // _WORKGROUP_TILE_SIZE_IN_PIXELS


def _name_of_the_import_of_layer(layer_index: int) -> str:
    """What a program names the import of a layer's picture, as a refusal of the picture names it."""
    return f"layer-{layer_index}-picture"


class _PictureHeldForALayer:
    """The newest picture of a layer above the backmost, named on every composite until a newer one
    arrives."""

    def __init__(self) -> None:
        self.newest: "Texture | None" = None
        self._composited_last: "Texture | None" = None

    def the_newest_was_composited(self) -> None:
        self._composited_last = self.newest

    def give_up_the_newest(self) -> None:
        """Name the picture composited before the newest, which was refused, and would be on every
        composite after."""
        self.newest = self._composited_last


class AlphaOverKernels:
    """The kernels a composite of `layer_count` layers dispatches, one for each number of
    textures a dispatch binds, closed once a composite of another count replaces them."""

    def __init__(self, gpu_limited_access: GpuContextLimitedAccess, layer_count: int) -> None:
        self.layer_count = layer_count
        """How many layers the composite these kernels dispatch lays."""
        self.dispatches = layers_of_each_dispatch(layer_count)
        """The layers each dispatch lays, back to front."""
        self.kernel_by_texture_count: "dict[int, ComputeKernel]" = {}
        for dispatch_index, layers in enumerate(self.dispatches):
            texture_count = texture_count_of_a_dispatch(dispatch_index, layers)
            if texture_count in self.kernel_by_texture_count:
                continue
            bindings = {
                _texture_binding_name(index): "sampled_texture" for index in range(texture_count)
            }
            bindings[_COMPOSITE_OUTPUT_BINDING_NAME] = "storage_image"
            self.kernel_by_texture_count[texture_count] = gpu_limited_access.create_compute_kernel(
                source=alpha_over_compute_kernel_slang(texture_count),
                push_constant_size=_LAYER_PLACEMENT_STRUCT.size * texture_count,
                bindings=bindings,
            )

    def close(self) -> None:
        for kernel in self.kernel_by_texture_count.values():
            kernel.close()


@dataclass(frozen=True)
class _DispatchDeclared:
    """One dispatch of a program, by what a frame sets of it."""

    layers: range
    lays_over_the_composite_so_far: bool
    placements: Any
    #: Chooses, for each layer but the backmost, its picture or, with none yet, a texture the
    #: dispatch binds anyway, which the kernel then never reads.
    reads_by_layer: "dict[int, Any]"


@dataclass(frozen=True)
class _ProgramDeclared:
    """One frame program of a composite, by what a frame sets of it."""

    program: Any
    group_count: Any
    #: The composite the program before wrote; `None` for the first.
    composite_so_far: Any
    picture_by_layer: "dict[int, Any]"
    dispatches: "list[_DispatchDeclared]"
    output_ring: NodeOutputTextureRing


class AlphaOverCompositing:
    """What a compositor keeps from frame to frame: each layer's newest picture, and the frame
    programs that lay them over one another."""

    def __init__(self) -> None:
        self._backmost_pictures = PicturesNamedForOneImport()
        # By layer, the backmost's place unused.
        self._pictures_held: "list[_PictureHeldForALayer]" = []
        self._composite_ring = NodeOutputTextureRing(
            _COMPOSITE_TEXTURE_FORMAT, _COMPOSITE_TEXTURE_USAGE
        )
        # What each program but the last hands the next.
        self._composite_so_far_rings: "list[NodeOutputTextureRing]" = []
        self._kernels_declared: "AlphaOverKernels | None" = None
        self._programs: "list[_ProgramDeclared]" = []

    def composite_one_frame(
        self,
        gpu_limited_access: GpuContextLimitedAccess,
        kernels: AlphaOverKernels,
        layers: "Sequence[AlphaOverLayer]",
        canvas: "tuple[int, int]",
        write: "Callable[[TextureToWrite, int], None]",
    ) -> None:
        """Hold each layer's newest picture and, on a frame of the backmost, lay the layers
        `kernels` were built for over one another at `canvas`, written with `write`.

        A layer past those the kernels were built for waits for the kernels of its count, and a
        layer they were built for that is no longer held is left out. A backmost picture the GPU
        still writes is not waited for: the one before it is composited, written only where it was
        not before, and the newer one is named again in the next run.
        """
        del self._pictures_held[len(layers) :]
        while len(self._pictures_held) < len(layers):
            self._pictures_held.append(_PictureHeldForALayer())
        if not layers:
            return
        for layer, held in zip(layers[1:], self._pictures_held[1:]):
            arrived = layer.picture.read()
            if arrived is not None:
                held.newest = arrived
        backmost_picture = self._backmost_pictures.picture_to_name(layers[0].picture.read())
        if backmost_picture is None or not kernels.dispatches:
            # Kernels built for no layer: the first layer wired waits for the kernels of its count.
            return
        try:
            composite, backmost_read = self._composite(
                gpu_limited_access, kernels, layers, backmost_picture, canvas
            )
        except Exception as failure:
            self._let_go_of_what_failed(failure)
            raise
        for held in self._pictures_held[: kernels.layer_count]:
            held.the_newest_was_composited()
        if not backmost_read.is_read_again:
            write(
                TextureToWrite.of_texture(composite, backmost_read.color),
                backmost_read.timestamp_ns,
            )

    def _let_go_of_what_failed(self, failure: Exception) -> None:
        """Have the composites after `failure` name the picture it names no more, or the backmost's
        where it names no layer's, and declare refused programs again: one the engine invalidated
        is refused every frame until then."""
        if isinstance(failure, FrameProgramRefused):
            self._kernels_declared = None
        for layer_index, held in enumerate(self._pictures_held):
            if layer_index and _name_of_the_import_of_layer(layer_index) in str(failure):
                held.give_up_the_newest()
                return
        self._backmost_pictures.the_frame_failed()

    def _composite(
        self,
        gpu_limited_access: GpuContextLimitedAccess,
        kernels: AlphaOverKernels,
        layers: "Sequence[AlphaOverLayer]",
        backmost_picture: Texture,
        canvas: "tuple[int, int]",
    ) -> "tuple[Any, PictureRead]":
        """Run each program, and answer the composite and the backmost layer's picture read."""
        if self._kernels_declared is not kernels:
            self._kernels_declared = None
            self._programs = self._declare(gpu_limited_access, kernels, canvas)
            self._kernels_declared = kernels
        composite: Any = None
        frame_reading_the_backmost: Any = None
        for declared in self._programs:
            with declared.program.frame() as frame:
                frame.set_extent(*canvas)
                frame.set_group_count(
                    declared.group_count,
                    (_workgroups_covering(canvas[0]), _workgroups_covering(canvas[1]), 1),
                )
                if declared.composite_so_far is not None:
                    frame.import_frame(declared.composite_so_far, composite)
                for dispatch in declared.dispatches:
                    self._set_a_dispatch(frame, declared, dispatch, layers, backmost_picture)
            if frame_reading_the_backmost is None:
                frame_reading_the_backmost = frame
            composite = declared.program.exported(declared.output_ring)
        return composite, self._backmost_pictures.picture_read_by(
            frame_reading_the_backmost, self._programs[0].picture_by_layer[0]
        )

    def _set_a_dispatch(
        self,
        frame: Any,
        declared: _ProgramDeclared,
        dispatch: _DispatchDeclared,
        layers: "Sequence[AlphaOverLayer]",
        backmost_picture: Texture,
    ) -> None:
        """Name the pictures `dispatch` reads and set where each lies."""
        placements: "list[tuple[int, int, float, bool]]" = []
        if dispatch.lays_over_the_composite_so_far:
            placements.append((*_COMPOSITE_SO_FAR_PLACEMENT, True))
        for layer_index in dispatch.layers:
            imported = declared.picture_by_layer[layer_index]
            if layer_index == 0:
                picture = backmost_picture
                self._backmost_pictures.name(frame, imported, picture)
            else:
                picture = (
                    self._pictures_held[layer_index].newest if layer_index < len(layers) else None
                )
                if picture is not None:
                    self._name_a_held_picture(frame, imported, layer_index, picture)
                # Its place among the selector's candidates: its picture, or the one never read.
                frame.choose(dispatch.reads_by_layer[layer_index], 0 if picture is not None else 1)
            if layer_index < len(layers):
                layer = layers[layer_index]
                placements.append((layer.x, layer.y, layer.opacity, picture is not None))
            else:
                placements.append((0, 0, 0.0, False))
        frame.set(dispatch.placements, pack_layer_placements(placements))

    @staticmethod
    def _name_a_held_picture(frame: Any, imported: Any, layer_index: int, picture: Texture) -> None:
        try:
            frame.import_frame(imported, picture.surface_id)
        except Exception as refusal:
            raise ValueError(
                f"AlphaOverCompositor: the frame {picture.surface_id!r} ({picture.width}x"
                f"{picture.height}) of {_name_of_the_import_of_layer(layer_index)} could not be "
                f"composited: {refusal}"
            ) from refusal

    def _declare(
        self,
        gpu_limited_access: GpuContextLimitedAccess,
        kernels: AlphaOverKernels,
        canvas: "tuple[int, int]",
    ) -> "list[_ProgramDeclared]":
        """Declare the programs that run the dispatches of `kernels`, each after the first over the
        composite the one before it wrote."""
        firsts = range(0, len(kernels.dispatches), _MOST_DISPATCHES_OF_ONE_PROGRAM)
        while len(self._composite_so_far_rings) < len(firsts) - 1:
            self._composite_so_far_rings.append(
                NodeOutputTextureRing(_COMPOSITE_TEXTURE_FORMAT, _COMPOSITE_TEXTURE_USAGE, depth=1)
            )
        rings = [*self._composite_so_far_rings[: len(firsts) - 1], self._composite_ring]
        return [
            self._declare_a_program(
                gpu_limited_access.frame_program(f"alpha-over-{program_index}"),
                kernels,
                kernels.dispatches[first : first + _MOST_DISPATCHES_OF_ONE_PROGRAM],
                output_ring,
                canvas,
                lays_over_the_composite_so_far=program_index > 0,
            )
            for program_index, (first, output_ring) in enumerate(zip(firsts, rings, strict=True))
        ]

    @staticmethod
    def _declare_a_program(
        program: Any,
        kernels: AlphaOverKernels,
        dispatches: "list[range]",
        output_ring: NodeOutputTextureRing,
        canvas: "tuple[int, int]",
        lays_over_the_composite_so_far: bool,
    ) -> _ProgramDeclared:
        with program.declare(extent=canvas) as declaration:
            group_count = declaration.per_frame_group_count("canvas workgroups")
            imported_so_far = (
                declaration.imported(
                    "composite-so-far", "texture", _COMPOSITE_TEXTURE_FORMAT, _LAYER_PICTURE_USAGE
                )
                if lays_over_the_composite_so_far
                else None
            )
            composite_so_far = imported_so_far
            picture_by_layer: "dict[int, Any]" = {}
            dispatches_declared: "list[_DispatchDeclared]" = []
            for dispatch_index, layers in enumerate(dispatches):
                is_the_last = dispatch_index == len(dispatches) - 1
                written = (
                    declaration.export_of_the_extent(output_ring)
                    if is_the_last
                    else declaration.transient_of_the_extent(
                        f"composite through layer {layers.stop - 1}",
                        _COMPOSITE_TEXTURE_FORMAT,
                        _COMPOSITE_TEXTURE_USAGE,
                    )
                )
                for layer_index in layers:
                    picture_by_layer[layer_index] = declaration.imported(
                        _name_of_the_import_of_layer(layer_index),
                        "texture",
                        _LAYER_PICTURE_FORMAT,
                        _LAYER_PICTURE_USAGE,
                    )
                bound_with_no_picture = (
                    picture_by_layer[0] if composite_so_far is None else composite_so_far
                )
                reads_by_layer = {
                    layer_index: declaration.selector(
                        f"layer {layer_index} reads",
                        [picture_by_layer[layer_index], bound_with_no_picture],
                    )
                    for layer_index in layers
                    if layer_index
                }
                textures = [] if composite_so_far is None else [composite_so_far]
                textures += [
                    reads_by_layer.get(layer_index, picture_by_layer[layer_index])
                    for layer_index in layers
                ]
                placements = declaration.per_frame_bytes(
                    f"placements of layers {layers.start} to {layers.stop - 1}",
                    bytes(_LAYER_PLACEMENT_STRUCT.size * len(textures)),
                )
                declaration.dispatch(
                    kernels.kernel_by_texture_count[len(textures)],
                    bindings={
                        **{
                            _texture_binding_name(index): texture
                            for index, texture in enumerate(textures)
                        },
                        _COMPOSITE_OUTPUT_BINDING_NAME: written,
                    },
                    group_count=group_count,
                    push_constants=placements,
                    name=f"layers {layers.start} to {layers.stop - 1}",
                )
                dispatches_declared.append(
                    _DispatchDeclared(layers, composite_so_far is not None, placements, reads_by_layer)
                )
                composite_so_far = written
        return _ProgramDeclared(
            program, group_count, imported_so_far, picture_by_layer, dispatches_declared, output_ring
        )


@node.meta(
    description="Layers any number of video inputs back to front, in premultiplied alpha, on the GPU",
)
@node(execution="reactive")
def AlphaOverCompositor(
    *,
    ctx: RuntimeContextFullAccess,
    width: Input[
        Annotated[
            int,
            NumberRange(minimum=1),
            Description("Canvas width in pixels; every composite is this wide."),
        ]
    ] = Input(1920),
    height: Input[
        Annotated[
            int,
            NumberRange(minimum=1),
            Description("Canvas height in pixels; every composite is this tall."),
        ]
    ] = Input(1080),
    layers: PinGroup[AlphaOverLayer],
    video: OutputPin[
        Annotated[
            Texture,
            TexturePixelFormats(_COMPOSITE_TEXTURE_FORMAT),
            Description("The composite, premultiplied RGBA at the canvas size"),
        ]
    ],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Its layers over one another onto transparent black, on the backmost layer's cadence.

    Each frame of layer 0 yields one composite carrying its timestamp; one that a node on another
    rate wrote is composited once the GPU has finished it, without waiting for it. Every other layer
    contributes its newest frame the GPU has finished, held until a newer one arrives; a layer that
    has never sent a frame is left out. Frames are read as premultiplied RGBA. The canvas size and
    each layer's place and opacity are read at each composite, so a change shows from the next one on. A
    layer added or taken out while the project plays builds the kernels for the new count off the
    frame thread, and composites keep the layers the last kernels were built for until then.
    """
    gpu = ctx.gpu_limited_access
    layer_count = computed(lambda: len(layers.get()))
    # Built from the count alone, so a layer's place or opacity set builds no kernel.
    kernels = computed(lambda: AlphaOverKernels(gpu, layer_count.get()))
    compositing = AlphaOverCompositing()

    def composite_one_frame(frame_ctx: RuntimeContextLimitedAccess) -> None:
        compositing.composite_one_frame(
            frame_ctx.gpu_limited_access,
            kernels.get(),
            layers.get(),
            (width.get(), height.get()),
            lambda frame, timestamp_ns: video.write(frame, timestamp_ns=timestamp_ns),
        )

    return composite_one_frame
