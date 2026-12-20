# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`OpticalFlow`: RAFT on each frame and the frame before it, handing on how far each pixel
moved as a two-channel texture.

The frame stays on the GPU throughout: `ModelInputTensorKernel` writes RAFT's input tensor from
it, the node keeps a copy of that tensor on the GPU for the next frame, torch runs RAFT on the
two, and the motion is written into the output texture through its device-tensor view.
"""

from __future__ import annotations

from collections.abc import Callable
from dataclasses import dataclass
from typing import Annotated, Any

from tatolab.sdk import (
    ColorInfo,
    Description,
    InputPin,
    Label,
    ModelInputTensorKernel,
    NodeOutputTextureRing,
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

from .inference_paced_around_the_render import InferencePacedAroundTheRender
from .optical_flow_values import (
    OPTICAL_FLOW_MODEL_INPUT_HEIGHT,
    OPTICAL_FLOW_MODEL_INPUT_WIDTH,
    OPTICAL_FLOW_MODEL_PIXEL_MEAN,
    OPTICAL_FLOW_MODEL_PIXEL_STD,
    RAFT_FLOW_UPDATES,
    motion_at_frame_size,
)

__all__ = ["OpticalFlow"]

#: The frame format the model input kernel reads; the engine converts a frame in any other.
VIDEO_TEXTURE_FORMAT = "rgba8_unorm"

MOTION_TEXTURE_FORMAT = "rg16_float"


@dataclass(frozen=True)
class LoadedFlowModel:
    """RAFT loaded onto the accelerator torch drives."""

    model: Any
    device: Any


def loaded_flow_model() -> LoadedFlowModel:
    """torchvision's RAFT Small, trained on FlyingChairs then FlyingThings3D, on the accelerator
    a frame's DLPack capsule imports onto. torchvision checks the weights' hash as it loads
    them."""
    import torch
    from torchvision.models.optical_flow import Raft_Small_Weights, raft_small

    device = torch.accelerator.current_accelerator(check_available=True)
    if device is None:
        raise RuntimeError(
            "torch sees no usable GPU, and Optical flow reads the frame where the engine left "
            "it, on the GPU"
        )
    weights = Raft_Small_Weights.C_T_V2
    model = raft_small(weights=weights, progress=False)
    model.to(device).eval()
    log.info("optical flow model ready", weights=weights.url, device=str(device))
    return LoadedFlowModel(model=model, device=device)


def flow_model_input_kernel(ctx: RuntimeContextFullAccess) -> ModelInputTensorKernel:
    """The kernel that stretches a frame to RAFT's input, normalized to -1 to 1."""
    return ModelInputTensorKernel.compile(
        ctx.gpu_limited_access,
        width=OPTICAL_FLOW_MODEL_INPUT_WIDTH,
        height=OPTICAL_FLOW_MODEL_INPUT_HEIGHT,
        fit="stretch",
        channel_order="rgb",
        layout="nchw",
        dtype="float32",
        scale=1.0 / 255.0,
        mean=OPTICAL_FLOW_MODEL_PIXEL_MEAN,
        std=OPTICAL_FLOW_MODEL_PIXEL_STD,
    )


@node.meta(
    category="Effects/AI",
    description="Find how far each pixel moved since the frame before with RAFT, as a "
    "two-channel motion texture.",
)
@node(execution="reactive")
def OpticalFlow(
    *,
    video: InputPin[
        Annotated[
            Texture,
            TexturePixelFormats(VIDEO_TEXTURE_FORMAT),
            StreamDelivery("newest"),
            Description("Frames to find the motion in"),
            Label("Video"),
        ]
    ],
    motion: OutputPin[
        Annotated[
            Texture,
            TexturePixelFormats(MOTION_TEXTURE_FORMAT),
            # A literal, as the catalog reads each description out of the source.
            Description(
                "How far each pixel moved since the frame the node read before, in pixels, at "
                "the frame's size: red is the distance right and green the distance down, each "
                "negative the other way"
            ),
            Label("Motion"),
        ]
    ],
    ctx: RuntimeContextFullAccess,
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Hands on one motion texture for each frame it reads, measured against the frame read
    before it, each inference paced around the project's renders, a frame skipped while they run
    behind, its motion not measured but the next measured from it; the first frame shows no
    motion."""
    loaded_model = computed(loaded_flow_model)
    model_input_kernel = flow_model_input_kernel(ctx)
    motion_textures = NodeOutputTextureRing(
        MOTION_TEXTURE_FORMAT, ["storage_binding", "texture_binding"]
    )
    # RAFT's input for the frame read before this one, kept on the GPU.
    previous_pixels: list[Any] = []
    inferences = InferencePacedAroundTheRender("optical flow")

    def each_frame(frame_ctx: RuntimeContextLimitedAccess) -> None:
        frame = video.read()
        if frame is None:
            return
        runs_on_the_frame = inferences.wait_for_the_turn_of_an_inference(frame_ctx, False)
        import torch

        flow_model_now = loaded_model.get()
        gpu = frame_ctx.gpu_limited_access
        with gpu.resolve_surface(frame.surface_id) as frame_surface:
            model_input = model_input_kernel.apply_to_surface(gpu, frame_surface)
        with torch.inference_mode():
            with model_input.tensor_surface as model_input_surface:
                # A copy, as the kernel's tensor is written again for a later frame.
                pixels = (
                    torch.from_dlpack(model_input_surface)
                    .to(flow_model_now.device)
                    .clone()
                )
            if not runs_on_the_frame:
                # A frame skipped is still the frame the next motion is measured from.
                previous_pixels[:] = [pixels]
                return
            if previous_pixels:
                flow = flow_model_now.model(
                    previous_pixels[0], pixels, num_flow_updates=RAFT_FLOW_UPDATES
                )[-1]
                moved = motion_at_frame_size(flow, frame.width, frame.height)
            else:
                moved = torch.zeros(
                    (frame.height, frame.width, 2), device=flow_model_now.device
                )
            previous_pixels[:] = [pixels]
            motion_texture = motion_textures.next_texture_for_this_frame(
                gpu, frame.width, frame.height
            )
            with motion_texture.as_device_tensor() as motion_pixels:
                motion_view = torch.from_dlpack(motion_pixels)
                motion_view.copy_(moved.to(torch.float16).reshape(motion_view.shape))
        motion.write(
            TextureToWrite.of_texture(motion_texture, ColorInfo()),
            timestamp_ns=frame.timestamp_ns,
        )

    return each_frame
