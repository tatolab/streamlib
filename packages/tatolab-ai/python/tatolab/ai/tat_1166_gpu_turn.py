# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""TAT-1166 experiment: how a model takes its turn at the GPU, and when each part happened."""

from __future__ import annotations

import fcntl
import os

from tatolab.sdk import log, monotonic_now_ns

LOCK_FILE = os.path.expanduser("~/worktrees/tat-1166-gpu-sharing/target/tat-1166-gpu-turn.lock")


class GpuTurn:
    """One node's turns: `paced`, `locked` (paced, inside one machine-wide flock) or `unpaced`."""

    def __init__(self, model: str) -> None:
        self.model = model
        self.lock_fd = -1
        self.asked_ns = self.held_ns = self.began_ns = self.synced_ns = 0
        self.locked = False

    def ask(self, how: str) -> None:
        self.asked_ns = monotonic_now_ns()
        if how == "locked":
            if self.lock_fd < 0:
                self.lock_fd = os.open(LOCK_FILE, os.O_RDWR | os.O_CREAT | os.O_CLOEXEC, 0o644)
            fcntl.flock(self.lock_fd, fcntl.LOCK_EX)
            self.locked = True
        self.held_ns = monotonic_now_ns()

    def begin(self) -> None:
        self.began_ns = monotonic_now_ns()

    def gpu_work_done(self) -> None:
        import torch

        torch.cuda.synchronize()
        self.synced_ns = monotonic_now_ns()
        self.release()

    def release(self) -> None:
        if self.locked:
            self.locked = False
            fcntl.flock(self.lock_fd, fcntl.LOCK_UN)

    def record(self, how: str, frame_timestamp_ns: int) -> None:
        log.debug(
            "TAT-1166 inference",
            model=self.model, how=how, pid=os.getpid(), asked_ns=self.asked_ns, held_ns=self.held_ns,
            began_ns=self.began_ns, synced_ns=self.synced_ns, frame_ns=frame_timestamp_ns,
        )


def save_once(path: str, tensor: object) -> None:
    """Keep a model's output beside `path`, for the still texture standing in for it."""
    if path and not os.path.exists(path):
        import numpy

        with open(path + ".part", "wb") as file:
            numpy.save(file, tensor.detach().cpu().numpy())  # type: ignore[attr-defined]
        os.replace(path + ".part", path)
