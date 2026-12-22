# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`FrameProgramRefused`, what a frame program raises when the engine refuses it."""

from __future__ import annotations

__all__ = ["FrameProgramRefused"]


class FrameProgramRefused(RuntimeError):
    """The engine refused a frame program's declaration, or one of its frames: the message names
    the program, what was refused and why.

    A refused declaration leaves the program as it was; a frame stale against the program's latest
    declaration, or of a program a released kernel or surface invalidated, is refused naming it.
    `reason` is the message without the program's name, and `refused_resource` the name the
    declaration gave the transient or temporal history the engine could not hold, where that
    refused it, `None` otherwise.
    """

    program: str
    reason: str
    refused_resource: str | None

    def __init__(self, program: str, reason: str, refused_resource: str | None = None) -> None:
        super().__init__(f'frame program "{program}": {reason}')
        self.program = program
        self.reason = reason
        self.refused_resource = refused_resource

    def __reduce__(self) -> tuple[type[FrameProgramRefused], tuple[str, str, str | None]]:
        # `RuntimeError` would rebuild it from its one argument, the whole message.
        return (type(self), (self.program, self.reason, self.refused_resource))
