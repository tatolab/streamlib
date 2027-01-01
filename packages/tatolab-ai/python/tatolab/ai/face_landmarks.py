# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`FaceLandmarks`: MediaPipe's Face Landmarker on each frame, handing on the face's points as a
GPU tensor, its blendshapes as a bundle and the head as a Transform.

The points tensor is a storage buffer a draw binds by name, so a face mesh takes its vertex
positions from the current points each frame. Face Landmarker answers on the CPU, so each frame's
points are written into a one-channel texture and one compute dispatch copies them into the
tensor the node publishes.
"""

from __future__ import annotations

from collections.abc import Callable
from typing import Annotated, Any

import numpy
from tatolab.sdk import (
    Description,
    InputPin,
    Label,
    NodeOutputTextureRing,
    OutputPin,
    PinMeaning,
    RuntimeContextFullAccess,
    RuntimeContextLimitedAccess,
    StreamDelivery,
    Tensor,
    Texture,
    TexturePixelFormats,
    Transform,
    computed,
    log,
    node,
    performance,
)

from .face_landmark_values import (
    FACE_POINT_COUNT,
    FACE_POINT_VALUES_PER_POINT,
    Blendshapes,
    blendshapes_of,
    face_point_rows_of,
    head_transform_of,
    next_detection_ms,
)
from .mediapipe_model_file import FACE_LANDMARKER_MODEL, mediapipe_model_file

__all__ = ["FaceLandmarks"]

#: The name the points tensor's one attribute goes by.
FACE_POINTS_TENSOR_NAME = "points"

#: The frame format Face Landmarker reads as it is, alpha and all, so no CPU copy reorders its
#: channels; the engine converts a frame in any other on the GPU.
VIDEO_TEXTURE_FORMAT = "rgba8_unorm"

_FACE_POINT_VALUE_COUNT = FACE_POINT_COUNT * FACE_POINT_VALUES_PER_POINT
_POINTS_COPY_WORKGROUP_SIZE = 64
_POINTS_COPY_POOL_KEY = "face_points"
_POINTS_COPY_POOL_DEPTH = 3

# Each texel of the `[FACE_POINT_COUNT, 3]` texture is one value; the tensor holds them row by
# row, so value `i` is the texel at column `i % 3` of row `i / 3`.
_FACE_POINTS_COPY_SLANG = f"""
static const uint FACE_POINT_VALUE_COUNT = {_FACE_POINT_VALUE_COUNT};
static const uint FACE_POINT_VALUES_PER_POINT = {FACE_POINT_VALUES_PER_POINT};

[[vk::binding(0, 0)]] Sampler2D face_point_values;
[[vk::binding(1, 0)]] RWStructuredBuffer<float> face_points;

[numthreads({_POINTS_COPY_WORKGROUP_SIZE}, 1, 1)]
void main(uint3 invocation : SV_DispatchThreadID) {{
    uint value_index = invocation.x;
    if (value_index >= FACE_POINT_VALUE_COUNT) {{
        return;
    }}
    int2 texel = int2(
        int(value_index % FACE_POINT_VALUES_PER_POINT),
        int(value_index / FACE_POINT_VALUES_PER_POINT)
    );
    face_points[value_index] = face_point_values.Load(int3(texel, 0)).r;
}}
"""


@performance.timed_block("load: Face Landmarker")
def loaded_face_landmarker() -> Any:
    """Face Landmarker in video mode, for one face, answering blendshapes and the head's
    transformation matrix beside the points."""
    from mediapipe.tasks.python import vision
    from mediapipe.tasks.python.core.base_options import BaseOptions

    return vision.FaceLandmarker.create_from_options(
        vision.FaceLandmarkerOptions(
            base_options=BaseOptions(
                model_asset_path=str(mediapipe_model_file(FACE_LANDMARKER_MODEL))
            ),
            running_mode=vision.RunningMode.VIDEO,
            num_faces=1,
            output_face_blendshapes=True,
            output_facial_transformation_matrixes=True,
        )
    )


@node.meta(
    category="Effects/AI",
    description="Find a face in each frame with MediaPipe Face Landmarker: its points, how far it "
    "makes each of 52 expressions, such as a smile or a blink, and where the head is.",
)
@node(execution="reactive")
def FaceLandmarks(
    *,
    video: InputPin[
        Annotated[
            Texture,
            TexturePixelFormats(VIDEO_TEXTURE_FORMAT),
            StreamDelivery("newest"),
            Description("Frames to find a face in"),
            Label("Video"),
        ]
    ],
    face_points: OutputPin[
        Annotated[
            Tensor,
            PinMeaning("places in the picture"),
            # A literal, as the catalog reads each description out of the source.
            Description(
                "The face's 478 points as a GPU tensor named points, float32 [478, 3]: x and y "
                "as fractions of the frame from its top-left corner, and z, depth on the scale of x"
            ),
            Label("Face points"),
        ]
    ],
    blendshapes: OutputPin[
        Annotated[
            Blendshapes,
            Description("How far the face makes each expression, from 0 to 1"),
            Label("Blendshapes"),
        ]
    ],
    head_transform: OutputPin[
        Annotated[
            Transform,
            Description("Where the head is in front of the camera, in centimeters"),
            Label("Head transform"),
        ]
    ],
    ctx: RuntimeContextFullAccess,
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Hands on what Face Landmarker finds in each frame it reads. A frame with no face writes
    nothing, so each output keeps the last face it handed on. A frame whose points cannot be
    published, when every slot of the points pool is still held, still hands on its blendshapes
    and head transform."""
    face_landmarker = computed(loaded_face_landmarker)
    face_points_copy_kernel = ctx.gpu_limited_access.create_compute_kernel(
        source=_FACE_POINTS_COPY_SLANG,
        bindings={
            "face_point_values": "sampled_texture",
            "face_points": "storage_buffer",
        },
    )
    face_point_values_textures = NodeOutputTextureRing(
        "r32_float", ["texture_binding"], depth=1
    )
    last_detection_ms: int | None = None
    a_points_publish_failure_was_logged = False

    def write_face_points(
        frame_ctx: RuntimeContextLimitedAccess, face_point_rows: numpy.ndarray
    ) -> None:
        gpu = frame_ctx.gpu_limited_access
        face_point_values_texture = (
            face_point_values_textures.next_texture_for_this_frame(
                gpu, FACE_POINT_VALUES_PER_POINT, FACE_POINT_COUNT
            )
        )
        face_point_values_texture.lock(read_only=False)
        try:
            face_point_values_texture.as_numpy()[:] = face_point_rows
        finally:
            face_point_values_texture.unlock()
        with gpu.acquire_storage_buffer_from_node_output_pool(
            _POINTS_COPY_POOL_KEY,
            _POINTS_COPY_POOL_DEPTH,
            [FACE_POINT_COUNT, FACE_POINT_VALUES_PER_POINT],
            "float32",
        ) as face_points_tensor_surface:
            # The dispatch returns once the copy has retired, so the tensor is whole when it is
            # written.
            face_points_copy_kernel.dispatch(
                bindings={
                    "face_point_values": face_point_values_texture,
                    "face_points": face_points_tensor_surface,
                },
                group_count=(
                    -(-_FACE_POINT_VALUE_COUNT // _POINTS_COPY_WORKGROUP_SIZE),
                    1,
                    1,
                ),
            )
            # A Tensor write takes a mapping of name to tensor surface, which the pin's typed
            # overloads do not state.
            face_points.write({FACE_POINTS_TENSOR_NAME: face_points_tensor_surface})  # pyright: ignore[reportArgumentType]

    def publish_face_points(
        frame_ctx: RuntimeContextLimitedAccess, face_point_rows: numpy.ndarray
    ) -> None:
        nonlocal a_points_publish_failure_was_logged
        try:
            write_face_points(frame_ctx, face_point_rows)
        except Exception as failure:  # noqa: BLE001 — the value outputs go on without the points
            if not a_points_publish_failure_was_logged:
                a_points_publish_failure_was_logged = True
                log.warn(
                    "a frame's face points could not be published, so its points are dropped; "
                    "the blendshapes and the head transform still go out. Not logged again.",
                    failure=str(failure),
                )

    def each_frame(frame_ctx: RuntimeContextLimitedAccess) -> None:
        frame = video.read()
        if frame is not None:
            find_and_hand_on_a_face(frame_ctx, frame)

    @performance.timed_block("find the face")
    def find_and_hand_on_a_face(frame_ctx: RuntimeContextLimitedAccess, frame: Any) -> None:
        nonlocal last_detection_ms
        import mediapipe

        detection_ms = next_detection_ms(frame.timestamp_ns, last_detection_ms)
        last_detection_ms = detection_ms
        frame_rgba = numpy.ascontiguousarray(numpy.from_dlpack(frame, device="cpu"))
        face_landmarker_now = face_landmarker.get()
        with performance.timed_block("run on the processor: Face Landmarker"):
            face_landmarker_result = face_landmarker_now.detect_for_video(
                mediapipe.Image(image_format=mediapipe.ImageFormat.SRGBA, data=frame_rgba),
                detection_ms,
            )
        if not face_landmarker_result.face_landmarks:
            return
        if face_landmarker_result.face_blendshapes:
            blendshapes.write(
                blendshapes_of(face_landmarker_result.face_blendshapes[0])
            )
        if face_landmarker_result.facial_transformation_matrixes:
            transform = head_transform_of(
                face_landmarker_result.facial_transformation_matrixes[0]
            )
            if transform is not None:
                head_transform.write(transform)
        face_point_rows = face_point_rows_of(face_landmarker_result.face_landmarks[0])
        if face_point_rows is not None:
            publish_face_points(frame_ctx, face_point_rows)

    return each_frame
