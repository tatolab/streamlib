# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The Instances node: adds many copies of one shape to the scene on the scene wire, each placed,
sized and colored by the values wired in, and passes the scene on.

The shape is added once, as a Model adds its object, marked to be drawn as copies, and the copies'
values travel beside it as the scene's `copies`. Scene Render lays the shape out once and draws
all of its copies in one instanced draw per pass, so a count that changes or copies that move
each frame rewrite only where the copies are, never the scene's layout.

The copies follow the values wired in, or, with a trigger wired into `spawn` or a `lifetime` set,
each trigger adds copies that keep the values they were added with until they leave.
"""

from __future__ import annotations

from dataclasses import replace
from typing import Annotated, Any, Callable

import numpy

from tatolab.sdk import (
    FormerlyNamed,
    Asset,
    AssetMedia,
    Description,
    Input,
    InputPin,
    NumberRange,
    NumberUnit,
    OutputPin,
    PinMeaning,
    RuntimeContextLimitedAccess,
    StreamDelivery,
    Tensor,
    TensorGpuAttribute,
    Trigger,
    node,
)

from .model import missing_shape, scene_with_the_object_added
from .scene_state import DEFAULT_LABEL_SIZE, AddedObject, MaterialState, ObjectCopies, SceneState
from .spawned_copies import NANOSECONDS_PER_SECOND, SpawnedCopies

#: The row an Instances node reports its live count in.
COPIES_ROW_PATH = "/ObjectCopies"
COPIES_ROW_KIND = "Instances"
#: The property of that row holding the project time, in seconds, `spawn` last fired at.
LAST_SPAWNED_AT = "last_spawned_at_seconds"

#: The most copies one Instances node draws.
MOST_COPIES = 100_000

#: Each per-copy input: the numbers each of its values holds, the widths it takes them in, and
#: the value a copy takes while nothing is wired.
_VALUES = {
    "positions": ((3,), (0.0, 0.0, 0.0)),
    "sizes": ((1, 3), (1.0, 1.0, 1.0)),
    "colors": ((3, 4), (1.0, 1.0, 1.0)),
}


def values_of(arrived: Tensor, widths: "tuple[int, ...]") -> "numpy.ndarray":
    """The values a Tensor wired into a per-copy input holds, from its first attribute, as rows
    of `widths[0]` or more numbers: `[n, width]` for one value per copy, or `[width]` or
    `[1, width]` for one value for all. Raises `ValueError` naming what it holds otherwise."""
    if not len(arrived):
        raise ValueError("the Tensor wired in holds no attribute")
    name = next(iter(arrived))
    attribute: Any = arrived[name]
    if isinstance(attribute, TensorGpuAttribute):
        with attribute.cpu() as pixels:
            values = numpy.array(pixels, dtype=numpy.float32)
    else:
        values = numpy.array(numpy.from_dlpack(attribute), dtype=numpy.float32)
    if values.ndim == 1:
        values = values.reshape(1, -1)
    if values.ndim != 2 or values.shape[1] not in widths:
        allowed = " or ".join(f"[n, {width}]" for width in widths)
        raise ValueError(f"its `{name}` is {list(values.shape)}, not {allowed}")
    if not numpy.isfinite(values).all():
        raise ValueError(f"its `{name}` holds a number that is not finite")
    return values


def copies_numbers(
    count: int, positions: "numpy.ndarray | None", sizes: "numpy.ndarray | None", colors: "numpy.ndarray | None"
) -> "tuple[bytes, int, str | None]":
    """The numbers of `count` copies, each where `positions` puts it, sized by `sizes` along each
    axis and colored by `colors`, as `ObjectCopies` holds them; each input holds one value per copy or
    one for all, and one left out gives every copy its default. Hands back the numbers, how many
    copies they are, and why fewer than `count` are drawn, where an input holds fewer values than
    copies but more than one."""
    why = None
    columns: "list[numpy.ndarray]" = []
    for name, values in (("positions", positions), ("sizes", sizes), ("colors", colors)):
        widths, default = _VALUES[name]
        if values is None:
            values = numpy.array([default], dtype=numpy.float32)
        if values.shape[1] == 1:
            values = numpy.repeat(values, 3, axis=1)
        values = values[:, :3]
        if values.shape[0] != 1 and values.shape[0] < count:
            why = f"its `{name}` holds {values.shape[0]} values for {count} copies"
            count = values.shape[0]
        columns.append(values)
    drawn = [numpy.broadcast_to(values if values.shape[0] == 1 else values[:count], (count, 3)) for values in columns]
    numbers = numpy.ascontiguousarray(numpy.concatenate(drawn, axis=1), dtype="<f4")
    return numbers.tobytes(), count, why


def labels_of(count: int, labels: "tuple[str, ...]") -> "tuple[str, ...]":
    """The labels of `count` copies: one of `labels` for each in turn, or the only one for all."""
    return labels * count if len(labels) == 1 else labels[:count]


def scene_with_the_copies(
    arrived: "SceneState | None",
    added: "AddedObject | None",
    copies: "ObjectCopies | None",
    material: "MaterialState | None" = None,
) -> SceneState:
    """`arrived` with `added`, an instanced object, added after what the chain before added, and
    its `copies` in place of any of its name the scene held; as it arrived where nothing is added.
    With a `material`, the copies are drawn with it."""
    scene = scene_with_the_object_added(arrived, added, material)
    if added is None or copies is None:
        return scene
    others = tuple(each for each in scene.copies if each.name != added.name)
    return replace(scene, copies=(*others, copies))


@node.meta(
    category="Sources",
    description=(
        "Add many copies of one 3D shape to the scene and pass the scene on: each copy placed, "
        "sized and colored by the values wired in, and drawn by Scene Render in one draw.\n\n"
        "Pick a .usd, .usda, .usdc, .usdz, .gltf or .glb file you imported in its `shape` "
        "input. Link a Scene node's `stage`, or a Model's or another Instances node's `stage`, "
        "to its `scene`, and its own `stage` on to a Scene Render node.\n\n"
        "Wire a Tensor into `positions` to place each copy, one row of x, y and z for each, in "
        "the scene's units; `count` follows how many rows it holds unless `count` is set. "
        "`sizes` scales each copy along each axis, one number for every axis or three, and "
        "`colors` multiplies each copy's color, red, green and blue (a fourth number is "
        "ignored). Each takes one row for each copy, or one row for all of them, from its "
        "Tensor's first attribute, and the count and the values can change every frame. With "
        "nothing in `positions` every copy sits at the origin, at size 1 and in the shape's "
        "own colors.\n\n"
        "Wire a list of texts into `labels`, such as Detections to boxes' `labels`, to draw one "
        "over each copy, facing the camera, `label_size` large in the scene: one for each copy in "
        "turn, or one for all of them. An empty text, or a copy past the end of the list, draws none. "
        "It draws Latin, Greek and Cyrillic letters, digits and common signs, and a box for any "
        "other character.\n\n"
        "Wire a Trigger into `spawn` to add copies as events happen: each one adds a copy for "
        "each row of `positions`, or one copy with nothing wired there, which keeps the place, "
        "size, color and label it was added with until `lifetime` seconds of project time have gone by. "
        "`count` is then the most alive at once, the oldest leaving first.\n\n"
        "The node reports its live count and when `spawn` last fired. Scene Render draws the copies with shadows, and "
        "names the copy a pick lands on. The copies are drawn in the shape's own materials, or with "
        "a Material node's linked to `material`."
    ),
)
@node(execution="continuous")
def Instances(
    *,
    scene: InputPin[
        Annotated[
            SceneState,
            StreamDelivery("newest"),
            Description("The scene to add the copies to; with nothing linked, the scene starts here"),
        ]
    ],
    shape: Input[Annotated[Asset, AssetMedia("scene")] | None] = Input(None),
    positions: InputPin[
        Annotated[
            Tensor,
            StreamDelivery("newest"),
            PinMeaning("places in the scene"),
            Description("Where each copy is: a row of x, y and z for each, or one row for all"),
        ]
    ],
    sizes: InputPin[
        Annotated[
            Tensor,
            StreamDelivery("newest"),
            PinMeaning("sizes in the scene"),
            Description(
                "Each copy's size: one number, or one along each axis, for each copy or for all"
            ),
        ]
    ],
    colors: InputPin[
        Annotated[
            Tensor,
            StreamDelivery("newest"),
            PinMeaning("colors"),
            Description("What each copy's color is multiplied by: red, green and blue, for each copy or for all"),
            FormerlyNamed("colours"),
        ]
    ],
    labels: InputPin[
        Annotated[
            list[str],
            StreamDelivery("newest"),
            Description("The text drawn over each copy, one for each or one for all; an empty one draws none"),
        ]
    ],
    label_size: Input[
        Annotated[
            float,
            NumberRange(minimum=0.0),
            Description("The size of the labels' text, as a font's size is counted, in the scene's units"),
        ]
    ] = Input(DEFAULT_LABEL_SIZE),
    count: Input[
        Annotated[
            int | None,
            NumberRange(minimum=0, maximum=MOST_COPIES),
            Description(
                "How many copies are drawn; with none, as many as `positions` holds rows. While copies are "
                "spawned, the most alive at once"
            ),
        ]
    ] = Input(None),
    spawn: InputPin[
        Annotated[
            Trigger,
            Description("Each trigger adds a copy for each row of `positions`, or one, as the wires place it then"),
        ]
    ],
    lifetime: Input[
        Annotated[
            float | None,
            NumberRange(minimum=0.0),
            NumberUnit("s"),
            Description(
                "How long a spawned copy stays; with none, it stays. Once set, only spawned copies are drawn"
            ),
        ]
    ] = Input(None),
    material: Input[
        Annotated[
            MaterialState | None,
            PinMeaning("a material"),
            Description("A Material node's `material` the copies are drawn with; with none, the shape's own"),
        ]
    ] = Input(None),
    visible: Input[Annotated[bool, Description("Whether the copies are drawn")]] = Input(True),
    stage: OutputPin[
        Annotated[
            SceneState,
            Description("The scene with this node's copies added, for the next node or a Scene Render"),
        ]
    ],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Sends on as `stage`, at every look, the newest scene arrived on `scene` with `shape` added
    to be drawn as copies, each placed, sized, colored and labeled by the newest values that arrived;
    the scene as it arrived while no shape is picked. Each input keeps its newest values until
    new ones arrive; values it cannot read are said once and leave the ones before. From the
    first trigger on `spawn`, or while `lifetime` is set, the copies are those spawned."""
    newest: "SceneState | None" = None
    held: "dict[str, numpy.ndarray | None]" = {"positions": None, "sizes": None, "colors": None}
    refused: "dict[str, str | None]" = {"positions": None, "sizes": None, "colors": None}
    read_shape: "tuple[str, str | None] | None" = None
    not_ready: "str | None" = None
    reported: "dict[str, Any] | None" = None
    spawned = SpawnedCopies()
    held_labels: "tuple[str, ...]" = ()
    pins = {"positions": positions, "sizes": sizes, "colors": colors}

    def take_up_the_values() -> None:
        nonlocal held_labels
        texts = labels.read()
        if texts is not None:
            held_labels = tuple(texts)
        for name, pin in pins.items():
            arrived = pin.read()
            if not isinstance(arrived, Tensor):
                continue
            try:
                held[name] = values_of(arrived, _VALUES[name][0])
                refused[name] = None
            except ValueError as why:
                refused[name] = f"`{name}` keeps its last values: {why}"

    def copies_as_wired(count_wanted: "int | None") -> "tuple[bytes, int, str | None]":
        positions_held = held["positions"]
        rows = positions_held.shape[0] if positions_held is not None else 1
        wanted = rows if count_wanted is None else count_wanted
        return copies_numbers(min(wanted, MOST_COPIES), positions_held, held["sizes"], held["colors"])

    def take_up_the_triggers(now_ns: int) -> "str | None":
        """Adds the copies the triggers waiting ask for and removes those whose time is up; hands
        back why a trigger added fewer than it asked for."""
        short = None
        while spawn.read() is not None:
            numbers, copies, short = copies_as_wired(None)
            spawned.add(now_ns, numbers, labels_of(copies, held_labels))
        most = count.get()
        spawned.remove(now_ns, lifetime.get(), MOST_COPIES if most is None else min(most, MOST_COPIES))
        return short

    def each_look(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal newest, read_shape, not_ready, reported
        arrived = scene.read()
        if isinstance(arrived, SceneState):
            newest = arrived
        take_up_the_values()
        short = take_up_the_triggers(ctx.time if ctx.tick is None else ctx.tick.time_ns)
        spawning = spawned.last_spawned_at_ns is not None or lifetime.get() is not None
        why = next((reason for reason in refused.values() if reason is not None), None)
        added: "AddedObject | None" = None
        copies: "ObjectCopies | None" = None
        drawn = 0
        picked = shape.get()
        if picked is not None:
            try:
                path = ctx.asset_content_path(picked.asset, picked.from_project)
            except (LookupError, ValueError) as missing:
                why = f"its shape is not in the project: {missing}"
            else:
                if read_shape is None or read_shape[0] != path:
                    read_shape = (path, missing_shape(path))
                if read_shape[1] is not None:
                    why = read_shape[1]
                else:
                    if spawning:
                        copies = spawned.as_the_copies_of(ctx.node_name, label_size.get())
                    else:
                        numbers, placed, short = copies_as_wired(count.get())
                        copies = ObjectCopies(
                            ctx.node_name, numbers, labels=labels_of(placed, held_labels), label_size=label_size.get()
                        )
                    drawn = copies.count
                    why = why or short
                    added = AddedObject(ctx.node_name, path, None, visible.get(), None, instanced=True)
        stage.write(scene_with_the_copies(newest, added, copies, material.get()))
        if why != not_ready:
            if why is None:
                ctx.report_ready()
            else:
                ctx.report_not_ready(f"Instances draws what it can: {why}")
            not_ready = why
        properties: "dict[str, Any]" = {"count": drawn}
        if spawned.last_spawned_at_ns is not None:
            properties[LAST_SPAWNED_AT] = spawned.last_spawned_at_ns / NANOSECONDS_PER_SECOND
        if properties != reported:
            ctx.report_contents([{"path": COPIES_ROW_PATH, "kind": COPIES_ROW_KIND, "properties": properties}])
            reported = properties

    return each_look
