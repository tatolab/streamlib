# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Scene Render's frame as one retained frame program: declared once, and run each frame from
the values that frame sets.

Each frame Scene Render lays its frame out as a `FramePlan`: its passes and copies in order, as
`FramePass`es and `FrameCopy`s, naming the textures the program holds by the `ProgramTexture`,
`HistoryView` and `ProgramExport` that stand for them, and marking what changes from one frame
to the next: `PerFrame` bytes, `PerFrameAt` bytes written into others declared once, a `Choice`
among candidates, a draw's `Counts`, a render area that is `ExtentOf` the program's, an enable
flag a pass names, the frame each `ProgramImport` reads and the extent itself. Everything else is
the program's structure. `SceneFrameProgram` declares the program again only when that structure
changes, and otherwise runs the frame from the marked values alone, which reach the engine through
shared memory with nothing sent over the node's socket.
"""

from __future__ import annotations

import time
from dataclasses import dataclass, field
from itertools import count
from operator import is_
from typing import Any, Callable, Iterator

from tatolab.sdk import FrameProgramRefused, log

#: The bytes of a delta's arena, which holds a frame's per-frame values and the choice of each
#: selector after them.
FRAME_PROGRAM_DELTA_ARENA_BYTES = 16 * 1024

#: The bytes of the arena the per-frame values may take, short of the whole for the selectors'
#: bytes after them, and the alignment each value takes in it. Past it, the values taking the
#: most of it are declared as they are, and a frame that changes one declares the program again.
ARENA_BYTES_FOR_VALUES = FRAME_PROGRAM_DELTA_ARENA_BYTES - 1024
ARENA_VALUE_ALIGNMENT = 16

#: The frames a structure whose declaration was refused is drawn without before it is declared
#: again, for a refusal that may not recur, such as the GPU's memory or the node's socket failing.
DECLARATION_RETRIED_AFTER_FRAMES = 60

#: The least time between two warnings that a value declared as it is changed and declared the
#: program again, while it keeps happening.
WARNING_INTERVAL_SECONDS = 5.0

#: The clock the warnings are spaced by.
_seconds_now = time.monotonic

#: Numbers each `ProgramTexture` in the order made, the order the program declares them in, so
#: the engine allocates them in that order.
_MADE = count()


@dataclass(frozen=True, eq=False)
class ProgramTexture:
    """A texture the program holds under `name`, of `texture_format` and `usage`, at the program's
    extent shifted right by `shift`: one texture, or a temporal history's two where `history`.
    `of_the_picture`, it is of the picture's extent instead, which a plan may hold larger."""

    name: str
    texture_format: str
    usage: "tuple[str, ...]"
    shift: int = 0
    history: bool = False
    of_the_picture: bool = False
    made: int = field(default_factory=lambda: next(_MADE))

    @property
    def width(self) -> None:
        """None: its size follows the program's extent."""
        return None

    @property
    def previous(self) -> "HistoryView":
        """The view of a temporal history the frame before wrote."""
        return HistoryView(self, "previous")

    @property
    def current(self) -> "HistoryView":
        """The view of a temporal history this frame writes."""
        return HistoryView(self, "current")


@dataclass(frozen=True)
class HistoryView:
    """One view of the temporal history `texture`: `"previous"` or `"current"`."""

    texture: ProgramTexture
    view: str


@dataclass(frozen=True, eq=False)
class ProgramExport:
    """The texture the program exports through `ring`, of the picture's extent."""

    ring: Any


@dataclass(frozen=True, eq=False)
class ProgramImport:
    """An imported slot of the program, `name`, a `"texture"` or a `"storage_buffer"` as `kind`
    says, of `texture_format`, for a storage buffer its element type, of at least `usage` for a
    texture and of `shape` for a storage buffer: a frame the node read, which each frame names
    anew or leaves unnamed."""

    name: str
    texture_format: str
    usage: "tuple[str, ...]"
    kind: str = "texture"
    shape: "tuple[int, ...]" = ()
    made: int = field(default_factory=lambda: next(_MADE))


@dataclass(eq=False)
class PerFrame:
    """Bytes a pass takes that a frame may change: push constants or a uniform buffer's. One
    object passed to several passes is one value they share."""

    data: bytes


@dataclass(eq=False)
class PerFrameAt:
    """A uniform buffer's bytes declared once, `data`, with `value`, bytes a frame may change,
    written into them at each byte offset of `at`, over whatever `data` holds there. None other of
    its bytes changes from one frame to the next."""

    data: bytes
    value: PerFrame
    at: "tuple[int, ...]"

    def written(self) -> bytes:
        """`data` with `value`'s bytes this frame at each offset."""
        written = bytearray(self.data)
        for offset in self.at:
            written[offset : offset + len(self.value.data)] = self.value.data
        return bytes(written)

    def declared_once(self) -> bytes:
        """`data` with the bytes `value` is written into zero: what holds from frame to frame."""
        declared = bytearray(self.data)
        for offset in self.at:
            declared[offset : offset + len(self.value.data)] = bytes(len(self.value.data))
        return bytes(declared)


@dataclass(eq=False)
class Choice:
    """A binding or target that chooses, each frame, the `chosen`th of `candidates`."""

    candidates: "tuple[Any, ...]"
    chosen: int = 0


@dataclass(eq=False)
class Groups:
    """How many groups a dispatch runs each way, which a frame may change."""

    count: "tuple[int, int, int]"


@dataclass(eq=False)
class Counts:
    """A draw's counts a frame may change, by the names `draw` takes them under."""

    counts: "dict[str, int]"


@dataclass(frozen=True)
class ExtentOf:
    """A render area of the program's extent shifted right by `shift`, or `of_the_picture`, of the
    picture's."""

    shift: int = 0
    of_the_picture: bool = False


@dataclass(frozen=True)
class FrameCopy:
    """One copy of a frame: `source` into `destination`, timed under `name`, run while the flag
    `enabled_by` is on where it names one."""

    source: Any
    destination: Any
    name: str
    enabled_by: "str | None" = None


@dataclass
class FramePlan:
    """One frame laid out: the copies ahead of the passes, the passes, the copies after them, the
    program's extent, and the picture's where it is another, each enable flag's state, the frame each import reads, by its surface id
    or the GPU attribute of a Tensor read, and which part of the frame owns each texture the program holds by its name, for a refusal of
    that texture. An import the frame names no frame for imports nothing, and no pass the frame
    runs may read it."""

    passes: "list[Any]"
    copies_before: "list[FrameCopy]" = field(default_factory=list)
    copies_after: "list[FrameCopy]" = field(default_factory=list)
    extent: "tuple[int, int]" = (1, 1)
    picture_extent: "tuple[int, int] | None" = None
    enabled: "dict[str, bool]" = field(default_factory=dict)
    imported: "dict[ProgramImport, Any]" = field(default_factory=dict)
    owners: "dict[str, str]" = field(default_factory=dict)


class ProgramTextureRefused(RuntimeError):
    """The engine could not hold the texture `name` of the part `owner` of the frame, for
    `reason`; nothing of the frame ran."""

    def __init__(self, owner: "str | None", name: str, reason: str) -> None:
        super().__init__(reason)
        self.owner, self.name, self.reason = owner, name, reason


class ProgramDeclarationRefused(RuntimeError):
    """The program's declaration was refused, for `reason`, and the program keeps the one it had;
    nothing of the frame ran. `first_for_its_structure` is whether this is the first refusal of
    this structure, the one warned about; a later frame of the same structure, and a retry of its
    declaration, are not."""

    def __init__(self, reason: str, first_for_its_structure: bool) -> None:
        super().__init__(reason)
        self.reason, self.first_for_its_structure = reason, first_for_its_structure


@dataclass
class _StructureRefused:
    """A structure whose declaration was refused for `reason`, and the frames of it since."""

    structure: "tuple[Any, ...]"
    reason: str
    frames_since: int = 0


class _Same:
    """`held`, compared by identity: a kernel, a surface or a buffer the program names."""

    __slots__ = ("held",)

    def __init__(self, held: Any) -> None:
        self.held = held

    def __eq__(self, other: object) -> bool:
        return isinstance(other, _Same) and other.held is self.held

    def __hash__(self) -> int:
        return id(self.held)


#: The shortest list worth holding the walk of: a scene's textures, which every draw binds.
_LONG_LIST = 16


class ListsWalked:
    """The long lists a plan's draws take that hold only what the program names by identity, such
    as a scene's hundreds of textures, each walked once for however many draws and frames take it.
    What a list held is compared with what it holds now, so one written into is walked again.

    And the passes the plans hold, each walked once for as long as plans hand on the same pass: a
    `FramePass` and its arguments never change once a plan has taken them, but for what the markers
    within them hold. A pass made anew that differs from the one at its place in the plan before by
    nothing but its markers is compared with that one's walk, and not walked."""

    def __init__(self) -> None:
        # By its id, each pass and its walk: those of the plan before and of this one.
        self._passes_before: "dict[int, tuple[Any, _PassWalked]]" = {}
        self._passes_now: "dict[int, tuple[Any, _PassWalked]]" = {}
        # The walk of the pass at each place of the plan before.
        self._in_order: "list[_PassWalked]" = []
        # By its id, each list, what it held, and what it was walked to, or nothing where it must
        # be walked each time; those of the plan before and of this one.
        self._before: "dict[int, tuple[Any, tuple[Any, ...], tuple[_Same, ...] | None]]" = {}
        self._now: "dict[int, tuple[Any, tuple[Any, ...], tuple[_Same, ...] | None]]" = {}

    def begin_a_plan(self, plan: FramePlan) -> None:
        """Let go of the lists and the passes the plan before did not take, and take up those `plan`
        hands on."""
        self._before, self._now = self._now, {}
        self._passes_before, self._passes_now = self._passes_now, {}
        for each, before in zip(plan.passes, self._in_order):
            if id(each) not in self._passes_before and (alike := _walked_as(before, each, self)) is not None:
                self._passes_now[id(each)] = (each, alike)
        self._in_order = [self.walk_of(each) for each in plan.passes]

    def walk_of(self, each: Any) -> "_PassWalked":
        """What is known of the pass `each`, the same from plan to plan while they hand it on."""
        held = self._passes_now.get(id(each)) or self._passes_before.get(id(each)) or (each, _PassWalked())
        self._passes_now[id(each)] = held
        return held[1]

    def walked(self, value: Any) -> "tuple[_Same, ...] | None":
        """What `value` is walked to, the same tuple while it holds the same, or `None` where it is
        short or holds anything that is more than its identity."""
        if len(value) < _LONG_LIST:
            return None
        held = self._now.get(id(value)) or self._before.get(id(value))
        if held is None or not _holds_the_same(held[1], value):
            alike = (each for each in (*self._now.values(), *self._before.values()) if _holds_the_same(each[1], value))
            held = next(alike, None)
        walked = held[2] if held is not None else _walked_by_identity(value)
        self._now[id(value)] = (value, held[1] if held is not None else tuple(value), walked)
        return walked


def _holds_the_same(held: "tuple[Any, ...]", value: Any) -> bool:
    return len(held) == len(value) and all(map(is_, held, value))


def _walked_by_identity(value: Any) -> "tuple[_Same, ...] | None":
    return None if any(isinstance(each, _MORE_THAN_THEIR_IDENTITY) for each in value) else tuple(map(_Same, value))


#: What a walk reads more of than which object it is: the markers, the textures the program holds,
#: what holds others, and plain values.
_MORE_THAN_THEIR_IDENTITY = (
    PerFrame, PerFrameAt, Choice, Counts, Groups, ExtentOf, ProgramTexture, HistoryView, ProgramExport, ProgramImport,
    dict, list, tuple, bytes, str, int, float, type(None),
)  # fmt: skip


@dataclass
class _PassWalked:
    """One pass, walked: the per-frame values its arguments hold and the place each is taken at, and
    their draw counts; then its part of the structure, and what it marked, each value beside its
    place among the plan's and its size, which that part names."""

    per_frame: "list[tuple[PerFrame, str]] | None" = None
    draw_counts: "list[Counts | Groups]" = field(default_factory=list)
    structure: "tuple[Any, ...] | None" = None
    values: "list[tuple[PerFrame, int, int]]" = field(default_factory=list)
    choices: "list[Choice]" = field(default_factory=list)
    counts: "list[Counts | Groups]" = field(default_factory=list)
    textures: "list[Any]" = field(default_factory=list)


@dataclass
class _Marked:
    """What a plan marks as changing from frame to frame, in the order its walk meets them."""

    #: The long lists walked already.
    lists: ListsWalked = field(default_factory=ListsWalked)
    values: "list[PerFrame]" = field(default_factory=list)
    choices: "list[Choice]" = field(default_factory=list)
    counts: "list[Counts | Groups]" = field(default_factory=list)
    textures: "list[Any]" = field(default_factory=list)
    #: The values the plan marked that are declared as they are, past the arena, and the bytes
    #: its per-frame values needed.
    as_they_are: "list[DeclaredAsItIs]" = field(default_factory=list)
    bytes_needed: int = 0
    #: The bytes of the per-frame values the plan lays out, those declared as they are left out.
    bytes_laid_out: int = 0
    # The place of each of `values`, and of each of `textures`, by its id.
    _places: "dict[int, int]" = field(default_factory=dict)
    _textures_met: "set[int]" = field(default_factory=set)
    #: Each value met here and its place, by its id.
    met: "dict[int, tuple[PerFrame, int]]" = field(default_factory=dict)

    def place_of(self, value: PerFrame) -> int:
        """The place of `value` among the plan's, the next one where it is met first."""
        place = self._places.setdefault(id(value), len(self.values))
        if place == len(self.values):
            self.values.append(value)
        self.met[id(value)] = (value, place)
        return place

    def of_one_pass(self) -> "_Marked":
        """Nothing marked yet, but for the places the plan's values have."""
        return _Marked(lists=self.lists, values=self.values, _places=self._places)

    def take_in(self, walk: "_PassWalked | _Marked") -> None:
        """Note what `walk` marked after what is marked already."""
        self.choices.extend(walk.choices)
        self.counts.extend(walk.counts)
        for texture in walk.textures:
            self.meet(texture)

    def meet(self, texture: Any) -> None:
        """Note `texture`, which the program holds, once."""
        if id(texture) not in self._textures_met:
            self._textures_met.add(id(texture))
            self.textures.append(texture)


@dataclass(frozen=True)
class DeclaredAsItIs:
    """A per-frame value declared as it is: the first pass taking it, by its place in the plan
    and its name, the place that pass takes it at, and its bytes."""

    pass_place: int
    pass_name: str
    place: str
    data: bytes

    @property
    def key(self) -> "tuple[int, str]":
        """What tells it from every other value declared as it is: its pass's place in the plan
        and the place that pass takes it at."""
        return (self.pass_place, self.place)

    def named(self) -> str:
        return f"the {self.place} of pass {self.pass_place} (`{self.pass_name}`), {len(self.data)} bytes"


def _walked(value: Any, marked: _Marked, mark: "Callable[[Any], Any] | None") -> Any:
    """`value` with every marker and texture the program holds met, in order, noted in `marked`
    and replaced by what `mark` makes of it; by its place in the structure where `mark` is
    `None`."""
    if isinstance(value, PerFrame):
        place = marked.place_of(value)
        return ("per frame", place, len(value.data)) if mark is None else mark(value)
    if isinstance(value, PerFrameAt):
        written_in = _walked(value.value, marked, mark)
        if mark is None:
            return ("per frame at", value.declared_once(), written_in, tuple(value.at))
        return mark((value, written_in))
    if isinstance(value, Choice):
        candidates = tuple(_walked(candidate, marked, mark) for candidate in value.candidates)
        marked.choices.append(value)
        return ("choice", candidates) if mark is None else mark((value, candidates))
    if isinstance(value, Counts):
        marked.counts.append(value)
        return ("counts", tuple(value.counts)) if mark is None else mark(value)
    if isinstance(value, Groups):
        marked.counts.append(value)
        return ("groups",) if mark is None else mark(value)
    if isinstance(value, (ProgramTexture, HistoryView, ProgramExport, ProgramImport)):
        texture = value.texture if isinstance(value, HistoryView) else value
        marked.meet(texture)
        if mark is None:
            return (_Same(texture), value.view) if isinstance(value, HistoryView) else _Same(texture)
        return mark(value)
    if isinstance(value, ExtentOf):
        return ("extent of", value.shift, value.of_the_picture) if mark is None else mark(value)
    if isinstance(value, dict):
        return {name: _walked(each, marked, mark) for name, each in value.items()} if mark else tuple(
            (name, _walked(each, marked, mark)) for name, each in value.items()
        )
    if isinstance(value, (list, tuple)):
        if mark is None and (held := marked.lists.walked(value)) is not None:
            return held
        walked = [_walked(each, marked, mark) for each in value]
        return tuple(walked) if mark is None or isinstance(value, tuple) else walked
    if value is None or isinstance(value, (bytes, str, int, float, bool)):
        return value
    return value if mark else _Same(value)


def _walked_as(walk: _PassWalked, each: Any, lists: ListsWalked) -> "_PassWalked | None":
    """The walk of the pass `each` where it differs from the pass of `walk` by nothing but the markers
    it holds at the same places, each of the same size, and `None` where it differs otherwise."""
    if walk.structure is None:
        return None
    _, name, enabled_by, draws, kernel, arguments = walk.structure
    if each.name != name or each.draws != draws or each.enabled_by != enabled_by or each.kernel is not kernel.held:
        return None
    alike = _PassWalked(structure=walk.structure, textures=walk.textures)
    met: "dict[int, tuple[PerFrame, int, int]]" = {}
    if not _is_as_walked(each.arguments, arguments, alike, met, lists):
        return None
    alike.values = list(met.values())
    # In the order a walk meets them; a value within a choice is counted otherwise.
    if walk.per_frame is not None and len(walk.per_frame) == len(alike.values) and len(walk.draw_counts) == len(alike.counts):
        alike.per_frame = [(value, place) for (value, _, _), (_, place) in zip(alike.values, walk.per_frame)]
        alike.draw_counts = alike.counts
    return alike


def _is_as_walked(value: Any, walked: Any, alike: _PassWalked, met: "dict[int, tuple[PerFrame, int, int]]", lists: ListsWalked) -> bool:
    """Whether `value` is walked to `walked`, noting in `alike` and `met`, by the place `walked` gives
    each, the markers it holds, in the order `_walked` meets them."""
    if type(walked) is _Same:
        return walked.held is value
    if type(walked) is not tuple:
        return type(value) is type(walked) and value == walked
    if isinstance(value, dict):
        if len(value) != len(walked):
            return False
        for (name, each), (known, held) in zip(value.items(), walked):
            # Most a pass takes is known by which object it is.
            if name != known or not (held.held is each if type(held) is _Same else _is_as_walked(each, held, alike, met, lists)):
                return False
        return True
    if isinstance(value, (list, tuple)):
        held = lists.walked(value)
        if held is not None:
            return held is walked
        return len(value) == len(walked) and all(_is_as_walked(each, part, alike, met, lists) for each, part in zip(value, walked))
    if isinstance(value, PerFrame):
        if walked[0] != "per frame" or walked[2] != len(value.data):
            return False
        return met.setdefault(id(value), (value, walked[1], walked[2]))[1] == walked[1]
    if isinstance(value, PerFrameAt):
        return walked[0] == "per frame at" and (
            walked[3] == tuple(value.at) and _is_as_walked(value.value, walked[2], alike, met, lists) and walked[1] == value.declared_once()
        )
    if isinstance(value, Choice):
        if walked[0] != "choice" or not _is_as_walked(value.candidates, walked[1], alike, met, lists):
            return False
        alike.choices.append(value)
        return True
    if isinstance(value, Counts):
        alike.counts.append(value)
        return walked == ("counts", tuple(value.counts))
    if isinstance(value, Groups):
        alike.counts.append(value)
        return walked == ("groups",)
    if isinstance(value, HistoryView):
        return type(walked[0]) is _Same and walked[0].held is value.texture and walked[1] == value.view
    return isinstance(value, ExtentOf) and walked == ("extent of", value.shift, value.of_the_picture)


def _structure_of_a_pass(each: Any, marked: _Marked) -> "tuple[Any, ...]":
    """What of the pass `each` declares it, and what it marks noted in `marked`: walked once, and
    the same again for as long as its values keep their places in the plan and their sizes."""
    walk = marked.lists.walk_of(each)
    if walk.structure is None or not all(
        [marked.place_of(value) == place and len(value.data) == size for value, place, size in walk.values]
    ):
        alone = marked.of_one_pass()
        walk.structure = ("draw", each.name, each.enabled_by, each.draws, _Same(each.kernel), _walked(each.arguments, alone, None))
        walk.values = [(value, place, len(value.data)) for value, place in alone.met.values()]
        walk.choices, walk.counts, walk.textures = alone.choices, alone.counts, alone.textures
    marked.take_in(walk)
    return walk.structure


def _entries(plan: FramePlan) -> "Iterator[tuple[str, Any]]":
    """Each copy and pass of `plan` in the order it runs, as `("copy", copy)` or
    `("draw", pass)`."""
    for copy in plan.copies_before:
        yield "copy", copy
    for each in plan.passes:
        yield "draw", each
    for copy in plan.copies_after:
        yield "copy", copy


#: The bytes of a draw's counts in the arena, which the engine lays out once for each `Counts` a
#: plan names.
ARENA_DRAW_COUNTS_BYTES = 36


def _with_each_per_frame(
    value: Any,
    visit: "Callable[[PerFrame, str], Any]",
    lists: ListsWalked,
    counted: "Callable[[Counts | Groups], Any] | None" = None,
    place: str = "",
) -> Any:
    """`value` with each `PerFrame` within it, in a dict, a list or a tuple, replaced by what
    `visit` makes of it and the place a pass takes it at, its push constants or a uniform buffer
    by its name, in order, and each `Counts` within it handed to `counted` where given: the one
    walk the arena's budget counts values by and declares them as they are by. The `PerFrame` a
    `PerFrameAt` writes is visited at the place of the bytes it is written into, and where the
    visit replaces it, those bytes are taken whole with it written in. A list `lists` holds the
    walk of has none within it."""
    if isinstance(value, PerFrame):
        return visit(value, place)
    if isinstance(value, PerFrameAt):
        visited = visit(value.value, place)
        return value if visited is value.value else value.written()
    if isinstance(value, (Counts, Groups)):
        if counted is not None:
            counted(value)
        return value
    if isinstance(value, dict):
        return {
            name: _with_each_per_frame(each, visit, lists, counted, _place_named(name) or place)
            for name, each in value.items()
        }
    if isinstance(value, (list, tuple)):
        if lists.walked(value) is not None:
            return value
        return type(value)(_with_each_per_frame(each, visit, lists, counted, place) for each in value)
    return value


def _place_named(name: str) -> str:
    """The place a pass's argument or binding `name` takes a value at, or nothing for the bindings
    themselves."""
    return {"push_constants": "push constants", "bindings": ""}.get(name, f"uniform buffer `{name}`")


def _per_frame_values_of(walk: _PassWalked, each: Any, lists: ListsWalked) -> "list[tuple[PerFrame, str]]":
    """Each `PerFrame` the arguments of the pass `each` hold and the first place it is taken at, once
    however many places take it, as the engine lays a value out once for every pass taking it; and
    in `walk` each `Counts`, each of which is a value of its own."""
    if walk.per_frame is None:
        found: "dict[int, tuple[PerFrame, str]]" = {}

        def noted(value: PerFrame, place: str) -> PerFrame:
            found.setdefault(id(value), (value, place))
            return value

        _with_each_per_frame(each.arguments, noted, lists, walk.draw_counts.append)
        walk.per_frame = list(found.values())
    return walk.per_frame


def _aligned(size: int) -> int:
    return -(-size // ARENA_VALUE_ALIGNMENT) * ARENA_VALUE_ALIGNMENT


def _declare_those_taking_the_most_of_the_arena_as_they_are(
    plan: FramePlan, lists: ListsWalked
) -> "tuple[list[DeclaredAsItIs], int]":
    """Replace, in each pass of `plan`, the values it marks as taken per frame that take the
    most of the arena with their bytes, until the rest and the draws' counts fit
    `ARENA_BYTES_FOR_VALUES`. A value takes its aligned size once, however many passes take it,
    as the engine lays it out. Answers the values declared as they are, and the bytes the
    plan's per-frame values needed."""
    found: "dict[int, tuple[PerFrame, str]]" = {}
    counted = 0
    first_taken_by: "dict[int, tuple[int, str]]" = {}
    for pass_place, each in enumerate(plan.passes):
        walk = lists.walk_of(each)
        for value, place in _per_frame_values_of(walk, each, lists):
            if id(value) not in found:
                found[id(value)], first_taken_by[id(value)] = (value, place), (pass_place, each.name)
        counted += len(walk.draw_counts)

    def taken(value: PerFrame) -> int:
        return _aligned(len(value.data))

    total = sum(taken(value) for value, _ in found.values()) + counted * _aligned(ARENA_DRAW_COUNTS_BYTES)
    needed = total
    if total <= ARENA_BYTES_FOR_VALUES:
        return [], needed
    as_they_are: "dict[int, DeclaredAsItIs]" = {}
    for value, place in sorted(found.values(), key=lambda found_at: taken(found_at[0]), reverse=True):
        if total <= ARENA_BYTES_FOR_VALUES:
            break
        as_they_are[id(value)] = DeclaredAsItIs(*first_taken_by[id(value)], place, value.data)
        total -= taken(value)

    def as_it_is_where_chosen(value: PerFrame, place: str) -> Any:
        return value.data if id(value) in as_they_are else value

    plan.passes = [
        type(each)(
            each.name, each.kernel, _with_each_per_frame(each.arguments, as_it_is_where_chosen, lists), each.enabled_by, each.draws
        )
        if any(id(value) in as_they_are for value, _ in _per_frame_values_of(lists.walk_of(each), each, lists))
        else each
        for each in plan.passes
    ]
    return list(as_they_are.values()), needed


def structure_of(plan: FramePlan, lists: "ListsWalked | None" = None) -> "tuple[tuple[Any, ...], _Marked]":
    """What of `plan` declares its program, everything a frame cannot change, and what it marks
    as changing, in the order the program's declaration names them. Values past the arena's
    budget are declared as they are, as part of the structure. `lists` holds the long lists of the
    plan before, walked."""
    lists = ListsWalked() if lists is None else lists
    lists.begin_a_plan(plan)
    as_they_are, bytes_needed = _declare_those_taking_the_most_of_the_arena_as_they_are(plan, lists)
    marked = _Marked(
        lists=lists,
        as_they_are=as_they_are,
        bytes_needed=bytes_needed,
        bytes_laid_out=bytes_needed - sum(_aligned(len(each.data)) for each in as_they_are),
    )
    # A picture's extent of its own is declared, not set each frame: another declares the program again.
    structure: "list[Any]" = [] if plan.picture_extent is None else [("picture", plan.picture_extent)]
    for kind, entry in _entries(plan):
        if kind == "copy":
            structure.append(
                ("copy", entry.name, entry.enabled_by, _walked([entry.source, entry.destination], marked, None))
            )
        else:
            structure.append(_structure_of_a_pass(entry, marked))
    return tuple(structure), marked


class SceneFrameProgram:
    """The frame program `name`, declared from the plan of the frame that first needs it and
    again from each plan whose structure differs from the one declared, and run each frame from
    the plan's marked values."""

    def __init__(self, name: str, apart: str = "") -> None:
        """`apart` follows the name of each temporal history the program holds: the engine holds those
        of a node's programs by their names, and no two of them share one."""
        self._name, self._histories_apart = name, apart
        #: What follows the name of each texture a frame draws anew: the programs of one node whose
        #: pictures are of one size draw through the same ones, and another's are held beside them.
        self.textures_apart = ""
        # Each name the engine holds a texture under, and the one the plan gives it.
        self._held_as: "dict[str, str]" = {}
        self._program: Any = None
        self._structure: "tuple[Any, ...] | None" = None
        # What the declaration made of each marked value, in the order the plans name them, and
        # what each frame last set, so a frame sets only what changed.
        self._values: "list[Any]" = []
        self._choices: "list[Any]" = []
        self._counts: "list[Any]" = []
        self._flags: "list[str]" = []
        self._imports: "list[tuple[ProgramImport, Any]]" = []
        self._set: "dict[tuple[str, Any], Any]" = {}
        # The latest frame that ran, which says what each import read, and the frame its plan
        # named for each.
        self._ran: Any = None
        self._named: "dict[ProgramImport, Any]" = {}
        # The structure whose declaration was refused last, so a frame of it is not declared
        # again until its frames are past `DECLARATION_RETRIED_AFTER_FRAMES`.
        self._structure_refused: "_StructureRefused | None" = None
        # The values the declaration made declared as they are, and the declarations a change of
        # one made since the last warning, and when that was.
        self._as_they_are: "list[DeclaredAsItIs]" = []
        self._declared_again_unwarned = 0
        self._warned_at: "float | None" = None
        self._value_bytes: "int | None" = None
        self._lists = ListsWalked()

    def run(self, gpu: Any, plan: FramePlan) -> Any:
        """Run `plan` as one frame on `gpu`, declaring the program first where its structure
        changed, and answer the frame that ran. Raises `ProgramDeclarationRefused` where its
        structure's declaration was refused, `ProgramTextureRefused` where the engine could not
        hold a texture the program holds, and whatever the frame raised otherwise."""
        if self._program is None:
            self._program = gpu.frame_program(self._name)
        structure, marked = structure_of(plan, self._lists)
        structure = (*structure, self.textures_apart)
        self._value_bytes = marked.bytes_laid_out
        if structure != self._structure:
            refused = self._structure_refused
            if refused is not None and refused.structure == structure:
                refused.frames_since += 1
                if refused.frames_since < DECLARATION_RETRIED_AFTER_FRAMES:
                    raise ProgramDeclarationRefused(refused.reason, first_for_its_structure=False)
            if self._structure is not None:
                self._warn_of_a_value_declared_as_it_is_that_changed(marked)
            try:
                self._declare(plan, marked)
            except FrameProgramRefused as raised:
                first = refused is None or refused.structure != structure
                self._structure_refused = _StructureRefused(structure, raised.reason)
                raise ProgramDeclarationRefused(
                    raised.reason, first_for_its_structure=first
                ) from raised
            self._structure_refused, self._as_they_are = None, marked.as_they_are
        # The latest of two alike, so the passes the next plan hands on again are compared at a glance.
        self._structure = structure
        try:
            with self._program.frame() as frame:
                self._set_the_values(frame, plan, marked)
        except FrameProgramRefused as refusal:
            self._set = {}
            resource = refusal.refused_resource
            if resource is None:
                raise
            resource = self._held_as.get(resource, resource)
            raise ProgramTextureRefused(
                plan.owners.get(resource), resource, refusal.reason
            ) from refusal
        except BaseException:
            self._set = {}
            raise
        self._ran, self._named = frame, dict(plan.imported)
        return frame

    def surface_id_read_by(self, imported: "ProgramImport") -> "str | None":
        """The surface id of the frame `imported` read in the latest frame that ran: the one the
        frame's plan named, or the one before it while the GPU still wrote that; `None` where
        the plan named none. The frame of a runtime older than this package may not say what it
        read, which is then taken to be what the plan named."""
        for known, declared_import in self._imports:
            if known == imported:
                the_runtime_says = getattr(self._ran, "surface_id_read_by", None)
                return self._named.get(imported) if the_runtime_says is None else the_runtime_says(declared_import)
        return None

    def _warn_of_a_value_declared_as_it_is_that_changed(self, marked: _Marked) -> None:
        """Warn that the program is declared again because a value declared as it is changed:
        the first time, then at most once each `WARNING_INTERVAL_SECONDS` while it keeps
        happening."""
        before = {each.key: each.data for each in self._as_they_are}
        changed = [each for each in marked.as_they_are if before.get(each.key, each.data) != each.data]
        if not changed:
            return
        self._declared_again_unwarned += 1
        now = _seconds_now()
        if self._warned_at is not None and now - self._warned_at < WARNING_INTERVAL_SECONDS:
            return
        # Declared again more than once since the warning before, the program is declared
        # again frame after frame.
        repeating = self._declared_again_unwarned > 1
        log.warning(
            f"Scene Render declares its frame program again{' each frame' if repeating else ''}: "
            f"{', '.join(each.named() for each in changed)}, changes, and is declared as it is since "
            f"the frame's per-frame values need {marked.bytes_needed} bytes, past the "
            f"{ARENA_BYTES_FOR_VALUES} of the {FRAME_PROGRAM_DELTA_ARENA_BYTES}-byte arena they may take",
            program=self._name,
            declarations_since_the_last_warning=self._declared_again_unwarned,
        )
        self._warned_at, self._declared_again_unwarned = now, 0

    @property
    def value_bytes(self) -> "int | None":
        """The bytes of the per-frame values the latest frame laid out in a delta's arena, each
        once at its alignment; `None` before the first frame."""
        return self._value_bytes

    @property
    def epoch(self) -> "int | None":
        """The epoch of the program's latest declaration, which rises by one with each; `None`
        before the first."""
        return None if self._program is None else self._program.epoch

    def exported(self, ring: Any) -> Any:
        """The frame the latest frame exported through `ring`."""
        return self._program.exported(ring)

    def let_go(self) -> None:
        """Have the engine hold none of the program's textures any more, until a plan is run again."""
        if self._structure is not None:
            self._structure = None
            with self._program.declare(extent=None):
                pass
            # What a declaration replaces is let go of as the first frame after it runs.
            with self._program.frame():
                pass

    def _declare(self, plan: FramePlan, marked: _Marked) -> None:
        textures = sorted(marked.textures, key=lambda texture: getattr(texture, "made", -1))
        self._set = {}
        with self._program.declare(extent=plan.extent) as declaration:
            held: "dict[int, Any]" = {}

            def name_of(texture: ProgramTexture) -> str:
                name = texture.name + (self._histories_apart if texture.history else self.textures_apart)
                self._held_as[name] = texture.name
                return name

            imports: "list[tuple[ProgramImport, Any]]" = []
            for texture in textures:
                if isinstance(texture, ProgramImport):
                    held[id(texture)] = declaration.imported(
                        texture.name,
                        texture.kind,
                        texture.texture_format,
                        list(texture.usage),
                        **({"shape": list(texture.shape)} if texture.shape else {}),
                    )
                    imports.append((texture, held[id(texture)]))
                elif isinstance(texture, ProgramExport):
                    held[id(texture)] = (
                        declaration.export_of_the_extent(texture.ring)
                        if plan.picture_extent is None
                        else declaration.export(texture.ring, *plan.picture_extent)
                    )
                elif texture.of_the_picture and plan.picture_extent is not None:
                    make = declaration.temporal_history if texture.history else declaration.transient
                    held[id(texture)] = make(
                        name_of(texture), *_shifted(plan.picture_extent, texture.shift), texture.texture_format,
                        list(texture.usage),
                    )
                elif texture.history:
                    held[id(texture)] = declaration.temporal_history_of_the_extent(
                        name_of(texture), texture.texture_format, list(texture.usage), shift=texture.shift
                    )
                else:
                    held[id(texture)] = declaration.transient_of_the_extent(
                        name_of(texture), texture.texture_format, list(texture.usage), shift=texture.shift
                    )
            values: "dict[int, Any]" = {}
            choices: "list[Any]" = []
            counts: "list[Any]" = []
            flags: "list[str]" = []

            def declared(value: Any) -> Any:
                if isinstance(value, PerFrame):
                    if id(value) not in values:
                        values[id(value)] = declaration.per_frame_bytes(f"value {len(values)}", value.data)
                    return values[id(value)]
                if isinstance(value, tuple) and isinstance(value[0], PerFrameAt):
                    written_into, value_written = value
                    return declaration.patched(written_into.written(), value_written, list(written_into.at))
                if isinstance(value, tuple) and isinstance(value[0], Choice):
                    choice, candidates = value
                    selector = declaration.selector(f"choice {len(choices)}", list(candidates))
                    choices.append(selector)
                    return selector
                if isinstance(value, Counts):
                    made = declaration.per_frame_draw_counts(f"counts {len(counts)}")
                    counts.append(made)
                    return made
                if isinstance(value, Groups):
                    made = declaration.per_frame_group_count(f"counts {len(counts)}", value.count)
                    counts.append(made)
                    return made
                if isinstance(value, ExtentOf) and value.of_the_picture and plan.picture_extent is not None:
                    return _shifted(plan.picture_extent, value.shift)
                if isinstance(value, ExtentOf):
                    return declaration.of_the_extent(value.shift)
                if isinstance(value, HistoryView):
                    previous, current = held[id(value.texture)]
                    return previous if value.view == "previous" else current
                return held[id(value)]

            walk = _Marked()
            for kind, entry in _entries(plan):
                if entry.enabled_by is not None and entry.enabled_by not in flags:
                    flags.append(entry.enabled_by)
                if kind == "copy":
                    source, destination = _walked([entry.source, entry.destination], walk, declared)
                    declaration.copy(source, destination, name=entry.name, enabled_by=entry.enabled_by)
                    continue
                arguments = _walked(entry.arguments, walk, declared)
                if entry.kernel is None:
                    declaration.build_meshes_again(**arguments, name=entry.name, enabled_by=entry.enabled_by)
                    continue
                if "group_count" in arguments:
                    declaration.dispatch(entry.kernel, **arguments, name=entry.name, enabled_by=entry.enabled_by)
                    continue
                draw_counts = arguments.pop("draw_counts", None)
                declaration.draw(
                    entry.kernel,
                    **{
                        **arguments,
                        **(draw_counts_of(entry.arguments["draw_counts"]) if draw_counts is not None else {}),
                    },
                    name=entry.name,
                    enabled_by=entry.enabled_by,
                    **({"draw_counts": draw_counts} if draw_counts is not None else {}),
                    **({"draws": entry.draws} if entry.draws else {}),
                )
        self._values = [values[id(value)] for value in marked.values]
        self._choices, self._counts, self._flags, self._imports = choices, counts, flags, imports
        # What a frame holds until it sets another: each value's bytes as declared, each
        # selector's first candidate, each draw's counts as named, every flag on.
        self._set = {
            **{("value", index): value.data for index, value in enumerate(marked.values)},
            **{("choice", index): 0 for index in range(len(choices))},
            **{
                ("counts", index): each.count if isinstance(each, Groups) else dict(each.counts)
                for index, each in enumerate(marked.counts)
            },
            **{("flag", flag): True for flag in flags},
        }

    def _set_the_values(self, frame: Any, plan: FramePlan, marked: _Marked) -> None:
        frame.set_extent(*plan.extent)
        for index, (declared, value) in enumerate(zip(self._values, marked.values)):
            if self._set.get(("value", index)) != value.data:
                frame.set(declared, value.data)
                self._set[("value", index)] = value.data
        for index, (declared, choice) in enumerate(zip(self._choices, marked.choices)):
            if self._set.get(("choice", index)) != choice.chosen:
                frame.choose(declared, choice.chosen)
                self._set[("choice", index)] = choice.chosen
        for index, (declared, counts) in enumerate(zip(self._counts, marked.counts)):
            if isinstance(counts, Groups):
                if self._set.get(("counts", index)) != counts.count:
                    frame.set_group_count(declared, counts.count)
                    self._set[("counts", index)] = counts.count
            elif self._set.get(("counts", index)) != counts.counts:
                frame.set_draw_counts(declared, **counts.counts)
                self._set[("counts", index)] = dict(counts.counts)
        for flag in self._flags:
            enabled = plan.enabled.get(flag, True)
            if self._set.get(("flag", flag)) != enabled:
                frame.enable(flag, enabled)
                self._set[("flag", flag)] = enabled
        for imported, declared_import in self._imports:
            named = plan.imported.get(imported)
            if named is not None:
                frame.import_frame(declared_import, named)


def _shifted(extent: "tuple[int, int]", shift: int) -> "tuple[int, int]":
    """`extent`, each side shifted right by `shift` and at least one pixel, as the program shifts its own."""
    return max(extent[0] >> shift, 1), max(extent[1] >> shift, 1)


def draw_counts_of(counts: Counts) -> "dict[str, int]":
    """The counts a draw names, as `draw` takes them, which it holds until a frame sets others."""
    return dict(counts.counts)


def plainly(value: Any) -> Any:
    """`value` with every marker replaced by what it holds this frame, for a pass list, which
    takes the frame's values as they are."""
    if isinstance(value, PerFrame):
        return value.data
    if isinstance(value, PerFrameAt):
        return value.written()
    if isinstance(value, Choice):
        return plainly(value.candidates[value.chosen])
    if isinstance(value, dict):
        plain = {name: plainly(each) for name, each in value.items() if name != "draw_counts"}
        counts = value.get("draw_counts")
        if isinstance(counts, Counts):
            plain.update(counts.counts)
        return plain
    if isinstance(value, list):
        return [plainly(each) for each in value]
    return value
