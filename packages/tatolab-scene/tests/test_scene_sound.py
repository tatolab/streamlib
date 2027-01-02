# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The sounds placed in a scene are heard from its camera: from where each is, as it moves, and on time."""

from __future__ import annotations

import math
import wave
import weakref
from pathlib import Path
from typing import Any

import numpy
import pytest
from scene_render_stand_ins import StatesArriving, ValueInput
from tatolab.scene import _native, scene_sound
from tatolab.scene.scene_sound import BLOCK, SceneSound
from tatolab.scene.scene_sound_clock import SceneSoundClock
from tatolab.scene.scene_sound_heard import SceneSoundHeard, _Changing, _ChangingTogether
from tatolab.scene.scene_state import AddedCamera, SceneState, SoundPlayed
from tatolab.scene.sound_bands import SAMPLE_RATE
from test_model_node import NamedProjectContext

A_TONE_IN_MP3 = Path(__file__).parent / "a_tone_of_440_hertz.mp3"
LONG = BLOCK / SAMPLE_RATE


def a_wav(file: Path, samples: Any, rate: int = SAMPLE_RATE) -> None:
    rows = numpy.atleast_2d(samples)
    with wave.open(str(file), "wb") as written:
        written.setnchannels(len(rows))
        written.setsampwidth(2)
        written.setframerate(rate)
        written.writeframes((rows.T * 32767).astype("<i2").tobytes())


def a_tone(hertz: float, seconds: float = 1.0, rate: int = SAMPLE_RATE) -> Any:
    return 0.25 * numpy.sin(2 * math.pi * hertz * numpy.arange(round(seconds * rate)) / rate)


def a_sound(name: str, file: str, at: str = "xformOp:translate = (0, 0, -1)", mode: str = "loopFromStage", more: str = "") -> str:
    return f"""
def SpatialAudio "{name}"
{{
    uniform asset filePath = @{file}@
    uniform token playbackMode = "{mode}"
    double3 {at}
    uniform token[] xformOpOrder = ["xformOp:translate"]
    {more}
}}
"""


def a_scene(folder: Path, *sounds: str) -> Path:
    """A scene of `sounds` around a camera at its origin that looks along -Z, a minute long."""
    file = folder / "scene.usda"
    head = "#usda 1.0\n(\n    metersPerUnit = 1\n    timeCodesPerSecond = 10\n    startTimeCode = 0\n    endTimeCode = 600\n)\n"
    file.write_text(head + 'def Camera "Shot"\n{\n}\n' + "".join(sounds))
    return file


def heard_in(folder: Path, *sounds: str, **given: Any) -> SceneSoundHeard:
    stage = _native.SceneStage(str(a_scene(folder, *sounds)), "", str(folder / "added"))
    return SceneSoundHeard(stage, "/Shot", **{"echo": 0.0, **given})


def blocks(heard: SceneSoundHeard, seconds: float, begins: float = 0.0) -> Any:
    return numpy.concatenate([heard.block(begins + at * LONG, BLOCK) for at in range(round(seconds / LONG))], axis=1)


def loudness(samples: Any) -> Any:
    return numpy.sqrt(numpy.mean(numpy.square(samples), axis=-1))


def pitch(samples: Any) -> float:
    spectrum = numpy.abs(numpy.fft.rfft(samples * numpy.hanning(len(samples)), 16 * len(samples)))
    return float(spectrum.argmax()) * SAMPLE_RATE / (16 * len(samples))


def test_a_sound_is_louder_and_earlier_in_the_ear_nearer_to_it(tmp_path: Path):
    click = numpy.zeros(SAMPLE_RATE)
    click[4800:4804] = 0.9
    a_wav(tmp_path / "click.wav", click)
    left, right = blocks(heard_in(tmp_path, a_sound("Click", "click.wav", "xformOp:translate = (2, 0, 0)")), 0.2)
    assert numpy.abs(right).max() > 1.5 * numpy.abs(left).max()
    # The ears are 17.5 cm apart, and the sound is 2 meters to the right.
    late = (numpy.abs(left).argmax() - numpy.abs(right).argmax()) / SAMPLE_RATE
    assert late == pytest.approx(0.175 / 343, abs=4e-5)
    assert numpy.abs(right).argmax() / SAMPLE_RATE == pytest.approx(0.1 + 1.9125 / 343, abs=1e-4)


def test_a_sound_twice_as_far_is_half_as_loud(tmp_path: Path):
    a_wav(tmp_path / "tone.wav", a_tone(200))

    def at(meters: float, more: str = "") -> float:
        where = f"xformOp:translate = (0, 0, -{meters})"
        return loudness(blocks(heard_in(tmp_path, a_sound("Tone", "tone.wav", where, more=more)), 0.5)[0, 9600:])

    assert at(8) == pytest.approx(at(4) / 2, rel=0.02)
    assert at(0.5) == pytest.approx(at(1), rel=0.05), "it is as loud as its file within a meter"
    assert at(4, "double tatolab:audio:fullVolumeWithin = 4") == pytest.approx(at(1), rel=0.05)


def test_a_sound_rises_in_pitch_as_it_nears_and_falls_as_it_leaves(tmp_path: Path):
    a_wav(tmp_path / "tone.wav", a_tone(400))
    passing = "xformOp:translate.timeSamples = { 0: (-3, 0, -150), 100: (-3, 0, 150) }"
    heard = blocks(heard_in(tmp_path, a_sound("Tone", "tone.wav", passing)), 10)[0]
    nears, leaves = pitch(heard[SAMPLE_RATE : 2 * SAMPLE_RATE]), pitch(heard[-SAMPLE_RATE:])
    assert nears == pytest.approx(400 * (1 + 30 / 343), rel=0.01)
    assert leaves == pytest.approx(400 * (1 - 30 / 343), rel=0.01)


def test_what_is_behind_is_duller(tmp_path: Path):
    a_wav(tmp_path / "low.wav", a_tone(200))
    a_wav(tmp_path / "high.wav", a_tone(8000))

    def at(file: str, z: int) -> float:
        sound = a_sound("Tone", file, f"xformOp:translate = (0, 0, {z})")
        return loudness(blocks(heard_in(tmp_path, sound), 0.5)[0, 9600:])

    assert at("high.wav", 3) < 0.7 * at("high.wav", -3)
    assert at("low.wav", 3) == pytest.approx(at("low.wav", -3), rel=0.02)


def test_a_loop_goes_round_without_a_click(tmp_path: Path):
    # 100 whole waves at another rate than what it is mixed at.
    a_wav(tmp_path / "tone.wav", a_tone(500, 0.2, 44100), 44100)
    heard = blocks(heard_in(tmp_path, a_sound("Tone", "tone.wav")), 1.0)[0, 9600:]
    steepest = heard.max() * (2 * math.pi * 500 / SAMPLE_RATE) ** 2
    assert numpy.abs(numpy.diff(heard, 2)).max() < 1.5 * steepest


def test_a_sound_plays_once_from_its_start_time_and_another_place_is_faded_over_to(tmp_path: Path):
    a_wav(tmp_path / "tone.wav", a_tone(500, 0.5))
    once = a_sound("Tone", "tone.wav", mode="onceFromStart", more="uniform timecode startTime = 10")
    heard = heard_in(tmp_path, once)
    samples = blocks(heard, 2.0)[0]
    assert loudness(samples[:47_900]) < 1e-4 < loudness(samples[48_500:71_000])
    assert loudness(samples[73_000:]) < 1e-4
    playing = blocks(heard, 0.1, 1.1)[0]
    away = heard.block(5.0, 1920)[0]
    assert numpy.abs(numpy.diff(numpy.concatenate([playing, away]), 2)).max() < 0.003
    assert numpy.abs(away[:300]).max() > 0.05 and numpy.abs(away[1500:]).max() < 1e-6


def test_a_sound_that_is_not_spatial_is_heard_as_it_was_recorded(tmp_path: Path):
    recorded = numpy.stack([a_tone(300), 0.5 * a_tone(600)])
    a_wav(tmp_path / "stereo.wav", recorded)
    sound = a_sound("Song", "stereo.wav", "xformOp:translate = (50, 0, 0)", more='uniform token auralMode = "nonSpatial"')
    samples = blocks(heard_in(tmp_path, sound), 0.5)
    assert numpy.allclose(samples[:, 4800:], recorded[:, 4800:24_000], atol=3e-3)


def test_a_file_that_does_not_read_is_named_while_the_others_play(tmp_path: Path):
    (tmp_path / "words.wav").write_text("no sound at all")
    (tmp_path / "tone.mp3").write_bytes(A_TONE_IN_MP3.read_bytes())
    refused: "list[str]" = []
    heard = heard_in(
        tmp_path, a_sound("Words", "words.wav"), a_sound("Again", "words.wav"), a_sound("Tone", "tone.mp3"),
        cannot_read=lambda file, _why: refused.append(file),
    )  # fmt: skip
    assert [Path(file).name for file in refused] == ["words.wav"]
    assert pitch(blocks(heard, 0.5)[0, 4800:]) == pytest.approx(440, rel=0.01)


def test_a_scenes_files_are_each_held_once_and_those_of_a_scene_before_are_kept(tmp_path: Path):
    a_wav(tmp_path / "one.wav", a_tone(440.0))
    a_wav(tmp_path / "two.wav", numpy.stack([a_tone(300.0), a_tone(600.0)]))
    first = heard_in(tmp_path, a_sound("One", "./one.wav"), a_sound("Again", "./one.wav"), a_sound("Two", "./two.wav"))
    one, two = first.files.values()
    later = heard_in(tmp_path, a_sound("One", "./one.wav"), files=first.files)
    assert list(later.files.values()) == [one, two]
    held = later._held._bands
    assert all(numpy.shares_memory(held[band], row[band]) for file in (one, two) for row in file.held for band in range(3))
    assert sum(map(len, held)) == sum(len(band) for file in (one, two) for row in file.held for band in row)


def test_a_sound_no_longer_heard_from_a_place_is_heard_as_it_was_recorded(tmp_path: Path):
    a_wav(tmp_path / "two.wav", numpy.stack([a_tone(300.0), a_tone(600.0)]))
    placed = heard_in(tmp_path, a_sound("Two", "./two.wav"))
    flat = a_sound("Two", "./two.wav", more='uniform token auralMode = "nonSpatial"')
    after = blocks(heard_in(tmp_path, flat, files=placed.files), 0.5)
    assert numpy.array_equal(after, blocks(heard_in(tmp_path, flat), 0.5))
    assert [round(pitch(ear[4800:])) for ear in after] == [300, 600]


def test_a_sound_a_node_plays_goes_as_fast_and_as_loud_as_it_says_and_back_without_a_click(tmp_path: Path):
    a_wav(tmp_path / "tone.wav", a_tone(440))
    heard = heard_in(tmp_path, a_sound("Engine", "tone.wav"))
    as_it_is = blocks(heard, 0.5)[0]

    heard.play((SoundPlayed("/Engine", gain=0.5, pace=1.5), SoundPlayed("/Gone", gain=0.5)))
    faster = blocks(heard, 1.0, 0.5)[0]
    heard.play((SoundPlayed("/Engine", gain=1.0, pace=1.0),))
    slower = blocks(heard, 1.0, 1.5)[0]
    heard.play(())
    back = blocks(heard, 0.5, 2.5)[0]

    assert [pitch(each[-12000:]) for each in (as_it_is, faster, slower, back)] == pytest.approx([440, 660, 440, 440], abs=2)
    full = loudness(as_it_is[-12000:])
    assert [loudness(each[-12000:]) / full for each in (faster, slower, back)] == pytest.approx([0.5, 1.0, 1.0], rel=0.03)
    # No sample is further from the one before than the fastest tone goes at its loudest.
    steepest = numpy.abs(numpy.diff(numpy.concatenate([as_it_is[4800:], faster, slower, back]))).max()
    assert steepest < 1.6 * numpy.abs(numpy.diff(as_it_is[4800:])).max()


def test_a_far_sound_that_slows_down_only_falls_in_pitch(tmp_path: Path):
    a_wav(tmp_path / "tone.wav", a_tone(440))
    heard = heard_in(tmp_path, a_sound("Engine", "tone.wav", "xformOp:translate = (0, 0, -60)"))
    heard.play((SoundPlayed("/Engine", gain=20.0, pace=3.0),))
    blocks(heard, 0.5)
    heard.play((SoundPlayed("/Engine", gain=20.0, pace=2.0),))
    slows = blocks(heard, 0.5, 0.5)[0]
    pitches = [pitch(slows[at : at + 1920]) for at in range(0, len(slows) - 1920, 960)]
    assert max(pitches) < 3.05 * 440
    assert pitches[-1] == pytest.approx(880, abs=5)


def test_a_sound_a_node_plays_goes_on_while_the_scene_stands_still(tmp_path: Path):
    a_wav(tmp_path / "tone.wav", a_tone(440))
    heard = heard_in(tmp_path, a_sound("Engine", "tone.wav"))
    heard.play((SoundPlayed("/Engine", pace=2.0),))
    still = numpy.concatenate([heard.block(3.0, BLOCK, held=True) for _ in range(50)], axis=1)[0]
    assert pitch(still[-12000:]) == pytest.approx(880, abs=2)


def test_how_sounds_are_played_travels_with_the_scene_and_makes_no_other_scene_of_it():
    state = SceneState("street.usda", sounds=(SoundPlayed("/Car/Engine", 0.4, 1.7), SoundPlayed("/Car/Tires", 0.0)))
    assert SceneState.from_bytes(state.to_bytes()).sounds == state.sounds
    assert state == SceneState("street.usda")


def test_the_echo_goes_on_after_the_sound(tmp_path: Path):
    a_wav(tmp_path / "clap.wav", numpy.random.default_rng(1).uniform(-0.5, 0.5, 2400))
    clap = a_sound("Clap", "clap.wav", mode="onceFromStart")
    dry, wet = (blocks(heard_in(tmp_path, clap, echo=echo), 0.4)[:, 9600:] for echo in (0.0, 1.0))
    assert loudness(dry).max() < 1e-6 and loudness(wet).min() > 1e-3
    assert abs(numpy.corrcoef(wet)[0, 1]) < 0.5, "it comes from all around"


def test_only_what_moves_is_looked_up_again_and_what_a_node_moved_once_more():
    looked_up: "list[tuple[str, float]]" = []

    def changing(name: str, still: bool) -> _Changing:
        def look(seconds: float) -> Any:
            looked_up.append((name, seconds))
            return numpy.array([0.0 if still else seconds])

        return _Changing(look, name, lambda: still)

    wall, car = changing("/Wall", True), changing("/Car", False)
    together = _ChangingTogether([wall, car], lambda found: found, (1,))
    places = [together.at(at * 0.01) for at in range(10)]
    assert numpy.allclose(places, [[[0.0], [at * 0.01]] for at in range(10)])
    assert looked_up == [("/Wall", 0.0), ("/Car", 0.0), ("/Car", 0.05), ("/Car", 0.1)]
    looked_up.clear()
    wall.look_again()
    together.look_again()
    together.at(0.09)
    assert looked_up == [("/Wall", 0.0)]


def test_a_still_sound_that_was_moved_is_heard_from_where_it_is_now(tmp_path: Path):
    a_wav(tmp_path / "tone.wav", a_tone(300))
    source = str(a_scene(tmp_path, a_sound("Tone", "tone.wav", "xformOp:translate = (-2, 0, 0)")))
    stage = _native.SceneStage(source, "", str(tmp_path / "added"))
    heard = SceneSoundHeard(stage, "/Shot", echo=0.0)
    left, right = loudness(blocks(heard, 0.5)[:, 9600:])
    assert left > 1.1 * right
    stage.replace_overrides('#usda 1.0\nover "Tone" {\n double3 xformOp:translate = (2, 0, 0)\n}\n')
    heard.moved(["/Tone"])
    moved = loudness(blocks(heard, 1.5, begins=0.5)[:, 48000:])
    assert moved == pytest.approx([right, left], rel=0.02)


def test_it_never_goes_past_full_scale(tmp_path: Path):
    a_wav(tmp_path / "loud.wav", 3.9 * a_tone(100))
    sounds = [a_sound(f"Loud{at}", "loud.wav") for at in range(6)]
    assert numpy.abs(blocks(heard_in(tmp_path, *sounds, volume=4.0), 0.3)).max() <= 1.0


def test_what_was_heard_lets_go_of_its_stage_at_once(tmp_path: Path):
    a_wav(tmp_path / "tone.wav", a_tone(100))
    heard = heard_in(tmp_path, a_sound("Tone", "tone.wav"))
    heard.block(0.0, BLOCK)
    gone = weakref.ref(heard)
    del heard
    assert gone() is None, "a stage may only be let go of on the thread that opened it"


def a_clock_after(came: "list[tuple[float, float]]", until: float) -> "list[tuple[float, bool]]":
    clock, blocks_heard, at = SceneSoundClock(), [], 0
    for block in range(round(until / LONG)):
        while at < len(came) and came[at][0] <= block * LONG:
            clock.arrived(came[at][1], block * LONG)
            at += 1
        blocks_heard.append(clock.next(block * LONG, LONG))
    return blocks_heard


def test_the_clock_goes_on_evenly_between_states_that_come_unevenly():
    late = numpy.random.default_rng(2).uniform(0.0, 0.012, 200)
    came = [(at / 30 + float(late[at]), at / 30) for at in range(150)]
    followed = a_clock_after(came, 4.9)[20:]
    assert not any(still for _, still in followed)
    steps = numpy.diff([seconds for seconds, _ in followed]) / LONG
    assert numpy.abs(steps - 1.0).max() < 0.0021, "no step in pitch anyone hears"
    assert abs(followed[-1][0] - 4.89) < 0.03


@pytest.mark.parametrize("speed", [0.5, 2.0])
def test_the_clock_follows_a_scene_played_slower_or_faster(speed: float):
    followed = a_clock_after([(at / 60, speed * at / 60) for at in range(300)], 4.9)[200:]
    steps = numpy.diff([seconds for seconds, _ in followed]) / LONG
    assert numpy.abs(steps - speed).max() < 0.0021
    assert abs(followed[-1][0] - speed * 4.89) < 0.1


def test_the_clock_stands_where_the_scene_does_and_goes_where_it_is_sent():
    came = [(at / 60, at / 60) for at in range(61)] + [(2.0 + at / 60, 7.0 + at / 60) for at in range(61)]
    followed = a_clock_after(came, 2.9)
    assert followed[190] == (1.0, True)
    assert followed[-1][1] is False and followed[-1][0] == pytest.approx(7.89, abs=0.03)
    assert a_clock_after([(0.0, 3.0)], 0.5)[-1] == (3.0, True), "a scene paused from the first"
    assert SceneSoundClock().next(0.0, LONG) == (0.0, True)


class RecordingAudio:
    def __init__(self) -> None:
        self.blocks: "list[Any]" = []
        self.stamps: "list[int]" = []
        self.starts: "list[int]" = []

    def write(self, samples: Any, *, timestamp_ns: int, start_sample: int, sample_rate: int) -> None:
        assert sample_rate == SAMPLE_RATE and samples.shape == (2, BLOCK) and samples.dtype == numpy.float32
        self.blocks.append(samples)
        self.stamps.append(timestamp_ns)
        self.starts.append(start_sample)


class ASceneSound:
    """A Scene Sound driven every 5 milliseconds."""

    def __init__(self, **inputs: Any) -> None:
        self.states, self.audio, self.ctx = StatesArriving(), RecordingAudio(), NamedProjectContext({}, "Sound")
        pins = {"camera": "", "volume": 1.0, "echo": 0.0, "full_volume_within": 1.0, **inputs}
        self.pins = {name: ValueInput(value) for name, value in pins.items()}
        self.each_look = SceneSound.__wrapped__(scene=self.states, audio=self.audio, **self.pins)

    def drive(self, seconds: float) -> Any:
        """What is written over the next `seconds`."""
        before = len(self.audio.blocks)
        for _ in range(round(seconds / 0.005)):
            self.each_look(self.ctx)
            self.ctx.time += 5_000_000
        return numpy.concatenate(self.audio.blocks[before:], axis=1)


def test_the_node_writes_in_time_with_the_project_and_leaves_a_long_gap_out():
    sounding = ASceneSound()
    sounding.drive(0.5)
    sounding.ctx.time += 2_000_000_000
    sounding.drive(0.1)
    audio = sounding.audio
    assert not numpy.any(audio.blocks), "there is no scene to hear"
    assert 57 <= len(audio.blocks) <= 60
    since_the_first = [stamp - audio.stamps[0] for stamp in audio.stamps]
    assert since_the_first == [start * 1_000_000_000 // SAMPLE_RATE for start in audio.starts]
    assert max(numpy.diff(audio.stamps)) > 1_900_000_000


def test_the_node_follows_what_the_wire_moves_without_a_click(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    warnings: "list[str]" = []
    monkeypatch.setattr(scene_sound.log, "warning", lambda text, **_: warnings.append(text))
    a_wav(tmp_path / "tone.wav", a_tone(300))
    scene = SceneState(str(a_scene(tmp_path, a_sound("Tone", "tone.wav", "xformOp:translate = (0, 0, -2)"))))
    sounding = ASceneSound()
    sounding.states.waiting.append(scene)
    before = sounding.drive(0.5)
    assert loudness(before[0, 9600:]) == pytest.approx(loudness(before[1, 9600:]), rel=0.02)

    def seen_from(x: float) -> AddedCamera:
        return AddedCamera("Wired", placement=(1.0, 0.0, 0.0, x, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0))

    sounding.states.waiting.append(SceneState(scene.source, cameras=(seen_from(0.0),)))
    sounding.pins["camera"].value = "/Nowhere"
    added = sounding.drive(0.2)
    assert warnings == [
        "Scene Sound finds no camera at /Nowhere, so it listens from /Shot. "
        "To fix: set `camera` to a camera of the scene, or empty it for the first"
    ]
    bends = before.max() * (2 * math.pi * 300 / SAMPLE_RATE) ** 2
    assert numpy.abs(numpy.diff(numpy.concatenate([before[0, 9600:], added[0]]), 2)).max() < 3 * bends


def test_the_node_falls_silent_as_an_edit_hides_what_sounds(tmp_path: Path):
    a_wav(tmp_path / "tone.wav", a_tone(300))
    source = str(a_scene(tmp_path, a_sound("Tone", "tone.wav", "xformOp:translate = (0, 0, -2)")))
    sounding = ASceneSound()
    sounding.states.waiting.append(SceneState(source))
    heard = sounding.drive(0.5)
    hidden = '#usda 1.0\nover "Tone" {\n token visibility = "invisible"\n}\n'

    sounding.states.waiting.append(SceneState(source, hidden))
    sounding.drive(1.5)
    after = sounding.drive(0.2)

    assert (loudness(after) < 0.01 * loudness(heard)).all()


def test_the_node_hears_from_a_camera_a_wire_moves(tmp_path: Path):
    a_wav(tmp_path / "tone.wav", a_tone(300))
    source = str(a_scene(tmp_path, a_sound("Tone", "tone.wav", "xformOp:translate = (0, 0, -2)")))

    def state(x: float) -> SceneState:
        placed = (1.0, 0.0, 0.0, x, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0)
        return SceneState(source, cameras=(AddedCamera("Wired", placement=placed),))

    stage = scene_sound.OpenedStage(state(0.0))
    stage.follow(state(0.0))
    sounding = ASceneSound(camera=stage.prims_of_the_nodes[0]["path"])
    sounding.states.waiting.append(state(0.0))
    sounding.drive(0.3)
    moved = []
    for step in range(60):
        sounding.states.waiting.append(state(-step / 30))
        moved.append(sounding.drive(0.015))
    after = sounding.drive(0.3)
    assert loudness(after[1, 4800:]) > 1.15 * loudness(after[0, 4800:]), "the tone is now to the right"
    heard = numpy.concatenate([*moved, after], axis=1)
    assert numpy.abs(numpy.diff(heard[0], 2)).max() < 3 * heard.max() * (2 * math.pi * 300 / SAMPLE_RATE) ** 2


def test_the_node_plays_on_time_with_the_scenes_animation(tmp_path: Path):
    a_wav(tmp_path / "tone.wav", a_tone(500, 0.5))
    once = a_sound("Tone", "tone.wav", mode="onceFromStart", more="uniform timecode startTime = 10")
    source = str(a_scene(tmp_path, once))
    sounding, heard = ASceneSound(), []
    for frame in range(100):
        sounding.states.waiting.append(SceneState(source, animated_at=0.5 + frame / 50))
        heard.append(sounding.drive(0.02))
    samples = numpy.concatenate(heard, axis=1)[0]
    begins = numpy.flatnonzero(numpy.abs(samples) > 0.01)[0] / SAMPLE_RATE
    assert begins == pytest.approx(0.5, abs=0.03)
    paused = sounding.drive(0.5)
    assert not numpy.any(paused[:, -4800:])
