# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Two cars to drive through the street into crates and cones, for the World of `comps/main.comp.json`.

Each player has the actions `gas`, `back`, `left`, `right` and `brake`, held down or pushed part of
the way, and 10 points of the score are in each crate, carton and cone a car sends flying."""

from __future__ import annotations

from tatolab.world import GameWorld, WorldBody

#: The car of each player.
CARS = {1: "CarAhead", 2: "CarComing"}

#: How hard the engine and the brakes of a car push, in newtons, and how much of the air each meter
#: a second pushes back against.
ENGINE, REVERSE, BRAKES, AIR = 9000.0, 5000.0, 14000.0, 14.0

#: How far the front wheels turn, in radians, at a stand and how much less for each meter a second,
#: and how far they come around in a second.
MOST_STEER, LESS_STEER_WITH_SPEED, STEERS_IN_A_SECOND = 0.55, 0.06, 1.8

#: How loud each car's engine is as it idles, and its tires at 4 meters a second.
ENGINE_LOUDNESS = {"CarAhead": 0.57, "CarComing": 0.57}
TIRES_LOUDNESS = {"CarAhead": 0.7, "CarComing": 0.65}

#: How fast a car goes, in meters a second, as each of its gears gives way to the next, and how many
#: times as fast as it idles its engine turns by then. It changes down a little slower than up.
GEARS, TURNS_AT_MOST, CHANGES_DOWN_AT = (6.0, 10.5, 16.0, 30.0), 2.7, 0.8

#: How long its engine takes to be most of the way to another speed, in seconds.
ENGINE_EASED = 0.12

#: The film's own sounds of the cars that stand or are driven here, which play how the film drives them.
CARS_IN_THE_FILM = ("CarAhead", "CarComing", "CarFarther", "CarComingLater")

#: How high each thing is stacked, in the middle of the road between the two cars: how far along
#: the street, how far across it and how high.
STACK = {
    "Crate0": (-33.0, -2.9, 0.14), "Crate1": (-33.0, -2.45, 0.14), "Crate2": (-33.0, -2.0, 0.14),
    "Crate3": (-33.0, -2.67, 0.41), "Crate4": (-33.0, -2.22, 0.41), "Crate5": (-33.0, -2.45, 0.68),
    "Carton0": (-38.0, 2.3, 0.19), "Carton1": (-38.0, 2.9, 0.17),
    "Cone0": (-27.0, -3.6, 0.35), "Cone1": (-29.0, -1.6, 0.35), "Cone2": (-31.0, -3.6, 0.35),
    "Cone3": (-42.0, 1.8, 0.35), "Cone4": (-40.0, 3.6, 0.35), "Cone5": (-36.0, 1.8, 0.35),
}
POINTS = 10.0

#: How fast a thing goes, in meters a second, once it was sent flying and not only nudged.
SENT_FLYING_AT = 1.5


def start(world: GameWorld) -> None:
    world.state["steer"] = {name: 0.0 for name in CARS.values()}
    world.state["gear"] = {name: 0 for name in CARS.values()}
    world.state["turns"] = {name: 1.0 for name in CARS.values()}
    world.state["touched"] = set()
    world.state["sent_flying"] = set()
    for name, (along, across, high) in STACK.items():
        world.bodies[name].place((across, high, along), (0.0, 0.0, 0.0, 1.0))
    for name in CARS_IN_THE_FILM:
        for part in ("engine", "tires", "body"):
            world.bodies[name].play(f"Sounds/{name.lower()}_{part}", gain=0.0)
    for name in CARS.values():
        sound_like_its_driving(world, name, 0.0, 0.0)


def pushed(world: GameWorld, action: str, player: int) -> float:
    """How far an action is pushed, from 0 to 1: all the way while it is held."""
    asked = world.action(action, player)
    return 1.0 if asked.held else min(max(asked.amount, 0.0), 1.0)


def speed_ahead(car: WorldBody) -> float:
    """How fast a car goes the way it faces, its own -Z."""
    (x, y, z, w), (vx, vy, vz) = car.turn, car.velocity
    return -(2 * (x * z + y * w) * vx + 2 * (y * z - x * w) * vy + (1 - 2 * (x * x + y * y)) * vz)


def sound_like_its_driving(world: GameWorld, name: str, speed: float, gas: float) -> None:
    """Have a car's engine turn and its tires roll as fast as it goes, louder the more gas it gets."""
    gear = world.state["gear"][name]
    if gear + 1 < len(GEARS) and speed > GEARS[gear]:
        gear += 1
    elif gear and speed < GEARS[gear - 1] * CHANGES_DOWN_AT:
        gear -= 1
    world.state["gear"][name] = gear
    wanted = 1.0 + (TURNS_AT_MOST - 1.0) * min(speed / GEARS[gear], 1.1) + 0.25 * gas
    turns = world.state["turns"][name]
    turns += (wanted - turns) * min(world.dt / ENGINE_EASED, 1.0)
    world.state["turns"][name] = turns
    car, called = world.bodies[name], name.lower()
    car.play(f"Sounds/{called}_driven_engine", gain=ENGINE_LOUDNESS[name] * (0.8 + 0.2 * turns + 0.7 * gas), pace=turns)
    car.play(f"Sounds/{called}_driven_tires", gain=TIRES_LOUDNESS[name] * min(speed / 4.0, 2.5), pace=0.85 + 0.02 * speed)


def step(world: GameWorld) -> None:
    for player, name in CARS.items():
        car = world.bodies[name]
        ahead = speed_ahead(car)
        gas, back = pushed(world, "gas", player), pushed(world, "back", player)
        # Back slows a car that goes ahead before it backs up, as gas does one that backs up.
        against = back if ahead > 0.5 else gas if ahead < -0.5 else 0.0
        brake = max(pushed(world, "brake", player), against)
        force = 0.0 if against else ENGINE * gas - REVERSE * back
        slows_down = brake > 0.0
        if not (gas or back or brake):
            brake = 0.1

        most = MOST_STEER / (1.0 + LESS_STEER_WITH_SPEED * abs(ahead))
        wanted = most * (pushed(world, "right", player) - pushed(world, "left", player))
        turns_by = STEERS_IN_A_SECOND * world.dt
        steer = world.state["steer"][name]
        steer += min(max(wanted - steer, -turns_by), turns_by)
        world.state["steer"][name] = steer
        car.drive(
            force=force - AIR * ahead * abs(ahead) if force else 0.0, steer=steer, brake=BRAKES * brake, brake_lights=slows_down
        )

        sound_like_its_driving(world, name, abs(ahead), 0.0 if against else max(gas, back))

        # One on its roof or off the end of the street is set back on the road where it was.
        x, y, z, w = car.turn
        across, high, along = car.position
        on_its_roof = 1 - 2 * (x * x + z * z) < 0.1 and sum(each * each for each in car.velocity) < 1.0
        if on_its_roof or high < -2.0:
            across = min(max(across, -4.0), 4.0)
            length = (y * y + w * w) ** 0.5
            upright = (0.0, y / length, 0.0, w / length) if length > 0.01 else (0.0, 0.0, 0.0, 1.0)
            car.velocity = car.spin = (0.0, 0.0, 0.0)
            car.place((across, 1.0, min(max(along, -95.0), 12.0)), upright)

    for hit in world.hits:
        for name in CARS.values():
            other = hit.other_than(name)
            if other is not None and other.name in STACK:
                world.state["touched"].add(other.name)
    for name in sorted(world.state["touched"] - world.state["sent_flying"]):
        if sum(each * each for each in world.bodies[name].velocity) > SENT_FLYING_AT**2:
            world.state["sent_flying"].add(name)
            world.score += POINTS
