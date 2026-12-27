# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The device half of the pixel exchange: graph frames as GPU tensors.

On Linux a frame published into the graph reaches CUDA through one engine-side
blit into an exportable staging buffer — zero CPU copies, and CUDA never
allocates; on macOS it reaches Metal as a no-copy buffer over the frame's own
IOSurface. The consumer writes ordinary user code: resolve the frame,
`torch.from_dlpack`, work on a device tensor.

Every node runs in its own node interpreter. On Linux the staging
lives one process away: the child imports it over the surface-share check-out
and waits on the staging's refill timeline for each copy `tatolabd` runs. What
is worth breaking a build over is that the tensor really is device-resident,
that its pixels are the frame's pixels, that a device-side edit publishes back
at unlock, and that a tensor outliving its handle keeps every layer of the
mapping alive.

Every probe reports one `MARKER:PROBE_RESULT` JSON line; each test starts the
probe's project on `tatolabd` and asserts on that line.

The device is the platform's own — CUDA on Linux, where these need an NVIDIA
driver as well as a GPU, and Metal on macOS, where torch reaches it as `mps`.
A rig without the device skips, because the CPU fallback is itself under test.
"""

import sys
from collections.abc import Callable

import pytest

import device_exchange_projects
from camera_under_test import reason_this_rig_has_no_camera
from device_exchange_probes import (
    FILL_CONSTANT_RGBA,
    NATURAL_DLPACK_DEVICE,
    NATURAL_TORCH_DEVICE_TYPE,
    SURFACE_HEIGHT,
    SURFACE_WIDTH,
)
from runtime_process_under_test import RuntimeProcessUnderTest

pytestmark = pytest.mark.requires_gpu

PROJECT_BY_SCENARIO = {
    "GraphFrameToTorchProbe": device_exchange_projects.a_test_pattern_into_graph_frame_to_torch_probe,
    "DeviceEditProbe": device_exchange_projects.a_test_pattern_into_device_edit_probe,
    "WithBlockEditProbe": device_exchange_projects.a_test_pattern_into_with_block_edit_probe,
    "TensorOutlivesHandleProbe": device_exchange_projects.a_test_pattern_into_tensor_outlives_handle_probe,
    "HostSideProbe": device_exchange_projects.a_test_pattern_into_host_side_probe,
    "CopyRequestRefusedAtBothDoorsProbe": device_exchange_projects.a_test_pattern_into_copy_request_refused_at_both_doors_probe,
    "PixelBufferScopeDiscardsOnRaiseProbe": device_exchange_projects.a_test_pattern_into_pixel_buffer_scope_discards_on_raise_probe,
    "MlxReadsTheFrameProbe": device_exchange_projects.a_test_pattern_into_mlx_reads_the_frame_probe,
    "MlxWritesTheFrameThroughTheWriteDoorProbe": device_exchange_projects.a_test_pattern_into_mlx_writes_the_frame_through_the_write_door_probe,
    "MlxWriteWithAViewAliveMissesTheFrameProbe": device_exchange_projects.a_test_pattern_into_mlx_write_with_a_view_alive_misses_the_frame_probe,
    "MlxWholeArrayAssignmentMissesTheFrameProbe": device_exchange_projects.a_test_pattern_into_mlx_whole_array_assignment_misses_the_frame_probe,
    "DmaBufExportProbe": device_exchange_projects.dma_buf_export_probe_alone,
    "PrivilegedCapabilityProbe": device_exchange_projects.privileged_capability_probe_alone,
    "TextureHandleRoundTripProbe": device_exchange_projects.texture_handle_round_trip_probe_alone,
    "DeviceTensorScopeDoublesAKernelOutputProbe": device_exchange_projects.device_tensor_scope_doubles_a_kernel_output_probe_alone,
    "DeviceTensorScopeDiscardsOnRaiseProbe": device_exchange_projects.device_tensor_scope_discards_on_raise_probe_alone,
    "PooledTextureExportProbe": device_exchange_projects.pooled_texture_export_probe_alone,
    "DeviceTensorScopeTakesEveryAcquiredTextureProbe": device_exchange_projects.device_tensor_scope_takes_every_acquired_texture_probe_alone,
    "DeviceTensorStridesFollowTheRowPitchProbe": device_exchange_projects.device_tensor_strides_follow_the_row_pitch_probe_alone,
    "TorchDeviceWriteThenEngineGpuReadProbe": device_exchange_projects.torch_device_write_then_engine_gpu_read_probe_alone,
    "MlxDeviceWriteThenEngineGpuReadProbe": device_exchange_projects.mlx_device_write_then_engine_gpu_read_probe_alone,
    "TorchAndMlxScopesAlternateInOneHelperProbe": device_exchange_projects.torch_and_mlx_scopes_alternate_in_one_helper_probe_alone,
    "TorchTensorOutlivesTextureHandleProbe": device_exchange_projects.torch_tensor_outlives_texture_handle_probe_alone,
    "MlxArrayOutlivesTextureHandleProbe": device_exchange_projects.mlx_array_outlives_texture_handle_probe_alone,
    "IOSurfaceExportProbe": device_exchange_projects.iosurface_export_probe_alone,
    "RawHandleOffItsPlatformRefusesProbe": device_exchange_projects.raw_handle_off_its_platform_refuses_probe_alone,
    "camera": device_exchange_projects.camera_into_the_lagged_consumer_probe,
}


def run_probe(
    start_tatolabd_running_project: "Callable[..., RuntimeProcessUnderTest]",
    scenario: str,
) -> dict:
    """One scenario, one observation dict — or a failure carrying the probe's
    own traceback, which names the cause better than a missing marker."""
    tatolabd = start_tatolabd_running_project(PROJECT_BY_SCENARIO[scenario])
    observation = tatolabd.await_marker("PROBE_RESULT")
    tatolabd.interrupt()
    tatolabd.await_clean_exit()
    assert isinstance(observation, dict), f"no parseable probe result:\n{tatolabd.stderr_text}"
    if "failure" in observation:
        pytest.fail(f"the probe raised in its node interpreter:\n{observation['failure']}")
    return observation


def skip_without_the_device(observation: dict) -> None:
    reason = observation.get("device_unavailable")
    if reason:
        pytest.skip(f"no usable {NATURAL_TORCH_DEVICE_TYPE} device on this rig: {reason}")


# ---------------------------------------------------------------------------
# The headline: a graph frame is a device tensor
# ---------------------------------------------------------------------------


@pytest.mark.rig_only_capability(reason="CUDA")
def test_a_graph_frame_reaches_torch_as_a_device_tensor(start_tatolabd_running_project):
    """The ticket's headline, in the user's own spelling.

    `torch.from_dlpack(resolved_frame)` yields a GPU-resident tensor whose
    pixels are the frame's pixels — one engine-side blit, no CPU copy, no
    user-facing buffer flavor to pick — from a node that does not share
    the engine's address space.
    """
    observation = run_probe(start_tatolabd_running_project, "GraphFrameToTorchProbe")
    skip_without_the_device(observation)
    assert observation["reported_device"][0] == NATURAL_DLPACK_DEVICE
    assert observation["tensor_device"].startswith(NATURAL_TORCH_DEVICE_TYPE)
    assert observation["tensor_shape"] == [SURFACE_HEIGHT, SURFACE_WIDTH, 4]
    assert observation["tensor_dtype"] == "torch.uint8"
    assert observation["pixels_match_host"], (
        "the device tensor's pixels differ from the frame's — the export aliased the wrong memory"
    )


# ---------------------------------------------------------------------------
# In-place edit: device write publishes back at unlock
# ---------------------------------------------------------------------------


@pytest.mark.rig_only_capability(reason="CUDA")
def test_a_device_side_edit_publishes_back_to_the_surface_at_unlock(
    start_tatolabd_running_project,
):
    """The mutate-in-place demo, on the GPU.

    torch writes the staging buffer; `unlock()` asks the parent to copy it back
    into the frame's own allocation, so a second, independent resolve observes
    the edit. Mental-revert: drop the copy-back from unlock and this reads the
    original pattern.
    """
    observation = run_probe(start_tatolabd_running_project, "DeviceEditProbe")
    skip_without_the_device(observation)
    assert observation["pixel_after_publish"] == [17, 34, 51, 68]
    assert observation["cleared_pixel"] == [0, 0, 0, 0]


@pytest.mark.rig_only_capability(reason="CUDA")
def test_a_device_edit_survives_the_with_block_spelling(start_tatolabd_running_project):
    """close() publishes pending device writes too.

    A `with` block that never calls unlock reaches close() directly; an edit
    silently discarded there is data loss in the API's own idiomatic spelling.
    """
    observation = run_probe(start_tatolabd_running_project, "WithBlockEditProbe")
    skip_without_the_device(observation)
    assert observation["pixel_after_with_block"] == [99, 88, 77, 66]


# ---------------------------------------------------------------------------
# Lifetime across every layer
# ---------------------------------------------------------------------------


@pytest.mark.rig_only_capability(reason="CUDA")
def test_a_device_tensor_outliving_its_handle_keeps_a_live_mapping(
    start_tatolabd_running_project,
):
    """Use-after-free across the engine allocation and the device import — closing the handle frees none of them while a tensor lives."""
    observation = run_probe(start_tatolabd_running_project, "TensorOutlivesHandleProbe")
    skip_without_the_device(observation)
    assert observation["checksum_after"] == observation["checksum_before"]


# ---------------------------------------------------------------------------
# The explicit host side
# ---------------------------------------------------------------------------


def test_the_host_side_stays_reachable_on_explicit_request(start_tatolabd_running_project):
    """`dl_device=(1, 0)` — numpy's `device="cpu"` — still yields the host
    mapping when a device side exists, on both floors; `as_numpy` rides the
    same request, so the two are one mapping, not two copies."""
    observation = run_probe(start_tatolabd_running_project, "HostSideProbe")
    assert observation["host_shape"] == [SURFACE_HEIGHT, SURFACE_WIDTH, 4]
    assert observation["as_numpy_shape"] == [SURFACE_HEIGHT, SURFACE_WIDTH, 4]
    assert observation["same_pixels"]
    assert observation["same_host_memory"]


@pytest.mark.rig_only_capability(reason="CUDA")
def test_a_copy_request_is_refused_at_both_doors(start_tatolabd_running_project):
    """Both doors export in place, so `copy=True` — a request for memory the
    consumer owns — is refused by name rather than answered with an alias."""
    observation = run_probe(start_tatolabd_running_project, "CopyRequestRefusedAtBothDoorsProbe")
    assert "exports in place" in observation["handle_refusal"], observation
    if observation.get("scope_device_unavailable"):
        pytest.skip(
            f"the handle refused; the scope needs a usable {NATURAL_TORCH_DEVICE_TYPE} device, "
            "which this rig lacks"
        )
    assert "exports in place" in observation["scope_refusal"], observation


# ---------------------------------------------------------------------------
# Row pitch, and a device write ordered ahead of the engine's own GPU read
# ---------------------------------------------------------------------------


@pytest.mark.rig_only_capability(reason="CUDA")
def test_the_device_tensor_strides_follow_the_surfaces_row_pitch(start_tatolabd_running_project):
    """A width whose GPU-image rows pad, over both backings: the last pixel of
    a row lands where the host finds it and never shears into the next row.

    On macOS the tensor is the IOSurface itself, so its row stride must be the
    surface's pitch — and the texture's rows must really pad, or the test
    proves nothing about padding. On Linux the device view is a staging whose
    pitch is its own, so only the landing is asserted there.
    """
    observation = run_probe(start_tatolabd_running_project, "DeviceTensorStridesFollowTheRowPitchProbe")
    skip_without_the_device(observation)
    for backing in ("pixel_buffer", "texture"):
        stored = observation[backing]
        assert stored["row_end_through_the_host"] == [11, 22, 33, 44], (backing, stored)
        assert stored["next_row_start_through_the_host"] == [0, 0, 0, 0], (
            f"the {backing} store sheared into the next row's start: {stored}"
        )
        if sys.platform == "darwin":
            assert stored["tensor_strides"] == [stored["bytes_per_row"], 4, 1], (backing, stored)
    if sys.platform == "darwin":
        assert observation["texture"]["bytes_per_row"] > 1000 * 4, (
            "the texture's IOSurface did not pad its rows, so nothing here proves the "
            f"stride follows a padded pitch: {observation['texture']}"
        )


def skip_without_mlx(observation: dict) -> None:
    reason = observation.get("mlx_unavailable")
    if reason:
        pytest.skip(reason)


@pytest.mark.parametrize(
    "probe", ["TorchDeviceWriteThenEngineGpuReadProbe", "MlxDeviceWriteThenEngineGpuReadProbe"]
)
@pytest.mark.rig_only_capability(reason="CUDA")
def test_a_device_write_is_ordered_ahead_of_the_engines_next_gpu_read(
    start_tatolabd_running_project,
    probe,
):
    """A framework's write through the scope, with no synchronize in user
    code, is what a kernel dispatched right after the scope reads — the scope's
    exit drains the framework's queue before anything downstream can run."""
    observation = run_probe(start_tatolabd_running_project, probe)
    skip_without_mlx(observation)
    skip_without_the_device(observation)
    assert observation["every_pixel_the_engine_read_is_the_write"], (
        f"the engine's GPU read saw {observation['engine_read_pixel']!r}"
    )


# ---------------------------------------------------------------------------
# MLX — the second consumer of the Metal capsule
# ---------------------------------------------------------------------------


def test_mlx_reads_a_graph_frame_over_its_own_bytes(start_tatolabd_running_project):
    observation = run_probe(start_tatolabd_running_project, "MlxReadsTheFrameProbe")
    skip_without_mlx(observation)
    assert observation["array_shape"] == [SURFACE_HEIGHT, SURFACE_WIDTH, 4]
    assert observation["array_dtype"] == "mlx.core.uint8"
    assert observation["pixels_are_not_all_zero"]
    assert observation["same_pixels_as_the_host_view"]


def test_an_evaluated_mlx_write_through_the_write_door_reaches_the_frame(
    start_tatolabd_running_project,
):
    observation = run_probe(start_tatolabd_running_project, "MlxWritesTheFrameThroughTheWriteDoorProbe")
    skip_without_mlx(observation)
    assert observation["the_frame_did_not_already_carry_the_edit"]
    assert observation["the_edited_rows_carry_the_edit"]
    assert observation["the_rest_of_the_frame_is_untouched"]


@pytest.mark.rig_only_capability(reason="CUDA")
def test_torch_and_mlx_scopes_alternate_in_one_helper_without_wedging_it(
    start_tatolabd_running_project,
):
    """The shape that deadlocked when the scope's exit called
    `mx.synchronize()`: many scopes in one helper, MLX's arrays freed as they
    go. Every scope completes and every write lands."""
    observation = run_probe(start_tatolabd_running_project, "TorchAndMlxScopesAlternateInOneHelperProbe")
    skip_without_mlx(observation)
    skip_without_the_device(observation)
    assert observation["scopes_completed"] == 12, observation
    assert observation["every_write_landed"], observation["pixels_that_landed"]


@pytest.mark.parametrize(
    "probe", ["TorchTensorOutlivesTextureHandleProbe", "MlxArrayOutlivesTextureHandleProbe"]
)
@pytest.mark.rig_only_capability(reason="CUDA")
def test_a_device_array_outliving_its_texture_handle_keeps_a_live_mapping(
    start_tatolabd_running_project,
    probe,
):
    """Closing a texture's handle frees nothing a device array still
    addresses, and dropping the array later releases the texture from the
    capsule's deleter without wedging the helper."""
    observation = run_probe(start_tatolabd_running_project, probe)
    skip_without_mlx(observation)
    skip_without_the_device(observation)
    assert observation["checksum_before"] == observation["expected_checksum"], observation
    assert observation["checksum_after"] == observation["checksum_before"], observation
    assert observation["helper_still_answers"]


def test_an_mlx_whole_array_assignment_misses_the_frame(start_tatolabd_running_project):
    """The partial-slice rule the stub states: MLX makes `a[:] = ...` a new
    array, so the frame keeps its pixels while the array shows the edit."""
    observation = run_probe(start_tatolabd_running_project, "MlxWholeArrayAssignmentMissesTheFrameProbe")
    skip_without_mlx(observation)
    assert observation["the_array_carries_the_edit"]
    assert observation["the_frame_is_unchanged"]


def test_an_mlx_write_with_a_view_alive_misses_the_frame(start_tatolabd_running_project):
    """The negative control the stub's MLX contract rests on: the array shows
    the edit, the frame does not — MLX wrote a buffer of its own."""
    observation = run_probe(start_tatolabd_running_project, "MlxWriteWithAViewAliveMissesTheFrameProbe")
    skip_without_mlx(observation)
    assert observation["the_array_carries_the_edit"]
    assert observation["the_frame_is_unchanged"]


# ---------------------------------------------------------------------------
# The rotating producer
# ---------------------------------------------------------------------------


@pytest.mark.rig_only_capability(reason="a camera")
def test_camera_device_pixels_match_host_across_ring_cycles(start_tatolabd_running_project):
    """Regression lock on the stale-blit-source bug, and on the frame itself.

    Two claims. The camera registers its transient ring texture under each
    frame's surface id, and the export used to resolve texture-first — so a
    cross-process GPU view read the slot the camera had already overwritten
    while the CPU view read the pooled member. The two views must agree.

    Agreement is necessary and not sufficient, which is why this test was
    skipped rather than trusted: two views of one recycled slot agree by
    construction, so identity alone cannot fail for the reason #1755 exists.
    The second claim is the real one — a consumer holding a frame while the
    producer runs 16 frames past it still reads the pixels it was delivered,
    because the checkout lease keeps the pool off that slot. The probe takes
    that lease by reading through its Texture pin; a read by name
    takes no claim, and a probe reading that way would assert a lease it never
    held.

    Only the *held* frame is protected. A later frame can recycle before this
    deliberately-slow consumer reaches it — publish-to-claim transit rides pool
    depth — so those are skipped rather than failed, and the count guard below
    keeps that tolerance from emptying the comparison.
    """
    no_camera = reason_this_rig_has_no_camera()
    if no_camera:
        pytest.skip(no_camera)
    observation = run_probe(start_tatolabd_running_project, "camera")
    skip_without_the_device(observation)

    # A later frame can recycle before this slow consumer reads it, which is
    # the lifetime contract rather than a fault — those are skipped, not failed.
    # Guarding the count keeps that tolerance from quietly emptying the
    # comparison out: an all-recycled run would satisfy `not mismatches`
    # vacuously and stop locking #1755 at all.
    assert len(observation["comparisons"]) >= observation["frames_the_producer_ran_ahead"] // 2, (
        f"only {len(observation['comparisons'])} of "
        f"{observation['frames_the_producer_ran_ahead']} frames were readable "
        f"({observation['frames_recycled_before_this_probe_read_them']} recycled before "
        f"this probe reached them) — too few to lock the blit source"
    )
    mismatches = [i for i, ok in enumerate(observation["comparisons"]) if not ok]
    assert not mismatches, (
        f"device pixels diverged from host pixels on frames {mismatches} — the blit "
        f"exported a stale ring texture"
    )

    if not observation["a_later_frame_differed"]:
        pytest.skip(
            "every frame this camera produced was identical, so a frame staying still "
            "proves nothing — point the rig at a scene that moves"
        )
    assert observation["held_frame_unchanged"], (
        f"the pixels under a held surface id changed while the producer ran "
        f"{observation['frames_the_producer_ran_ahead']} frames past it — its pool slot "
        f"was rehanded despite the checkout lease"
    )


# ---------------------------------------------------------------------------
# DMA-BUF — the other dialect native code speaks
# ---------------------------------------------------------------------------


@pytest.mark.linux_only_capability(reason="DMA-BUF and OPAQUE_FD are Linux file-descriptor handles")
@pytest.mark.rig_only_capability(reason="DMA-BUF modifiers")
def test_a_dma_buf_fd_round_trips_out_of_and_back_into_the_graph(
    start_tatolabd_running_project,
):
    """The shape third-party native code gets: an fd it can hand to EGL, a V4L2
    output device, or another process — and the way one comes back.

    Export answers from the fds the checkout delivered, costing no round trip.
    Import adopts the fd as a fresh registration the graph can resolve; the
    adopted mapping reads the very pixels the exporter wrote, so the handle is
    genuinely the same memory, not a copy.
    """
    observation = run_probe(start_tatolabd_running_project, "DmaBufExportProbe")
    assert observation["fd_is_real"]
    assert observation["byte_size"] == observation["expected_byte_size"]
    assert observation["fd_closes_cleanly"]
    assert observation["adopted_pixel"] == [21, 43, 65, 87], (
        f"the adopted surface must map the exporter's memory: {observation['adopted_pixel']!r}"
    )
    assert observation["adopted_surface_id"] != observation["exported_surface_id"], (
        "an adoption is a fresh registration, not an alias of the exporter's id"
    )


@pytest.mark.linux_only_capability(reason="DMA-BUF and OPAQUE_FD are Linux file-descriptor handles")
@pytest.mark.rig_only_capability(reason="CUDA")
def test_a_texture_handle_round_trips_across_the_process_boundary(
    start_tatolabd_running_project,
):
    """A kernel output reaches a consumer as the texture itself, both handle
    flavors where the format allows.

    The OPAQUE_FD flavor resolves — the child rebuilt the tiled image on its
    own device — and the kernel's pixels read back through the device export,
    which only happens when the layout chain (dispatch publish, checkout,
    acquire barrier, staging refill) named the truth at every step. Its CPU
    accessors read the same pixels over the host-visible staging, and its
    DMA-BUF export refuses by naming the backing. The
    render-target flavor is kernel-written too and exports the fd native
    code imports — the demo shape. A second resolve after release proves the
    round trip left the frame usable.
    """
    observation = run_probe(start_tatolabd_running_project, "TextureHandleRoundTripProbe")
    assert observation["limited_surface_mints_no_raw_handle"], (
        "raw handles mint only via the Full surface, on every path"
    )
    assert observation["kernel_dispatched"]
    assert observation["opaque_resolved_extent"] == [SURFACE_WIDTH, SURFACE_HEIGHT]
    assert observation["opaque_resolved_format"] == "rgba8_unorm"
    assert observation["opaque_device_pixel"] == FILL_CONSTANT_RGBA, (
        f"the imported texture must read the kernel's own pixels: "
        f"{observation['opaque_device_pixel']!r}"
    )
    assert observation["opaque_cpu_pixel"] == FILL_CONSTANT_RGBA, (
        f"the CPU door over the tiled texture must read the same pixels the "
        f"device tensor did: {observation['opaque_cpu_pixel']!r}"
    )
    assert observation["opaque_cpu_bytes_per_row"] >= SURFACE_WIDTH * 4, (
        f"the staged row pitch must span the row it describes: "
        f"{observation['opaque_cpu_bytes_per_row']!r}"
    )
    assert "OPAQUE_FD" in observation["opaque_export_refusal"], (
        f"the export refusal should name the handle flavor: "
        f"{observation['opaque_export_refusal']!r}"
    )
    assert "export_opaque_fd" in observation["opaque_export_refusal"], (
        f"the refusal must point at the door that answers: {observation['opaque_export_refusal']!r}"
    )
    assert observation["opaque_export_fd_is_real"]
    export_metadata = observation["opaque_export_metadata"]
    assert export_metadata["width"] == SURFACE_WIDTH
    assert export_metadata["height"] == SURFACE_HEIGHT
    assert export_metadata["format"] == "rgba8_unorm"
    assert export_metadata["allocation_byte_size"] >= SURFACE_WIDTH * SURFACE_HEIGHT * 4, (
        "the whole-VkDeviceMemory size can pad past the tight size but never under it"
    )
    # The recipe constants a conforming foreign re-import must reproduce —
    # `new_exported_as_an_opaque_handle`'s hardcoded shape, read back off the wire.
    assert export_metadata["vk_image_tiling"] == 0  # VK_IMAGE_TILING_OPTIMAL
    assert export_metadata["vk_image_usage_flags"] == 0x0F, (
        "TRANSFER_SRC | TRANSFER_DST | SAMPLED | STORAGE"
    )
    assert export_metadata["vk_image_mip_levels"] == 1
    assert export_metadata["vk_image_array_layers"] == 1
    assert export_metadata["vk_image_samples"] == 1
    assert export_metadata["dedicated_allocation"] is True
    assert export_metadata["vk_memory_type_index"] < 32, "VK_MAX_MEMORY_TYPES"
    assert len(export_metadata["exporting_device_uuid_hex"]) == 32
    assert export_metadata["exporting_device_uuid_hex"] != "00" * 16, (
        "an all-zero device UUID binds no device"
    )
    assert observation["opaque_export_fd_closes_cleanly"]
    assert "Resolve its surface id" in observation["unresolved_export_refusal"], (
        f"an acquired-by-name texture holds no fd child-side: "
        f"{observation['unresolved_export_refusal']!r}"
    )
    assert observation["opaque_second_resolve_extent"] == [
        SURFACE_WIDTH,
        SURFACE_HEIGHT,
    ]
    assert observation["rt_export_fd_is_real"]
    assert observation["rt_export_byte_size"] > 0
    assert observation["rt_fd_closes_cleanly"]
    assert "export_dma_buf" in observation["dma_buf_flavor_export_refusal"], (
        f"the DMA-BUF flavor's refusal must mirror the redirect: "
        f"{observation['dma_buf_flavor_export_refusal']!r}"
    )
    assert "export_dma_buf" in observation["pixel_buffer_export_refusal"], (
        f"a pixel buffer's memory fd has a door, and the refusal names it: "
        f"{observation['pixel_buffer_export_refusal']!r}"
    )


# ---------------------------------------------------------------------------
# IOSurface — the macOS raw handle
# ---------------------------------------------------------------------------


@pytest.mark.skipif(sys.platform != "darwin", reason="an IOSurface Mach port is a macOS handle")
@pytest.mark.parametrize("backing", ["pixel_buffer", "texture"])
def test_an_iosurface_port_is_looked_up_and_read_by_native_code_in_the_helper(
    start_tatolabd_running_project, backing
):
    """The macOS raw handle, as a C consumer spells it: the helper exports a
    send right to the surface's IOSurface, a ctypes shim in the same helper
    looks the surface up from the port and reads the very pixels the CPU door
    stored — on a texture whose rows pad, at the surface's own pitch."""
    observation = run_probe(start_tatolabd_running_project, "IOSurfaceExportProbe")[backing]
    export = observation["export"]
    assert observation["ports_are_real"]
    assert observation["looked_up"], "the exported port named no IOSurface"
    assert observation["pixels_match"], (
        f"native code reading the {backing}'s IOSurface did not find the pixels the "
        f"CPU door stored: {observation}"
    )
    assert (observation["width"], observation["height"]) == (export["width"], export["height"])
    assert observation["bytes_per_row"] == export["bytes_per_row"]
    assert export["allocation_byte_size"] >= export["bytes_per_row"] * export["height"]
    recipe = [
        export[field]
        for field in (
            "vk_image_tiling",
            "vk_image_usage_flags",
            "vk_image_mip_levels",
            "vk_image_array_layers",
            "vk_image_samples",
        )
    ]
    if backing == "pixel_buffer":
        assert export["format"] == "bgra32"
        assert recipe == [None] * 5, "a pixel buffer backs no image"
    else:
        assert export["format"] == "rgba8_unorm"
        assert export["bytes_per_row"] > export["width"] * 4, (
            f"the texture's IOSurface did not pad its rows, so the pitch is unproven: {export}"
        )
        # OPTIMAL, one mip, one layer, one sample, and a usage holding every
        # bit the probe asked for — TRANSFER_SRC | SAMPLED | STORAGE |
        # COLOR_ATTACHMENT. COLOR_ATTACHMENT is absent from the wire's
        # absent-default, so only a real parse of the registration reads it.
        tiling, usage, mip_levels, array_layers, samples = recipe
        assert (tiling, mip_levels, array_layers, samples) == (0, 1, 1, 1), recipe
        assert usage & 0x1D == 0x1D, f"requested usage bits missing: {usage:#x}"


@pytest.mark.skipif(sys.platform != "darwin", reason="an IOSurface Mach port is a macOS handle")
def test_each_iosurface_export_is_a_fresh_send_right_the_caller_owns_and_gives_back(
    start_tatolabd_running_project,
):
    """Every export mints its own send right, and each names the same
    surface. The caller's `mach_port_deallocate` of each succeeds and leaves
    the task holding nothing under that name — the right was the caller's
    alone, with no reference the engine keeps or expects back."""
    observations = run_probe(start_tatolabd_running_project, "IOSurfaceExportProbe")
    for backing in ("pixel_buffer", "texture"):
        observation = observations[backing]
        assert observation["ports_are_real"], (backing, observation)
        assert observation["each_export_is_its_own_right"], (backing, observation)
        assert observation["second_port_reads_the_same_pixels"], (backing, observation)
        assert all(held >= 1 for held in observation["references_while_held"]), (
            backing,
            observation,
        )
        assert observation["deallocations"] == [0, 0], (
            f"KERN_SUCCESS for each right the caller owns: {backing} {observation}"
        )
        assert observation["references_after_given_back"] == [0, 0], (
            f"the {backing}'s rights were the caller's alone, so giving them back leaves "
            f"nothing under their names: {observation}"
        )


def test_each_raw_handle_flavor_refuses_by_name_off_its_platform(start_tatolabd_running_project):
    """All three raw-handle methods exist on both binaries. Off its platform
    each refuses, naming the flavor this platform does mint instead of
    leaving the caller an `AttributeError`."""
    observation = run_probe(start_tatolabd_running_project, "RawHandleOffItsPlatformRefusesProbe")
    if sys.platform == "darwin":
        for fd_flavor in ("export_dma_buf", "export_opaque_fd"):
            refusal = observation[fd_flavor]
            assert refusal is not None, f"{fd_flavor} exported on macOS"
            assert f"{fd_flavor} is Linux-only" in refusal, refusal
            assert "export_iosurface" in refusal, refusal
    else:
        refusal = observation["export_iosurface"]
        assert refusal is not None, "export_iosurface exported off macOS"
        assert "export_iosurface is macOS-only" in refusal, refusal
        if sys.platform == "linux":
            assert "export_dma_buf" in refusal and "export_opaque_fd" in refusal, refusal


# ---------------------------------------------------------------------------
# The privileged capability, from a helper process
# ---------------------------------------------------------------------------


def test_the_privileged_capability_works_from_a_helper_process(start_tatolabd_running_project):
    """`ctx.gpu_full_access` is reachable from a `setup` hook running in a
    child: each method is its own escalate round trip to the parent, which runs
    the privileged work against the engine and answers with a real surface.

    `escalate(callback)` is the one thing that refuses, and for a reason the
    message has to carry: what cannot cross the boundary is the callback's
    atomic scope, not the privileged operations — those are all still here.
    """
    observation = run_probe(start_tatolabd_running_project, "PrivilegedCapabilityProbe")
    assert observation["privileged_acquire_shape"] == [SURFACE_HEIGHT, SURFACE_WIDTH, 4]
    assert observation["privileged_surface_id"]
    assert observation["waited_for_device_idle"]
    assert "atomic" in observation["escalate_refusal"], (
        f"the escalate refusal should say what actually cannot cross: "
        f"{observation['escalate_refusal']!r}"
    )
    assert observation["acquired_texture_surface_id"], (
        "a device texture acquires from a helper process and carries the "
        "surface id a kernel dispatch binds"
    )
    assert observation["acquired_texture_extent"] == [SURFACE_WIDTH, SURFACE_HEIGHT]


# ---------------------------------------------------------------------------
# The scoped device-tensor view over a kernel output
# ---------------------------------------------------------------------------


@pytest.mark.rig_only_capability(reason="CUDA")
def test_a_kernel_output_doubles_in_place_through_the_device_tensor_scope(
    start_tatolabd_running_project,
):
    """The demo, in the user's own spelling: `with output.as_device_tensor()
    as tensor: torch.from_dlpack(tensor).mul_(2.0)`.

    The rgba16_float output reaches torch as float16 — the float-format
    acceptance this ticket adds — and the doubled values survive a second
    scope entry, whose blit re-reads the engine's texture: the write-back
    landed in the texture, not just the staging.
    """
    observation = run_probe(start_tatolabd_running_project, "DeviceTensorScopeDoublesAKernelOutputProbe")
    skip_without_the_device(observation)
    assert observation["tensor_dtype"] == "torch.float16"
    assert observation["tensor_shape"] == [SURFACE_HEIGHT, SURFACE_WIDTH, 4]
    assert observation["tensor_device"].startswith(NATURAL_TORCH_DEVICE_TYPE)
    assert observation["filled_pixel"] == [0.25, 0.5, 1.5, 2.0]
    assert observation["doubled_pixel"] == [0.5, 1.0, 3.0, 4.0], (
        "the in-place edit must survive the scope's blit-back into the texture"
    )


@pytest.mark.rig_only_capability(reason="CUDA")
def test_a_raise_inside_the_device_tensor_scope_follows_its_floors_publication_rule(
    start_tatolabd_running_project,
):
    """Owner decision 2026-08-07, per floor. On Linux the scope edits a
    staging, so leaving by a propagating exception discards the write and the
    engine's texture keeps the kernel output it already held. On macOS the
    tensor is the IOSurface itself and publishes per store, so the stores that
    landed before the raise are the frame. On both the exception is not
    suppressed, and the surface — and the kernel writing it — keep working on
    the next frame.
    """
    observation = run_probe(start_tatolabd_running_project, "DeviceTensorScopeDiscardsOnRaiseProbe")
    skip_without_the_device(observation)
    assert observation["exception_propagated"] == "deliberate mid-scope failure"
    if sys.platform == "darwin":
        assert observation["pixel_after_raise"] == [0, 0, 0, 0], (
            f"the direct door publishes per store, so the zeros stored before the "
            f"raise are the frame: {observation['pixel_after_raise']!r}"
        )
    else:
        assert observation["pixel_after_raise"] == FILL_CONSTANT_RGBA, (
            f"a raise mid-scope must leave the pre-scope pixels in place: "
            f"{observation['pixel_after_raise']!r}"
        )
    assert observation["pixel_after_redispatch"] == FILL_CONSTANT_RGBA


@pytest.mark.rig_only_capability(reason="CUDA")
def test_a_raise_inside_the_pixel_buffer_scope_follows_its_floors_publication_rule(
    start_tatolabd_running_project,
):
    """One rule for both scopes (owner, 2026-08-07), per floor: on Linux the
    handle stops publishing a pending device write when the block is left by a
    raise; on macOS the device tensor is the IOSurface itself, so the stores
    that landed before the raise are the frame.
    """
    observation = run_probe(start_tatolabd_running_project, "PixelBufferScopeDiscardsOnRaiseProbe")
    skip_without_the_device(observation)
    assert observation["exception_propagated"] == "deliberate mid-scope failure"
    if sys.platform == "darwin":
        assert observation["pixel_after"] == [0, 0, 0, 0], (
            "the direct door publishes per store, so the zeros stored before the "
            f"raise are the frame: {observation['pixel_after']!r}"
        )
    else:
        assert observation["pixel_after"] == observation["pixel_before"], (
            "a raise inside the with-block must leave the frame's pixels untouched"
        )


@pytest.mark.rig_only_capability(reason="CUDA")
def test_a_pooled_texture_exports_a_device_tensor(start_tatolabd_running_project):
    """Resurrected from #1737 (removed by #1754, carried by #1757): the
    texture-first blit arm serves an acquired pooled texture through the
    handle itself — registration at acquire keys the export, and the tensor
    is device memory of the texture's extent."""
    observation = run_probe(start_tatolabd_running_project, "PooledTextureExportProbe")
    skip_without_the_device(observation)
    assert observation["texture_surface_id"]
    if observation["texture_device"][0] != NATURAL_DLPACK_DEVICE:
        pytest.skip(f"no usable device runtime: {observation['texture_device']}")
    assert observation["texture_tensor_shape"] == [SURFACE_HEIGHT, SURFACE_WIDTH, 4]
    assert observation["texture_tensor_device"].startswith(NATURAL_TORCH_DEVICE_TYPE)


@pytest.mark.rig_only_capability(reason="CUDA")
def test_no_acquire_texture_usage_can_close_the_device_tensor_scope(
    start_tatolabd_running_project,
):
    """`acquire_texture` implies `copy_src | copy_dst`, so the usage tokens an
    author spells cannot leave a texture unable to blit out or take the blit
    back. The spellings that used to refuse now enter.

    The copy guard itself is untouched — it still refuses a registration that
    genuinely lacks the usage, which Python cannot mint — and keeps its
    coverage engine-side, over images built without the bits.
    """
    observation = run_probe(
        start_tatolabd_running_project,
        "DeviceTensorScopeTakesEveryAcquiredTextureProbe",
    )
    skip_without_the_device(observation)
    assert observation["scope_over_one_token"] == "entered", (
        f"one usage token is enough — the copy bits ride every acquire: "
        f"{observation['scope_over_one_token']!r}"
    )
    assert observation["scope_over_copy_src_only"] == "entered", (
        f"a copy_dst-less spelling still reaches the implied mask: "
        f"{observation['scope_over_copy_src_only']!r}"
    )
