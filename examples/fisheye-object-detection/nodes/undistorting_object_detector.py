# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Rectify the lens, then detect: the order a wide-FOV perception stack runs.

Importable as `nodes.undistorting_object_detector:UndistortingObjectDetector`.
The frame stays on the GPU throughout: a compute kernel rectifies it,
`ModelInputTensorKernel` writes the detector's input tensor from it, and the
boxes are drawn back into it through its DLPack view.
"""

from __future__ import annotations

import struct
from dataclasses import dataclass
from pathlib import Path
from typing import Annotated, Callable

import torch
from tatolab.sdk import (
    Description,
    Input,
    InputPin,
    Label,
    ModelInputTensorGeometry,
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
from ultralytics import YOLO
from ultralytics.engine.results import Results

from nodes.radial_distortion_model import (
    DEFAULT_RADIAL_DISTORTION_K1,
    DEFAULT_RADIAL_DISTORTION_K2,
    FRAME_TEXTURE_FORMAT,
    RADIAL_DISTORTION_MODEL_SLANG,
    STORAGE_AND_SAMPLED_TEXTURE_USAGE,
    largest_recoverable_normalized_radius,
    workgroups_covering,
)

FISHEYE_FRAME_BINDING = "fisheye_frame"
UNDISTORTED_FRAME_BINDING = "undistorted_frame"

# The project directory, which holds `nodes/`. A node's child interpreter may
# start in any working directory, so a relative weights path resolves here.
PROJECT_DIRECTORY = Path(__file__).resolve().parent.parent

# Push constants are little-endian at the wire:
# `float k1; float k2; float largest_recoverable_radius;`.
LENS_COEFFICIENT_AND_RECOVERY_LIMIT_FORMAT = "<3f"
LENS_COEFFICIENT_AND_RECOVERY_LIMIT_SIZE = struct.calcsize(
    LENS_COEFFICIENT_AND_RECOVERY_LIMIT_FORMAT
)

# Newton converges on this polynomial in three steps for the coefficients a
# real lens has; the fourth covers the rest.
NEWTON_ITERATIONS = 4

# YOLOv8's coarsest feature stride. ultralytics takes a tensor source as already
# preprocessed and does not letterbox it, so both spatial dimensions must be
# whole multiples of this.
DETECTOR_INPUT_STRIDE = 32

DETECTION_REPORT_INTERVAL_NS = 1_000_000_000

# Cycled by class index; RGBA, the texture's own channel order.
BOX_COLOR_PALETTE_RGBA = (
    (0, 255, 128, 255),
    (255, 96, 0, 255),
    (64, 160, 255, 255),
    (255, 224, 0, 255),
    (255, 64, 192, 255),
    (160, 255, 64, 255),
)

FISHEYE_RECTIFY_SLANG = (
    RADIAL_DISTORTION_MODEL_SLANG
    + f"static const int NEWTON_ITERATIONS = {NEWTON_ITERATIONS};\n"
    + """
[[vk::binding(0, 0)]] Sampler2D fisheye_frame;
[[vk::binding(1, 0)]] [format("rgba8")] RWTexture2D<float4> undistorted_frame;

struct LensCoefficients {
    float k1;
    float k2;
    float largest_recoverable_radius;
};
[[vk::push_constant]] ConstantBuffer<LensCoefficients> lens;

[numthreads(WORKGROUP_TILE_SIZE, WORKGROUP_TILE_SIZE, 1)]
void main(uint3 invocation : SV_DispatchThreadID) {
    int2 at = int2(invocation.xy);
    int2 extent = frame_extent_of(undistorted_frame);
    if (at.x >= extent.x || at.y >= extent.y) {
        return;
    }

    float recovered_radius = normalized_radius(at, extent);

    // Nothing was carried across beyond this radius. Newton would still find a
    // root, and sampling at it paints the corners with a mirrored, stretched
    // copy of content from elsewhere in the frame.
    if (recovered_radius > lens.largest_recoverable_radius) {
        undistorted_frame[invocation.xy] = float4(0.0, 0.0, 0.0, 1.0);
        return;
    }

    // Solve radius * radial_scale(radius) = recovered_radius for the distorted
    // radius, by Newton from the recovered radius itself.
    float distorted_radius = recovered_radius;
    for (int iteration = 0; iteration < NEWTON_ITERATIONS; ++iteration) {
        float radius_squared = distorted_radius * distorted_radius;
        float residual =
            distorted_radius * radial_scale(distorted_radius, lens.k1, lens.k2)
            - recovered_radius;
        float derivative = 1.0
            + 3.0 * lens.k1 * radius_squared
            + 5.0 * lens.k2 * radius_squared * radius_squared;
        if (abs(derivative) < 1e-6) {
            break;
        }
        distorted_radius -= residual / derivative;
    }

    float2 center = frame_center(extent);
    float radius_correction =
        recovered_radius > 1e-6 ? distorted_radius / recovered_radius : 1.0;
    float2 source_texel = center + (float2(at) - center) * radius_correction;

    // The radius test asks whether a circle holds anything; the frame is a
    // rectangle. A texel straight above the center can reach past the top edge,
    // where the sampler would clamp it into a smeared band. The outermost texels
    // reach half a texel past their centers, so a radius recovered a rounding
    // away from the edge's own still reads the edge.
    float2 last_texel = float2(extent) - 1.0;
    if (any(source_texel < float2(-0.5)) || any(source_texel > last_texel + 0.5)) {
        undistorted_frame[invocation.xy] = float4(0.0, 0.0, 0.0, 1.0);
        return;
    }

    // Level 0 named: a compute stage has no derivatives to choose one by.
    float3 sampled = fisheye_frame.SampleLevel(
        texel_to_sampler_coordinates(source_texel, extent), 0.0
    ).rgb;
    undistorted_frame[invocation.xy] = float4(sampled, 1.0);
}
"""
)


@dataclass(frozen=True)
class DetectedObject:
    """One detection, its box in frame pixels from its top-left corner to its bottom-right."""

    class_index: int
    class_name: str
    confidence: float
    left: float
    top: float
    right: float
    bottom: float


def lens_coefficient_push_constants(
    radial_distortion_k1: float, radial_distortion_k2: float
) -> bytes:
    """The rectify kernel's push constants for a lens of these coefficients.

    Push constants travel with each dispatch and never persist on the kernel,
    so these are handed to every one.
    """
    return struct.pack(
        LENS_COEFFICIENT_AND_RECOVERY_LIMIT_FORMAT,
        radial_distortion_k1,
        radial_distortion_k2,
        largest_recoverable_normalized_radius(radial_distortion_k1, radial_distortion_k2),
    )


class LoadedDetector:
    """A detection model loaded onto the accelerator, and the colors its boxes are drawn in."""

    def __init__(self, detection_model_weights: str) -> None:
        weights_path = PROJECT_DIRECTORY / detection_model_weights
        # A frame's DLPack capsule imports onto the accelerator this torch
        # build drives, so the model and the box colors go there too.
        detection_device = torch.accelerator.current_accelerator(check_available=True)
        if detection_device is None:
            raise RuntimeError(
                "torch.accelerator.current_accelerator() is None: this torch "
                "build sees no usable GPU, and the detector reads the frame "
                "where the engine left it, on the GPU"
            )
        self.model = YOLO(str(weights_path))
        self.model.to(detection_device)
        self.box_colors = [
            torch.tensor(color, dtype=torch.uint8, device=detection_device)
            for color in BOX_COLOR_PALETTE_RGBA
        ]
        log.info("detector ready", detection_model_weights=str(weights_path))


@node.meta(
    description="Rectifies the fisheye frame, detects objects in it, and draws their boxes on",
)
@node(execution="reactive")
def UndistortingObjectDetector(
    *,
    radial_distortion_k1: Input[
        Annotated[float, Description("The first radial coefficient of the lens to undo."), Label("Radial distortion (k1)")]
    ] = Input(DEFAULT_RADIAL_DISTORTION_K1),
    radial_distortion_k2: Input[
        Annotated[float, Description("The second radial coefficient of the lens to undo."), Label("Radial distortion (k2)")]
    ] = Input(DEFAULT_RADIAL_DISTORTION_K2),
    detection_confidence_threshold: Input[
        Annotated[
            float,
            NumberRange(minimum=0.0, maximum=1.0),
            Description("The least confidence a detection is kept at."),
        ]
    ] = Input(0.35),
    detection_model_weights: Input[
        Annotated[
            str,
            Description(
                "An ultralytics detection checkpoint; a relative path resolves against the project "
                "directory, where a missing known checkpoint is downloaded."
            ),
        ]
    ] = Input("yolov8n.pt"),
    draws_the_boxes: Input[
        Annotated[
            bool,
            Description(
                "Whether each detection's box is drawn on the frame handed on. Off, to show the boxes "
                "some other way over the very frame they were found in."
            ),
        ]
    ] = Input(True),
    fisheye_frame_from_upstream: InputPin[
        Annotated[
            Texture, StreamDelivery("newest"), Description("Barrelled frames from the lens"), Label("Fisheye")
        ]
    ],
    annotated_frame_to_downstream: OutputPin[
        Annotated[
            Texture,
            TexturePixelFormats(FRAME_TEXTURE_FORMAT),
            Description("The rectified frames the detections were found in, with their boxes drawn on unless turned off"),
            Label("Annotated video"),
        ]
    ],
    detections_to_downstream: OutputPin[
        Annotated[
            list[DetectedObject],
            Description("The detections in the latest annotated frame, boxes in frame pixels"),
            Label("Detections"),
        ]
    ],
    ctx: RuntimeContextFullAccess,
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Fisheye frame in; the rectified frame with its boxes drawn on, and the detections, out."""

    lens_push_constants = computed(
        lambda: lens_coefficient_push_constants(
            radial_distortion_k1.get(), radial_distortion_k2.get()
        )
    )
    loaded_detector = computed(lambda: LoadedDetector(detection_model_weights.get()))
    next_detection_report_at_ns = 0

    undistorted_frame_ring = NodeOutputTextureRing(
        FRAME_TEXTURE_FORMAT, STORAGE_AND_SAMPLED_TEXTURE_USAGE
    )
    fisheye_rectify_kernel = ctx.gpu_limited_access.create_compute_kernel(
        source=FISHEYE_RECTIFY_SLANG,
        push_constant_size=LENS_COEFFICIENT_AND_RECOVERY_LIMIT_SIZE,
        bindings={
            FISHEYE_FRAME_BINDING: "sampled_texture",
            UNDISTORTED_FRAME_BINDING: "storage_image",
        },
    )
    # Padded at the right and bottom rather than resized, so a box the
    # model reports is already in frame coordinates.
    detector_input_kernel = ModelInputTensorKernel.compile(
        ctx.gpu_limited_access,
        fit="pad_bottom_right",
        pad_to_multiple_of=DETECTOR_INPUT_STRIDE,
        channel_order="rgb",
        layout="nchw",
        dtype="float32",
        scale=1.0 / 255.0,
    )
    log.info("rectifier ready")

    def detections_in(
        detector_input_batch: torch.Tensor,
        detector_input_geometry: ModelInputTensorGeometry,
    ) -> list[DetectedObject]:
        """Run the detector over the prepared input on the GPU; boxes come back in frame pixels."""
        width = detector_input_geometry.source_width
        height = detector_input_geometry.source_height
        detector = loaded_detector.get()
        (detection_result,) = detector.model.predict(
            source=detector_input_batch,
            conf=detection_confidence_threshold.get(),
            verbose=False,
        )
        assert isinstance(detection_result, Results)
        boxes = detection_result.boxes
        if boxes is None or len(boxes) == 0:
            return []

        # One host transfer of a few dozen numbers. The pixels stay on the GPU.
        corners = detector_input_geometry.boxes_to_source(boxes.xyxy).tolist()
        class_indices = torch.as_tensor(boxes.cls).to(torch.int32).tolist()
        confidences = torch.as_tensor(boxes.conf).tolist()
        return [
            DetectedObject(
                class_index=class_index,
                class_name=detector.model.names[class_index],
                confidence=round(confidence, 4),
                left=max(0.0, min(left, width - 1.0)),
                top=max(0.0, min(top, height - 1.0)),
                right=max(0.0, min(right, float(width))),
                bottom=max(0.0, min(bottom, float(height))),
            )
            for (left, top, right, bottom), class_index, confidence in zip(
                corners, class_indices, confidences
            )
        ]

    def draw_boxes_into(rectified_frame: torch.Tensor, detections: list[DetectedObject]) -> None:
        """Outline each detection in the frame itself, on the GPU, four slice assignments an edge."""
        height, _, _ = rectified_frame.shape
        # Scaled with the frame, with a floor so an edge stays visible at small
        # capture sizes.
        edge = max(2, height // 240)
        for detection in detections:
            left, top = round(detection.left), round(detection.top)
            right, bottom = round(detection.right), round(detection.bottom)
            if right - left < edge or bottom - top < edge:
                continue
            box_colors = loaded_detector.get().box_colors
            color = box_colors[detection.class_index % len(box_colors)]
            rectified_frame[top : top + edge, left:right] = color
            rectified_frame[bottom - edge : bottom, left:right] = color
            rectified_frame[top:bottom, left : left + edge] = color
            rectified_frame[top:bottom, right - edge : right] = color

    def report_detections(monotonic_now_ns: int, detections: list[DetectedObject]) -> None:
        """Log a summary of the detections, at most once a second."""
        nonlocal next_detection_report_at_ns
        if monotonic_now_ns < next_detection_report_at_ns:
            return
        next_detection_report_at_ns = (
            monotonic_now_ns + DETECTION_REPORT_INTERVAL_NS
        )
        log.info(
            "detections on the rectified frame",
            detection_count=len(detections),
            class_names=sorted({detection.class_name for detection in detections}),
        )

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        frame = fisheye_frame_from_upstream.read()
        if frame is None:
            return

        undistorted_frame_texture = (
            undistorted_frame_ring.next_texture_for_this_frame(
                ctx.gpu_limited_access, frame.width, frame.height
            )
        )
        # The lens published a kernel's texture-backed output, so its surface
        # id binds straight into this dispatch with no landing copy.
        fisheye_rectify_kernel.dispatch(
            bindings={
                FISHEYE_FRAME_BINDING: frame.surface_id,
                UNDISTORTED_FRAME_BINDING: undistorted_frame_texture,
            },
            group_count=(
                workgroups_covering(frame.width),
                workgroups_covering(frame.height),
                1,
            ),
            push_constants=lens_push_constants.get(),
        )

        detector_model_input = detector_input_kernel.apply_to_surface(
            ctx.gpu_limited_access, undistorted_frame_texture
        )
        with detector_model_input.tensor_surface as detector_input_tensor_surface:
            detections = detections_in(
                torch.from_dlpack(detector_input_tensor_surface),
                detector_model_input.geometry,
            )

        if draws_the_boxes.get():
            with undistorted_frame_texture.as_device_tensor() as rectified_pixels:
                draw_boxes_into(torch.from_dlpack(rectified_pixels), detections)

        report_detections(ctx.time, detections)
        # Both stamped with the capture's timestamp: downstream orders by it, and draws the
        # detections on the frame they were found in.
        annotated_frame_to_downstream.write(
            TextureToWrite.of_texture(undistorted_frame_texture, frame.color),
            timestamp_ns=frame.timestamp_ns,
        )
        detections_to_downstream.write(detections, timestamp_ns=frame.timestamp_ns)

    return each_frame
