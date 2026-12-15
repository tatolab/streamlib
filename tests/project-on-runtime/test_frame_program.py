# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Retained frame programs, from a Python node in its own helper process.

A program is declared once over the node's socket; each frame after runs from a delta handed to
the engine through shared memory. What is worth breaking a build over: a hundred frames send not
one byte over the node's socket after the first, and still draw what each frame set; a
declaration the engine refuses raises in the node, naming why; and a render area following the
program's extent draws at a new extent without a declaration, and at a new fixed shape once
declared again.

Every probe runs in its own node interpreter and reports one `MARKER:PROBE_RESULT` JSON line;
each test starts the probe's project on `tatolabd` and asserts on that line.
"""

from collections.abc import Callable

import pytest

import frame_program_projects
from runtime_process_under_test import RuntimeProcessUnderTest

pytestmark = pytest.mark.requires_gpu

PROBE_PROJECTS = {
    "HundredFramesOfAProgramProbe": frame_program_projects.hundred_frames_of_a_program_probe_alone,
    "RefusedFrameProgramDeclarationProbe": (
        frame_program_projects.refused_frame_program_declaration_probe_alone
    ),
    "ResizedFrameProgramProbe": frame_program_projects.resized_frame_program_probe_alone,
    "ImportingFrameProgramReader": frame_program_projects.an_upstream_frame_imported_into_a_frame_program,
    "HistoryFallbackFrameProgramProbe": frame_program_projects.history_fallback_frame_program_probe_alone,
    "TensorWrittenBeforeAFrameProgramProbe": (
        frame_program_projects.tensor_written_before_a_frame_program_probe_alone
    ),
}

RED = [255, 0, 0, 255]
GREEN = [0, 255, 0, 255]
BLUE = [0, 0, 255, 255]
BLACK = [0, 0, 0, 255]
WHITE = [255, 255, 255, 255]


def run_probe(
    start_tatolabd_running_project: "Callable[..., RuntimeProcessUnderTest]", probe_class_name: str
) -> dict:
    """One probe, one observation dict, or a failure carrying the probe's own traceback."""
    tatolabd = start_tatolabd_running_project(PROBE_PROJECTS[probe_class_name])
    observation = tatolabd.await_marker("PROBE_RESULT")
    tatolabd.interrupt()
    tatolabd.await_clean_exit()
    assert isinstance(observation, dict), f"no parseable probe result:\n{tatolabd.stderr_text}"
    if "failure" in observation:
        pytest.fail(f"the probe raised in its node interpreter:\n{observation['failure']}")
    return observation


def test_a_hundred_frames_send_nothing_on_the_nodes_socket_after_the_first_and_each_draws(
    start_tatolabd_running_project,
):
    """The count of bytes the engine read from the node's socket, as each frame's answer carries
    it, is the same after the hundredth frame, and after a settle, as after the first: every frame
    after the first travels in shared memory. The GPU times of every frame counted arrive exactly
    once, named by the program's passes, and never before their frame. The color the last frame set is what the node's
    texture, and the frame it exported, hold."""
    observed = run_probe(start_tatolabd_running_project, "HundredFramesOfAProgramProbe")

    assert observed["frames_ran"] == 100, observed
    ticks = observed["ticks"]
    assert len(ticks) == 101 and ticks == sorted(set(ticks)), ticks
    assert observed["bytes_after_the_first_frame"] > 0, (
        "the declaration crossed the socket before the first frame"
    )
    assert observed["bytes_after_the_hundredth_frame"] == observed["bytes_after_the_first_frame"], (
        "a frame after the first sent bytes over the node's socket: "
        f"{observed['bytes_after_the_first_frame']} after the first, "
        f"{observed['bytes_after_the_hundredth_frame']} after the hundredth"
    )
    assert observed["bytes_after_settling"] == observed["bytes_after_the_first_frame"], observed
    # A tick's GPU times are carried once its batch is found complete, which a later tick reads
    # as it starts, or its own once it waited for its batch; the node runs further frames until
    # every counted tick's have arrived. A dropped tick submits nothing, so it has none.
    assert observed["arrivals_of_each_counted_tick"] == [1] * 101, observed["arrivals_of_each_counted_tick"]
    assert observed["arrivals_of_a_dropped_tick"] == 0, observed
    assert observed["pass_names_of_each_arrival"] == [["paint", "export"]], observed
    assert not observed["a_frame_carried_a_later_ticks_times"], observed
    expected = [round(channel * 255) for channel in observed["last_drawn_color"]]
    assert observed["drawn"] == [expected], observed["drawn"]
    assert observed["exported"] == [expected], observed["exported"]


def test_a_declaration_the_engine_refuses_raises_in_the_node_naming_why(
    start_tatolabd_running_project,
):
    """Refused by the engine, not the node: a per-frame uniform buffer past a delta's 16 KiB arena,
    and a per-frame viewport and scissor of a draw whose render area follows the program's extent.
    Each raises `FrameProgramRefused` as its declaration scope is left, names the program and the
    cause, and leaves the program undeclared; a program declared after them runs."""
    observed = run_probe(start_tatolabd_running_project, "RefusedFrameProgramDeclarationProbe")

    assert observed["reached_past_the_scope"] == {}, observed
    over_the_arena_type, over_the_arena = observed["refusals"]["over_the_arena"]
    assert over_the_arena_type == "FrameProgramRefused", over_the_arena_type
    assert "over-the-arena" in over_the_arena, over_the_arena
    assert "uniform buffer `large`" in over_the_arena, over_the_arena
    assert "past the 16384 bytes of a delta's arena" in over_the_arena, over_the_arena
    scissor_type, scissor = observed["refusals"]["scissor_of_the_extent"]
    assert scissor_type == "FrameProgramRefused", scissor_type
    assert "scissor-of-the-extent" in scissor, scissor
    assert "follows the program's extent" in scissor, scissor
    assert observed["epochs_after_the_refusals"] == [None, None], observed
    assert observed["accepted_drew"] == [GREEN], observed


def test_a_render_area_following_the_extent_draws_after_a_resize_and_after_a_declaration_again(
    start_tatolabd_running_project,
):
    """Read back after each frame: the painted color fills exactly the render area, the rest of the
    target cleared black. At extent A it is A; after a frame sets extent B, with no declaration, it
    is B under the same epoch; declared again with the area fixed at a third shape, the next frame
    runs the new epoch over that shape."""
    observed = run_probe(start_tatolabd_running_project, "ResizedFrameProgramProbe")

    assert observed["at_extent_a"] == {"inside": [RED], "outside": [BLACK]}, observed
    assert observed["after_the_extent_changed"] == {"inside": [GREEN], "outside": [BLACK]}, observed
    assert observed["epoch_after_the_extent_changed"] == observed["epoch_of_the_extent"], observed
    assert observed["epoch_declared_again"] != observed["epoch_of_the_extent"], observed
    assert observed["after_the_declaration_again"] == {"inside": [BLUE], "outside": [BLACK]}, observed


def test_a_frame_an_upstream_node_published_is_imported_and_drawn_each_frame(
    start_tatolabd_running_project,
):
    """Behind the producer of two rendered halves, the reader first runs a frame importing
    nothing with its copy disabled, then imports each frame it reads into its program's imported
    slot and copies it into a texture it holds: the texture holds the producer's two halves."""
    observed = run_probe(start_tatolabd_running_project, "ImportingFrameProgramReader")

    assert observed["importing_nothing_ran"] is True, observed
    assert observed["frames_imported"] == 3, observed
    assert observed["halves"] == {"left": [RED], "right": [BLUE]}, observed


def test_a_previous_view_reads_its_fallback_until_written_and_again_once_reset(
    start_tatolabd_running_project,
):
    """The first frame's previous views were never written: `trail` reads its clear, black, and
    `glow`, through its selector, the fallback the frame paints green. The second frame's read
    what the first painted, red. A frame resetting both reads the fallbacks again."""
    observed = run_probe(start_tatolabd_running_project, "HistoryFallbackFrameProgramProbe")

    assert observed["first"] == {"trail": [BLACK], "glow": [GREEN]}, observed
    assert observed["second"] == {"trail": [RED], "glow": [RED]}, observed
    assert observed["reset"] == {"trail": [BLACK], "glow": [GREEN]}, observed


def test_a_frame_draws_what_torch_wrote_on_the_cuda_device_just_before_it(
    start_tatolabd_running_project,
):
    """Torch queues a long run of work on the CUDA device and then writes the frame's color into a
    tensor the program binds, or one a selector of it chooses as its second candidate, without
    synchronizing: each frame draws that color, so the frame's GPU work waits for torch's write. The CUDA device and torch are the rig's, from
    `uv sync --group rig`; a process with neither says so and this asserts nothing more."""
    observed = run_probe(start_tatolabd_running_project, "TensorWrittenBeforeAFrameProgramProbe")
    if "no_cuda_device_here" in observed:
        return

    for read_through in ("bound", "chosen_through_a_selector"):
        frames = observed[read_through]
        wrong = [frame for frame in frames if frame["drawn"] != [frame["expected"]]]
        assert len(frames) == 12 and wrong == [], (
            f"frames reading the tensor {read_through} drew before torch's write landed: {wrong}"
        )
