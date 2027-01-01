# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The named actions wired into a World, as each step of the world has them."""

from __future__ import annotations

from dataclasses import dataclass
from typing import Annotated

from tatolab.sdk import Description, InputPin, Trigger

from .game_rules import PlayerAction


@dataclass(frozen=True)
class WiredAction:
    """One element of a World's `actions`: a named action of one player."""

    pressed: InputPin[Annotated[Trigger, Description("Presses it, such as an Action node's `pressed`")]]
    released: InputPin[Annotated[Trigger, Description("Lets it go, such as an Action node's `released`")]]
    action: Annotated[str, Description("The name the rules know it by, such as `jump`")] = ""
    player: Annotated[int, Description("Whose it is, counted from 1")] = 1
    amount: Annotated[float, Description("How far it is pushed, such as a throttle's 0 to 1, as it stands at each frame")] = 0.0


class ActionsOfThePlayers:
    """What each action is at each step: pressed and let go at the step their time falls in, so
    the same presses act on the same steps at any frame rate. An amount has no time of its own, so
    it is as it stands at each look for every step that look takes."""

    def __init__(self) -> None:
        # Each press and release not yet taken, by its time, a press before a release of one time.
        self._waiting: "list[tuple[int, bool, tuple[str, int]]]" = []
        self._held: "set[tuple[str, int]]" = set()
        self._amounts: "dict[tuple[str, int], float]" = {}

    def read(self, wired: "tuple[WiredAction, ...]") -> None:
        """Take in what arrived since the last look."""
        self._amounts = {}
        for each in wired:
            key = (each.action.strip(), each.player)
            # Releases first, so each one read has its press already waiting to be read.
            while (release := each.released.read_message()) is not None:
                self._waiting.append((release.timestamp_ns, True, key))
            while (press := each.pressed.read_message()) is not None:
                self._waiting.append((press.timestamp_ns, False, key))
            # Two wired to one action of one player push it as far as the one pushed furthest.
            self._amounts[key] = max(each.amount, self._amounts.get(key, 0.0), key=abs)
        self._waiting.sort()

    def at_the_step(self, until_ns: int) -> "dict[tuple[str, int], PlayerAction]":
        """Each action at the step ending at `until_ns`, taking the presses made by then."""
        actions = {
            key: PlayerAction(held=key in self._held, amount=self._amounts.get(key, 0.0))
            for key in {*self._amounts, *self._held}
        }
        while self._waiting and self._waiting[0][0] <= until_ns:
            _, is_a_release, key = self._waiting.pop(0)
            action = actions.setdefault(key, PlayerAction())
            if is_a_release:
                action.released, action.held = True, False
                self._held.discard(key)
            else:
                action.pressed = action.held = True
                self._held.add(key)
        return actions

    def start_over(self, now_ns: int) -> None:
        """Take what was pressed before `now_ns` as over, as the world starts then, but for what
        is still held."""
        while self._waiting and self._waiting[0][0] < now_ns:
            _, is_a_release, key = self._waiting.pop(0)
            (self._held.discard if is_a_release else self._held.add)(key)
