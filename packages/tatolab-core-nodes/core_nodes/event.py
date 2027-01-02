# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Event, which one fire sets off and any number of wired nodes hear."""

from __future__ import annotations

from collections.abc import Callable
from typing import Annotated

from tatolab.sdk import (
    Description,
    InputPin,
    OutputPin,
    RuntimeContextLimitedAccess,
    Trigger,
    node,
)


@node.meta(
    category="Logic",
    description="Fires every node wired to it when it is fired itself, by its button, a control or another trigger. Wire it where one event should set off several things.",
)
@node(execution="reactive")
def Event(
    *,
    fire: InputPin[Annotated[Trigger, Description("Fires the event")]],
    fired: OutputPin[Annotated[Trigger, Description("Fires once for each fire")]],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Passes each waiting fire on with the time it was made at."""

    def each_wake(_ctx: RuntimeContextLimitedAccess) -> None:
        while (each_fire := fire.read_message()) is not None:
            fired.write(True, each_fire.timestamp_ns)

    return each_wake
