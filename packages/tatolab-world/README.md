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
the same times end the same way, and `reset` starts it over exactly.
