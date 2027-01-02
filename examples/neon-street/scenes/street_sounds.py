# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What the street sounds like: each thing in it a track of its own, made from the sounds `CREDITS.md` names and
from tones made here, and placed where it is as a USD `SpatialAudio`. What moves is as long as the shot and follows
it: the engine how fast the motorbike goes, each step the foot that lands."""

from __future__ import annotations

import math
import subprocess
from pathlib import Path

import numpy as np
import street_ride as ride
import street_weight as weight
from pxr import Gf, Sdf, UsdGeom, UsdMedia
from street_figures import DRIVES, SPRUNG, paced

RATE = 48_000
SECONDS = ride.SECONDS
LONG = round(SECONDS * RATE)
TIMES = np.arange(LONG) / RATE
OUT = Path(__file__).parent / "sounds"

#: What each person walks in.
SHOES = {"hooded": "boots", "masked": "boots", "runner": "sneakers", "suited": "shoes", "plain": "sneakers"}


# --------------------------------------------------------------------------- shaping


def decibels(level):
    return 10 ** (level / 20)


def filtered(x, low=0.0, high=1e9, steep=4):
    """`x` between `low` and `high` hertz."""
    spectrum = np.fft.rfft(x, axis=-1)
    f = np.fft.rfftfreq(x.shape[-1], 1 / RATE)
    keeps = 1 / np.sqrt(1 + (f / high) ** (2 * steep))
    if low:
        keeps *= 1 / np.sqrt(1 + (low / np.maximum(f, 1e-3)) ** (2 * steep))
    return np.fft.irfft(spectrum * keeps, x.shape[-1], axis=-1)


def loudness(x):
    """How loud `x` is where it sounds, in decibels, as an ear weighs it: low tones little."""
    heard = np.atleast_2d(filtered(x, 180, 12_000, 1))
    each = heard[:, : heard.shape[1] // 2400 * 2400].reshape(len(heard), -1, 2400)
    power = (each**2).mean(-1).sum(0)
    return 10 * math.log10(power[power > power.max() * 0.03].mean() + 1e-12)


def round_and_round(x, start=0.0, blend=0.3):
    """`x` over and over for as long as the shot is, from `start` seconds in, its ends laid over each other."""
    n = round(blend * RATE)
    fade = np.sin(np.linspace(0, math.pi / 2, n))
    laid = x[..., n:].copy()
    laid[..., -n:] = laid[..., -n:] * fade[::-1] + x[..., :n] * fade
    times = math.ceil(LONG / laid.shape[-1]) + 2
    whole = np.concatenate([laid] * times, -1)
    first = round(start * RATE) % laid.shape[-1]
    out = whole[..., first : first + LONG].copy()
    after = whole[..., first + LONG : first + LONG + n]
    # The shot starts over too.
    out[..., :n] = out[..., :n] * fade + after * fade[::-1]
    return out


def at_its_pace(x, pace):
    """The loop `x` played `pace` times as fast at each sample."""
    n = round(0.05 * RATE)
    fade = np.linspace(0, 1, n)
    loop = x[n:].copy()
    loop[-n:] = loop[-n:] * (1 - fade) + x[:n] * fade
    where = np.cumsum(pace) % len(loop)
    return np.interp(where, np.arange(len(loop) + 1), np.append(loop, loop[0]))


def eased_over(keys):
    """The value of `keys`, rows of a second and a value, through the shot."""
    return np.interp(TIMES, *np.transpose(keys))


def put(out, x, second, gain=1.0):
    """`x` laid into `out` from `second`, past the end of the shot round into its start."""
    first = round(second * RATE)
    where = (first + np.arange(len(x))) % len(out)
    out[where] += x * gain


def looped(x, a, b, blend=0.3):
    """`x` from `a` to `b` seconds, its end laid over what comes before it, so it goes round."""
    n = round(blend * RATE)
    fade = np.sin(np.linspace(0, math.pi / 2, n))
    loop = x[round(a * RATE) : round(b * RATE)].copy()
    loop[-n:] = loop[-n:] * fade[::-1] + x[round(a * RATE) - n : round(a * RATE)] * fade
    return loop


def cut(x, a, b, fade=0.01):
    piece = x[round(a * RATE) : round(b * RATE)].copy()
    n = round(fade * RATE)
    piece[:n] *= np.linspace(0, 1, n)
    piece[-n:] *= np.linspace(1, 0, n)
    return piece


def hits(x, apart=0.35, before=0.012, long=0.42):
    """Each separate knock in `x`, as loud as each other."""
    heard = filtered(x, 150, 9000)
    level = np.sqrt(np.convolve(heard**2, np.ones(240) / 240, "same"))
    found, order = [], np.argsort(-level[::48]) * 48
    for i in order:
        if level[i] < 0.2 * level.max():
            break
        if all(abs(i - j) > apart * RATE for j in found) and before * RATE * 6 < i < len(x) - long * RATE:
            found.append(int(i))
    cuts = []
    for i in sorted(found):
        # From where it begins, not from where it is loudest.
        near = level[max(i - 4000, 0) : i + 1]
        begins = max(i - 4000, 0) + int(np.argmax(near > 0.12 * level[i]))
        piece = cut(x, begins / RATE - before, begins / RATE + long, 0.006)
        piece *= np.exp(-np.maximum(np.arange(len(piece)) / RATE - 0.2, 0) * 14)
        cuts.append(piece / np.sqrt((filtered(piece, 150, 9000) ** 2).max()) * 0.5)
    return cuts


def noise(rng, low, high, n=LONG):
    x = filtered(rng.standard_normal(n), low, high, 2)
    return x / x.std()


# --------------------------------------------------------------------------- the tracks


class Sounds:
    """The street's tracks: each written once, and placed as often as it is heard."""

    def __init__(self, street, takes: Path):
        self.street, self.takes, self.made = street, takes, {}
        self.rng = np.random.default_rng(2077)
        OUT.mkdir(exist_ok=True)
        for old in OUT.glob("*.mp3"):
            old.unlink()

    def take(self, name, channels=1):
        """One of the downloaded sounds, as 48 kHz samples."""
        run = ["ffmpeg", "-v", "error", "-i", str(self.takes / f"{name}.mp3"), "-ac", str(channels), "-ar", str(RATE), "-f", "f32le", "-"]
        x = np.frombuffer(subprocess.run(run, capture_output=True, check=True).stdout, "f4").reshape(-1, channels).T.astype("f8")
        return x[0] if channels == 1 else x

    def track(self, name, x, kbps=64):
        """Writes `x` as the track `name`, just below clipping."""
        x = np.atleast_2d(x)
        # A drop or a heel that stands far out of the rest is bent down to six times how loud the track is.
        power = np.sort((x**2).reshape(-1))
        most = 6 * math.sqrt(power[-len(power) // 4 :].mean())
        x = most * np.tanh(x / most)
        x = x / np.abs(x).max() * 0.89
        self.made[name] = loudness(x)
        run = ["ffmpeg", "-v", "error", "-y", "-f", "f32le", "-ar", str(RATE), "-ac", str(len(x)), "-i", "-", "-c:a", "libmp3lame", "-b:a", f"{kbps}k", str(OUT / f"{name}.mp3")]
        subprocess.run(run, input=x.T.astype("f4").tobytes(), check=True)

    def place(self, name, level, at=(0.0, 0.0, 0.0), on=None, within=1.0, offset=0.0, heard_everywhere=False, in_the_film=True):
        """The track `name` at `at`, on the moving thing `on` where given, `level` decibels loud up to `within` meters
        from it. `offset` starts it that many seconds in, so two of one track do not sound as one. One not `in_the_film` is silent until a World plays it."""
        under = "/Street/Sounds" if on is None else f"/Street/Moving/{on}/Sounds"
        UsdGeom.Scope.Define(self.street.stage, under)
        path, i = f"{under}/{name}", 1
        while self.street.stage.GetPrimAtPath(path):
            path, i = f"{under}/{name}_{i}", i + 1
        it = UsdMedia.SpatialAudio.Define(self.street.stage, path)
        it.CreateFilePathAttr(Sdf.AssetPath(f"./sounds/{name}.mp3"))
        it.CreateAuralModeAttr("nonSpatial" if heard_everywhere else "spatial")
        it.CreatePlaybackModeAttr("loopFromStage")
        it.CreateGainAttr(round(decibels(level - self.made[name]), 4) if in_the_film else 0.0)
        if offset:
            it.CreateMediaOffsetAttr(offset)
        if not heard_everywhere:
            it.AddTranslateOp().Set(Gf.Vec3d(*map(float, at)))
            it.GetPrim().CreateAttribute("tatolab:audio:fullVolumeWithin", Sdf.ValueTypeNames.Float, True).Set(within)


def motorbike(sounds: Sounds, hollows):
    """An engine in six layers, its tires, what they splash through, its fork, and who rides it."""
    rng = sounds.rng
    pace = np.interp(TIMES, ride._TIMES, ride._PACES)
    gains = np.gradient(pace, 1 / RATE)
    # While it idles and creeps it turns over as fast as it goes, and is blipped as a gear goes down. Each time it pulls
    # away it is heard through two of its gears, and crackles as the throttle closes.
    blip = lambda at, high, long: high * np.where(TIMES > at, np.minimum((TIMES - at) / 0.09, 1) * np.exp(-np.maximum(TIMES - at - 0.09, 0) / long), 0)
    turns = 0.92 + 0.22 * (pace - 0.7) + 0.35 * np.clip(gains, 0, 1) + sum(blip(*each) for each in ((2.1, 0.75, 0.24), (2.75, 0.6, 0.22), (5.7, 0.8, 0.2), (6.2, 0.95, 0.3), (14.1, 0.8, 0.25), (15.9, 0.7, 0.25))) + 0.012 * noise(rng, 0.2, 2.0)
    load = np.clip(0.35 + 0.9 * np.clip(gains, 0, 1) + 0.16 * (pace - 0.7) + (turns - 1) * 0.9, 0.2, 1.6)
    idle = cut(sounds.take("bike_low"), 3.4, 7.1)
    idle /= idle.std()
    away = filtered(sounds.take("bike_away"), 30)
    away /= away[2 * RATE : 4 * RATE].std()
    pulls, held = np.zeros(LONG), np.zeros(LONG)
    for second, higher in ((6.9, 1.0), (16.4, 0.93)):
        piece = np.interp(np.arange(0, len(away) - 1, higher), np.arange(len(away)), away)
        t = np.arange(len(piece)) / RATE
        by = np.clip(t / 0.5, 0, 1) * np.clip((t[-1] - t) / 1.8, 0, 1)
        put(pulls, piece * np.sin(by * math.pi / 2), second)
        put(held, by, second)
    running = at_its_pace(idle, turns) * (0.5 + 0.6 * load) * np.cos(np.clip(held, 0, 1) * math.pi / 2) + 1.25 * pulls
    load = np.maximum(load, held)
    # Small speakers play no bass: what says engine lies between its bass and its hiss.
    exhaust = filtered(running, 35, 2600) + 1.6 * filtered(running, 170, 2600, 2)
    sounds.track("bike_exhaust", np.tanh(0.8 * exhaust), 128)
    sounds.track("bike_engine", filtered(running, 600, 9000, 2), 96)
    # The same, driven hard, only while it pulls.
    growl = np.tanh(2.6 * filtered(running, 140, 1500, 2))
    sounds.track("bike_growl", filtered(growl, 200, 4200, 2) * np.clip(load - 0.4, 0.03, 1.2) ** 1.3, 96)
    pops, out = sounds.take("bike_pops"), np.zeros(LONG)
    for second, first in ((1.95, 0.0), (12.6, 0.9), (13.5, 0.2), (22.0, 1.0)):
        put(out, filtered(cut(pops, first, first + 1.5, 0.05), 90), second, rng.uniform(0.7, 1.0))
    sounds.track("bike_pops", out, 96)
    # Its firing as pulses, felt more than heard.
    fires = np.cumsum(turns * 23.0) / RATE
    sub = sum(math.pow(0.6, k) * np.sin(2 * np.pi * (k + 1) * fires + k) for k in range(4)) * (0.75 + 0.25 * np.sin(np.pi * fires))
    sounds.track("bike_sub", sub * (0.6 + 0.4 * load))
    # The whine of its gears goes with its wheels.
    whine = np.cumsum(260 + 190 * pace) / RATE
    teeth = np.sin(2 * np.pi * whine) + 0.45 * np.sin(4.02 * np.pi * whine + 1) + 0.2 * np.sin(2 * np.pi * 3.01 * whine)
    sounds.track("bike_whine", teeth * (0.25 + 0.3 * pace / 2.6) * (1 + 0.12 * noise(rng, 3, 14)))
    chain = sounds.take("chain")
    sounds.track("bike_chain", filtered(at_its_pace(chain, 0.35 + 0.42 * pace), 900, 12000) * (0.3 + 0.27 * pace))
    tire = round_and_round(sounds.take("tire"), 2.0)
    hiss = filtered(tire, 500, 13000)
    sounds.track("bike_tires", hiss / hiss.std() * (0.12 + 0.34 * pace) * (1 + 0.15 * noise(rng, 0.5, 5)), 96)
    # Where it goes through what stands on the road, front wheel then rear.
    puddles, out = [cut(filtered(sounds.take("puddle_a"), 250), 0.33, 1.6, 0.03), cut(filtered(sounds.take("puddle_b"), 500), 0.48, 1.3, 0.03)], np.zeros(LONG)
    ways = np.array([ride.place(t) for t in np.arange(0, SECONDS, 0.02)])
    for i, (x, z, across, along) in enumerate(hollows):
        for wheel, ahead in enumerate((-0.74, 0.75)):
            inside = np.hypot((ways[:, 0] - x) / across, (ways[:, 1] + ahead - z) / along) < 1
            if inside.any():
                # Louder the more of it lies in its way and the faster it goes.
                second, deep = 0.02 * int(np.argmax(inside)), 0.02 * inside.sum() * ride.pace(0.02 * int(np.argmax(inside))) / along
                piece = puddles[(i + wheel) % 2]
                put(out, piece / np.abs(piece).max(), second, min(deep, 1.0) * rng.uniform(0.7, 1.0) * (0.8 if wheel else 1.0))
    sounds.track("bike_puddles", out, 96)
    knocks, out = [cut(sounds.take("fork_b"), 1.33, 1.85, 0.01), cut(sounds.take("fork_a"), 0.3, 1.1, 0.05)], np.zeros(LONG)
    for i, second in enumerate(ride.KNOCKS):
        piece = knocks[i % 2]
        put(out, piece / np.abs(piece).max(), second, rng.uniform(0.35, 1.0))
    sounds.track("bike_fork", out)
    # Leather as they turn to look, which `street_ride.LOOKS` says when.
    leather, out = sounds.take("leather"), np.zeros(LONG)
    for i, ((a, *was), (b, *now)) in enumerate(zip(ride.LOOKS[:-1], ride.LOOKS[1:])):
        turned = math.dist(was, now)
        if turned > 8:
            first = (0.2, 2.4, 4.4, 6.1)[i % 4]
            put(out, cut(leather, first, first + min(b - a, 1.4), 0.08), a, 0.4 + turned / 60)
    sounds.track("rider_leather", filtered(out, 200))
    swish = round_and_round(sounds.take("coat"), 1.0)
    sounds.track("rider_jacket", filtered(swish, 300) * (0.2 + 0.3 * pace))
    for name, level, at in (
        ("bike_exhaust", -15, (0.16, 0.42, 0.62)), ("bike_engine", -23, (0, 0.45, -0.05)), ("bike_growl", -18, (0.12, 0.5, 0.3)), ("bike_pops", -21, (0.16, 0.42, 0.66)), ("bike_sub", -33, (0, 0.35, 0.2)), ("bike_whine", -40, (-0.1, 0.4, 0.1)),
        ("bike_chain", -36, (-0.12, 0.32, 0.4)), ("bike_tires", -30, (0, 0.05, 0.0)), ("bike_puddles", -24, (0, 0.05, -0.3)), ("bike_fork", -31, (0, 0.6, -0.65)), ("rider_leather", -28, (0, 1.2, 0.15)), ("rider_jacket", -38, (0, 1.1, 0.2)),
    ):  # fmt: skip
        sounds.place(name, level, at, "Rider")


def people(sounds: Sounds, strikes: dict):
    """A step for each foot that lands, rain on each umbrella, coats, and who is on the phone."""
    rng = sounds.rng
    steps = {kind: hits(filtered(sounds.take(kind), 90)) for kind in set(SHOES.values())}
    print("steps:", {k: len(v) for k, v in steps.items()})
    for i in range(3):
        rain = sounds.take("rain_umbrella")
        sounds.track(f"umbrella_{i}", round_and_round(np.roll(rain, i * 170_000), i * 3.1, 0.2) + 0.0)
    sounds.track("coat", filtered(round_and_round(sounds.take("coat")), 250))
    for n, (name, (who, umbrella, landed)) in enumerate(strikes.items()):
        kind = SHOES[who.split("_")[0]]
        heavy = rng.uniform(0.94, 1.07)
        out, last = np.zeros(LONG), -1
        for second, side in landed:
            k = int(rng.integers(len(steps[kind])))
            last = k = (k + 1) % len(steps[kind]) if k == last else k
            piece = steps[kind][k]
            pace = heavy * rng.uniform(0.96, 1.04) * (1.02 if side else 0.98)
            put(out, np.interp(np.arange(0, len(piece) - 1, pace), np.arange(len(piece)), piece), second - 0.012, rng.uniform(0.7, 1.0))
        sounds.track(f"steps_{name.lower()}", out, 64)
        sounds.place(f"steps_{name.lower()}", {"boots": -17, "sneakers": -19, "shoes": -16}[kind], (0, 0.03, 0), name)
        if umbrella:
            sounds.place(f"umbrella_{n % 3}", -28, (0.1, 2.0, -0.1), name, offset=round(n * 1.37 % 20, 2))
        if n % 2 == 0:
            sounds.place("coat", -35, (0, 1.0, 0), name, offset=round(n * 0.83 % 20, 2))
    for name, take, who, second in (("phone_him", "phone_him", "Walker11", 6.0), ("phone_her", "phone_her", "Walker15", 11.0)):
        out = np.zeros(LONG)
        put(out, filtered(sounds.take(take), 120, 7000), second)
        sounds.track(name, out)
        sounds.place(name, -20, (0.05, 1.55, -0.12), who)
    sounds.track("crowd", round_and_round(filtered(sounds.take("crowd"), 200, 5000)))
    for i, (x, z) in enumerate(((-7.6, -14.0), (7.6, -20.0), (-7.4, -34.0), (7.4, -47.0))):
        sounds.place("crowd", -29, (x, 1.6, z), within=3.0, offset=i * 5.3)


#: The cars someone may drive, and when each stands and when it rolls steadily in the film, in seconds.
DRIVEN = {"CarAhead": ((8.3, 10.0), (3.2, 5.9)), "CarComing": ((10.1, 11.5), (2.0, 6.5))}


def driven(sounds: Sounds, name, engine, tires, fast):
    """The engine of the car `name` idling and its tires rolling, taken from its tracks in the film as loops, which
    `rules/drive.py` plays as fast and as loud as it is driven."""
    called, (stands, rolls) = name.lower(), DRIVEN[name]
    for part, loop, kbps, at in (("engine", looped(engine, *stands), 96, (0, 0.6, -1.4)), ("tires", looped(tires / (0.02 + 0.3 * fast), *rolls), 64, (0, 0.1, 0.4))):
        sounds.track(f"{called}_driven_{part}", loop, kbps)
        sounds.place(f"{called}_driven_{part}", 0, at, name, 1.5, in_the_film=False)


def vehicles(sounds: Sounds):
    rng = sounds.rng
    tires, brakes, springs = round_and_round(sounds.take("tire"), 4.4), sounds.take("brakes"), sounds.take("springs")
    # Each engine where it is held steady, and how it is pitched: the sports car's is the taxi's, turning faster.
    engines = {"sedan": (cut(sounds.take("car_held"), 0.3, 7.6), 0.78), "taxi": (cut(sounds.take("taxi_held"), 2.2, 4.9), 0.62), "sportscar": (cut(sounds.take("taxi_held"), 2.2, 4.9), 0.85)}
    squeal, thump = (piece / np.abs(piece).max() for piece in (brakes, filtered(springs, 30, 6000)))
    for name, (shape, lane, start, ahead, _) in DRIVES.items():
        pace = paced(name)
        fast, pulls = np.interp(TIMES, weight.TIMES, pace), np.interp(TIMES, weight.TIMES, np.gradient(pace, weight.STEP))
        kind, called = "taxi" if shape == "taxi" else "car", name.lower()
        # It idles where it stands, climbs as it pulls away, drops as it changes up, and is let off as it slows.
        idles, pitch = engines[shape]
        gear = 1.0 + np.clip((fast - 3.1) / 0.25, 0, 1)
        turns = pitch * (1.0 + 0.36 * fast / gear**0.7 + 0.22 * np.clip(pulls, 0, 2.5))
        loud = 0.42 + 0.09 * fast + 0.34 * np.clip(pulls, 0, 2.5) + 0.05 * np.clip(pulls, -2, 0)
        running = at_its_pace(idles / idles.std(), turns)
        running = filtered(running, 45) + 1.5 * filtered(running, 180, 3000, 2)
        engine, rolling = np.tanh(0.6 * running) * loud * (1 + 0.1 * noise(rng, 0.2, 2)), filtered(tires, 700, 12000) * (0.02 + 0.3 * fast)
        sounds.track(f"{called}_engine", engine, 96)
        sounds.track(f"{called}_tires", rolling, 48)
        # Its brakes at the end of each stop, and its springs over what is uneven.
        out, stops = np.zeros(LONG), np.flatnonzero((pace[1:] <= 0) & (pace[:-1] > 0))
        for i in stops:
            put(out, squeal, weight.TIMES[i] - float(np.argmax(np.convolve(np.abs(squeal), np.ones(4800), "same"))) / RATE - 0.3, 1.0 if kind == "taxi" else 0.35)
        gone = start + ahead * weight.summed(pace)
        for z, high, _ in weight.BUMPS:
            for end, base in ((1, SPRUNG[shape][0] / 2), (-1, SPRUNG[shape][0] / 2)):
                over = np.flatnonzero(np.diff(np.sign(gone + end * ahead * base - z)))
                if len(over):
                    put(out, thump[: 2 * RATE] * np.linspace(1, 0, 2 * RATE) ** 0.5, weight.TIMES[over[0]] - np.argmax(np.abs(thump)) / RATE, 6 * abs(high) * float(pace[over[0]]))
        sounds.track(f"{called}_body", out)
        sounds.place(f"{called}_engine", {"taxi": -14, "sedan": -17, "sportscar": -13}[shape], (0, 0.6, -1.4), name, 1.5)
        sounds.place(f"{called}_tires", -22, (0, 0.1, 0.4), name, 1.5)
        sounds.place(f"{called}_body", -22, (0, 0.3, -0.6), name, 1.5)
        if name in DRIVEN:
            driven(sounds, name, engine, rolling, fast)
    hover = round_and_round(sounds.take("hover"))
    beat = np.cumsum(41 + 1.2 * np.sin(2 * np.pi * TIMES * 2 / SECONDS)) / RATE
    sounds.track("flyer_drone", hover / hover.std() + 0.9 * np.sin(2 * np.pi * beat) + 0.9 * np.sin(2 * np.pi * (beat * 1.02)))
    # Two rotors that never quite agree, up high.
    spin = np.cumsum(610 + 25 * np.sin(2 * np.pi * TIMES * 3 / SECONDS)) / RATE
    sounds.track("flyer_whine", (np.sin(2 * np.pi * spin) + np.sin(2 * np.pi * spin * 1.009) + 0.5 * np.sin(2 * np.pi * spin * 2.51)) * (0.75 + 0.25 * np.sin(2 * np.pi * 11 * TIMES)))
    sounds.track("flyer_wash", filtered(round_and_round(sounds.take("thrust")), 60, 6000))
    for name in ("Flyer", "FlyerComing"):
        offset = 0.0 if name == "Flyer" else 9.0
        for track, level, at in (("flyer_drone", -27, (0, 0.3, 0)), ("flyer_whine", -42, (0, 0.5, -1.5)), ("flyer_wash", -29, (0, -0.4, 1.5))):
            sounds.place(track, level, at, name, 4.0, offset=offset)


def weather(sounds: Sounds):
    sounds.track("rain", round_and_round(filtered(sounds.take("rain_road", 2), 150)), 128)
    sounds.place("rain", -35, heard_everywhere=True)
    sounds.track("wind", round_and_round(sounds.take("wind", 2)), 96)
    sounds.place("wind", -44, heard_everywhere=True)
    sounds.track("city", round_and_round(sounds.take("city", 2)), 96)
    sounds.place("city", -38, heard_everywhere=True)
    sounds.track("awning_rain", round_and_round(filtered(sounds.take("rain_awning"), 200)))
    for i, (x, z) in enumerate(((-8.0, 4.0), (8.0, 0.0), (8.0, -9.0), (-8.0, -16.0), (8.0, -26.0), (-8.0, -31.0), (-8.0, -43.0))):
        sounds.place("awning_rain", -31, (x, 3.3, z), within=1.5, offset=i * 3.3)
    sounds.track("gutter", round_and_round(filtered(sounds.take("gutter"), 180)))
    for i, (x, z) in enumerate(((-5.9, 1.0), (5.9, -7.0), (-5.9, -21.5), (5.9, -30.0), (-5.9, -44.0))):
        sounds.place("gutter", -33, (x, 0.05, z), offset=i * 4.7)
    sounds.track("drips", round_and_round(filtered(sounds.take("drips"), 250)))
    for i, (x, z) in enumerate(((-2.0, -25.5), (2.6, -28.4), (-7.6, -7.0), (7.7, -21.0))):
        sounds.place("drips", -28, (x, 0.05, z), offset=i * 2.9)


def neon(sounds: Sounds, cycles, seed):
    """A tube's hum: its transformer's tone, the buzz of its gas and a little of its own unsteadiness."""
    rng = np.random.default_rng(seed)
    phase = 2 * np.pi * (cycles * TIMES + 0.02 * np.cumsum(noise(rng, 0.1, 1.5)) / RATE)
    hum = sum(a * np.sin(k * phase + rng.uniform(0, 6)) for k, a in ((1, 0.8), (2, 1.0), (3, 0.35), (4, 0.5), (6, 0.35), (8, 0.3), (12, 0.2), (17, 0.12)))
    gas = noise(rng, 2500, 9000) * np.maximum(np.sin(phase), 0) ** 6 * 0.55
    return (hum + gas) * (1 + 0.08 * noise(rng, 0.5, 6))


def signs(sounds: Sounds):
    rng = sounds.rng
    sounds.track("neon_low", neon(sounds, 100, 1))
    sounds.track("neon_high", neon(sounds, 120, 2))
    for i, (side, y, z) in enumerate(((-1, 4.0, 1.2), (1, 3.95, 5.5), (1, 9.0, -11.0), (-1, 5.1, -14.6), (1, 3.95, -14.6), (-1, 8.2, -19.5), (1, 5.4, -17.0), (1, 9.6, -22.5), (1, 5.6, -27.4), (-1, 4.9, -29.0), (-1, 7.6, -32.5), (-1, 4.0, -40.0), (0, 7.3, -25.3))):
        sounds.place(("neon_low", "neon_high")[i % 2], -34, (side * 7.9, y, z), within=1.5, offset=i * 1.7)
    # The sign that fails arcs in bursts.
    bursts, out = [cut(sounds.take("spark_a"), 0.28, 2.8, 0.002), cut(sounds.take("spark_b"), 0.42, 3.0, 0.002)], np.zeros(LONG)
    second = 0.6
    while second < SECONDS - 1:
        for _ in range(int(rng.integers(1, 5))):
            first, long = rng.uniform(0, 1.8), rng.uniform(0.02, 0.16)
            piece = cut(filtered(bursts[int(rng.integers(2))], 500), first, first + long, 0.003)
            put(out, piece / np.abs(piece).max(), second, rng.uniform(0.25, 1.0))
            second += rng.uniform(0.03, 0.2)
        second += rng.uniform(0.5, 2.6)
    sounds.track("failing_sign", out)
    sounds.place("failing_sign", -12, (-7.6, 9.4, -7.0), within=2.0)
    chime, out = sounds.take("chime"), np.zeros(LONG)
    for second in (2.2, 14.8):
        put(out, chime, second)
    # A screen's own small sounds between them.
    for second in np.sort(rng.uniform(0, SECONDS, 34)):
        n = np.arange(round(rng.uniform(0.03, 0.12) * RATE)) / RATE
        tone = rng.choice([880, 1175, 1320, 1760, 2349])
        put(out, np.sin(2 * np.pi * tone * n * (1 + rng.uniform(-0.3, 0.5) * n)) * np.exp(-n * 34) * np.minimum(n * 400, 1), second, 0.1)
    sounds.track("screens", filtered(out, 250, 6500))
    sounds.place("screens", -21, (-8.0, 7.0, -3.4), within=3.0)
    sounds.place("screens", -23, (0.0, 14.0, -72.0), within=12.0, offset=6.0)
    # The crossing chirps while people cross, one side answering the other.
    out = np.zeros(LONG)
    for i, second in enumerate(np.arange(0.2, 7.2, 0.62)):
        n = np.arange(round(0.17 * RATE)) / RATE
        sweep = np.cumsum((2050 if i % 2 else 2700) - 5200 * n) / RATE
        put(out, np.sin(2 * np.pi * sweep) * np.sin(np.pi * n / 0.17) ** 0.7, second)
    sounds.track("crossing", out)
    sounds.place("crossing", -25, (6.3, 2.6, -8.0), within=1.5)
    sounds.place("crossing", -25, (-6.3, 2.6, -11.6), within=1.5, offset=0.31)


def places(sounds: Sounds):
    """The shops, the machines on the walls and what stands about."""
    kitchen = round_and_round(sounds.take("kitchen"))
    sounds.track("kitchen", filtered(kitchen, 150, 7000))
    sounds.place("kitchen", -21, (-8.7, 1.5, 1.2), within=1.5)
    sounds.place("kitchen", -21, (-8.7, 1.5, -40.0), within=1.5, offset=11.0)
    # Through the wall: its bass and little else, and more of it from the door.
    music = sounds.take("karaoke")
    sounds.track("karaoke", round_and_round(filtered(music, 45, 420, 2) + 0.1 * filtered(music, 420, 5000, 2), blend=1.3), 96)
    sounds.place("karaoke", -19, (-8.9, 1.6, -10.1), within=2.0)
    sounds.track("aircon", round_and_round(filtered(sounds.take("aircon"), 60)))
    for i, (x, y, z) in enumerate(((-8.6, 4.6, -3.0), (8.6, 4.4, -13.0), (-8.6, 4.5, -24.0), (8.6, 4.6, -36.0))):
        sounds.place("aircon", -28, (x, y, z), offset=i * 5.9)
    sounds.track("vending", round_and_round(cut(sounds.take("vending"), 0.0, 6.1)))
    for i, (x, z) in enumerate(((-8.18, 6.0), (8.18, -5.0), (-8.18, -17.5), (8.18, -27.8))):
        sounds.place("vending", -32, (x, 0.9, z), offset=i * 4.1)
    steam = filtered(round_and_round(sounds.take("steam")), 300)
    sounds.track("steam", steam * (1 + 0.25 * noise(sounds.rng, 0.15, 1.2)))
    for i, (x, z) in enumerate(((-2.9, -3.2), (3.4, -15.0), (-1.2, -24.0), (2.3, -37.0))):
        sounds.place("steam", -26, (x, 0.1, z), offset=i * 6.1)
    sounds.track("lanterns", round_and_round(filtered(sounds.take("lanterns"), 250)))
    sounds.place("lanterns", -27, (7.7, 3.2, -0.6), within=1.5)
    sounds.place("lanterns", -27, (-7.9, 3.2, -14.3), within=1.5, offset=5.0)
    out = np.zeros(LONG)
    for second in (3.8, 12.2, 19.0):
        put(out, cut(filtered(sounds.take("shutter"), 180), 1.0, 4.3, 0.4), second)
    sounds.track("shutter", out)
    sounds.place("shutter", -25, (8.8, 1.5, -18.5), within=1.5)
    sounds.place("shutter", -25, (-8.8, 1.5, -27.0), within=1.5, offset=4.4)
    paper = filtered(sounds.take("paper"), 400)
    for i in range(3):
        out = np.zeros(LONG)
        for second in np.arange(0.5 + i, SECONDS - 1, 4.1 + 0.7 * i):
            first = sounds.rng.uniform(0, 4.4)
            put(out, cut(paper, first, first + 1.2, 0.12), second)
        sounds.track(f"paper_{i}", out, 64)
    for i in range(9):
        sounds.place(f"paper_{i % 3}", -30, (0, 0, 0), f"Blown{i}", offset=round(i * 1.9, 2))


def far_away(sounds: Sounds):
    """What the rest of the city does, once each time round."""
    once = lambda x, second: (out := np.zeros(LONG), put(out, x, second))[0]
    sounds.track("siren", once(cut(filtered(sounds.take("siren"), 300, 3000), 0, 12, 1.5), 14.5))
    sounds.place("siren", -38, (70, 12, -140), within=120)
    sounds.track("thunder", once(cut(sounds.take("thunder"), 0, 9, 0.6), 17.0))
    sounds.place("thunder", -31, (-150, 120, -260), within=300)
    sounds.track("train", once(cut(filtered(sounds.take("train"), 60, 2500), 0, 14, 2.0), 3.0))
    sounds.place("train", -35, (-60, 14, -60), within=70)
    sounds.track("dog", once(cut(filtered(sounds.take("dog"), 200), 0, 4, 0.02), 21.0))
    sounds.place("dog", -36, (-45, 1, -30), within=45)
    # Out of a horn on the footbridge: no low tones, driven too hard, and late from the wall across.
    said = filtered(sounds.take("announcement"), 420, 3600)
    said = np.tanh(said / np.abs(said).max() * 3)
    late = np.concatenate([said, np.zeros(RATE)])
    for after, share in ((0.11, 0.4), (0.23, 0.25), (0.41, 0.14)):
        late[round(after * RATE) :] += share * np.concatenate([said, np.zeros(RATE)])[: len(late) - round(after * RATE)]
    sounds.track("announcement", once(late, 9.6))
    sounds.place("announcement", -22, (0.0, 6.4, -25.3), within=4.0)


def sound(street, takes: Path, strikes: dict, hollows):
    """Every track of the street, from the sounds in `takes`, with the seconds each foot of `strikes` lands at and
    the road's `hollows`, which rain stands in."""
    sounds = Sounds(street, takes)
    motorbike(sounds, hollows)
    for group in (vehicles, weather, signs, places, far_away):
        group(sounds)
    people(sounds, strikes)
    print(len(sounds.made), "tracks,", sum(p.stat().st_size for p in OUT.glob("*.mp3")) // 1024, "KB")
