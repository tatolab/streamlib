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
from typing import Annotated, Any, Literal

from tatolab.sdk import (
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
from .depth_estimation_values import (
    DEPTH_ANYTHING_IMAGE_MEAN,
    DEPTH_ANYTHING_IMAGE_STD,
    DEPTH_MODEL_BY_SIZE,
    DepthModelSize,
    model_input_side,
    nearness_of,
    within_the_frame,
)

__all__ = ["EstimateDepth"]

#: The frame format the model input kernel reads; the engine converts a frame in any other.
VIDEO_TEXTURE_FORMAT = "rgba8_unorm"

DEPTH_TEXTURE_FORMAT = "r32_float"


@dataclass(frozen=True)
class LoadedDepthModel:
    """One Depth Anything checkpoint loaded onto the accelerator torch drives."""

    model: Any
    device: Any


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
    depth_checkpoint = DEPTH_MODEL_BY_SIZE[size]
    model = AutoModelForDepthEstimation.from_pretrained(
        depth_checkpoint.repository,
        revision=depth_checkpoint.revision,
        dtype=torch.float16,
    )
    model.to(device).eval()
    log.info(
        "depth model ready",
        repository=depth_checkpoint.repository,
        license=depth_checkpoint.license,
        device=str(device),
    )
    return LoadedDepthModel(model=model, device=device)


def depth_network(model: Any) -> Callable[[Any], Any]:
    return lambda pixel_values: model(pixel_values=pixel_values).predicted_depth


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
    gpu_turn: Input[Annotated[str, Description("TAT-1166: paced, locked or unpaced"), Label("GPU turn")]] = Input("paced"),
    save_output_to: Input[Annotated[str, Description("TAT-1166: where to keep one output"), Label("Save output to")]] = Input(""),
    compiled_form: Input[Annotated[str, Description("TAT-1166: empty, a torch.compile mode, or a TensorRT engine file"), Label("Compiled form")]] = Input(""),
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
    """Hands on one depth texture for each frame it reads, each inference paced around the
    project's renders, a frame skipped while they run behind. Changing Size loads the new model
    off the frame thread, and frames keep the last model until it is ready."""
    loaded_model = computed(lambda: loaded_depth_model(size.get()))
    network = computed(lambda: compiled_form_of(compiled_form.get(), depth_network(loaded_model.get().model)))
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
    inferences = InferencePacedAroundTheRender("estimate depth")
    turn = GpuTurn("estimate depth")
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
            with each_inference_recorded("estimate depth", record_each_inference.get()):
                estimate_and_hand_on_depth(frame_ctx, frame)
            turn.record(how, frame.timestamp_ns)
        finally:
            turn.release()

    def estimate_and_hand_on_depth(frame_ctx: RuntimeContextLimitedAccess, frame: Any) -> None:
        import torch
        import torch.nn.functional as functional

        depth_model_now = loaded_model.get()
        gpu = frame_ctx.gpu_limited_access
        with gpu.resolve_surface(frame.surface_id) as frame_surface:
            model_input = model_input_kernel.get().apply_to_surface(gpu, frame_surface)
        with torch.inference_mode():
            with model_input.tensor_surface as model_input_surface:
                pixel_values = torch.from_dlpack(model_input_surface).to(
                    depth_model_now.device
                )
                # Depth Anything answers relative inverse depth: larger is nearer.
                inverse_depth = network.get()(pixel_values)[0]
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
        turn.gpu_work_done()
        nonlocal inferences_done
        inferences_done += 1
        if inferences_done == 200:
            save_once(save_output_to.get(), nearness)
        depth.write(
            TextureToWrite.of_texture(depth_texture, ColorInfo()),
            timestamp_ns=frame.timestamp_ns,
        )

    return each_frame
