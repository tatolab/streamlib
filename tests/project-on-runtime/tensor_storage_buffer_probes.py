# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only


from typing import Annotated, Callable
import json
import math
import os
import sys
import threading
import traceback
import uuid

from json_messages import JsonMessagesInOrder, json_bytes, json_read
from tatolab.sdk import EncodedVideo, Input, InputPin, OutputPin, RuntimeContextFullAccess, RuntimeContextLimitedAccess, StreamDelivery, Tensor, clock, log, node

MODEL_INPUT_TENSOR_SHAPE = [1, 3, 640, 640]
ODD_TENSOR_SHAPE = [3, 7, 11]
TENSORS_BY_NAME = {
    "model_input": (MODEL_INPUT_TENSOR_SHAPE, "float32"),
    "odd": (ODD_TENSOR_SHAPE, "float16"),
}
POOL_ROTATION_DEPTH = 2
FRAMES_PUBLISHED_WHILE_THE_FIRST_IS_HELD = 3 * POOL_ROTATION_DEPTH
MINIMUM_INTERVAL_BETWEEN_HELD_TENSOR_PUBLISHES_NS = 150_000_000

RESULT_MARKER = "MARKER:PROBE_RESULT "

# The device a tensor's DLPack export lands on, in torch's name for it.
NATURAL_TORCH_DEVICE_TYPE = "mps" if sys.platform == "darwin" else "cuda"
# A DLPack device the tensor does not live on: CUDA on macOS, Metal on Linux.
FOREIGN_DLPACK_DEVICE = (2, 0) if sys.platform == "darwin" else (8, 0)


def _report(probe_name: str, observation_body) -> None:
    """One result line per observation — a failure carries its own traceback."""
    try:
        observation = observation_body()
    except BaseException:  # noqa: BLE001 — re-raised by the asserting test
        observation = {"failure": traceback.format_exc()}
    log.info(
        RESULT_MARKER
        + json.dumps({"probe": probe_name, "pid": os.getpid(), **observation})
    )


def _torch_device_unavailable_reason() -> "str | None":
    import torch

    if NATURAL_TORCH_DEVICE_TYPE == "mps" and not torch.backends.mps.is_available():
        return "torch sees no MPS device"
    if NATURAL_TORCH_DEVICE_TYPE == "cuda" and not torch.cuda.is_available():
        return "torch sees no CUDA device"
    return None


def _synchronize_the_torch_device(torch) -> None:
    if NATURAL_TORCH_DEVICE_TYPE == "mps":
        torch.mps.synchronize()
    else:
        torch.cuda.synchronize()


def _mlx_or_none():
    """MLX on macOS, where it reads a `kDLMetal` capsule; `None` elsewhere."""
    if sys.platform != "darwin":
        return None
    try:
        import mlx.core  # pyright: ignore[reportMissingImports]

        return mlx.core
    except ImportError:
        return None


def expected_tensor_values(torch, shape: "list[int]", dtype: str, frame_index: int):
    """The values frame `frame_index` carries: a position ramp offset by the
    frame, small enough that float16 holds every one exactly."""
    element_count = math.prod(shape)
    ramp = torch.arange(element_count, dtype=torch.float32) % 251 + frame_index + 1
    return ramp.reshape(shape).to(getattr(torch, dtype))


@node(execution="continuous", interval_ms=10)
def TensorStorageBufferPublishingSource(
    *,
    tensors_to_downstream: OutputPin[EncodedVideo],
    tensor_name: Input[str] = Input("model_input"),
    frames_to_publish: Input[int] = Input(POOL_ROTATION_DEPTH),
    minimum_interval_between_publishes_ns: Input[int] = Input(0),
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Writes each frame's values into a pooled tensor through torch and
    publishes its surface id once the handle's close has ordered the writes."""
    pool_key = f"tensor-storage-buffer-probe-{uuid.uuid4().hex}"
    last_publish_ns: "int | None" = None
    surface_ids_published_so_far: "list[str]" = []
    producer_observations: "list[dict]" = []
    stopped = False

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal stopped, last_publish_ns
        import torch

        if stopped:
            return
        frame_index = len(surface_ids_published_so_far)
        if frame_index >= frames_to_publish.get():
            return
        unavailable = _torch_device_unavailable_reason()
        if unavailable is not None:
            stopped = True
            _report(
                "TensorStorageBufferPublishingSource",
                lambda: {"torch_device_unavailable": unavailable},
            )
            return
        shape, dtype = TENSORS_BY_NAME[tensor_name.get()]
        now_ns = clock.monotonic_now_ns()
        if (
            last_publish_ns is not None
            and now_ns - last_publish_ns
            < minimum_interval_between_publishes_ns.get()
        ):
            return
        last_publish_ns = now_ns

        with ctx.gpu_limited_access.acquire_storage_buffer_from_node_output_pool(
            pool_key,
            POOL_ROTATION_DEPTH,
            shape,
            dtype,
        ) as tensor_surface:
            surface_id = tensor_surface.surface_id
            written = torch.from_dlpack(tensor_surface)
            expected = expected_tensor_values(torch, shape, dtype, frame_index)
            written.copy_(expected.to(written.device))
            reread = torch.from_dlpack(tensor_surface)
            cpu_read_matches_the_write = None
            if sys.platform.startswith("linux"):
                # No synchronize first: the read-only CPU door orders the
                # writes the writable capsule took before it copies.
                tensor_surface.lock(read_only=True)
                try:
                    cpu_read = torch.from_numpy(tensor_surface.as_numpy().copy())
                finally:
                    tensor_surface.unlock()
                cpu_read_matches_the_write = bool(
                    torch.equal(cpu_read, expected.to(cpu_read.dtype))
                )
            _synchronize_the_torch_device(torch)
            with ctx.gpu_limited_access.resolve_surface(
                surface_id
            ) as independently_imported_surface:
                # A second checkout imports the engine allocation on its own,
                # so it sees the write before the close only if torch wrote
                # that allocation rather than a staging copy of it.
                write_visible_through_an_independent_import = bool(
                    torch.equal(
                        torch.from_dlpack(independently_imported_surface), written
                    )
                )
            producer_observations.append(
                {
                    "surface_id": surface_id,
                    "stated_shape": tensor_surface.shape,
                    "stated_dtype": tensor_surface.dtype,
                    "tensor_device": str(written.device),
                    "tensor_shape": list(written.shape),
                    "tensor_dtype": str(written.dtype),
                    "exports_share_memory": written.data_ptr() == reread.data_ptr(),
                    "write_visible_through_an_independent_import": (
                        write_visible_through_an_independent_import
                    ),
                    "cpu_read_matches_the_write": cpu_read_matches_the_write,
                }
            )

        tensors_to_downstream.write(
            json_bytes(
                {
                    "surface_id": surface_id,
                    "frame_index": frame_index,
                    "timestamp_ns": clock.monotonic_now_ns(),
                }
            )
        )
        surface_ids_published_so_far.append(surface_id)
        if len(surface_ids_published_so_far) == frames_to_publish.get():
            _report(
                "TensorStorageBufferPublishingSource",
                lambda: {
                    "surface_ids_published": surface_ids_published_so_far,
                    "producer_observations": producer_observations,
                },
            )

    return each_frame


def _read_a_published_tensor(
    ctx, surface_id: str, shape, dtype, frame_index, resolved_frame_index
) -> dict:
    """Compare the tensor `surface_id` names against the values of the frame
    whose message arrived and of the frame the id was published for."""
    import torch

    with ctx.gpu_limited_access.resolve_surface(surface_id) as tensor_surface:
        read = torch.from_dlpack(tensor_surface)

        def equals_frame(index: int) -> bool:
            expected = expected_tensor_values(torch, shape, dtype, index)
            return bool(torch.equal(read, expected.to(read.device)))

        observation = {
            "surface_id": surface_id,
            "stated_shape": tensor_surface.shape,
            "stated_dtype": tensor_surface.dtype,
            "tensor_device": str(read.device),
            "tensor_shape": list(read.shape),
            "values_equal": equals_frame(frame_index),
            "values_equal_its_own_frames": equals_frame(resolved_frame_index),
        }
        mx = _mlx_or_none()
        if mx is not None:
            mlx_read = mx.from_dlpack(tensor_surface, copy=False)
            expected = expected_tensor_values(torch, shape, dtype, frame_index)
            observation["mlx_shape"] = list(mlx_read.shape)
            observation["mlx_values_equal"] = bool(
                mx.array_equal(mlx_read, mx.array(expected.float().numpy()))
            )
        return observation


@node(execution="reactive")
def PublishedTensorReadingSink(
    *,
    tensors_from_upstream: InputPin[JsonMessagesInOrder],
    tensor_name: Input[str] = Input("model_input"),
    resolve_the_previous_frames_id: Input[bool] = Input(False),
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Resolves each published tensor id and compares its values to the ones
    its producer wrote for that frame."""

    _previous_surface_id: "str | None" = None

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal _previous_surface_id
        unit = tensors_from_upstream.read()
        if unit is None:
            return
        message = json_read(unit)
        resolved_surface_id = message["surface_id"]
        resolved_frame_index = message["frame_index"]
        if resolve_the_previous_frames_id.get():
            previous_surface_id = _previous_surface_id
            _previous_surface_id = message["surface_id"]
            if previous_surface_id is None:
                return
            resolved_surface_id = previous_surface_id
            resolved_frame_index = message["frame_index"] - 1

        _report(
            "PublishedTensorReadingSink",
            lambda: {
                "frame_index": message["frame_index"],
                "published_surface_id": message["surface_id"],
                **_read_a_published_tensor(
                    ctx,
                    resolved_surface_id,
                    *TENSORS_BY_NAME[tensor_name.get()],
                    message["frame_index"],
                    resolved_frame_index,
                ),
            },
        )

    return each_frame


TENSOR_PIN_ATTRIBUTE = "points"
TENSOR_PIN_SHAPE = [468, 3]


def _frame_index_the_values_carry(read) -> int:
    """The frame `expected_tensor_values` wrote: its first element is the index plus one."""
    return int(read.reshape(-1)[0].item()) - 1


@node(execution="continuous", interval_ms=10)
def TensorPinPublishingSource(
    *,
    tensor: OutputPin[Tensor],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Writes the pool's depth of tensors through torch, each as the
    `TENSOR_PIN_ATTRIBUTE` of a Tensor on a typed pin, the way a model node
    publishes its output."""
    pool_key = f"tensor-pin-probe-{uuid.uuid4().hex}"
    frames_published = 0

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal frames_published
        import torch

        if frames_published >= POOL_ROTATION_DEPTH:
            return
        unavailable = _torch_device_unavailable_reason()
        if unavailable is not None:
            frames_published = POOL_ROTATION_DEPTH
            _report(
                "TensorPinPublishingSource",
                lambda: {"torch_device_unavailable": unavailable},
            )
            return
        with ctx.gpu_limited_access.acquire_storage_buffer_from_node_output_pool(
            pool_key, POOL_ROTATION_DEPTH, TENSOR_PIN_SHAPE, "float32"
        ) as tensor_surface:
            written = torch.from_dlpack(tensor_surface)
            written.copy_(
                expected_tensor_values(
                    torch, TENSOR_PIN_SHAPE, "float32", frames_published
                ).to(written.device)
            )
            _synchronize_the_torch_device(torch)
            # A Tensor write takes a mapping of name to tensor surface, which the pin's typed
            # overloads do not state.
            tensor.write({TENSOR_PIN_ATTRIBUTE: tensor_surface})  # pyright: ignore[reportArgumentType]
        frames_published += 1

    return each_frame


@node(execution="reactive")
def TensorPinReadingSink(
    *,
    tensor: InputPin[Annotated[Tensor, StreamDelivery("ordered")]],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Reads each Tensor the documented way, `torch.from_dlpack(frame[name])`,
    and compares its values to the ones its producer wrote."""

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        frame = tensor.read()
        if frame is None:
            return

        def read_the_attribute_in_place() -> dict:
            import torch

            attribute = frame[TENSOR_PIN_ATTRIBUTE]
            read = torch.from_dlpack(attribute)
            frame_index = _frame_index_the_values_carry(read)
            expected = expected_tensor_values(
                torch, TENSOR_PIN_SHAPE, "float32", frame_index
            )
            return {
                "frame_index": frame_index,
                "stated_shape": list(attribute.shape),
                "stated_dtype": attribute.dtype,
                "tensor_device": str(read.device),
                "tensor_shape": list(read.shape),
                "values_equal": bool(torch.equal(read, expected.to(read.device))),
            }

        _report("TensorPinReadingSink", read_the_attribute_in_place)

    return each_frame


@node(execution="reactive")
def HeldTensorRereadingSink(
    *,
    tensors_from_upstream: InputPin[JsonMessagesInOrder],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Resolves the first tensor and holds its handle open, re-reading it
    through torch as every later tensor is published."""

    _held_tensor_surface = None
    later_tensors_seen = 0

    # Loading torch and its CUDA context takes longer than the producer
    # takes to cycle the pool; done lazily in the first process() it
    # outlasts the first tensor.
    import torch

    if _torch_device_unavailable_reason() is None:
        torch.zeros(1, device=NATURAL_TORCH_DEVICE_TYPE)

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal _held_tensor_surface, later_tensors_seen
        import torch

        unit = tensors_from_upstream.read()
        if unit is None:
            return
        message = json_read(unit)
        if _held_tensor_surface is None:
            # The claim holds the slot from the read to the resolve, then
            # drops, so the rereads rest on the resolved handle alone.
            claim_from_the_read = (
                ctx.gpu_limited_access.claim_surface_against_producer_reuse(
                    message["surface_id"]
                )
            )
            _held_tensor_surface = ctx.gpu_limited_access.resolve_surface(
                message["surface_id"]
            )
            del claim_from_the_read
            return
        later_tensors_seen += 1
        held_tensor_surface = _held_tensor_surface

        def reread_the_held_tensor() -> dict:
            read = torch.from_dlpack(held_tensor_surface)
            expected = expected_tensor_values(
                torch, MODEL_INPUT_TENSOR_SHAPE, "float32", 0
            ).to(read.device)
            return {
                "held_surface_id": held_tensor_surface.surface_id,
                "later_surface_id": message["surface_id"],
                "later_tensors_seen": later_tensors_seen,
                "held_values_still_frame_0s": bool(torch.equal(read, expected)),
            }

        _report("HeldTensorRereadingSink", reread_the_held_tensor)

    return each_frame


KERNEL_WRITTEN_TENSOR_SHAPE = [4, 64, 64]
KERNEL_TENSOR_UNWRITTEN_SENTINEL = -1.0
INDEX_PATTERN_TENSOR_BINDING = "index_pattern_tensor"
WRITE_INDEX_PATTERN_SLANG = """\
[[vk::binding(0, 0)]] RWStructuredBuffer<float> index_pattern_tensor;
[numthreads(64, 1, 1)]
void main(uint3 invocation : SV_DispatchThreadID) {
    uint element_count;
    uint element_stride;
    index_pattern_tensor.GetDimensions(element_count, element_stride);
    if (invocation.x < element_count) {
        index_pattern_tensor[invocation.x] = float(invocation.x);
    }
}
"""

DRAWN_COLOR_TARGET_EXTENT = 16
PAINT_COLOR_BINDING = "paint_color_tensor"
# Each channel a multiple of 1/255 exactly, so the rgba8 target holds it with
# no rounding to argue about.
PAINT_COLOR = [0.2, 0.4, 0.6, 1.0]
CONTROL_PAINT_COLOR = [0.6, 0.2, 0.4, 1.0]
FULL_SCREEN_TRIANGLE_VERTEX_SLANG = """\
float4 main(uint vertex_index : SV_VulkanVertexID) : SV_Position {
    float2 corner = float2((vertex_index << 1) & 2, vertex_index & 2);
    return float4(corner * 2.0 - 1.0, 0.0, 1.0);
}
"""
PAINT_THE_TENSORS_COLOR_FRAGMENT_SLANG = """\
[[vk::binding(0, 0)]] StructuredBuffer<float> paint_color_tensor;
float4 main() : SV_Target {
    return float4(
        paint_color_tensor[0],
        paint_color_tensor[1],
        paint_color_tensor[2],
        paint_color_tensor[3]
    );
}
"""


@node.meta(
    description="A compute kernel and a draw each bind a tensor storage buffer by surface id",
)
@node(execution="manual")
def TensorStorageBufferKernelBindingProbe(
    *,
    ctx: RuntimeContextFullAccess,
) -> None:
    """A compute kernel writes an index pattern into one tensor, which torch
    reads back; a second tensor the kernel never names keeps its sentinel.
    A draw reads its color from a tensor, and a second tensor paints a
    different color — so the pixels come from the binding, not the shader."""

    import torch

    unavailable = _torch_device_unavailable_reason()
    if unavailable is not None:
        _report(
            "TensorStorageBufferKernelBindingProbe",
            lambda: {"torch_device_unavailable": unavailable},
        )
        return
    gpu = ctx.gpu_full_access

    def observe() -> dict:
        element_count = math.prod(KERNEL_WRITTEN_TENSOR_SHAPE)
        index_pattern = (
            torch.arange(element_count, dtype=torch.float32)
            .reshape(KERNEL_WRITTEN_TENSOR_SHAPE)
            .to(NATURAL_TORCH_DEVICE_TYPE)
        )
        compute_kernel = ctx.gpu_limited_access.create_compute_kernel(
            source=WRITE_INDEX_PATTERN_SLANG
        )
        with (
            gpu.acquire_storage_buffer(
                KERNEL_WRITTEN_TENSOR_SHAPE, "float32"
            ) as dispatched_tensor,
            gpu.acquire_storage_buffer(
                KERNEL_WRITTEN_TENSOR_SHAPE, "float32"
            ) as undispatched_tensor,
        ):
            for tensor_surface in (dispatched_tensor, undispatched_tensor):
                torch.from_dlpack(tensor_surface).fill_(
                    KERNEL_TENSOR_UNWRITTEN_SENTINEL
                )
            compute_kernel.dispatch(
                bindings={INDEX_PATTERN_TENSOR_BINDING: dispatched_tensor},
                group_count=(element_count // 64, 1, 1),
            )
            dispatched = torch.from_dlpack(dispatched_tensor)
            undispatched = torch.from_dlpack(undispatched_tensor)
            try:
                dispatched_tensor.__dlpack__(
                    max_version=(1, 0), dl_device=FOREIGN_DLPACK_DEVICE
                )
                foreign_device_refusal = None
            except BufferError as refusal:
                foreign_device_refusal = str(refusal)
            compute_observation = {
                "foreign_device_refusal": foreign_device_refusal,
                "compute_binding_names": list(compute_kernel.binding_names),
                "dispatched_tensor_device": str(dispatched.device),
                "dispatched_tensor_shape": list(dispatched.shape),
                "dispatched_holds_the_index_pattern": bool(
                    torch.equal(dispatched, index_pattern)
                ),
                "undispatched_holds_the_index_pattern": bool(
                    torch.equal(undispatched, index_pattern)
                ),
                "undispatched_still_holds_the_sentinel": bool(
                    torch.all(undispatched == KERNEL_TENSOR_UNWRITTEN_SENTINEL)
                ),
            }

        graphics_kernel = gpu.create_graphics_kernel(
            color_attachment_formats=["rgba8_unorm"],
            vertex_source=FULL_SCREEN_TRIANGLE_VERTEX_SLANG,
            fragment_source=PAINT_THE_TENSORS_COLOR_FRAGMENT_SLANG,
            label="python-tensor-painted-fullscreen-triangle",
        )
        color_target = gpu.acquire_texture(
            DRAWN_COLOR_TARGET_EXTENT,
            DRAWN_COLOR_TARGET_EXTENT,
            "rgba8_unorm",
            ["render_attachment", "texture_binding", "copy_src", "copy_dst"],
        )

        def draw_painting_from(color: "list[float]") -> "list[list[int]]":
            with gpu.acquire_storage_buffer([4], "float32") as color_tensor:
                torch.from_dlpack(color_tensor).copy_(
                    torch.tensor(color, dtype=torch.float32)
                )
                graphics_kernel.draw(
                    bindings={PAINT_COLOR_BINDING: color_tensor},
                    color_targets=[color_target],
                    extent=(DRAWN_COLOR_TARGET_EXTENT, DRAWN_COLOR_TARGET_EXTENT),
                    vertex_count=3,
                )
            color_target.lock(read_only=True)
            try:
                pixels = color_target.as_numpy().reshape(-1, 4)
                distinct = {tuple(int(channel) for channel in pixel) for pixel in pixels}
                return [list(pixel) for pixel in sorted(distinct)]
            finally:
                color_target.unlock()

        return {
            **compute_observation,
            "graphics_binding_names": list(graphics_kernel.binding_names),
            "distinct_pixels_painted_from_the_tensor": draw_painting_from(
                PAINT_COLOR
            ),
            "distinct_pixels_painted_from_the_control_tensor": draw_painting_from(
                CONTROL_PAINT_COLOR
            ),
        }

    _report("TensorStorageBufferKernelBindingProbe", observe)


STREAM_NAMING_TENSOR_SHAPE = [4, 64, 64]
STREAM_NAMING_TEXTURE_EXTENT = 64
VALUE_WRITTEN_DURING_THE_CAPTURE = 7
CAPTURED_GRAPH_INPUT = 3.0
SECONDS_TO_WAIT_FOR_THE_OTHER_THREAD = 30.0


class _ThreadCapturingACudaGraph:
    """Captures a graph that doubles its input, on a stream and a thread of its
    own, and leaves the capture open from `begin` until `end`."""

    def __init__(self, torch) -> None:
        self._torch = torch
        self._capture_began = threading.Event()
        self._capture_may_end = threading.Event()
        self._failure: "str | None" = None
        self._graph = torch.cuda.CUDAGraph()
        self._stream = torch.cuda.Stream()
        self._graph_input = torch.full((1024,), 1.0, device="cuda")
        self._graph_output = None
        self._thread = threading.Thread(target=self._capture, daemon=True)

    def _capture(self) -> None:
        try:
            with self._torch.cuda.graph(
                self._graph, stream=self._stream, capture_error_mode="thread_local"
            ):
                self._graph_output = self._graph_input * 2
                self._capture_began.set()
                if not self._capture_may_end.wait(SECONDS_TO_WAIT_FOR_THE_OTHER_THREAD):
                    raise TimeoutError("nothing ended the capture")
        except BaseException:  # noqa: BLE001 — reported by `end`
            self._failure = traceback.format_exc()
        finally:
            self._capture_began.set()

    def begin(self) -> None:
        self._thread.start()
        if not self._capture_began.wait(SECONDS_TO_WAIT_FOR_THE_OTHER_THREAD):
            raise TimeoutError("the capture never began")
        if self._failure is not None:
            raise RuntimeError(self._failure)

    def end(self) -> "str | None":
        """End the capture, and return what broke it, if anything did."""
        self._capture_may_end.set()
        self._thread.join(SECONDS_TO_WAIT_FOR_THE_OTHER_THREAD)
        return self._failure

    def replayed_values(self) -> "list[float]":
        """The distinct values the graph writes for an input it did not see."""
        assert self._graph_output is not None
        self._graph_input.fill_(CAPTURED_GRAPH_INPUT)
        self._graph.replay()
        self._torch.cuda.synchronize()
        return self._graph_output.unique().tolist()


@node(execution="manual")
def WritesOrderedDuringACudaGraphCaptureProbe(
    *,
    ctx: RuntimeContextFullAccess,
) -> None:
    """While another thread captures a CUDA graph, writes on a named stream are
    ordered by a tensor's close, by the drop of a tensor kept past its handle,
    and by the end of a texture's device-tensor scope."""

    def probe() -> dict:
        import torch

        unavailable = _torch_device_unavailable_reason()
        if unavailable is not None:
            return {"torch_device_unavailable": unavailable}
        gpu = ctx.gpu_full_access
        writing_stream = torch.cuda.Stream()
        capture = _ThreadCapturingACudaGraph(torch)

        tensor_surface = gpu.acquire_storage_buffer(STREAM_NAMING_TENSOR_SHAPE, "float32")
        tensor_reader = ctx.gpu_limited_access.resolve_surface(tensor_surface.surface_id)
        kept_surface = gpu.acquire_storage_buffer(STREAM_NAMING_TENSOR_SHAPE, "float32")
        kept_reader = ctx.gpu_limited_access.resolve_surface(kept_surface.surface_id)
        texture = gpu.acquire_texture(
            STREAM_NAMING_TEXTURE_EXTENT,
            STREAM_NAMING_TEXTURE_EXTENT,
            "rgba8_unorm",
            ["texture_binding", "storage_binding", "copy_src", "copy_dst"],
        )
        for surface in (tensor_surface, kept_surface, texture):
            surface.written_on_cuda_streams([writing_stream.cuda_stream])

        tensor = torch.from_dlpack(tensor_surface)
        kept_tensor = torch.from_dlpack(kept_surface)
        ordering_failure = None
        with texture.as_device_tensor() as device_tensor:
            pixels = torch.from_dlpack(device_tensor)
            capture.begin()
            with torch.cuda.stream(writing_stream):
                for written in (tensor, kept_tensor, pixels):
                    written.fill_(VALUE_WRITTEN_DURING_THE_CAPTURE)
            try:
                tensor_surface.close()
                kept_surface.close()
                del written, kept_tensor
            except BaseException:  # noqa: BLE001 — reported, with the capture ended
                ordering_failure = traceback.format_exc()
        capture_failure = capture.end()

        texture.lock(read_only=True)
        pixels_read = sorted(set(texture.as_numpy().reshape(-1).tolist()))
        texture.unlock()
        observation = {
            "ordering_failure": ordering_failure,
            "capture_failure": capture_failure,
            "replayed_values": (
                capture.replayed_values() if capture_failure is None else None
            ),
            "closed_tensor_values": torch.from_dlpack(tensor_reader).unique().tolist(),
            "kept_tensor_values": torch.from_dlpack(kept_reader).unique().tolist(),
            "texture_values": pixels_read,
        }
        del tensor, pixels
        for surface in (tensor_reader, kept_reader, texture):
            surface.close()
        return observation

    _report("WritesOrderedDuringACudaGraphCaptureProbe", probe)
