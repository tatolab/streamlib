# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Action, which gives the graph one named action, whatever key, control or event is mapped to it."""

from __future__ import annotations

from collections.abc import Callable
from typing import Annotated

from tatolab.sdk import (
    Description,
    Input,
    InputPin,
    OutputPin,
    RuntimeContextLimitedAccess,
    Trigger,
    node,
)


@node.meta(
    category="Logic",
    description="Gives the graph a named action, such as jump or throttle. Map keys, MIDI controls or events to the name, and wire what should happen from here.",
)
@node(execution="continuous")
def Action(
    *,
    action: Input[
        Annotated[str, Description("The action's name, which keys and controls are mapped to")]
    ] = Input(""),
    press: InputPin[Annotated[Trigger, Description("Presses the action")]],
    release: InputPin[Annotated[Trigger, Description("Lets the action go")]],
    move_to: Input[
        Annotated[float, Description("How far the action is pushed, such as a throttle's 0 to 1")]
    ] = Input(0.0),
    pressed: OutputPin[Annotated[Trigger, Description("Fires once for each press")]],
    released: OutputPin[Annotated[Trigger, Description("Fires once each time it is let go")]],
    held: OutputPin[Annotated[bool, Description("On from a press until it is let go")]],
    amount: OutputPin[Annotated[float, Description("How far the action is pushed")]],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Passes presses and releases on in the order they were made, on the first tick after each."""
    is_held: "bool | None" = None
    newest_change_ns = 0
    amount_sent: "float | None" = None

    def each_tick(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal is_held, newest_change_ns, amount_sent
        now_ns = ctx.time if ctx.tick is None else ctx.tick.time_ns
        if is_held is None:
            is_held = False
            held.write(False, now_ns)
        changes: "list[tuple[int, bool]]" = []
        # Releases are read first, so each one read has its press already waiting to be read.
        while (each_release := release.read_message()) is not None:
            changes.append((each_release.timestamp_ns, False))
        while (each_press := press.read_message()) is not None:
            changes.append((each_press.timestamp_ns, True))
        # A press and a release at one time are a tap, so the press goes first.
        for made_at_ns, is_a_press in sorted(changes, key=lambda change: (change[0], not change[1])):
            (pressed if is_a_press else released).write(True, made_at_ns)
            # One that arrived a tick late changes nothing a newer one already said. Stamps stand
            # still while the project's time is held, so an equal one is not late.
            if made_at_ns < newest_change_ns:
                continue
            newest_change_ns = made_at_ns
            if is_a_press != is_held:
                is_held = is_a_press
                held.write(is_held, made_at_ns)
        if (pushed_to := move_to.get()) != amount_sent:
            amount_sent = pushed_to
            amount.write(pushed_to, now_ns)

    return each_tick
