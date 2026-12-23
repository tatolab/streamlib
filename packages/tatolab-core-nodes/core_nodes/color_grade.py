# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`ColorGrade`: a picture's look, graded on the GPU with OpenColorIO's grading transforms.

The grade runs in up to three passes, each an OCIO transform whose controls are live values, so
moving a control changes a value in the next frame's draw and builds no shader:

1. exposure and contrast, then lift, gamma, gain, saturation and white balance;
2. the tone curve's shadows, midtones and highlights;
3. a look-up table file as the look, mixed with the picture by its strength.

The passes are one frame program, declared once for the look chosen: a frame names its picture,
the passes it draws and their live values. The node reports the GPU's time on a frame's draws as
its `grade` timing. A pass whose controls are all neutral is not drawn, so a grade left at neutral
hands the picture on unchanged, pixel for pixel. Between passes the picture is held in 16-bit
float, so one pass's rounding does not band the next.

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
    ColorInfo,
    Description,
    FinishOff,
    FrameProgramRefused,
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
#: The timing that reports the GPU's time on a frame's draws.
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

#: The names of the two textures the engine holds for the frame's passes to draw into in turn.
BETWEEN_PASSES = ("color grade between passes 0", "color grade between passes 1")
#: The enable flag of each pass a frame may leave out.
PRIMARY_DRAWN, TONE_DRAWN, LOOK_DRAWN = "primary", "tone", "look"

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


class _Look:
    """A look-up table file's pass, or none while no look is chosen."""

    def __init__(self, transform: "ocio_gpu.OcioGpuTransform | None") -> None:
        self.transform = transform

    def close(self) -> None:
        if self.transform is not None:
            self.transform.close()


def live_values_of(transform: ocio_gpu.OcioGpuTransform, strength: float = 1.0) -> bytes:
    """The push constants `transform`'s draw takes now, mixed by `strength` where it takes one."""
    return transform.draw_arguments(None, None, (1, 1), strength)["push_constants"]


@dataclass(frozen=True)
class _PictureNamed:
    """What a graded picture is written with of the picture it was graded from."""

    timestamp_ns: int
    color: ColorInfo


@dataclass(frozen=True)
class _LookDeclared:
    """The pass of the look a program was declared for, by what a frame sets of it."""

    transform: ocio_gpu.OcioGpuTransform
    live_values: Any
    reads: Any
    draws_into: Any


@dataclass(frozen=True)
class _GradeDeclared:
    """What a declaration of the grade's program names, for a frame to set."""

    picture: Any
    between_passes: "tuple[Any, Any]"
    primary_live_values: Any
    tone_live_values: Any
    tone_reads: Any
    look: "_LookDeclared | None"
    hand_on_reads: Any

    @property
    def look_transform(self) -> "ocio_gpu.OcioGpuTransform | None":
        return self.look.transform if self.look is not None else None


class _GradeProgram:
    """The frame program that grades each picture into the next texture of `output_ring`: every
    pass the grade may draw, each reading the picture as the last pass drawn before it left it.
    A new look declares it again; a new size or setting does not."""

    def __init__(
        self,
        gpu_full: Any,
        primary: ocio_gpu.OcioGpuTransform,
        tone: ocio_gpu.OcioGpuTransform,
        hand_on: Any,
        output_ring: NodeOutputTextureRing,
    ) -> None:
        self._program = gpu_full.frame_program("color-grade")
        self._primary = primary
        self._tone = tone
        self._hand_on = hand_on
        self._output_ring = output_ring
        # `None` where the next picture declares the program.
        self._declared: "_GradeDeclared | None" = None
        # Each picture named since the one read last, itself among them, by its surface id,
        # oldest first.
        self._named: "dict[str, _PictureNamed]" = {}
        # The newest picture named, held while the program has not read it.
        self._named_and_not_read: "Texture | None" = None

    def picture_to_grade(self, newest: "Texture | None") -> "Texture | None":
        """The picture a run grades: `newest`, the one it read from its input, or where nothing
        newer arrived, the one named before that the program did not read, the GPU having yet to
        finish it or the frame having been dropped; `None` with neither."""
        if newest is not None:
            self._named_and_not_read = None
            return newest
        return self._named_and_not_read

    def grade(
        self,
        frame_ctx: RuntimeContextLimitedAccess,
        frame: Texture,
        controls: GradeControls,
        look: "ocio_gpu.OcioGpuTransform | None",
    ) -> "tuple[Any, _PictureNamed]":
        """Grade `frame` by `controls` and `look`, and answer the texture it was graded into and
        what to write it with. A `frame` of a node on another rate that the GPU still writes is
        not waited for: the picture before it is graded, and `picture_to_grade` answers `frame`
        again."""
        declared = self._declared
        if declared is None or declared.look_transform is not look:
            declared = self._declared = self._declare(look, (frame.width, frame.height))
        # Taken out first, so a slot its pool reuses is named last again.
        self._named.pop(frame.surface_id, None)
        self._named[frame.surface_id] = _PictureNamed(frame.timestamp_ns, frame.color)
        self._named_and_not_read = frame
        try:
            with self._program.frame() as this_frame:
                this_frame.set_extent(frame.width, frame.height)
                this_frame.import_frame(declared.picture, frame.surface_id)
                self._set_the_passes(this_frame, declared, controls)
        except FrameProgramRefused:
            # A program the engine invalidated is refused every frame until it is declared again.
            self._declared = None
            self._named_and_not_read = None
            raise
        except Exception:
            # Naming a picture the program cannot take again would fail every run. A frame dropped
            # at the frames-in-flight budget is no `Exception`, so its picture is named again.
            self._named_and_not_read = None
            raise
        read = this_frame.surface_id_read_by(declared.picture) or frame.surface_id
        if read == frame.surface_id:
            self._named_and_not_read = None
        for earlier in list(self._named):
            if earlier == read:
                break
            del self._named[earlier]
        for completed in this_frame.gpu_times_of_completed_ticks:
            frame_ctx.report_timing(
                GRADE_TIMING, sum(milliseconds for _, milliseconds in completed.gpu_time_of_each_pass)
            )
        return self._program.exported(self._output_ring), self._named[read]

    def _set_the_passes(self, this_frame: Any, declared: _GradeDeclared, controls: GradeControls) -> None:
        """Have `this_frame` draw the passes `controls` moves off neutral, each reading what the
        one before it drew, and hand on what the last one drew."""
        first, second = declared.between_passes
        latest = declared.picture
        this_frame.enable(PRIMARY_DRAWN, not controls.primary_is_neutral)
        if not controls.primary_is_neutral:
            set_primary_values(self._primary, controls)
            this_frame.set(declared.primary_live_values, live_values_of(self._primary))
            latest = first
        this_frame.enable(TONE_DRAWN, not controls.tone_is_neutral)
        if not controls.tone_is_neutral:
            set_tone_values(self._tone, controls)
            this_frame.set(declared.tone_live_values, live_values_of(self._tone))
            this_frame.choose(declared.tone_reads, latest)
            latest = second
        look = declared.look
        if look is not None:
            this_frame.enable(LOOK_DRAWN, controls.look_strength > 0.0)
            if controls.look_strength > 0.0:
                this_frame.set(look.live_values, live_values_of(look.transform, controls.look_strength))
                this_frame.choose(look.reads, latest)
                latest = second if latest is first else first
                this_frame.choose(look.draws_into, latest)
        this_frame.choose(declared.hand_on_reads, latest)

    def _declare(self, look: "ocio_gpu.OcioGpuTransform | None", extent: "tuple[int, int]") -> _GradeDeclared:
        """Declare the program with `look`'s pass, or with none."""
        with self._program.declare(extent=extent) as declaration:
            picture = declaration.imported("picture", "texture", PICTURE_FORMAT, _SAMPLED_USAGE)
            first, second = (
                declaration.transient_of_the_extent(name, BETWEEN_PASSES_FORMAT, _DRAWN_AND_SAMPLED_USAGE)
                for name in BETWEEN_PASSES
            )
            whole_picture = declaration.of_the_extent()

            def declare_a_pass(transform: ocio_gpu.OcioGpuTransform, flag: str, reads: Any, target: Any) -> Any:
                """Declare `transform`'s draw, run by `flag`, and answer its live values."""
                arguments = transform.draw_arguments(reads, target, whole_picture)
                live_values = declaration.per_frame_bytes(f"{flag} live values", arguments["push_constants"])
                declaration.draw(
                    transform.kernel, **{**arguments, "push_constants": live_values}, name="grade", enabled_by=flag
                )
                return live_values

            primary_live_values = declare_a_pass(self._primary, PRIMARY_DRAWN, picture, first)
            tone_reads = declaration.selector("tone reads", [picture, first])
            tone_live_values = declare_a_pass(self._tone, TONE_DRAWN, tone_reads, second)
            look_declared = None
            if look is not None:
                look_reads = declaration.selector("look reads", [picture, first, second])
                look_draws_into = declaration.selector("look draws into", [first, second])
                look_live_values = declare_a_pass(look, LOOK_DRAWN, look_reads, look_draws_into)
                look_declared = _LookDeclared(look, look_live_values, look_reads, look_draws_into)
            hand_on_reads = declaration.selector("hand on reads", [picture, first, second])
            declaration.draw(
                self._hand_on,
                bindings={"picture": hand_on_reads},
                color_targets=[declaration.export_of_the_extent(self._output_ring)],
                extent=whole_picture,
                vertex_count=3,
                name="hand on",
            )
        return _GradeDeclared(
            picture, (first, second), primary_live_values, tone_live_values, tone_reads, look_declared, hand_on_reads
        )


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
    then. A picture of a node on another rate that the GPU still writes is not waited for: the
    picture before it is graded, and written as of its own time.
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
    grade_program = _GradeProgram(
        gpu_full, primary, tone, hand_on, NodeOutputTextureRing(PICTURE_FORMAT, _DRAWN_AND_SAMPLED_USAGE)
    )

    def grade_one_frame(frame_ctx: RuntimeContextLimitedAccess) -> None:
        frame = grade_program.picture_to_grade(video.read())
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
        picture, graded_from = grade_program.grade(frame_ctx, frame, controls, look_pass.get().transform)
        graded.write(TextureToWrite.of_texture(picture, graded_from.color), timestamp_ns=graded_from.timestamp_ns)

    return grade_one_frame
