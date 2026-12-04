# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`EstimateDepth`: Depth Anything on each frame, handing on how near each pixel is as a
one-channel texture.

The frame stays on the GPU throughout: `ModelInputTensorKernel` writes the model's input
tensor from it, torch runs the model on that tensor, and the depth is written into the output
texture through its device-tensor view.
"""

from __future__ import annotations

from collections.abc import Callable
from dataclasses import dataclass
from typing import Annotated, Any

from tatolab.stream import (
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

from .depth_estimation_values import (
    DEFAULT_MODEL_INPUT_SIZE,
    DEPTH_ANYTHING_IMAGE_MEAN,
    DEPTH_ANYTHING_IMAGE_STD,
    DEPTH_MODEL_BY_SIZE,
    DepthModelSize,
    model_input_extent,
)

__all__ = ["EstimateDepth"]

#: The frame format the model input kernel reads; the engine converts a frame in any other.
VIDEO_TEXTURE_FORMAT = "rgba8_unorm"

DEPTH_TEXTURE_FORMAT = "r32_float"

# The least spread of the model's answer over a frame that is stretched to 0 to 1; a flatter
# answer, such as a blank frame's, is all far.
_LEAST_DEPTH_SPREAD = 1e-6


@dataclass(frozen=True)
class LoadedDepthModel:
    """One Depth Anything checkpoint loaded onto the accelerator torch drives."""

    model: Any
    device: Any
    dtype: Any


def loaded_depth_model(size: DepthModelSize) -> LoadedDepthModel:
    """The checkpoint behind `size`, at its pinned revision, on the accelerator a frame's DLPack
    capsule imports onto, in half precision."""
    import torch
    from transformers import AutoModelForDepthEstimation

    device = torch.accelerator.current_accelerator(check_available=True)
    if device is None:
        raise RuntimeError(
            "torch sees no usable GPU, and Estimate depth reads the frame where the engine "
            "left it, on the GPU"
        )
    depth_model = DEPTH_MODEL_BY_SIZE[size]
    model = AutoModelForDepthEstimation.from_pretrained(
        depth_model.repository,
        revision=depth_model.revision,
        torch_dtype=torch.float16,
    )
    model.to(device).eval()
    log.info(
        "depth model ready",
        repository=depth_model.repository,
        licence=depth_model.licence,
        device=str(device),
    )
    return LoadedDepthModel(model=model, device=device, dtype=torch.float16)


@node.meta(
    category="AI",
    description="Estimate how near each pixel of each frame is with Depth Anything, as a "
    "one-channel depth texture.",
)
@node(execution="reactive")
def EstimateDepth(
    *,
    video: InputPin[
        Annotated[
            Texture,
            TexturePixelFormats(VIDEO_TEXTURE_FORMAT),
            StreamDelivery("newest"),
            Description("Frames to estimate depth in"),
            Label("Video"),
        ]
    ],
    size: Input[
        Annotated[
            DepthModelSize,
            Description(
                "Which Depth Anything V2 model runs: Small is the fastest, Large the finest. "
                "Small is Apache 2.0; Base and Large are for non-commercial use only "
                "(CC BY-NC 4.0)."
            ),
            Label("Size"),
        ]
    ] = Input("small"),
    model_input_size: Input[
        Annotated[
            int,
            NumberRange(minimum=140, maximum=1036),
            Description(
                "The shorter side, in pixels, each frame is resized to before the model reads "
                "it: larger is finer and slower."
            ),
            Label("Input size"),
        ]
    ] = Input(DEFAULT_MODEL_INPUT_SIZE),
    depth: OutputPin[
        Annotated[
            Texture,
            TexturePixelFormats(DEPTH_TEXTURE_FORMAT),
            Description(
                "How near each pixel is, at the frame's size: 1 at the nearest point of the "
                "frame and 0 at the farthest"
            ),
            Label("Depth"),
        ]
    ],
    ctx: RuntimeContextFullAccess,
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Hands on one depth texture for each frame it reads. Changing Size loads the new model off
    the frame thread, and frames keep the last model until it is ready."""
    loaded_model = computed(lambda: loaded_depth_model(size.get()))
    depth_textures = NodeOutputTextureRing(
        DEPTH_TEXTURE_FORMAT, ["storage_binding", "texture_binding"]
    )
    # One kernel per model input extent, which follows the input size and the frame's aspect.
    model_input_kernels: dict[tuple[int, int], ModelInputTensorKernel] = {}

    def model_input_kernel_for(
        frame_ctx: RuntimeContextLimitedAccess, frame_width: int, frame_height: int
    ) -> ModelInputTensorKernel:
        extent = model_input_extent(model_input_size.get(), frame_width, frame_height)
        kernel = model_input_kernels.get(extent)
        if kernel is None:
            model_width, model_height = extent
            kernel = ModelInputTensorKernel.compile(
                frame_ctx.gpu_limited_access,
                width=model_width,
                height=model_height,
                fit="stretch",
                channel_order="rgb",
                layout="nchw",
                dtype="float32",
                scale=1.0 / 255.0,
                mean=DEPTH_ANYTHING_IMAGE_MEAN,
                std=DEPTH_ANYTHING_IMAGE_STD,
            )
            model_input_kernels.clear()
            model_input_kernels[extent] = kernel
        return kernel

    def each_frame(frame_ctx: RuntimeContextLimitedAccess) -> None:
        frame = video.read()
        if frame is None:
            return
        import torch
        import torch.nn.functional as functional

        depth_model = loaded_model.get()
        gpu = frame_ctx.gpu_limited_access
        model_input_kernel = model_input_kernel_for(
            frame_ctx, frame.width, frame.height
        )
        with gpu.resolve_surface(frame.surface_id) as frame_surface:
            model_input = model_input_kernel.apply_to_surface(gpu, frame_surface)
        with torch.inference_mode():
            with model_input.tensor_surface as model_input_surface:
                pixel_values = torch.from_dlpack(model_input_surface).to(
                    depth_model.device, depth_model.dtype
                )
                # Depth Anything answers relative inverse depth: larger is nearer.
                inverse_depth = depth_model.model(
                    pixel_values=pixel_values
                ).predicted_depth
            inverse_depth = functional.interpolate(
                inverse_depth[:, None].float(),
                size=(frame.height, frame.width),
                mode="bilinear",
                align_corners=False,
            )[0, 0]
            nearest, farthest = inverse_depth.amax(), inverse_depth.amin()
            nearness = (inverse_depth - farthest) / (nearest - farthest).clamp_min(
                _LEAST_DEPTH_SPREAD
            )
            depth_texture = depth_textures.next_texture_for_this_frame(
                gpu, frame.width, frame.height
            )
            with depth_texture.as_device_tensor() as depth_pixels:
                depth_view = torch.from_dlpack(depth_pixels)
                depth_view.copy_(nearness.reshape(depth_view.shape))
        depth.write(
            TextureToWrite.of_texture(depth_texture, ColorInfo()),
            timestamp_ns=frame.timestamp_ns,
        )

    return each_frame
