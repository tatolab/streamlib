# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Which audio devices an audio-gated test plays to and captures from: the engine's
virtual audio device fixture, a PipeWire null sink, and that sink's monitor, never
the machine's own speaker or microphone.

The fixture is `runtime/streamlib-engine/tests/fixtures/virtual_audio_device.sh`,
which the engine's own audio tests drive too: it reaches the user's PipeWire
session, needs no root and no sound card, and leaves nothing behind once stopped.
"""

from __future__ import annotations

import subprocess
from dataclasses import dataclass

from runtime_unit_under_test import REPOSITORY_ROOT

VIRTUAL_AUDIO_DEVICE_FIXTURE = (
    REPOSITORY_ROOT / "runtime/streamlib-engine/tests/fixtures/virtual_audio_device.sh"
)

#: How a PipeWire device id names what a sink plays, as a capture device.
MONITOR_OF_A_SINK_SUFFIX = ".monitor"

FIXTURE_TIMEOUT_SECONDS = 30.0


@dataclass(frozen=True)
class VirtualAudioDevices:
    """The null sink a speaker plays to, and the capture device a microphone reads: its monitor."""

    playback_device_id: str
    capture_device_id: str


def _the_fixture(verb: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        ["bash", str(VIRTUAL_AUDIO_DEVICE_FIXTURE), verb],
        capture_output=True,
        text=True,
        check=False,
        timeout=FIXTURE_TIMEOUT_SECONDS,
    )


def reason_this_rig_has_no_virtual_audio_device() -> str | None:
    """Why the virtual audio device cannot be made here, or None when it can."""
    checked = _the_fixture("check")
    if checked.returncode != 0:
        return (
            checked.stdout + checked.stderr
        ).strip() or "the virtual audio device fixture failed"
    return None


def start_the_virtual_audio_devices() -> VirtualAudioDevices:
    """Make the null sink, or find the one made before, and name it and its monitor."""
    started = _the_fixture("start")
    if started.returncode != 0:
        raise RuntimeError(
            f"the virtual audio device did not start: {(started.stdout + started.stderr).strip()}"
        )
    sink = started.stdout.strip().splitlines()[-1]
    return VirtualAudioDevices(
        playback_device_id=sink, capture_device_id=f"{sink}{MONITOR_OF_A_SINK_SUFFIX}"
    )


def stop_the_virtual_audio_devices() -> None:
    """Destroy the null sink; a sink left behind fails, as it could become the session's default."""
    stopped = _the_fixture("stop")
    if stopped.returncode != 0:
        raise RuntimeError(
            f"the virtual audio device was not destroyed: {(stopped.stdout + stopped.stderr).strip()}"
        )
