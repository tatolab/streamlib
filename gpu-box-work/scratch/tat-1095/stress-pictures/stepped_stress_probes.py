# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only
"""Temporary: the pose the cubes are held at, and every picture of a stress project hashed."""

import hashlib, json, os, time, traceback
from dataclasses import dataclass
from typing import Annotated, Callable

import numpy
from tatolab.sdk import Input, InputPin, RuntimeContextLimitedAccess, State, Stateful, StreamDelivery, Texture, Time, log, node

RESULT_MARKER = "MARKER:PROBE_RESULT "
OUT = os.path.expanduser("~/worktrees/scratch/tat-1095/pictures-out")
STEP_NS, HELD_STEPS = 16_000_000, 12
POSES = (-0.1, 0.037, 0.1, -0.052, 0.071, 0.0)
WARM_SECONDS = 60.0


@dataclass(frozen=True)
class Began:
    at_ns: int = 0
    began: bool = False


@node
def PoseHeldForSteps(*, now: Time, previous: State[Began]) -> Stateful[float, Began]:
    """One of the poses, the next every `HELD_STEPS` steps."""
    began = previous if previous.began else Began(now, True)
    return POSES[((now - began.at_ns) // (STEP_NS * HELD_STEPS)) % len(POSES)], began


@node(execution="reactive")
def HashesEachPictureOnceWarm(
    *,
    pictures_hashed: Input[int] = Input(482),
    keep_every: Input[int] = Input(40),
    picture: InputPin[Annotated[Texture, StreamDelivery("ordered")]],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Hashes the pictures after the first minute, each with its place since the first one drawn."""
    place, first_at, done, hashed, kept = -1, 0.0, False, [], set()

    def report(observation: dict) -> None:
        log.info(RESULT_MARKER + json.dumps({"probe": "stress pictures", "pid": os.getpid(), **observation}))

    def each_frame(frame_ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal place, first_at, done
        frame = picture.read()
        if frame is None or done:
            return
        try:
            if place >= 0 and time.monotonic() - first_at < WARM_SECONDS:
                place += 1
                return
            with frame.cpu() as pixels:
                held = numpy.ascontiguousarray(pixels)
                if place < 0:
                    if not held.any():
                        return
                    place, first_at = 0, time.monotonic()
                    return
                place += 1
                digest = hashlib.sha256(held.tobytes()).hexdigest()
                hashed.append([place, frame.timestamp_ns, digest])
                keep = digest not in kept and len(kept) < 90 and (keep_every.get() == 1 or place % 241 % keep_every.get() == 0)
                if keep:
                    kept.add(digest)
                    os.makedirs(f"{OUT}/{os.getpid()}", exist_ok=True)
                    numpy.save(f"{OUT}/{os.getpid()}/{digest[:16]}.npy", held)
            if len(hashed) == pictures_hashed.get():
                done = True
                os.makedirs(f"{OUT}/{os.getpid()}", exist_ok=True)
                with open(f"{OUT}/{os.getpid()}/pictures.json", "w") as file:
                    json.dump({"shape": list(held.shape), "dtype": str(held.dtype), "pictures": hashed}, file)
                report({"hashed": len(hashed)})
        except BaseException:  # noqa: BLE001
            done = True
            report({"failure": traceback.format_exc()})

    return each_frame
