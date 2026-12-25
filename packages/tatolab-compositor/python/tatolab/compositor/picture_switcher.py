# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`PictureSwitcher`: one of many pictures at a time, changed live with a cut or a fade.

Its pictures are a pin group that grows as it is wired, and `live` names the one that shows. What
it sends never stops or changes size when the picture does, so an encoder after it runs on: each
picture is scaled to one canvas, and a picture that falls silent, a still image or a camera that
was unplugged, is sent again and again under the time it is by then.
"""

from __future__ import annotations

import struct
from collections.abc import Callable, Sequence
from dataclasses import dataclass
from typing import Annotated, Any, Literal

from tatolab.sdk import (
    ComputeKernel,
    Description,
    FrameProgramRefused,
    GpuContextLimitedAccess,
    Input,
    InputPin,
    NodeOutputTextureRing,
    NumberRange,
    OutputPin,
    PictureRead,
    PicturesNamedForOneImport,
    PinGroup,
    RuntimeContextFullAccess,
    RuntimeContextLimitedAccess,
    StreamDelivery,
    Texture,
    TexturePixelFormats,
    TextureToWrite,
    log,
    node,
)

PictureFit = Literal["fill", "fit"]

_PICTURE_FORMAT = "rgba8_unorm"
_WORKGROUP_TILE_SIZE_IN_PIXELS = 8

# std430: `float live_picture_share`, `int fills_the_canvas`.
_SWITCH_STRUCT = struct.Struct("<fi")

A_PICTURE_IS_SILENT_AFTER_NS = 100_000_000
"""How long the live picture sends nothing before the switcher sends it again by itself: longer
than between two frames of a camera at ten a second or more."""

SILENT_PICTURE_INTERVAL_NS = 33_000_000
"""How often the switcher sends a silent picture again: thirty times a second."""

_SHORTEST_STEP_NS = 1_000_000

SWITCHER_COMPUTE_KERNEL_SLANG = f"""\
[[vk::binding(0, 0)]] Sampler2D live_picture;
[[vk::binding(1, 0)]] Sampler2D leaving_picture;
[[vk::binding(2, 0)]] [format("rgba8")] RWTexture2D<float4> switched_output;
struct Switch {{
    float live_picture_share;
    int fills_the_canvas;
}};
[[vk::push_constant]] ConstantBuffer<Switch> switching;
float4 on_the_canvas(Sampler2D picture, float2 at, float2 canvas) {{
    uint width;
    uint height;
    picture.GetDimensions(width, height);
    float2 size = float2(float(width), float(height));
    float2 scales = canvas / size;
    float scale = switching.fills_the_canvas != 0 ? max(scales.x, scales.y) : min(scales.x, scales.y);
    float2 uv = (at - canvas * 0.5) / (size * scale) + 0.5;
    if (any(uv < float2(0.0)) || any(uv > float2(1.0))) {{
        return float4(0.0, 0.0, 0.0, 1.0);
    }}
    return picture.SampleLevel(uv, 0);
}}
[numthreads({_WORKGROUP_TILE_SIZE_IN_PIXELS}, {_WORKGROUP_TILE_SIZE_IN_PIXELS}, 1)]
void main(uint3 invocation : SV_DispatchThreadID) {{
    uint canvas_width;
    uint canvas_height;
    switched_output.GetDimensions(canvas_width, canvas_height);
    if (invocation.x >= canvas_width || invocation.y >= canvas_height) {{
        return;
    }}
    float2 canvas = float2(float(canvas_width), float(canvas_height));
    float2 at = float2(invocation.xy) + 0.5;
    float4 color = on_the_canvas(live_picture, at, canvas);
    if (switching.live_picture_share < 1.0) {{
        color = lerp(on_the_canvas(leaving_picture, at, canvas), color, switching.live_picture_share);
    }}
    switched_output[invocation.xy] = color;
}}
"""


@dataclass(frozen=True)
class SwitchedPicture:
    """One picture that can go live."""

    picture: InputPin[
        Annotated[
            Texture,
            StreamDelivery("newest"),
            Description("A camera, a still image or any other picture, of any size"),
        ]
    ]


@dataclass(eq=False)
class PictureHeld:
    """The newest picture of one link, held so that it can go live at once. It is told apart by
    which one it is, so it stays itself where its input is moved among the others."""

    links: "tuple[str, ...]" = ()
    newest: "Texture | None" = None
    arrived_ns: int = 0


class LivePictureChoice:
    """Which picture is live, which one it is fading from, and how far the fade is."""

    def __init__(self) -> None:
        self.live: "PictureHeld | None" = None
        self.leaving: "PictureHeld | None" = None
        self._fade_started_ns = 0
        self._fade_ns = 0

    def change_to(self, picture: PictureHeld, now_ns: int, fade_seconds: float) -> None:
        """Make `picture` live, by a cut or, with `fade_seconds` above 0, a fade starting at
        `now_ns`. A change amid a fade goes on from the picture of the two that shows more, and one
        back to the picture leaving takes back what the fade had done."""
        if picture is self.live:
            return
        shown = self.live_picture_share(now_ns)
        fade_ns = int(fade_seconds * 1e9)
        if picture is self.leaving:
            started_ns = now_ns - int((1.0 - shown) * fade_ns)
            leaving = self.live
        else:
            started_ns = now_ns
            leaving = self.live if shown >= 0.5 else self.leaving
        self.live = picture
        self.leaving = leaving if fade_ns > 0 else None
        self._fade_started_ns, self._fade_ns = started_ns, fade_ns

    def live_picture_share(self, now_ns: int) -> float:
        """How much of the live picture shows at `now_ns`, 1 once no fade runs."""
        if self.leaving is None:
            return 1.0
        return min(max((now_ns - self._fade_started_ns) / self._fade_ns, 0.0), 1.0)

    def end_the_fade(self) -> None:
        self.leaving = None


@dataclass(frozen=True)
class _ProgramDeclared:
    """The switcher's frame program, by what a frame sets of it."""

    program: Any
    group_count: Any
    live_picture: Any
    leaving_picture: Any
    #: The leaving picture or, with no fade, the live one, which the kernel then reads once.
    leaving_reads: Any
    switching: Any


class PictureSwitching:
    """What a switcher keeps from tick to tick."""

    def __init__(self) -> None:
        self.choice = LivePictureChoice()
        self._held: "list[PictureHeld]" = []
        self._live_pictures = PicturesNamedForOneImport()
        self._output_ring = NodeOutputTextureRing(
            _PICTURE_FORMAT, ["storage_binding", "texture_binding"]
        )
        self._declared: "_ProgramDeclared | None" = None
        #: The time the picture sent last carries, and the time it was sent at.
        self._sent_last_ns: "int | None" = None
        self._sent_last_at_ns = 0
        self._said_to_wait_for: "int | None" = None

    def switch_one_tick(
        self,
        gpu_limited_access: GpuContextLimitedAccess,
        kernel: ComputeKernel,
        pictures: "Sequence[SwitchedPicture]",
        *,
        live: int,
        fade_seconds: float,
        fit: PictureFit,
        canvas: "tuple[int, int]",
        now_ns: int,
        write: "Callable[[TextureToWrite, int], None]",
    ) -> None:
        """Take in what arrived, change to picture `live` once it has sent one, and send the live
        picture when it is new, or silent and due again."""
        self._follow_each_link(pictures)
        arrived: "list[PictureHeld]" = []
        for switched, held in zip(pictures, self._held):
            newest = switched.picture.read()
            if newest is not None:
                held.newest, held.arrived_ns = newest, now_ns
                arrived.append(held)
        self._change_the_live_picture(live, fade_seconds, now_ns)
        showing = self.choice.live
        if showing is None:
            return
        picture, sent_again_as_of_ns = self._picture_due(
            showing, showing.newest if showing in arrived else None, now_ns
        )
        if picture is None:
            return
        sent_as_of_ns = (
            picture.timestamp_ns if sent_again_as_of_ns is None else sent_again_as_of_ns
        )
        share = self.choice.live_picture_share(sent_as_of_ns)
        if share >= 1.0:
            self.choice.end_the_fade()
        try:
            read = self._draw(gpu_limited_access, kernel, picture, share, fit, canvas)
        except Exception as failure:
            self._live_pictures.the_frame_failed()
            self.choice.end_the_fade()
            if isinstance(failure, FrameProgramRefused):
                self._declared = None
            raise
        if sent_again_as_of_ns is None:
            # The GPU may have finished only a picture before the one named.
            sent_as_of_ns = read.timestamp_ns
        if read.is_read_again or not self._is_later(sent_as_of_ns):
            return
        assert self._declared is not None
        write(
            TextureToWrite.of_texture(
                self._declared.program.exported(self._output_ring), read.color
            ),
            sent_as_of_ns,
        )
        self._sent_last_ns, self._sent_last_at_ns = sent_as_of_ns, now_ns

    def _follow_each_link(self, pictures: "Sequence[SwitchedPicture]") -> None:
        """Have the picture held for each link follow it to the input it feeds by now. An input
        that was unwired in place keeps its picture, and one that moved in does not take over
        another's."""
        links_by_input = [tuple(switched.picture.inbound_link_names()) for switched in pictures]
        held_by_links = {held.links: held for held in self._held if held.links}
        inputs_moved = len(links_by_input) != len(self._held)
        followed: "list[PictureHeld]" = []
        for index, links in enumerate(links_by_input):
            if links in held_by_links:
                followed.append(held_by_links[links])
            elif not links and not inputs_moved and self._held[index].links not in links_by_input:
                followed.append(self._held[index])
            else:
                followed.append(PictureHeld(links))
        self._held = followed

    def _is_later(self, timestamp_ns: int) -> bool:
        return self._sent_last_ns is None or timestamp_ns > self._sent_last_ns

    def _change_the_live_picture(self, live: int, fade_seconds: float, now_ns: int) -> None:
        chosen = self._held[live] if live < len(self._held) else None
        if chosen is not None and chosen.newest is not None:
            started_ns = now_ns if self._sent_last_ns is None else self._sent_last_ns
            self.choice.change_to(chosen, started_ns, fade_seconds)
            self._said_to_wait_for = None
        elif self.choice.live is not None and self._said_to_wait_for != live:
            self._said_to_wait_for = live
            log.warn(
                f"PictureSwitcher: picture {live} has sent nothing yet, so it goes live once it does",
                pictures=len(self._held),
            )

    def _picture_due(
        self, showing: PictureHeld, arrived: "Texture | None", now_ns: int
    ) -> "tuple[Texture | None, int | None]":
        """The live picture to send now, or `None`, and the time to send it under when it is sent
        again rather than under its own.

        A silent picture is sent again under the time it is by now. One that keeps arriving with
        times before what was sent last, such as a camera behind a slow node, is sent the shortest
        step after it until its own time has caught up, so the sound stays in step with it.
        """
        newest = self._live_pictures.picture_to_name(arrived)
        if (
            newest is not None
            and newest is showing.newest
            and self._is_later(newest.timestamp_ns)
        ):
            return newest, None
        if self._sent_last_ns is None:
            return showing.newest, now_ns
        since_the_last_ns = now_ns - self._sent_last_at_ns
        next_step_ns = self._sent_last_ns + _SHORTEST_STEP_NS
        if now_ns - showing.arrived_ns >= A_PICTURE_IS_SILENT_AFTER_NS:
            if since_the_last_ns >= SILENT_PICTURE_INTERVAL_NS:
                return showing.newest, max(now_ns, next_step_ns)
        elif since_the_last_ns >= A_PICTURE_IS_SILENT_AFTER_NS:
            return showing.newest, next_step_ns
        return None, None

    def _draw(
        self,
        gpu_limited_access: GpuContextLimitedAccess,
        kernel: ComputeKernel,
        picture: Texture,
        share: float,
        fit: PictureFit,
        canvas: "tuple[int, int]",
    ) -> PictureRead:
        """Draw `picture`, `share` of it over the leaving one, and answer the picture read."""
        if self._declared is None:
            self._declared = self._declare(gpu_limited_access, kernel, canvas)
        declared = self._declared
        leaving = None if self.choice.leaving is None else self.choice.leaving.newest
        with declared.program.frame() as frame:
            frame.set_extent(*canvas)
            frame.set_group_count(
                declared.group_count,
                (_workgroups_covering(canvas[0]), _workgroups_covering(canvas[1]), 1),
            )
            self._live_pictures.name(frame, declared.live_picture, picture)
            if leaving is not None:
                frame.import_frame(declared.leaving_picture, leaving.surface_id)
            frame.choose(declared.leaving_reads, 0 if leaving is not None else 1)
            frame.set(
                declared.switching,
                _SWITCH_STRUCT.pack(share if leaving is not None else 1.0, int(fit == "fill")),
            )
        return self._live_pictures.picture_read_by(frame, declared.live_picture)

    def _declare(
        self,
        gpu_limited_access: GpuContextLimitedAccess,
        kernel: ComputeKernel,
        canvas: "tuple[int, int]",
    ) -> _ProgramDeclared:
        program = gpu_limited_access.frame_program("picture-switcher")
        with program.declare(extent=canvas) as declaration:
            group_count = declaration.per_frame_group_count("canvas workgroups")
            live_picture, leaving_picture = (
                declaration.imported(name, "texture", _PICTURE_FORMAT, ["texture_binding"])
                for name in ("live-picture", "leaving-picture")
            )
            leaving_reads = declaration.selector(
                "leaving picture reads", [leaving_picture, live_picture]
            )
            switching = declaration.per_frame_bytes("switching", bytes(_SWITCH_STRUCT.size))
            declaration.dispatch(
                kernel,
                bindings={
                    "live_picture": live_picture,
                    "leaving_picture": leaving_reads,
                    "switched_output": declaration.export_of_the_extent(self._output_ring),
                },
                group_count=group_count,
                push_constants=switching,
                name="switch",
            )
        return _ProgramDeclared(
            program, group_count, live_picture, leaving_picture, leaving_reads, switching
        )


def _workgroups_covering(pixels: int) -> int:
    return (pixels + _WORKGROUP_TILE_SIZE_IN_PIXELS - 1) // _WORKGROUP_TILE_SIZE_IN_PIXELS


@node.meta(
    description=(
        "Switches between cameras and other pictures live, with a cut or a fade.\n\n"
        "Wire each camera or picture into `pictures` and set `live` to the one to show, counting "
        "from 0. Every picture is scaled to one canvas, so an encoder or a live stream after the "
        "switcher runs on through each change. A still image can go live too, and a camera that "
        "stops sending stays on its last picture."
    ),
)
@node(execution="continuous")
def PictureSwitcher(
    *,
    ctx: RuntimeContextFullAccess,
    live: Input[
        Annotated[
            int,
            NumberRange(minimum=0),
            Description(
                "Which picture shows, counting from 0. One that has sent nothing yet goes live "
                "once it does, and the one before it shows until then."
            ),
        ]
    ] = Input(0),
    fade_seconds: Input[
        Annotated[
            float,
            NumberRange(minimum=0.0, maximum=10.0),
            Description("How long a change fades from one picture to the next; 0 cuts."),
        ]
    ] = Input(0.0),
    fit: Input[
        Annotated[
            PictureFit,
            Description(
                "`fill` covers the canvas and crops what is left over; `fit` shows the whole "
                "picture with black beside it."
            ),
        ]
    ] = Input("fill"),
    width: Input[
        Annotated[int, NumberRange(minimum=1), Description("Canvas width in pixels.")]
    ] = Input(1920),
    height: Input[
        Annotated[int, NumberRange(minimum=1), Description("Canvas height in pixels.")]
    ] = Input(1080),
    pictures: PinGroup[SwitchedPicture],
    video: OutputPin[
        Annotated[
            Texture,
            TexturePixelFormats(_PICTURE_FORMAT),
            Description("The live picture at the canvas size"),
        ]
    ],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Many pictures in, the live one out.

    A frame of the live picture is sent on under its own time. While the live picture is silent it
    is sent again under the project's time, thirty times a second.
    """
    kernel = ctx.gpu_limited_access.create_compute_kernel(
        source=SWITCHER_COMPUTE_KERNEL_SLANG,
        push_constant_size=_SWITCH_STRUCT.size,
        bindings={
            "live_picture": "sampled_texture",
            "leaving_picture": "sampled_texture",
            "switched_output": "storage_image",
        },
    )
    switching = PictureSwitching()

    def switch_one_tick(frame_ctx: RuntimeContextLimitedAccess) -> None:
        switching.switch_one_tick(
            frame_ctx.gpu_limited_access,
            kernel,
            pictures.get(),
            live=live.get(),
            fade_seconds=fade_seconds.get(),
            fit=fit.get(),
            canvas=(width.get(), height.get()),
            now_ns=frame_ctx.time,
            write=lambda frame, timestamp_ns: video.write(frame, timestamp_ns=timestamp_ns),
        )

    return switch_one_tick
