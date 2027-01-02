# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A world's bodies, in Rust."""

from typing import final

__all__ = ["RigidBodies"]

@final
class RigidBodies:
    """The bodies of one world, moved and collided a whole step at a time."""

    def __new__(cls, steps_per_second: int, gravity: tuple[float, float, float]) -> "RigidBodies":
        """A world with no bodies, taking `steps_per_second` steps for each second of its own time.
        Raises `ValueError` for no steps, or a gravity that is not finite."""

    @property
    def steps_taken(self) -> int:
        """How many steps the world has taken."""

    def set_gravity(self, gravity: tuple[float, float, float]) -> None:
        """Pull the bodies by another gravity from the next step on."""

    def add(
        self,
        name: str,
        moved_by: str,
        shape: str,
        size: tuple[float, float, float],
        position: tuple[float, float, float],
        turn: tuple[float, float, float, float],
        *,
        mass: float,
        friction: float,
        bounce: float,
        triangles: bytes = ...,
    ) -> None:
        """Add a body moved by `nothing`, `physics` or `rules`, colliding as a `box`, a `sphere` or a
        `capsule` that fills `size`, or as a `mesh` of `triangles`, little-endian 32-bit floats, three
        for each corner and three corners for each, its middle at `position`, turned by a quaternion's x, y, z, w.
        Raises `ValueError` saying why there can be no such body."""

    def retune(self, name: str, *, mass: float, friction: float, bounce: float) -> None:
        """Give a body another weight, grip and bounce as it goes on."""

    def put_on_wheels(
        self,
        name: str,
        facing: tuple[float, float, float],
        wheels: list[tuple[tuple[float, float, float], float]],
    ) -> None:
        """Set a body physics moves on wheels, each `(middle, radius)` along the body's own axes from
        its middle, facing a way along them, its own Y up. Those ahead of their middle steer."""

    def drive(self, name: str, *, force: float, steer: float, brake: float) -> None:
        """Push a body on wheels on by `force` and hold it back by `brake`, its front wheels turned
        `steer` radians to the right, until it is told again. Raises `ValueError` for one without
        wheels."""

    def wheels_between_steps(
        self, name: str, fraction: float
    ) -> list[tuple[tuple[float, float, float], tuple[float, float, float, float]]]:
        """How each wheel of a body stands on it `fraction` of the way from a step ago to now, as
        `(middle, turn)` along the body's own axes, in the order they were put on."""

    def felt_g(self, name: str) -> float:
        """The force a body physics moves feels, in g: 1 at rest on the ground, 0 as it falls.
        One physics does not move feels none."""

    def step(self) -> None:
        """Move and collide every body by one step."""

    def hits(self) -> list[tuple[str, str, float]]:
        """Each pair that came to touch in the last step, as `(name, name, impulse)`."""

    def placed_at(self, name: str) -> tuple[tuple[float, float, float], tuple[float, float, float, float]]:
        """Where a body's middle is and how it is turned."""

    def placed_between_steps(
        self, fraction: float
    ) -> list[tuple[str, tuple[float, float, float], tuple[float, float, float, float]]]:
        """Where each body but those nothing moves is drawn `fraction` of the way from a step ago to
        now, by name, as `(name, position, turn)`."""

    def clear_way(
        self, start: tuple[float, float, float], end: tuple[float, float, float], radius: float
    ) -> float:
        """How much of the way from one point to another a ball of this `radius` goes before it
        meets a body nothing moves, 1 for all of it."""

    def place(
        self, name: str, position: tuple[float, float, float], turn: tuple[float, float, float, float]
    ) -> None:
        """Put a body somewhere at once; one the rules move is carried there over the next step."""

    def velocity(self, name: str) -> tuple[float, float, float]:
        """How fast a body moves, a second."""

    def set_velocity(self, name: str, velocity: tuple[float, float, float]) -> None:
        """Raises `ValueError` for a body physics does not move, as `set_spin` and `push` do."""

    def spin(self, name: str) -> tuple[float, float, float]:
        """How fast a body turns about each axis, in radians a second."""

    def set_spin(self, name: str, spin: tuple[float, float, float]) -> None: ...
    def push(
        self, name: str, impulse: tuple[float, float, float], at: tuple[float, float, float] | None = None
    ) -> None:
        """Change a body's speed at once by `impulse` over its mass, at a point of the world or at
        its middle."""

    def save(self) -> bytes:
        """The whole world as it is now, which `restore` goes on from exactly."""

    def restore(self, saved: bytes) -> None:
        """Go back to a saved world, pulled by the gravity there is now. Raises `ValueError` for one
        that does not read, keeping the world there is."""
