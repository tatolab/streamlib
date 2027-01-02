# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A scene's sounds as its camera hears them: each from where its prim is at that time, in both ears.

Each ear reads a sound's file as late as the sound takes to reach it. So it comes to the near ear first, and its
pitch rises as it nears and falls as it leaves. The head, what is behind it and the air dull it by a gain on each of
three bands. Compiled code reads and adds them up, a block at a time."""

from __future__ import annotations

import math
import os
from collections.abc import Callable, Iterable
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass, field

import numpy

from . import _native
from .scene_sound_echo import StreetEcho
from .scene_state import SoundPlayed
from .sound_bands import BANDS, SAMPLE_RATE, Samples, SoundInBands, SoundsHeld

SPEED_OF_SOUND = 343.0
"""Meters a second."""

EAR_FROM_THE_MIDDLE = 0.0875
"""Meters from the middle of the head to each ear."""

#: How often where things are is looked up, a second; between two looks it goes straight.
LOOKS_A_SECOND = 20

#: How far the scene's time may be from where the last block left it before it is another place on the time line, which
#: is faded over to instead of caught up with.
CAUGHT_UP_WITHIN_SECONDS = 0.02

FADE_SECONDS = 0.03
"""How long the sound of a place on the time line that was left takes to fade out as the next fades in."""

#: How long what a node moves takes to be most of the way to where it was put. A node places it now and then, and
#: going straight there within a block would be heard as a flutter of its pitch.
EASED_SECONDS = 0.1

#: How long a sound a node plays louder or faster takes to be most of the way there, for the same reason.
PLAYED_EASED_SECONDS = 0.04

#: How many meters a node may move a sound or the camera at once before it is faded over to instead.
EASED_WITHIN_METERS = 5.0

#: What is quieter than this is not mixed.
SILENCE = 3e-5

#: How many decibels quieter each band is at the ear turned away than at the one turned to a sound, at its loudest.
_BEHIND_THE_HEAD_DB = numpy.array([1.5, 7.0, 17.0])
_TOWARDS_THE_EAR_DB = numpy.array([0.4, 1.5, 3.0])
#: How many decibels quieter each band is from behind.
_FROM_BEHIND_DB = numpy.array([0.0, 1.5, 5.0])
#: How many decibels the air takes from each band, a meter.
_AIR_DB = numpy.array([0.0, 0.01, 0.07])

#: How much of a sound's loudness goes to the echo, and how much each band of it.
_TO_THE_ECHO = 0.35
_ECHO_BANDS = numpy.array([0.8, 1.0, 0.5], numpy.float32)


@dataclass(frozen=True)
class SceneSoundRow:
    """One `SpatialAudio` prim, as the stage reads it."""

    path: str
    file: str
    spatial: bool
    loops: bool
    from_the_stage_start: bool
    stops_at_the_end_time: bool
    start: float
    end: float
    media_offset: float
    gain: float
    gain_changes: bool
    full_volume_within: "float | None"

    @property
    def follows_the_time_line(self) -> bool:
        """Whether it plays at one time of the scene, not all through it."""
        return not self.loops or self.stops_at_the_end_time

    @property
    def ears(self) -> "tuple[int | None, int | None]":
        """Whose channel of its file the left and the right ear read: `None`, all of them as one, for a sound heard
        from a place, and the ear's own for any other."""
        return (None, None) if self.spatial else (0, 1)


def _read_into(files: "dict[str, SoundInBands]", sounds: "Iterable[SceneSoundRow]") -> "dict[str, str]":
    """Add to `files` each that `sounds` play and it does not hold yet, and say why for each that does not decode.
    They are read side by side, as a scene may have a hundred."""
    missing = list(dict.fromkeys(sound.file for sound in sounds if sound.file not in files))
    refused: "dict[str, str]" = {}
    if not missing:
        return refused
    with ThreadPoolExecutor(min(len(missing), os.cpu_count() or 1), "scene-sound-files") as readers:
        reading = {file: readers.submit(SoundInBands, file) for file in missing}
        for file, read in reading.items():
            try:
                files[file] = read.result()
            except ValueError as why:
                refused[file] = str(why)
    return refused


@dataclass
class _Playing:
    """One place on the time line being played: the scene's time and the loops' own, each at the next block's start,
    and where each ear was reading each sound then and how loud."""

    seconds: float
    loops_seconds: float
    held: bool
    #: Which sounds go at a pace of their own, and where each ear was reading those that did before.
    at_own_pace: Samples
    read_before: Samples
    places: "Samples | None" = None
    #: How long each sound took to each ear.
    late: "Samples | None" = None
    gains: "Samples | None" = None
    echoed: "Samples | None" = None
    #: How many samples are left to fade out over; `None` for the one that stays.
    fading: "int | None" = None


@dataclass
class _Changing:
    """A number or more that changes over the scene's time, looked up `LOOKS_A_SECOND` times a second and kept."""

    look: "Callable[[float], Samples]"
    #: The prim it is looked up of.
    prim: str
    #: Whether it stays as it is.
    still: "Callable[[], bool]"
    kept: "dict[int, Samples]" = field(default_factory=dict)
    is_still: bool = field(init=False)

    def __post_init__(self) -> None:
        self.is_still = self.still()

    def look_again(self) -> None:
        self.kept.clear()
        self.is_still = self.still()

    def at_look(self, step: int) -> Samples:
        """What it is at the look numbered `step`, of which each second has `LOOKS_A_SECOND`."""
        found = self.kept.get(step)
        if found is None:
            found = self.kept[step] = self.look(step / LOOKS_A_SECOND)
        return found

    def at(self, seconds: float) -> Samples:
        if self.is_still:
            return self.at_look(0)
        before = math.floor(seconds * LOOKS_A_SECOND)
        share = seconds * LOOKS_A_SECOND - before
        here = self.at_look(before)
        return here + (self.at_look(before + 1) - here) * share if share else here


class _ChangingTogether:
    """What `take` takes of each of many that change, in one array: only those that do not stay as they are are looked
    up, and only once for each look."""

    def __init__(self, changing: "list[_Changing]", take: "Callable[[Samples], Samples]", shape: "tuple[int, ...]") -> None:
        self._changing, self._take = changing, take
        self._before = numpy.zeros((len(changing), *shape))
        self._after = self._before.copy()
        self._step: "int | None" = None
        self._not_still: "list[int]" = []

    def look_again(self) -> None:
        self._step = None

    def at(self, seconds: float) -> Samples:
        step = math.floor(seconds * LOOKS_A_SECOND)
        if self._step is None:
            self._not_still = [number for number, each in enumerate(self._changing) if not each.is_still]
            for number, each in enumerate(self._changing):
                if each.is_still:
                    self._before[number] = self._after[number] = self._take(each.at_look(0))
        if step != self._step:
            for number in self._not_still:
                each = self._changing[number]
                self._before[number] = self._take(each.at_look(step))
                self._after[number] = self._take(each.at_look(step + 1))
            self._step = step
        return self._before + (self._after - self._before) * (seconds * LOOKS_A_SECOND - step)


def _is_under(prim: str, others: "set[str]") -> bool:
    """Whether `prim` is one of `others` or under one."""
    return any(prim == other or prim.startswith(other + "/") for other in others)


def _softly_limited(samples: Samples) -> Samples:
    """`samples` with what is above 0.8 bent to stay below 1."""
    over = numpy.abs(samples) - 0.8
    if over.max(initial=0.0) <= 0.0:
        return samples
    return numpy.where(over > 0.0, numpy.sign(samples) * (0.8 + 0.2 * numpy.tanh(over / 0.2)), samples)


class SceneSoundHeard:
    """The sounds of an open `stage` heard from its camera at `camera_path`, a block at a time.

    `cannot_read(file, why)` is told of each file that does not decode, once; its sounds are left out. With no camera
    they are heard from the scene's origin, looking along -Z. `volume`, `echo` and `full_volume_within`, the meters
    from a sound within which it is as loud as its file where its prim does not say, may be set between blocks."""

    def __init__(
        self,
        stage: "_native.SceneStage",
        camera_path: "str | None",
        *,
        volume: float = 1.0,
        echo: float = 0.3,
        full_volume_within: float = 1.0,
        cannot_read: "Callable[[str, str], None]" = lambda _file, _why: None,
        files: "dict[str, SoundInBands] | None" = None,
    ) -> None:
        self.volume, self.echo, self.full_volume_within = volume, echo, full_volume_within
        self._stage = stage
        self.camera_path = camera_path
        self._codes_per_second, self._meters = _native.time_and_length_units(stage)
        #: Each file decoded, which another of these may be given to not decode it again.
        self.files = {} if files is None else files
        self._rows = _native.sounds_of(stage)
        sounds_of_the_stage = [SceneSoundRow(**row) for row in self._rows]
        for file, why in _read_into(self.files, sounds_of_the_stage).items():
            cannot_read(file, why)
        self.sounds = [sound for sound in sounds_of_the_stage if sound.file in self.files]
        sounds = [(sound, self.files[sound.file]) for sound in self.sounds]
        self._held = SoundsHeld(
            self.files.values(), [(file, file.row_of(ear)) for sound, file in sounds for ear in sound.ears]
        )
        self._loops = numpy.array([sound.loops for sound in self.sounds], bool)
        self._timed = numpy.array([sound.follows_the_time_line for sound in self.sounds], bool)
        self._spatial = numpy.array([sound.spatial for sound in self.sounds], bool)
        self._starts = numpy.array([sound.start for sound in self.sounds])
        # One that loops all through the scene has no start to be silent before.
        self._sounds_from = numpy.where(
            [sound.from_the_stage_start for sound in self.sounds], -math.inf, self._starts
        )
        self._offsets = numpy.array([sound.media_offset for sound in self.sounds])
        ends = [
            min(
                sound.end if sound.stops_at_the_end_time and sound.end > sound.start else math.inf,
                math.inf if sound.loops else sound.start + file.length / SAMPLE_RATE - sound.media_offset,
            )
            for sound, file in sounds
        ]
        self._ends = numpy.array(ends)
        self._loudest = numpy.array([max(file.peaks) for _, file in sounds])
        self._own_reach = [sound.full_volume_within for sound in self.sounds]
        self._camera = self._placed(camera_path) if camera_path is not None else None
        self._where = [self._placed(sound.path) for sound in self.sounds if sound.spatial]
        self._gains = [self._gain_of(sound) for sound in self.sounds]
        self._places_together = _ChangingTogether(self._where, lambda world: world[:3, 3], (3,))
        self._gains_together = _ChangingTogether(self._gains, lambda gain: gain, ())
        self._echo = StreetEcho()
        self._playing: "list[_Playing]" = []
        #: How many samples it still fades in over, from its first.
        self._opening = round(FADE_SECONDS * SAMPLE_RATE)
        #: How far from where they are the camera, first, and each sound are still heard, and the last looked at so.
        self._eased = numpy.zeros((len(self.sounds) + 1, 3))
        self._heard_at: "tuple[float, Samples] | None" = None
        self._moved_away = False
        self._played: "tuple[SoundPlayed, ...]" = ()
        self._numbered = {sound.path: number for number, sound in enumerate(self.sounds)}
        #: Which sounds a node plays, and how loud and how fast it has each, and how they are heard now.
        self._plays = numpy.zeros(len(self.sounds), bool)
        self._at_own_pace = self._plays.copy()
        self._gain_played, self._pace_played = numpy.ones(len(self.sounds)), numpy.ones(len(self.sounds))
        self._gain_heard, self._pace_heard = self._gain_played.copy(), self._pace_played.copy()

    def play(self, sounds: "tuple[SoundPlayed, ...]") -> None:
        """Play `sounds` as a node has them, and every other as its prim does."""
        if sounds == self._played:
            return
        self._played = sounds
        played_before, at_own_pace_before = self._plays, self._at_own_pace
        self._plays, self._at_own_pace = numpy.zeros((2, len(self.sounds)), bool)
        for sound in sounds:
            number = self._numbered.get(sound.path)
            if number is None:
                continue
            self._plays[number] = True
            self._gain_played[number] = max(sound.gain, 0.0)
            if sound.pace is not None and not self._timed[number]:
                self._at_own_pace[number] = True
                self._pace_played[number] = max(sound.pace, 0.0)
        begins = self._at_own_pace & ~at_own_pace_before
        self._pace_heard[begins] = self._pace_played[begins]
        if (self._plays != played_before).any() or (self._at_own_pace != at_own_pace_before).any():
            # Each goes on from another place in its file or at another loudness, so it is faded over to.
            self._gain_heard[self._plays] = self._gain_played[self._plays]
            self._moved_away = True

    # What looks things up holds the stage and not this, so both go as soon as nothing else holds them.
    def _placed(self, path: str) -> _Changing:
        stage, codes_per_second = self._stage, self._codes_per_second

        def look(seconds: float) -> Samples:
            return numpy.array(stage.world_transform_at(path, seconds * codes_per_second)).reshape(4, 4)

        return _Changing(look, path, lambda: stage.transform_time_span_of(path) is None)

    def _gain_of(self, sound: SceneSoundRow) -> _Changing:
        stage, codes_per_second = self._stage, self._codes_per_second

        def look(seconds: float) -> Samples:
            if not sound.gain_changes:
                return numpy.array(sound.gain)
            return numpy.array(_native.gain_of_the_sound_at(stage, sound.path, seconds * codes_per_second))

        return _Changing(look, sound.path, lambda: not sound.gain_changes)

    @property
    def is_new(self) -> bool:
        """Whether no block of it was heard yet."""
        return not self._playing

    def holds_the_sounds_of_its_stage(self) -> bool:
        """Whether the stage, since changed, still has the sounds these were read as."""
        return _native.sounds_of(self._stage) == self._rows

    def moved(self, prims: "Iterable[str] | None" = None) -> None:
        """Look again where what is under `prims` is, or everything with none: the stage was changed. What moved
        eases to where it is now."""
        under = None if prims is None else {prim.rstrip("/") for prim in prims}
        looked_again = False
        for changing in (self._camera, *self._where, *self._gains):
            if changing is not None and (under is None or _is_under(changing.prim, under)):
                changing.look_again()
                looked_again = True
        if looked_again:
            self._places_together.look_again()
            self._gains_together.look_again()
        if self._heard_at is None or not looked_again:
            return
        seconds, before = self._heard_at
        self._eased = before - self._places(seconds)[0]
        if numpy.linalg.norm(self._eased, axis=1).max() * self._meters > EASED_WITHIN_METERS:
            self._eased[:] = 0.0
            self._moved_away = True

    def block(self, scene_seconds: float, count: int, *, held: bool = False) -> Samples:
        """The next `count` samples at `SAMPLE_RATE`, left and right, from when the scene is at `scene_seconds`. A block
        that starts where the last left off goes straight on, one that starts a little off it bends to there, and one
        further off fades over to it. `held` is for a scene that stands still there: only its loops go on."""
        now = self._playing[-1] if self._playing else None
        self._eased *= math.exp(-count / SAMPLE_RATE / EASED_SECONDS)
        elsewhere = now is None or now.held != held or abs(scene_seconds - now.seconds) > CAUGHT_UP_WITHIN_SECONDS
        if now is None or elsewhere or self._moved_away:
            if now is not None:
                now.fading = round(FADE_SECONDS * SAMPLE_RATE)
            loops_seconds = now.loops_seconds if now is not None and (held or not elsewhere) else scene_seconds
            read_before = numpy.full((len(self.sounds), 2), loops_seconds)
            if now is not None and now.places is not None:
                read_before[now.at_own_pace] = now.places[now.at_own_pace]
            now = _Playing(scene_seconds, loops_seconds, held, self._at_own_pace, read_before)
            self._playing.append(now)
            self._moved_away = False
        now.seconds = scene_seconds
        nearer = 1.0 - math.exp(-count / SAMPLE_RATE / PLAYED_EASED_SECONDS)
        self._gain_heard += (self._gain_played - self._gain_heard) * nearer
        self._pace_heard += (self._pace_played - self._pace_heard) * nearer
        out = numpy.zeros((2, count))
        to_echo = numpy.zeros(count)
        fades_in = numpy.clip((self._opening - numpy.arange(count)) / round(FADE_SECONDS * SAMPLE_RATE), 0.0, 1.0)
        self._opening = max(self._opening - count, 0)
        for playing in self._playing[:-1]:
            left = playing.fading or 0
            fade = numpy.clip((left - numpy.arange(count)) / round(FADE_SECONDS * SAMPLE_RATE), 0.0, 1.0)
            heard, echoed = self._heard(playing, count)
            out += heard * fade
            to_echo += echoed * fade
            fades_in = numpy.maximum(fades_in, fade)
            playing.fading = left - count
        heard, echoed = self._heard(now, count)
        out += heard * (1.0 - fades_in)
        to_echo += echoed * (1.0 - fades_in)
        self._playing = [each for each in self._playing if each.fading is None or each.fading > 0]
        out += self._echo.of(to_echo) * self.echo
        return _softly_limited(out * self.volume).astype(numpy.float32)

    def _places(self, seconds: float) -> "tuple[Samples, Samples]":
        """Where the camera, first, and each sound are at the scene's `seconds`, and the camera's world transform."""
        world = numpy.eye(4) if self._camera is None else self._camera.at(seconds)
        places = numpy.tile(world[:3, 3], (len(self.sounds) + 1, 1))
        places[1:][self._spatial] = self._places_together.at(seconds)
        return places, world

    def _ears_and_gains(self, seconds: float) -> "tuple[Samples, Samples, Samples]":
        """For each sound, how many seconds it takes to each ear, how loud each band of it is there, and how loud it
        goes to the echo, at the scene's `seconds`."""
        count = len(self.sounds)
        places, world = self._places(seconds)
        places = places + self._eased
        self._heard_at = seconds, places
        middle, at = places[0], places[1:]
        axes = world[:3, :3] / numpy.maximum(numpy.linalg.norm(world[:3, :3], axis=0), 1e-12)
        # To its right, up and behind it, in meters.
        seen = (at - middle) @ axes * self._meters
        ears = numpy.array([-EAR_FROM_THE_MIDDLE, EAR_FROM_THE_MIDDLE])
        away = numpy.sqrt((seen[:, :1] - ears) ** 2 + (seen[:, 1:] ** 2).sum(1, keepdims=True))
        reach = numpy.array([self.full_volume_within if own is None else own for own in self._own_reach])
        reach = numpy.maximum(reach, 1e-3)
        distance = numpy.maximum(numpy.linalg.norm(seen, axis=1), 1e-6)
        # One is all round whoever stands inside it.
        pointed = distance / numpy.maximum(distance, reach)
        across = (seen[:, 0] / distance * pointed)[:, None] * numpy.array([-1.0, 1.0])
        behind = numpy.maximum(seen[:, 2] / distance * pointed, 0.0)
        turned = across[..., None]
        decibels = numpy.where(turned > 0, _TOWARDS_THE_EAR_DB * turned, _BEHIND_THE_HEAD_DB * turned)
        decibels = decibels - _FROM_BEHIND_DB * behind[:, None, None] - _AIR_DB * distance[:, None, None]
        loudness = numpy.where(self._plays, self._gain_heard, self._gains_together.at(seconds))
        gains = 10.0 ** (decibels / 20.0) * (loudness[:, None] * reach[:, None] / numpy.maximum(away, reach[:, None]))[..., None]
        echoed = _TO_THE_ECHO * loudness * numpy.sqrt(reach / numpy.maximum(distance, reach))
        flat = ~self._spatial
        gains[flat] = loudness[flat, None, None]
        away[flat] = 0.0
        echoed[flat] = 0.0
        return (away / SPEED_OF_SOUND).reshape(count, 2), gains.reshape(count, 2, BANDS), echoed

    def _heard(self, playing: _Playing, count: int) -> "tuple[Samples, Samples]":
        """The next `count` samples of what is `playing`, left and right, and what of them goes to the echo."""
        long = count / SAMPLE_RATE
        if not self.sounds:
            playing.seconds += 0.0 if playing.held else long
            return numpy.zeros((2, count)), numpy.zeros(count)
        begins, loops_begin = playing.seconds, playing.loops_seconds
        ends, loops_end = begins + (0.0 if playing.held else long), loops_begin + long
        if not playing.held:
            loops_begin, loops_end = begins, ends

        own, pace = playing.at_own_pace[:, None], self._pace_heard[:, None]

        def emitted(late: Samples, seconds: float, loops_seconds: float) -> Samples:
            # The time a sound was sent that is heard now.
            clock = numpy.where(self._timed, seconds, loops_seconds)
            return clock[:, None] - late

        if playing.places is None or playing.late is None or playing.gains is None or playing.echoed is None:
            late, gains, echoed = self._ears_and_gains(begins)
            playing.places = numpy.where(own, playing.read_before, emitted(late, begins, loops_begin))
            playing.late, playing.gains, playing.echoed = late, gains, echoed
            if playing.held:
                playing.gains[self._timed] = 0.0
                playing.echoed[self._timed] = 0.0
        late, gains, echoed = self._ears_and_gains(ends)
        if playing.held:
            gains[self._timed] = 0.0
            echoed[self._timed] = 0.0
        # What goes at its own pace is read on from where it was: from its clock less the whole way to the ear, a far
        # one would jump as its pace changes.
        sent = numpy.where(own, playing.places + pace * (long - (late - playing.late)), emitted(late, ends, loops_end))
        before, gains_before, echoed_before = playing.places, playing.gains, playing.echoed
        # Silent before it starts and after it ends, and where it is too quiet to hear.
        plays = (sent.max(1) >= self._sounds_from) & (before.min(1) <= self._ends)
        loudest = numpy.maximum(gains.max((1, 2)), gains_before.max((1, 2))) * self._loudest
        shown = numpy.flatnonzero(plays & (loudest * max(self.volume, 1.0) > SILENCE))
        playing.places, playing.late, playing.gains, playing.echoed = sent, late, gains, echoed
        playing.seconds, playing.loops_seconds = ends, loops_end
        if not len(shown):
            return numpy.zeros((2, count)), numpy.zeros(count)

        ears = numpy.repeat(shown, 2)
        into_its_file = self._offsets - self._starts
        seconds = numpy.column_stack(
            [
                before[shown].reshape(-1),
                sent[shown].reshape(-1),
                self._sounds_from[ears],
                self._ends[ears],
            ]
        )
        return self._held.mixed(
            shown,
            self._loops[ears],
            self._offsets[ears] > 0.0,
            (seconds + into_its_file[ears, None]) * SAMPLE_RATE,
            numpy.stack([gains_before[shown], gains[shown]], 2).reshape(-1, 2, BANDS),
            numpy.stack([echoed_before[shown], echoed[shown]], 1)[..., None] * _ECHO_BANDS,
            count,
        )
