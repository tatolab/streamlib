# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Game rules and physics for Tatolab projects.

A World node moves the objects of the scene on its wire: Body nodes say which of them collide and
how, and a Python file of the project holds the rules. It takes the same number of steps for each
second whatever the frame rate, so the same presses at the same times end the same way.
"""

from __future__ import annotations

from .body import Body
from .body_motion import BodiesInMotion, BodyMotion
from .body_state import BodyState
from .chase_camera import ChaseCamera, ChaseCameraState
from .game_rules import GameWorld, Hit, WorldBody
from .world import World

__all__ = [
    "BodiesInMotion",
    "Body",
    "BodyMotion",
    "BodyState",
    "ChaseCamera",
    "ChaseCameraState",
    "GameWorld",
    "Hit",
    "World",
    "WorldBody",
]
