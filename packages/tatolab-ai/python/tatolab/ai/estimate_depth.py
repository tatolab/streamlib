# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`EstimateDepth`: Depth Anything on each frame, handing on how near each pixel is as a
one-channel texture.

The frame stays on the GPU throughout: `ModelInputTensorKernel` writes the model's input
tensor from it, the model runs on that tensor, in PyTorch until its compiled form is ready, and
the depth is written into the output texture through its device-tensor view.
"""

from __future__ import annotations

from collections.abc import Callable
from functools import partial
from typing import TYPE_CHECKING, Annotated, Any, Literal

from tatolab.sdk import (
    ColorInfo,
    CompiledModel,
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
    compiled_model,
    computed,
    log,
    node,
    performance,
)

from .each_inference_recorded import RECORD_EACH_INFERENCE_DESCRIPTION, each_inference_recorded
from .gpu_a_model_runs_on import gpu_a_model_runs_on
from .depth_estimation_values import (
    DEPTH_ANYTHING_IMAGE_MEAN,
    DEPTH_ANYTHING_IMAGE_STD,
    DEPTH_MODEL_BY_SIZE,
    DepthModelSize,
    model_input_side,
    nearness_of,
    within_the_frame,
)

if TYPE_CHECKING:
    from .depth_anything_network import DepthAnythingNetwork

__all__ = ["EstimateDepth"]

#: The frame format the model input kernel reads; the engine converts a frame in any other.
VIDEO_TEXTURE_FORMAT = "rgba8_unorm"

DEPTH_TEXTURE_FORMAT = "r32_float"


def loaded_depth_model(size: DepthModelSize) -> DepthAnythingNetwork:
    """The checkpoint behind `size`, at its pinned revision, on the accelerator a frame's DLPack
    capsule imports onto, in half precision."""
    depth_checkpoint = DEPTH_MODEL_BY_SIZE[size]
    with performance.timed_block(f"load: Depth Anything {size}"):
        import torch
        from transformers import AutoModelForDepthEstimation

        from .depth_anything_network import DepthAnythingNetwork

        device = gpu_a_model_runs_on("Estimate depth")
        model = AutoModelForDepthEstimation.from_pretrained(
            depth_checkpoint.repository,
            revision=depth_checkpoint.revision,
            dtype=torch.float16,
        )
        network = DepthAnythingNetwork(model).to(device).eval()
    log.info(
        "depth model ready",
        repository=depth_checkpoint.repository,
        license=depth_checkpoint.license,
        device=str(device),
    )
    return network


def model_input_kernel_of_side(
    ctx: RuntimeContextFullAccess, side: int
) -> ModelInputTensorKernel:
    """The kernel that fits a frame, its aspect kept, into the model's `side` x `side` input in
    half precision, normalized as Depth Anything was trained."""
    return ModelInputTensorKernel.compile(
        ctx.gpu_limited_access,
        width=side,
        height=side,
        fit="letterbox",
        channel_order="rgb",
        layout="nchw",
        dtype="float16",
        scale=1.0 / 255.0,
        mean=DEPTH_ANYTHING_IMAGE_MEAN,
        std=DEPTH_ANYTHING_IMAGE_STD,
    )


@node.meta(
    category="Effects/AI",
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
            # Written out, as the catalog reads each choice out of the source.
            Literal["small", "base", "large"],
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
                "The side, in pixels, of the square each frame is fitted into, its aspect "
                "kept, before the model reads it: larger is finer and slower."
            ),
            Label("Input size"),
        ]
    ] = Input(518),
    record_each_inference: Input[
        Annotated[
            bool,
            Description(RECORD_EACH_INFERENCE_DESCRIPTION),
            Label("Record each inference"),
        ]
    ] = Input(False),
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
    loaded_network = computed(lambda: loaded_depth_model(size.get()))

    def depth_network_for_the_input_size() -> CompiledModel:
        import torch

        side = model_input_side(model_input_size.get())
        network = loaded_network.get()
        weight = next(network.parameters())
        return compiled_model(
            ctx,
            network,
            (torch.zeros((1, 3, side, side), dtype=weight.dtype, device=weight.device),),
            name=f"Depth Anything {size.get()} at {side} x {side}",
            name_in_recordings=f"Depth Anything {size.get()}",
            made_by=partial(loaded_depth_model, size.get()),
        )

    depth_network = computed(depth_network_for_the_input_size)
    depth_textures = NodeOutputTextureRing(
        DEPTH_TEXTURE_FORMAT, ["storage_binding", "texture_binding"]
    )
    # A kernel is created off the frame thread, so its extent follows only the input size: every
    # frame is letterboxed into one square. A kernel holds its own GPU pools until the node
    # stops, so each side is compiled once and kept: at most one kernel per side Input size
    # reaches.
    model_input_kernel_by_side: dict[int, ModelInputTensorKernel] = {}

    def model_input_kernel_for_the_input_size() -> ModelInputTensorKernel:
        side = model_input_side(model_input_size.get())
        if side not in model_input_kernel_by_side:
            model_input_kernel_by_side[side] = model_input_kernel_of_side(ctx, side)
        return model_input_kernel_by_side[side]

    model_input_kernel = computed(model_input_kernel_for_the_input_size)

    def each_frame(frame_ctx: RuntimeContextLimitedAccess) -> None:
        frame = video.read()
        if frame is None:
            return
        with each_inference_recorded("estimate depth", record_each_inference.get()):
            estimate_and_hand_on_depth(frame_ctx, frame)

    @performance.timed_block("estimate depth")
    def estimate_and_hand_on_depth(frame_ctx: RuntimeContextLimitedAccess, frame: Any) -> None:
        import torch
        import torch.nn.functional as functional

        gpu = frame_ctx.gpu_limited_access
        with gpu.resolve_surface(frame.surface_id) as frame_surface:
            model_input = model_input_kernel.get().apply_to_surface(gpu, frame_surface)
        with torch.inference_mode():
            with model_input.tensor_surface as model_input_surface:
                pixel_values = torch.from_dlpack(model_input_surface)
                # Depth Anything answers relative inverse depth: larger is nearer.
                inverse_depth = depth_network.get()(pixel_values)[0]
            framed_inverse_depth = within_the_frame(inverse_depth, model_input.geometry)
            inverse_depth_at_frame_size = functional.interpolate(
                framed_inverse_depth[None, None].float(),
                size=(frame.height, frame.width),
                mode="bilinear",
                align_corners=False,
            )[0, 0]
            nearness = nearness_of(inverse_depth_at_frame_size)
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
