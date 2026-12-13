# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The cast-claim contract, over a live camera, in the real placement.

`[surface-id-lifetime-contract]` says the claim on a frame's pixels is taken
when a Texture read builds its `Texture` and released when that object drops,
after which the frame's id rides pool depth like any other. Both halves are
load-bearing: the first is what lets a node outlive the producer's ring,
and the second is what keeps a dropped frame from pinning a slot.

Proving it needs all the real parts at once — a producer whose pool actually
cycles, a consumer one process away, and the surface-share service between
them — so these start a `cast_claim_projects` project on `tatolabd` against the
rig's camera (`camera_under_test`) and assert on the probe's own report. The
A/B is the whole design: the two probes differ in one line, holding the
`Texture` versus dropping it, and must reach opposite outcomes. Either one passing alone
proves little.

`[cast-object-tensor-protocol]` then says that same object *is* the tensor
protocol: `torch.from_dlpack(frame)` straight off the read, GPU-resident, with
the resolve and the lock absorbed. That half is proven here for the `Texture` a
Texture read returns. Its write doors close the gradient, and the only place they can be proven
is one with a real producer behind the frame: an edit through `writable()` or
`cpu()` is checked by resolving the surface again from scratch, because
published means every *other* holder observes it.

Every test here is `requires_gpu`, but they do not all need the same
hardware. The lifetime pair and the camera write-door pair are camera-gated;
the rest drive the engine's native test pattern. The device-side tensor pair,
the GPU write door and the bare-view pair need CUDA — the bare view asserts
the read advertises `kDLCUDA` — and the CPU write-door pair needs a device and
nothing else. Each gate skips by name, so a missing camera or a CPU-only torch
reads as what it is rather than as a failure of the capability.

The write doors are proven against both sources deliberately. A producer that
published an internal transient under the frame's id would leave the
test-pattern cases passing while every camera edit went somewhere no in-process
consumer looks — which is exactly the defect #1932 fixed, and exactly what the
camera pair now guards.
"""

import sys
from collections.abc import Callable

import pytest

import cast_claim_projects
from camera_under_test import reason_this_rig_has_no_camera
from device_exchange_probes import NATURAL_DLPACK_DEVICE, NATURAL_TORCH_DEVICE_TYPE
from runtime_process_under_test import RuntimeProcessUnderTest

pytestmark = pytest.mark.requires_gpu

PROJECT_BY_PROBE_AND_SOURCE = {
    (
        "TheHeldImageFrameKeepsItsSlotProbe",
        "camera",
    ): cast_claim_projects.the_held_image_frame_keeps_its_slot_probe_off_the_camera,
    (
        "ADroppedImageFrameReleasesItsSlotProbe",
        "camera",
    ): cast_claim_projects.a_dropped_image_frame_releases_its_slot_probe_off_the_camera,
    (
        "TheImageFrameReachesItsPixelsBareProbe",
        "test_pattern",
    ): cast_claim_projects.the_image_frame_reaches_its_pixels_bare_probe_off_the_test_pattern,
    (
        "TheImageFrameReachesItsPixelsAsADeviceTensorProbe",
        "camera",
    ): cast_claim_projects.the_image_frame_reaches_its_pixels_as_a_device_tensor_probe_off_the_camera,
    (
        "TheGpuWriteDoorEditsTheFrameProbe",
        "test_pattern",
    ): cast_claim_projects.the_gpu_write_door_edits_the_frame_probe_off_the_test_pattern,
    (
        "TheGpuWriteDoorEditsTheFrameProbe",
        "camera",
    ): cast_claim_projects.the_gpu_write_door_edits_the_frame_probe_off_the_camera,
    (
        "ARaiseInsideTheGpuWriteDoorDiscardsTheEditProbe",
        "test_pattern",
    ): cast_claim_projects.a_raise_inside_the_gpu_write_door_discards_the_edit_probe_off_the_test_pattern,
    (
        "TheCpuWriteDoorEditsTheFrameProbe",
        "test_pattern",
    ): cast_claim_projects.the_cpu_write_door_edits_the_frame_probe_off_the_test_pattern,
    (
        "TheCpuWriteDoorEditsTheFrameProbe",
        "camera",
    ): cast_claim_projects.the_cpu_write_door_edits_the_frame_probe_off_the_camera,
    (
        "ARaiseInsideTheCpuWriteDoorPropagatesProbe",
        "test_pattern",
    ): cast_claim_projects.a_raise_inside_the_cpu_write_door_propagates_probe_off_the_test_pattern,
    (
        "AnInnerCpuDoorKeepsTheOuterEditProbe",
        "test_pattern",
    ): cast_claim_projects.an_inner_cpu_door_keeps_the_outer_edit_probe_off_the_test_pattern,
    (
        "AnInnerGpuWriteDoorKeepsTheOuterEditProbe",
        "test_pattern",
    ): cast_claim_projects.an_inner_gpu_write_door_keeps_the_outer_edit_probe_off_the_test_pattern,
    (
        "ACpuDoorInsideAGpuWriteDoorKeepsTheOuterEditProbe",
        "test_pattern",
    ): cast_claim_projects.a_cpu_door_inside_a_gpu_write_door_keeps_the_outer_edit_probe_off_the_test_pattern,
}


def run_claim_probe(
    start_tatolabd_running_project: "Callable[..., RuntimeProcessUnderTest]",
    probe_class_name: str,
    source: str = "camera",
) -> dict:
    """One probe, one observation dict — or a failure carrying the probe's own
    traceback, which names the cause better than a missing marker."""
    if source == "camera":
        no_camera = reason_this_rig_has_no_camera()
        if no_camera:
            pytest.skip(no_camera)
    tatolabd = start_tatolabd_running_project(PROJECT_BY_PROBE_AND_SOURCE[(probe_class_name, source)])
    observation = tatolabd.await_marker("PROBE_RESULT")
    tatolabd.interrupt()
    tatolabd.await_clean_exit()
    assert isinstance(observation, dict), f"no parseable probe result:\n{tatolabd.stderr_text}"
    if "failure" in observation:
        pytest.fail(f"the probe raised in its node interpreter:\n{observation['failure']}")
    return observation


def _require_a_moving_scene(observation: dict) -> None:
    """A camera pointed at a still wall cannot fail either probe: unchanged
    pixels are what a held frame is supposed to show, and also what an
    overwritten slot shows when nothing moved."""
    if not observation["the_source_produced_a_different_picture"]:
        pytest.skip(
            "every frame this camera produced was identical, so a frame staying "
            "still proves nothing — point the rig at a scene that moves"
        )


@pytest.mark.rig_only_capability(reason="a camera")
def test_a_held_image_frame_claims_its_slot_and_outlives_the_producers_ring(
    start_tatolabd_running_project,
):
    """A Texture read takes the claim, and holding the `Texture` is what keeps
    the producer off that slot.

    No handle, no view, no context manager — the frame alone. A lease that rode
    any of those instead would release at `close()` and let the camera recycle
    the slot underneath a consumer that is still holding the frame.
    """
    observation = run_claim_probe(
        start_tatolabd_running_project, "TheHeldImageFrameKeepsItsSlotProbe"
    )
    _require_a_moving_scene(observation)

    assert observation["claim_taken"] is True, (
        "the read must offer the cast a claim; a frame that took none is "
        "protected by pool depth alone"
    )
    assert not observation["late_read_refused_as_recycled"], (
        "the held frame's id was refused as recycled after the producer ran "
        f"{observation['frames_the_producer_ran_ahead']} frames past it: "
        f"{observation['late_read_refusal']}"
    )
    assert observation["held_frame_unchanged"], (
        "the pixels under the held surface id changed while the producer ran "
        f"{observation['frames_the_producer_ran_ahead']} frames past it — the "
        "claim did not keep its pool slot"
    )


@pytest.mark.rig_only_capability(reason="a camera")
def test_a_dropped_image_frame_releases_its_slot_and_is_refused_once_the_slot_cycles(
    start_tatolabd_running_project,
):
    """The control: the claim ends when the `Texture` drops.

    What the contract owes a consumer that keeps only the id is not protection
    it let go of, but a *loud* failure: outwaiting pool depth is an error
    naming the recycling, never somebody else's pixels served silently.
    """
    observation = run_claim_probe(
        start_tatolabd_running_project, "ADroppedImageFrameReleasesItsSlotProbe"
    )
    _require_a_moving_scene(observation)

    assert observation["claim_taken"] is True, (
        "the read must offer the frame a claim, so the control differs from the "
        "held probe only in dropping it"
    )
    assert observation["late_read_refused_as_recycled"], (
        "the recycled id resolved instead of being refused — a stale id "
        "serving the slot's newer pixels is the silent wrongness this "
        "contract exists to make impossible"
    )
    assert "recycled frame" in (observation["late_read_refusal"] or ""), (
        "the refusal must name the recycling so a reader learns the rule at "
        f"the point of failure, got: {observation['late_read_refusal']!r}"
    )


# ---- the bare tensor protocol, against a real published surface ------------


def _assert_the_bare_view_is_this_frames_pixels(observation: dict) -> None:
    """What every host-side bare-protocol probe must show, whichever type read
    the bag. The seam is entirely real here — a resolved handle, a read-only
    lock and a capsule the engine minted; only the consumer is plain numpy."""
    assert observation["claim_taken"] is True, (
        "the view rides the claim, so a frame that took none has no stable pixels to export"
    )
    assert observation["device_the_object_advertised"][0] == NATURAL_DLPACK_DEVICE, (
        "the bare read path is GPU-resident: the object must advertise the "
        f"platform's device ({NATURAL_DLPACK_DEVICE}), and a host answer here "
        "means the device export silently downgraded"
    )
    assert observation["pixels_are_not_all_zero"], (
        "an all-zero surface would make the comparison below vacuous"
    )
    assert (
        observation["host_view_shape"]
        == observation["host_view_shape_through_the_resolve_and_lock"]
    )
    assert observation["the_bare_view_is_the_same_pixels"], (
        "the bare view must be this frame's pixels, not merely a valid view over some surface"
    )


@pytest.mark.rig_only_capability(reason="CUDA")
def test_the_image_frame_reaches_its_pixels_with_no_ceremony(
    start_tatolabd_running_project,
):
    """The `Texture` a Texture read returns hands its pixels to a DLPack
    consumer with no `resolve_surface`, no `lock` and no context manager, and
    they are the surface's own pixels."""
    observation = run_claim_probe(
        start_tatolabd_running_project,
        "TheImageFrameReachesItsPixelsBareProbe",
        source="test_pattern",
    )

    _assert_the_bare_view_is_this_frames_pixels(observation)


# ---- the device half: a GPU package eating the bare capsule ----------------


def _assert_the_bare_device_tensor_is_this_frames_pixels(observation: dict) -> None:
    assert observation["claim_taken"] is True
    assert observation["tensor_device"].startswith(NATURAL_TORCH_DEVICE_TYPE), (
        "`torch.from_dlpack(frame)` must land on the GPU — a host tensor here "
        "means the device export silently downgraded"
    )
    assert observation["tensor_shape"] == observation["tensor_shape_through_the_resolve_and_lock"]
    assert (
        observation["checksum_through_the_bare_view"]
        == observation["checksum_through_the_resolve_and_lock"]
    )


def _require_a_device_consumer() -> None:
    """These need a torch built for the platform's device in the venv, which a
    rig does not necessarily have. Skipped rather than failed: what is missing
    is the consumer, not the capability under test."""
    torch = pytest.importorskip("torch")
    if not torch.accelerator.is_available():
        pytest.skip(
            f"torch in this venv has no {NATURAL_TORCH_DEVICE_TYPE} "
            "backend, so it cannot eat the device capsule"
        )


@pytest.mark.rig_only_capability(reason="CUDA")
def test_the_image_frame_reaches_torch_as_a_device_tensor(
    start_tatolabd_running_project,
):
    """`torch.from_dlpack(frame)` off a live camera frame, in a real helper
    placement — the shortest spelling is the fast path, and it is GPU-resident.
    """
    _require_a_device_consumer()
    observation = run_claim_probe(
        start_tatolabd_running_project, "TheImageFrameReachesItsPixelsAsADeviceTensorProbe"
    )

    _assert_the_bare_device_tensor_is_this_frames_pixels(observation)


# ---- the write doors: an edit through the object, seen on the surface -------


def _assert_the_edit_reached_the_surface(observation: dict) -> None:
    assert observation["claim_taken"] is True
    assert observation["the_frame_did_not_already_carry_the_edit"], (
        "the producer happened to send exactly the edit, so the surface "
        "carrying it afterwards proves nothing"
    )
    assert observation["the_edited_rows_carry_the_edit"], (
        "a fresh resolve of the same surface does not show the edit, so the "
        "block edge published nothing"
    )
    assert observation["the_rest_of_the_frame_is_untouched"], (
        "the frame outside the edited rows changed too, so what landed was an "
        "overwrite rather than an edit of the frame that was read"
    )


@pytest.mark.rig_only_capability(reason="CUDA")
def test_a_gpu_edit_through_the_write_door_is_on_the_surface_after_the_block(
    start_tatolabd_running_project,
):
    """`with frame.writable() as t:` over a live frame, in a real helper placement:
    a GPU package edits in place and the surface carries the edit once the
    block ends, which is what every other holder observes.

    Sourced from the native test pattern rather than the camera deliberately —
    see the refusal test below, which is why a camera frame cannot take this
    door at all."""
    _require_a_device_consumer()
    observation = run_claim_probe(
        start_tatolabd_running_project,
        "TheGpuWriteDoorEditsTheFrameProbe",
        source="test_pattern",
    )

    _assert_the_edit_reached_the_surface(observation)


@pytest.mark.rig_only_capability(reason="CUDA")
def test_a_raise_inside_the_gpu_write_door_follows_its_floors_publication_rule(
    start_tatolabd_running_project,
):
    """The other half of the one write rule, per floor. On Linux a half-written
    view blitted back would publish a torn frame that surfaces as corruption
    somewhere downstream rather than at the `raise`, so the write is dropped.
    On macOS the device tensor is the IOSurface itself and publishes per store,
    so the stores that landed before the raise are the frame and nothing else
    changed. On both the exception still reaches the caller."""
    _require_a_device_consumer()
    observation = run_claim_probe(
        start_tatolabd_running_project,
        "ARaiseInsideTheGpuWriteDoorDiscardsTheEditProbe",
        source="test_pattern",
    )

    assert observation["claim_taken"] is True
    assert observation["the_exception_propagated"], (
        "the scope suppressed the raise, which no write scope may do"
    )
    if sys.platform == "darwin":
        _assert_the_edit_reached_the_surface(observation)
    else:
        assert observation["the_surface_still_holds_the_frame_the_producer_sent"]


def test_a_cpu_edit_through_the_write_door_is_on_the_surface_after_the_block(
    start_tatolabd_running_project,
):
    """The named slow path against a real surface, with plain numpy as the
    consumer: `with frame.cpu() as img:` reaches the host mapping and the edit
    is the surface's own afterwards."""
    observation = run_claim_probe(
        start_tatolabd_running_project,
        "TheCpuWriteDoorEditsTheFrameProbe",
        source="test_pattern",
    )

    _assert_the_edit_reached_the_surface(observation)


def test_a_raise_inside_the_cpu_write_door_propagates_and_closes_the_scope(
    start_tatolabd_running_project,
):
    """What the CPU door can honestly promise on its exception path.

    The host view is the surface's own mapping, so bytes already written are
    already in the frame — there is no staging to drop, and this asserts no
    discard. What it does assert is the half that is real: the raise is never
    suppressed, and the scope closes cleanly enough that the surface is still
    reachable afterwards.
    """
    observation = run_claim_probe(
        start_tatolabd_running_project,
        "ARaiseInsideTheCpuWriteDoorPropagatesProbe",
        source="test_pattern",
    )

    assert observation["claim_taken"] is True
    assert observation["the_exception_propagated"]
    assert observation["the_door_opens_again_after_a_raise"]


@pytest.mark.rig_only_capability(reason="a camera")
def test_a_gpu_edit_of_a_camera_frame_is_on_the_surface_after_the_block(
    start_tatolabd_running_project,
):
    """The same GPU door against a live camera frame.

    A camera publishes one picture under one id — its capture ring is its own
    scratch space and answers to nothing outside it — so a camera frame takes
    an edit exactly like any other single-backed frame, and a fresh resolve
    shows it. Locked separately from the test-pattern case because the camera
    is the source the product's first-run app actually uses, and because a
    producer that leaked an internal texture under the published id would
    make this refuse while the test-pattern case kept passing.
    """
    _require_a_device_consumer()
    observation = run_claim_probe(start_tatolabd_running_project, "TheGpuWriteDoorEditsTheFrameProbe")

    _assert_the_edit_reached_the_surface(observation)


@pytest.mark.rig_only_capability(reason="a camera")
def test_a_cpu_edit_of_a_camera_frame_is_on_the_surface_after_the_block(
    start_tatolabd_running_project,
):
    """The CPU door's half of the same claim, with plain numpy as the
    consumer and no CUDA anywhere in it."""
    observation = run_claim_probe(start_tatolabd_running_project, "TheCpuWriteDoorEditsTheFrameProbe")

    _assert_the_edit_reached_the_surface(observation)


def test_an_inner_cpu_door_over_the_same_frame_keeps_the_outer_edit(
    start_tatolabd_running_project,
):
    """`with frame.cpu()` nested in another over the same frame: the inner
    door opens or is refused by name, and the outer edit, written on both
    sides of it, is on the surface once the outer block ends."""
    observation = run_claim_probe(
        start_tatolabd_running_project,
        "AnInnerCpuDoorKeepsTheOuterEditProbe",
        source="test_pattern",
    )

    _assert_the_edit_reached_the_surface(observation)


@pytest.mark.rig_only_capability(reason="CUDA")
def test_an_inner_gpu_write_door_over_the_same_frame_is_refused_and_keeps_the_outer_edit(
    start_tatolabd_running_project,
):
    """`with frame.writable()` nested in another over the same frame shares
    the outer scope's staging and pending edit, so on Linux it is refused by
    name; the outer edit, written on both sides of it, still lands."""
    _require_a_device_consumer()
    observation = run_claim_probe(
        start_tatolabd_running_project,
        "AnInnerGpuWriteDoorKeepsTheOuterEditProbe",
        source="test_pattern",
    )

    if sys.platform != "darwin":
        assert observation["the_inner_door_was_refused_by_name"]
    _assert_the_edit_reached_the_surface(observation)


@pytest.mark.rig_only_capability(reason="CUDA")
def test_a_cpu_edit_inside_a_gpu_write_door_over_the_same_frame_is_refused(
    start_tatolabd_running_project,
):
    """`with frame.cpu()` writing inside `with frame.writable()` before the
    outer scope's first tensor: on Linux the outer scope holds the frame's
    pool slot from its entry, so the inner edit is refused by name rather
    than overwritten at the outer scope's exit, and the outer edit lands."""
    _require_a_device_consumer()
    observation = run_claim_probe(
        start_tatolabd_running_project,
        "ACpuDoorInsideAGpuWriteDoorKeepsTheOuterEditProbe",
        source="test_pattern",
    )

    if sys.platform != "darwin":
        assert observation["the_inner_door_was_refused_by_name"]
        _assert_the_edit_reached_the_surface(observation)
