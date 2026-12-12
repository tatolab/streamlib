# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Number nodes that move with project time."""

from __future__ import annotations

import math
from dataclasses import dataclass
from typing import Annotated

from tatolab.sdk import Label, NumberRange, NumberUnit, State, Stateful, Time, node

# A rate in cycles a second.
Hertz = Annotated[float, NumberUnit("Hz")]

# A length of project time, never below 0.
Seconds = Annotated[float, NumberRange(minimum=0.0), NumberUnit("s")]


@dataclass(frozen=True)
class LfoPhase:
    """Where an `Lfo` is in its cycle, and the project time it was last evaluated at."""

    cycles: float = 0.0
    last_evaluated_at_ns: int = 0
    started: bool = False


@node.meta(
    category="Animation",
    description="A smooth wave that swings between -1 and 1, rate_hz times a second. Wire it into any number input to animate it.",
)
@node
def Lfo(  # noqa: N802
    rate_hz: Annotated[Hertz, Label("Rate")] = 1.0, *, now: Time, previous: State[LfoPhase]
) -> Stateful[float, LfoPhase]:
    """A sine wave from -1 to 1 at `rate_hz`, advanced by the project time between reads."""
    elapsed_seconds = (now - previous.last_evaluated_at_ns) * 1e-9 if previous.started else 0.0
    cycles = (previous.cycles + rate_hz * elapsed_seconds) % 1.0
    return math.sin(2.0 * math.pi * cycles), LfoPhase(cycles, now, True)


@dataclass(frozen=True)
class TimerStart:
    """The project time a `Timer` counts from."""

    started_at_ns: int = 0
    started: bool = False


@node.meta(
    category="Animation",
    description="Seconds since the project started, or since reset was last on.",
)
@node
def Timer(  # noqa: N802
    reset: bool = False, *, now: Time, previous: State[TimerStart]
) -> Stateful[float, TimerStart]:
    """The seconds of project time since the first evaluation, or since the last one `reset` was on."""
    if reset or not previous.started:
        return 0.0, TimerStart(now, True)
    return (now - previous.started_at_ns) * 1e-9, previous


@dataclass(frozen=True)
class LagValue:
    """Where a `Lag` has got to, and the project time it got there."""

    value: float = 0.0
    last_evaluated_at_ns: int = 0
    started: bool = False


@node.meta(
    category="Animation",
    description="Smooth a jumpy number: follow it, taking about `seconds` to catch up.",
)
@node
def Lag(  # noqa: N802
    x: float = 0.0, seconds: Seconds = 0.1, *, now: Time, previous: State[LagValue]
) -> Stateful[float, LagValue]:
    """`x` followed smoothly, closing about two thirds of the gap each `seconds` of project time."""
    if not previous.started or seconds <= 0.0:
        return x, LagValue(x, now, True)
    elapsed_seconds = (now - previous.last_evaluated_at_ns) * 1e-9
    followed = x + (previous.value - x) * math.exp(-elapsed_seconds / seconds)
    return followed, LagValue(followed, now, True)


@dataclass(frozen=True)
class RampPhase:
    """Where a `Ramp` is in its cycle, and the project time it was last evaluated at."""

    cycles: float = 0.0
    last_evaluated_at_ns: int = 0
    started: bool = False


@node.meta(
    category="Animation",
    description="A number that climbs from 0 to 1 and starts over, rate_hz times a second. Drives anything that loops: a wipe, a rotation, a scroll.",
)
@node
def Ramp(  # noqa: N802
    rate_hz: Annotated[Hertz, Label("Rate")] = 1.0, *, now: Time, previous: State[RampPhase]
) -> Stateful[float, RampPhase]:
    """A sawtooth from 0 up to 1 at `rate_hz`, advanced by the project time between reads."""
    elapsed_seconds = (now - previous.last_evaluated_at_ns) * 1e-9 if previous.started else 0.0
    cycles = (previous.cycles + rate_hz * elapsed_seconds) % 1.0
    return cycles, RampPhase(cycles, now, True)


@dataclass(frozen=True)
class PulsePhase:
    """Where a `Pulse` is in its cycle, and the project time it was last evaluated at."""

    cycles: float = 0.0
    last_evaluated_at_ns: int = 0
    started: bool = False


@node.meta(
    category="Animation",
    description="On and off in a steady beat: on for the first `width` of each cycle, rate_hz times a second. Set rate_hz to BPM / 60 for a beat.",
)
@node
def Pulse(  # noqa: N802
    rate_hz: Annotated[Hertz, Label("Rate")] = 2.0,
    width: Annotated[float, NumberRange(minimum=0.0, maximum=1.0)] = 0.5,
    *,
    now: Time,
    previous: State[PulsePhase],
) -> Stateful[bool, PulsePhase]:
    """On while the cycle at `rate_hz` is in its first `width`, advanced by the project time between reads."""
    elapsed_seconds = (now - previous.last_evaluated_at_ns) * 1e-9 if previous.started else 0.0
    cycles = (previous.cycles + rate_hz * elapsed_seconds) % 1.0
    return cycles < width, PulsePhase(cycles, now, True)


@dataclass(frozen=True)
class SpeedPosition:
    """How far a `Speed` has traveled, and the project time it got there."""

    position: float = 0.0
    last_evaluated_at_ns: int = 0
    started: bool = False


@node.meta(
    category="Animation",
    description="Turn a speed into a position: adds `rate` every second, so a steady input makes a steadily growing number. Reset sends it back to 0.",
)
@node
def Speed(  # noqa: N802
    rate: float = 1.0, reset: bool = False, *, now: Time, previous: State[SpeedPosition]
) -> Stateful[float, SpeedPosition]:
    """`rate` per second summed over project time, back to 0 while `reset` is on."""
    if reset or not previous.started:
        return 0.0, SpeedPosition(0.0, now, True)
    position = previous.position + rate * (now - previous.last_evaluated_at_ns) * 1e-9
    return position, SpeedPosition(position, now, True)


@dataclass(frozen=True)
class EnvelopeLevel:
    """Where an `Envelope` has got to, and the project time it got there."""

    level: float = 0.0
    last_evaluated_at_ns: int = 0
    started: bool = False


@node.meta(
    category="Animation",
    description="Fade up while the gate is on and fade down when it lets go: rises to 1 over `attack_seconds`, falls to 0 over `release_seconds`.",
)
@node
def Envelope(  # noqa: N802
    gate: bool = False,
    attack_seconds: Seconds = 0.1,
    release_seconds: Seconds = 0.5,
    *,
    now: Time,
    previous: State[EnvelopeLevel],
) -> Stateful[float, EnvelopeLevel]:
    """A level rising linearly to 1 while `gate` is on and falling linearly to 0 while it is off."""
    elapsed_seconds = (now - previous.last_evaluated_at_ns) * 1e-9 if previous.started else 0.0
    if gate:
        level = 1.0 if attack_seconds <= 0.0 else min(previous.level + elapsed_seconds / attack_seconds, 1.0)
    else:
        level = 0.0 if release_seconds <= 0.0 else max(previous.level - elapsed_seconds / release_seconds, 0.0)
    return level, EnvelopeLevel(level, now, True)
