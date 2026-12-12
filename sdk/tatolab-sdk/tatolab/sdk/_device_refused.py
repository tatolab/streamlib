# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`DeviceRefused`, what a build raises when the device it opens refuses it."""

from __future__ import annotations

from typing import Literal

__all__ = ["DeviceRefused", "WhyTheDeviceRefused"]

WhyTheDeviceRefused = Literal["missing", "busy", "not_permitted", "list_not_read"]
"""Why a device refused: it is not attached, another holder has it open, this runtime is not
permitted to open it, or the system failed a read of its device list, so it could not be looked
up."""


class DeviceRefused(OSError):
    """The device a computed value's build opens refused it, for a cause outside the project's
    graph: it is missing, busy, not permitted, or not looked up since the system could not list
    its devices.

    Raised in a build, the node shows `device_missing`, `device_busy`, `device_not_permitted` or
    `device_list_not_read`, and the runtime builds it again by itself, instead of the
    `computed_value_build_failed` a refusal over one of its values shows. `words` name the device
    and what to change.
    """

    why: WhyTheDeviceRefused
    words: str

    def __init__(self, why: WhyTheDeviceRefused, words: str) -> None:
        if why not in ("missing", "busy", "not_permitted", "list_not_read"):
            raise ValueError(
                "a device refuses as 'missing', 'busy', 'not_permitted' or 'list_not_read', "
                f"not {why!r}"
            )
        super().__init__(words)
        self.why = why
        self.words = words

    def __reduce__(self) -> tuple[type[DeviceRefused], tuple[WhyTheDeviceRefused, str]]:
        # `OSError` would rebuild it from its one argument, the words, without the reason.
        return (type(self), (self.why, self.words))
