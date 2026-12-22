# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`SegmentBodyParts`: MediaPipe's multi-class selfie segmenter on each frame, handing on a mask
for the person, the hair, the skin and the clothes, each a one-channel texture.

The frame stays on the GPU throughout: `ModelInputTensorKernel` writes the segmenter's input
tensor from it, the segmenter's TFLite graph runs in torch on that tensor, and each mask is
written into its output texture through the texture's device-tensor view.
"""

from __future__ import annotations

from collections.abc import Callable
from typing import Annotated, Any

from tatolab.sdk import (
    FormerlyNamed,
    ColorInfo,
    Description,
    Input,
    InputPin,
    Label,
    ModelInputTensorKernel,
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
    log,
    node,
)

from .each_inference_recorded import RECORD_EACH_INFERENCE_DESCRIPTION, each_inference_recorded
from .inference_paced_around_the_render import InferencePacedAroundTheRender
from .tat_1166_compiled import compiled_form_of
from .tat_1166_gpu_turn import GpuTurn, save_once
from .background_seen import BackgroundSeen
from .body_part_values import (
    BODY_PARTS_MODEL_INPUT_SIDE,
    BODY_PARTS_MODEL_PIXEL_MEAN,
    BODY_PARTS_MODEL_PIXEL_STD,
    BodyPartClass,
)
from .mediapipe_model_file import BODY_PARTS_SEGMENTER_MODEL, mediapipe_model_file
from .person_regions import body_part_masks_kept_at
from .tflite_graph_in_torch import TfliteGraphInTorch

__all__ = ["SegmentBodyParts"]

#: The frame format the model input kernel reads; the engine converts a frame in any other.
VIDEO_TEXTURE_FORMAT = "rgba8_unorm"

MASK_TEXTURE_FORMAT = "r8_unorm"


def loaded_body_parts_segmenter() -> TfliteGraphInTorch:
    """The segmenter's graph, its weights on the accelerator a frame's DLPack capsule imports
    onto."""
    import torch

    device = torch.accelerator.current_accelerator(check_available=True)
    if device is None:
        raise RuntimeError(
            "torch sees no usable GPU, and Segment body parts reads the frame where the engine "
            "left it, on the GPU"
        )
    segmenter = TfliteGraphInTorch(
        mediapipe_model_file(BODY_PARTS_SEGMENTER_MODEL), device, torch.float32
    )
    log.info(
        "body parts segmenter ready",
        model=BODY_PARTS_SEGMENTER_MODEL.url,
        device=str(device),
    )
    return segmenter


def body_parts_model_input_kernel(
    ctx: RuntimeContextFullAccess,
) -> ModelInputTensorKernel:
    """The kernel that stretches a frame to the segmenter's square input, as MediaPipe's own
    segmenter does, normalized to -1 to 1."""
    return ModelInputTensorKernel.compile(
        ctx.gpu_limited_access,
        width=BODY_PARTS_MODEL_INPUT_SIDE,
        height=BODY_PARTS_MODEL_INPUT_SIDE,
        fit="stretch",
        channel_order="rgb",
        layout="nhwc",
        dtype="float32",
        scale=1.0 / 255.0,
        mean=BODY_PARTS_MODEL_PIXEL_MEAN,
        std=BODY_PARTS_MODEL_PIXEL_STD,
    )


@node.meta(
    category="Effects/AI",
    description="Find the person in each frame with MediaPipe's multi-class selfie segmenter, "
    "as a mask each for the person, the hair, the skin and the clothes. With "
    "`smallest_region_kept_share` above 0, a region of the person much smaller than the largest "
    "and apart from it, such as a patch of wall the person's shadow darkens, is cut out of every "
    "mask. With `background_color_tolerance` above 0, a pixel the segmenter is less than sure "
    "of that shows the color a still camera saw there as background is cut out too.",
)
@node(execution="reactive")
def SegmentBodyParts(
    *,
    video: InputPin[
        Annotated[
            Texture,
            TexturePixelFormats(VIDEO_TEXTURE_FORMAT),
            StreamDelivery("newest"),
            Description("Frames to find the person in"),
            Label("Video"),
        ]
    ],
    smallest_region_kept_share: Input[
        Annotated[
            float,
            NumberRange(minimum=0.0, maximum=1.0),
            Description(
                "The smallest share of the largest region of the person, by area, that a region "
                "apart from it keeps: a smaller one, such as a patch of wall the person's shadow "
                "darkens, is cut out of every mask. 0 keeps every region; 0.2 suits one person "
                "in front of the camera."
            ),
            Label("Smallest region kept"),
        ]
    ] = Input(0.0),
    background_color_tolerance: Input[
        Annotated[
            float,
            NumberRange(minimum=0.0, maximum=1.0),
            Description(
                "How near, as a distance between RGB colors from 0 to 1, a pixel's color must "
                "be to the background a still camera saw there before for a pixel the segmenter "
                "is less than sure of to be taken back as background, such as a patch of wall it "
                "takes for clothes beside the person. 0 takes none; 0.06 suits a still camera."
            ),
            Label("Background color tolerance"),
            FormerlyNamed("background_colour_tolerance"),
        ]
    ] = Input(0.0),
    record_each_inference: Input[
        Annotated[
            bool,
            Description(RECORD_EACH_INFERENCE_DESCRIPTION),
            Label("Record each inference"),
        ]
    ] = Input(False),
    gpu_turn: Input[Annotated[str, Description("TAT-1166: paced, locked or unpaced"), Label("GPU turn")]] = Input("paced"),
    save_output_to: Input[Annotated[str, Description("TAT-1166: where to keep one output"), Label("Save output to")]] = Input(""),
    compiled_form: Input[Annotated[str, Description("TAT-1166: empty, a torch.compile mode, or a TensorRT engine file"), Label("Compiled form")]] = Input(""),
    person: OutputPin[
        Annotated[
            Texture,
            TexturePixelFormats(MASK_TEXTURE_FORMAT),
            # A literal, as the catalog reads each description out of the source.
            Description(
                "White on the person, hair, clothes and accessories included, and black on the "
                "background, at the frame's size"
            ),
            Label("Person"),
        ]
    ],
    hair: OutputPin[
        Annotated[
            Texture,
            TexturePixelFormats(MASK_TEXTURE_FORMAT),
            Description("White on the hair and black elsewhere, at the frame's size"),
            Label("Hair"),
        ]
    ],
    skin: OutputPin[
        Annotated[
            Texture,
            TexturePixelFormats(MASK_TEXTURE_FORMAT),
            Description(
                "White on the skin of the face and the body and black elsewhere, at the frame's "
                "size"
            ),
            Label("Skin"),
        ]
    ],
    clothes: OutputPin[
        Annotated[
            Texture,
            TexturePixelFormats(MASK_TEXTURE_FORMAT),
            Description(
                "White on the clothes and black elsewhere, at the frame's size"
            ),
            Label("Clothes"),
        ]
    ],
    ctx: RuntimeContextFullAccess,
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Hands on the four masks for each frame it reads, each soft at the part's edge, each
    inference paced around the project's renders, a frame skipped while they run behind."""
    segmenter = computed(lambda: compiled_form_of(compiled_form.get(), loaded_body_parts_segmenter()))
    model_input_kernel = body_parts_model_input_kernel(ctx)
    mask_outputs = (person, hair, skin, clothes)
    mask_texture_rings = [
        NodeOutputTextureRing(
            MASK_TEXTURE_FORMAT, ["storage_binding", "texture_binding"]
        )
        for _ in mask_outputs
    ]
    background_seen = BackgroundSeen()
    # The model input's standard deviation and mean, made on its device once.
    color_scaling: dict[Any, tuple[Any, Any]] = {}

    def model_input_scaling(device: Any) -> tuple[Any, Any]:
        import torch

        if device not in color_scaling:
            color_scaling[device] = (
                torch.tensor(BODY_PARTS_MODEL_PIXEL_STD, device=device),
                torch.tensor(BODY_PARTS_MODEL_PIXEL_MEAN, device=device),
            )
        return color_scaling[device]

    inferences = InferencePacedAroundTheRender("segment body parts")
    turn = GpuTurn("segment body parts")
    inferences_done = 0

    def each_frame(frame_ctx: RuntimeContextLimitedAccess) -> None:
        frame = video.read()
        if frame is None:
            return
        how = gpu_turn.get()
        turn.ask(how)
        try:
            if how != "unpaced" and not inferences.wait_for_the_turn_of_an_inference(
                frame_ctx, record_each_inference.get()
            ):
                return
            turn.begin()
            with each_inference_recorded("segment body parts", record_each_inference.get()):
                segment_and_hand_on_the_masks(frame_ctx, frame)
            turn.record(how, frame.timestamp_ns)
        finally:
            turn.release()

    def segment_and_hand_on_the_masks(frame_ctx: RuntimeContextLimitedAccess, frame: Any) -> None:
        import torch

        segmenter_now = segmenter.get()
        gpu = frame_ctx.gpu_limited_access
        with gpu.resolve_surface(frame.surface_id) as frame_surface:
            model_input = model_input_kernel.apply_to_surface(gpu, frame_surface)
        mask_textures: list[tuple[Any, Any]] = []
        with torch.inference_mode():
            with model_input.tensor_surface as model_input_surface:
                pixels = torch.from_dlpack(model_input_surface)
                # The segmenter answers each class's score, NHWC; a softmax makes them how
                # likely each pixel is to be each class.
                likelihoods = torch.softmax(segmenter_now(pixels), dim=-1)
                tolerance = background_color_tolerance.get()
                # Off, it neither remembers nor takes anything back, so it costs nothing.
                background_shown = None
                if tolerance > 0.0:
                    # Each pixel's color as the segmenter saw it, from 0 to 1.
                    std, mean = model_input_scaling(pixels.device)
                    color = pixels[0] * std + mean
                    background_shown = background_seen.background_shown_in(
                        1.0 - likelihoods[0, :, :, BodyPartClass.BACKGROUND], color, tolerance
                    )
            masks = body_part_masks_kept_at(
                likelihoods,
                smallest_region_kept_share.get(),
                frame.height,
                frame.width,
                background_shown,
            )
            for mask_output, mask_texture_ring, mask in zip(
                mask_outputs,
                mask_texture_rings,
                (masks.person, masks.hair, masks.skin, masks.clothes),
                strict=True,
            ):
                mask_texture = mask_texture_ring.next_texture_for_this_frame(
                    gpu, frame.width, frame.height
                )
                with mask_texture.as_device_tensor() as mask_pixels:
                    mask_view = torch.from_dlpack(mask_pixels)
                    mask_view.copy_(
                        (mask.clamp(0.0, 1.0) * 255.0)
                        .round()
                        .to(torch.uint8)
                        .reshape(mask_view.shape)
                    )
                mask_textures.append((mask_output, mask_texture))
        turn.gpu_work_done()
        nonlocal inferences_done
        inferences_done += 1
        if inferences_done == 200:
            save_once(save_output_to.get(), masks.person)
        for mask_output, mask_texture in mask_textures:
            mask_output.write(
                TextureToWrite.of_texture(mask_texture, ColorInfo()),
                timestamp_ns=frame.timestamp_ns,
            )

    return each_frame
