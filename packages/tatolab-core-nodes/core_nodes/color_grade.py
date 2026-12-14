# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`ColorGrade`: a picture's look, graded on the GPU with OpenColorIO's grading transforms.

The grade runs in up to three passes, each an OCIO transform whose controls are live values, so
moving a control changes a value in the next frame's draw and builds no shader:

1. exposure and contrast, then lift, gamma, gain, saturation and white balance;
2. the tone curve's shadows, midtones and highlights;
3. a look-up table file as the look, mixed with the picture by its strength.

The frame's passes go to the GPU as one pass list. The list first copies the picture into a
texture of the node's own, because a picture may arrive as a pixel buffer, as a shader node writes
it, and a draw samples only a texture. The node reports the GPU's time on that copy as its
`landing copy` timing, and on the draws after it as its `grade` timing. A pass whose controls are
all neutral is not drawn, so a grade left at neutral hands the picture on unchanged, pixel for
pixel. Between passes the picture is held in 16-bit float, so one pass's rounding does not band
the next.

Pictures between nodes are 8-bit sRGB, so the grade is display-referred, in OCIO's video style.
"""

from __future__ import annotations

from collections.abc import Callable
from dataclasses import dataclass
from typing import Annotated, Any

import PyOpenColorIO as OCIO
from tatolab.sdk import (
    Asset,
    AssetMedia,
    Description,
    FinishOff,
    GpuContextLimitedAccess,
    GpuSurfaceHandle,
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
    computed,
    node,
)

from tatolab.sdk import ocio_gpu

__all__ = ["CONTROL_RANGES", "ColorGrade", "GradeControls", "white_balance_gains"]

PICTURE_FORMAT = "rgba8_unorm"
#: The format the picture is held in between passes.
BETWEEN_PASSES_FORMAT = "rgba16_float"
_DRAWN_AND_SAMPLED_USAGE = ["render_attachment", "texture_binding"]
_SAMPLED_USAGE = ["texture_binding"]
#: The name of the copy landing the picture ahead of the frame's draws, and of the timing that
#: reports the GPU's time on it; the time on the draws after it is reported as `GRADE_TIMING`.
LANDING_COPY = "landing copy"
GRADE_TIMING = "grade"

#: Each control's lowest and highest setting: within what OCIO's grading transforms accept, and
#: short of where one stops acting, as Gain at 0 does.
CONTROL_RANGES = {
    "exposure": (-4.0, 4.0),
    "temperature": (-1.0, 1.0),
    "tint": (-1.0, 1.0),
    "contrast": (0.0, 2.0),
    "saturation": (0.0, 2.0),
    "lift": (-0.5, 0.5),
    "gamma": (0.2, 5.0),
    "gain": (0.01, 4.0),
    "shadows": (0.2, 1.8),
    "midtones": (0.1, 1.8),
    "highlights": (0.2, 1.8),
    "look_strength": (0.0, 1.0),
}



def _range_of(control: str) -> NumberRange:
    lowest, highest = CONTROL_RANGES[control]
    return NumberRange(minimum=lowest, maximum=highest)


#: How far the ends of Temperature and Tint move a channel's gain from 1.
WHITE_BALANCE_REACH = 0.25
#: Rec. 709's luma weights: white balance keeps a gray's brightness by them.
_LUMA_WEIGHTS = (0.2126, 0.7152, 0.0722)

#: Hands the picture on as it is: the last step of every frame, into the 8-bit output.
_HAND_ON_SLANG = """
[[vk::binding(0, 0)]] Sampler2D picture;
float4 main(float4 position : SV_Position) : SV_Target0 {
    return picture.Load(int3(int2(position.xy), 0));
}
"""


def white_balance_gains(temperature: float, tint: float) -> "tuple[float, float, float]":
    """The red, green and blue gains Temperature and Tint, each -1 to 1, set: warmer raises red
    and lowers blue, a magenta tint lowers green, and a gray keeps its brightness. OCIO has no
    temperature control, so white balance is a gain per channel."""
    red = 1.0 + WHITE_BALANCE_REACH * temperature
    green = 1.0 - WHITE_BALANCE_REACH * tint
    blue = 1.0 - WHITE_BALANCE_REACH * temperature
    brightness = _LUMA_WEIGHTS[0] * red + _LUMA_WEIGHTS[1] * green + _LUMA_WEIGHTS[2] * blue
    return red / brightness, green / brightness, blue / brightness


@dataclass(frozen=True)
class GradeControls:
    """What the grade is set to, as the node's inputs state it; every default is neutral."""

    exposure: float = 0.0
    temperature: float = 0.0
    tint: float = 0.0
    contrast: float = 1.0
    saturation: float = 1.0
    lift: float = 0.0
    gamma: float = 1.0
    gain: float = 1.0
    shadows: float = 1.0
    midtones: float = 1.0
    highlights: float = 1.0
    look_strength: float = 1.0

    @classmethod
    def within_range(cls, **values: float) -> "GradeControls":
        """The controls set to `values`, each held to its `CONTROL_RANGES`: a value that arrives
        on a wire is not checked against the range as a set value is, and OCIO refuses one past
        it."""
        return cls(**{name: min(max(value, CONTROL_RANGES[name][0]), CONTROL_RANGES[name][1]) for name, value in values.items()})

    @property
    def primary_is_neutral(self) -> bool:
        neutral = GradeControls()
        return (
            self.exposure,
            self.temperature,
            self.tint,
            self.contrast,
            self.saturation,
            self.lift,
            self.gamma,
            self.gain,
        ) == (
            neutral.exposure,
            neutral.temperature,
            neutral.tint,
            neutral.contrast,
            neutral.saturation,
            neutral.lift,
            neutral.gamma,
            neutral.gain,
        )

    @property
    def tone_is_neutral(self) -> bool:
        return (self.shadows, self.midtones, self.highlights) == (1.0, 1.0, 1.0)


def primary_transform() -> Any:
    """Exposure and contrast, then lift, gamma, gain and saturation, each live."""
    exposure_contrast = OCIO.ExposureContrastTransform(style=OCIO.EXPOSURE_CONTRAST_VIDEO)
    exposure_contrast.makeExposureDynamic()
    exposure_contrast.makeContrastDynamic()
    primary = OCIO.GradingPrimaryTransform(OCIO.GRADING_VIDEO)
    primary.makeDynamic()
    group = OCIO.GroupTransform()
    group.appendTransform(exposure_contrast)
    group.appendTransform(primary)
    return group


def tone_transform() -> Any:
    """The tone curve's shadows, midtones and highlights, live."""
    tone = OCIO.GradingToneTransform(OCIO.GRADING_VIDEO)
    tone.makeDynamic()
    return tone


def look_transform(path: str) -> Any:
    """The look-up table file at `path` as OCIO reads it."""
    return OCIO.FileTransform(path, interpolation=OCIO.INTERP_BEST)


def set_primary_values(transform: ocio_gpu.OcioGpuTransform, controls: GradeControls) -> None:
    transform.dynamic_property(OCIO.DYNAMIC_PROPERTY_EXPOSURE).setDouble(controls.exposure)
    transform.dynamic_property(OCIO.DYNAMIC_PROPERTY_CONTRAST).setDouble(controls.contrast)
    red, green, blue = white_balance_gains(controls.temperature, controls.tint)
    primary = OCIO.GradingPrimary(OCIO.GRADING_VIDEO)
    primary.lift = OCIO.GradingRGBM(0.0, 0.0, 0.0, controls.lift)
    primary.gamma = OCIO.GradingRGBM(1.0, 1.0, 1.0, controls.gamma)
    primary.gain = OCIO.GradingRGBM(red, green, blue, controls.gain)
    primary.saturation = controls.saturation
    transform.dynamic_property(OCIO.DYNAMIC_PROPERTY_GRADING_PRIMARY).setGradingPrimary(primary)


def set_tone_values(transform: ocio_gpu.OcioGpuTransform, controls: GradeControls) -> None:
    tone = OCIO.GradingTone(OCIO.GRADING_VIDEO)
    tone.shadows.master = controls.shadows
    tone.midtones.master = controls.midtones
    tone.highlights.master = controls.highlights
    transform.dynamic_property(OCIO.DYNAMIC_PROPERTY_GRADING_TONE).setGradingTone(tone)


class _BetweenPasses:
    """The two textures the passes draw into in turn, acquired again only when the picture's
    size changes."""

    def __init__(self) -> None:
        self._textures: "list[GpuSurfaceHandle]" = []
        self._extent = (0, 0)

    def textures(self, gpu: GpuContextLimitedAccess, extent: "tuple[int, int]") -> "list[GpuSurfaceHandle]":
        if extent != self._extent:
            self.close()
            self._textures = [
                gpu.acquire_texture(extent[0], extent[1], BETWEEN_PASSES_FORMAT, _DRAWN_AND_SAMPLED_USAGE)
                for _ in range(2)
            ]
            self._extent = extent
        return self._textures

    def close(self) -> None:
        for texture in self._textures:
            texture.close()
        self._textures = []
        self._extent = (0, 0)


class _Look:
    """A look-up table file's pass, or none while no look is chosen."""

    def __init__(self, transform: "ocio_gpu.OcioGpuTransform | None") -> None:
        self.transform = transform

    def close(self) -> None:
        if self.transform is not None:
            self.transform.close()


@node.meta(
    category="Color",
    description="Give a picture its look: exposure, white balance, contrast, saturation, lift, "
    "gamma and gain, a tone curve, and a look-up table file. Every input starts neutral, leaving "
    "the picture as it was.",
)
@node(execution="reactive")
def ColorGrade(
    *,
    ctx: RuntimeContextFullAccess,
    video: InputPin[
        Annotated[
            Texture,
            TexturePixelFormats(PICTURE_FORMAT),
            StreamDelivery("newest"),
            Description("The picture to grade"),
            Label("Video"),
        ]
    ],
    exposure: Input[
        Annotated[float, _range_of("exposure"), FinishOff(0.0), Description("Brighter or darker, in stops"), Label("Exposure")]
    ] = Input(0.0),
    temperature: Input[
        Annotated[
            float,
            _range_of("temperature"), FinishOff(0.0),
            Description("Warmer toward 1, cooler toward -1"),
            Label("Temperature"),
        ]
    ] = Input(0.0),
    tint: Input[
        Annotated[
            float,
            _range_of("tint"), FinishOff(0.0),
            Description("Toward magenta at 1, toward green at -1"),
            Label("Tint"),
        ]
    ] = Input(0.0),
    contrast: Input[
        Annotated[
            float,
            _range_of("contrast"), FinishOff(1.0),
            Description("How far tones spread from mid gray; 1 leaves them"),
            Label("Contrast"),
        ]
    ] = Input(1.0),
    saturation: Input[
        Annotated[
            float,
            _range_of("saturation"), FinishOff(1.0),
            Description("How strong colors are; 0 is black and white, 1 leaves them"),
            Label("Saturation"),
        ]
    ] = Input(1.0),
    lift: Input[
        Annotated[
            float,
            _range_of("lift"), FinishOff(0.0),
            Description("Raises or lowers the blacks, leaving white"),
            Label("Lift"),
        ]
    ] = Input(0.0),
    gamma: Input[
        Annotated[
            float,
            _range_of("gamma"), FinishOff(1.0),
            Description("Brightens the midtones above 1 and darkens them below, leaving black and white"),
            Label("Gamma"),
        ]
    ] = Input(1.0),
    gain: Input[
        Annotated[
            float,
            _range_of("gain"), FinishOff(1.0),
            Description("Scales the whites, leaving black"),
            Label("Gain"),
        ]
    ] = Input(1.0),
    shadows: Input[
        Annotated[
            float,
            _range_of("shadows"), FinishOff(1.0),
            Description("The tone curve's shadows: brighter above 1, darker below"),
            Label("Shadows"),
        ]
    ] = Input(1.0),
    midtones: Input[
        Annotated[
            float,
            _range_of("midtones"), FinishOff(1.0),
            Description("The tone curve's midtones: brighter above 1, darker below"),
            Label("Midtones"),
        ]
    ] = Input(1.0),
    highlights: Input[
        Annotated[
            float,
            _range_of("highlights"), FinishOff(1.0),
            Description("The tone curve's highlights: brighter above 1, darker below"),
            Label("Highlights"),
        ]
    ] = Input(1.0),
    look: Input[
        Annotated[
            Asset,
            AssetMedia("lut"),
            Description("A look-up table file, such as a .cube, applied after the grade"),
            Label("Look"),
        ]
        | None
    ] = Input(None),
    look_strength: Input[
        Annotated[
            float,
            _range_of("look_strength"), FinishOff(0.0),
            Description("How much of the look shows: 0 is none of it, 1 all of it"),
            Label("Look strength"),
        ]
    ] = Input(1.0),
    graded: OutputPin[
        Annotated[
            Texture,
            TexturePixelFormats(PICTURE_FORMAT),
            Description("The picture graded, at its size"),
            Label("Graded"),
        ]
    ],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Grades each frame of `video` into `graded`, with the settings as they are at that frame.

    A new look builds its pass off the frame thread, and frames keep the look before it until
    then.
    """
    gpu_full = ctx.gpu_full_access
    raw = OCIO.Config.CreateRaw()
    primary = ocio_gpu.OcioGpuTransform(
        gpu_full, raw, primary_transform(), BETWEEN_PASSES_FORMAT, label="color-grade-primary"
    )
    tone = ocio_gpu.OcioGpuTransform(gpu_full, raw, tone_transform(), BETWEEN_PASSES_FORMAT, label="color-grade-tone")
    hand_on = gpu_full.create_graphics_kernel(
        color_attachment_formats=[PICTURE_FORMAT],
        vertex_source=ocio_gpu.FULL_SCREEN_TRIANGLE_SLANG,
        fragment_source=_HAND_ON_SLANG,
        samplers={"picture": {"filter": "nearest"}},
        label="color-grade-hand-on",
    )

    def build_look() -> _Look:
        chosen = look.get()
        if chosen is None:
            return _Look(None)
        path = ctx.asset_content_path(chosen.asset, chosen.from_project)
        return _Look(
            ocio_gpu.OcioGpuTransform(
                gpu_full, raw, look_transform(path), BETWEEN_PASSES_FORMAT, label="color-grade-look", with_strength=True
            )
        )

    look_pass = computed(build_look)
    between_passes = _BetweenPasses()
    output_ring = NodeOutputTextureRing(PICTURE_FORMAT, _DRAWN_AND_SAMPLED_USAGE)
    # Read only inside the frame's pass list; the next frame's list, on the engine's one queue, lands
    # the next frame only once the GPU has read this one.
    landing_ring = NodeOutputTextureRing(PICTURE_FORMAT, _SAMPLED_USAGE, depth=1)
    # The grade's pass lists whose GPU times have not arrived yet: those of its lone draws are not
    # the grade's.
    grade_batches = ocio_gpu.BatchesAwaitingTheirGpuTimes()

    def grade_one_frame(frame_ctx: RuntimeContextLimitedAccess) -> None:
        frame = video.read()
        if frame is None:
            return
        controls = GradeControls.within_range(
            exposure=exposure.get(),
            temperature=temperature.get(),
            tint=tint.get(),
            contrast=contrast.get(),
            saturation=saturation.get(),
            lift=lift.get(),
            gamma=gamma.get(),
            gain=gain.get(),
            shadows=shadows.get(),
            midtones=midtones.get(),
            highlights=highlights.get(),
            look_strength=look_strength.get(),
        )
        extent = (frame.width, frame.height)
        gpu = frame_ctx.gpu_limited_access
        passes: "list[tuple[ocio_gpu.OcioGpuTransform, float]]" = []
        if not controls.primary_is_neutral:
            set_primary_values(primary, controls)
            passes.append((primary, 1.0))
        if not controls.tone_is_neutral:
            set_tone_values(tone, controls)
            passes.append((tone, 1.0))
        chosen_look = look_pass.get().transform
        if chosen_look is not None and controls.look_strength > 0.0:
            passes.append((chosen_look, controls.look_strength))

        landed = landing_ring.next_texture_for_this_frame(gpu, frame.width, frame.height)
        picture: Any = landed
        textures = between_passes.textures(gpu, extent) if passes else []
        output = output_ring.next_texture_for_this_frame(gpu, frame.width, frame.height)
        # One submission for the frame's copy and passes: one round trip, however many.
        with gpu.pass_list() as frame_passes:
            frame_passes.copy(frame.surface_id, landed, name=LANDING_COPY)
            for index, (transform, strength) in enumerate(passes):
                target = textures[index % 2]
                arguments = transform.draw_arguments(picture, target, extent, strength)
                frame_passes.draw(transform.kernel, **arguments, name="grade")
                picture = target
            frame_passes.draw(
                hand_on, bindings={"picture": picture}, color_targets=[output], extent=extent, vertex_count=3, name="hand on"
            )
        for passes in grade_batches.gpu_times_of_each_pass_arrived_with(frame_passes):
            landing = [milliseconds for name, milliseconds in passes if name == LANDING_COPY]
            if landing:
                frame_ctx.report_timing(LANDING_COPY, sum(landing))
            frame_ctx.report_timing(
                GRADE_TIMING, sum(milliseconds for name, milliseconds in passes if name != LANDING_COPY)
            )
        graded.write(TextureToWrite.of_texture(output, frame.color), timestamp_ns=frame.timestamp_ns)

    return grade_one_frame
