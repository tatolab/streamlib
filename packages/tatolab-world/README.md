# tatolab-world

Game rules and physics for [Tatolab](https://tatolab.com) projects, as an extension wheel: rigid
bodies in Rust inside, ordinary `@node`s as the binding.

> **New to Tatolab? Install the Tatolab app first.** This package adds nodes to a Tatolab
> project; the Tatolab runtime, which comes with the app, is what runs them. See
> [Install Tatolab](https://tatolab.com/docs/install) and the
> [Quickstart](https://tatolab.com/docs/quickstart).

In a Tatolab project:

```bash
uv add tatolab-world
```

Link a Scene node's `stage` to a `World` node's `scene`, a `Body` node's `body` to one of its
`bodies` for each object that collides, and the World's `stage` on to a Scene Render. Its `rules`
input names a Python file of the project:

```python
def start(world):
    world.state["fuel"] = 10.0


def step(world):
    car = world.bodies["Car"]
    if world.action("boost").held and world.state["fuel"] > 0.0:
        world.state["fuel"] -= world.dt
        car.push((0.0, 0.0, -400.0 * world.dt))
    for hit in world.hits:
        if hit.other_than("Car") is not None:
            world.score += 1
```

A World takes the same number of steps for each second at any frame rate, so the same presses at
the same times end the same way, and `reset` starts it over exactly. With `running` off the scene goes on as it came, its cameras
standing by to be looked through, and turning it on starts the world at once.

## A car to drive

Name a Body's `wheels`, objects under it such as `Wheel*`, and the way it `faces`, and it stands on
springs, rolls and grips. The rules drive it:

```python
def step(world):
    car = world.bodies["Car"]
    gas, right = world.action("gas").held, world.action("right").held
    brake = world.action("brake").held
    car.drive(force=6000.0 * gas, steer=0.4 * right, brake=9000.0 * brake)
```

Name its `brake_lights`, objects under it such as `Body/Brakes*`, and they are drawn while it
brakes. While it does not, they shrink to a speck at their own origins, so keep those inside the car.

Where the scene's own animation moves parts of the car, such as its `Body` rocking, name them in
`held_still`, and they stay on it as the scene rests.

Its sounds are `SpatialAudio` prims under it, which a Scene Sound plays from where it is. The rules
say how loud and how fast each goes, so a loop of its engine rises in pitch as it speeds up:

```python
    car.play("Engine", gain=0.5 + 0.5 * gas, pace=1.0 + 0.1 * abs(car.velocity[2]))
```

A `ChaseCamera` node's `camera`, linked to one of the World's `cameras`, follows the car, and a
`BodyMotion` node linked to the World's `motion` hands its speed and the force it feels, in g, to
the rest of the graph.
