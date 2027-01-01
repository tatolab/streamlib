# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Walks captured from someone who walked them, put on people whose joints lie elsewhere: a few steps
out of each recording that end as they begin, so that they repeat."""

from __future__ import annotations

from pathlib import Path

import numpy as np

#: How many of a recording's 60 frames a second one kept pose stands for.
EVERY = 2
#: The joints of a recording that move each joint of a person, and whether the joint is turned from the way
#: its own bone lies at rest to the way the recording's does: a limb is, a trunk and a foot keep their stance.
FOLLOWS = {
    "hips": ("Hips", None), "spine1": ("Chest", None), "spine2": ("Chest2", None), "spine3": ("Chest4", None), "neck": ("Neck", None), "head": ("Head", None),
    "shoulder": ("Collar", None), "arm": ("Shoulder", "Elbow"), "forearm": ("Elbow", "Wrist"),
    "leg": ("Hip", "Knee"), "knee": ("Knee", "Ankle"), "foot": ("Ankle", None), "toes": ("Toe", None),
}  # fmt: skip
#: How many degrees an elbow bends and straightens by in a walk, about, at most. One recording of someone in a hurry
#: throws the forearms about by more than a hundred twice a second, which on a person in a street looks broken.
ELBOW_BENDS = 40.0
#: How many degrees a foot that stands points outward from the way its walk goes: the least and the most.
TOES_OUT = (3.0, 12.0)


def _turned(axis, degrees):
    a = np.radians(degrees)
    c, s, one, none = np.cos(a), np.sin(a), np.ones_like(a), np.zeros_like(a)
    rows = {
        "X": ((one, none, none), (none, c, -s), (none, s, c)),
        "Y": ((c, none, s), (none, one, none), (-s, none, c)),
        "Z": ((c, -s, none), (s, c, none), (none, none, one)),
    }[axis]
    return np.stack([np.stack(row, -1) for row in rows], -2)


class Recording:
    """A BVH file: where each joint is and how it is turned at each frame, in meters, facing -Z."""

    def __init__(self, path: Path):
        words, self.names, self.above, self.offsets, channels = path.read_text().split(), [], [], [], []
        held, at = [], 0
        while words[at] != "MOTION":
            word = words[at]
            if word in ("ROOT", "JOINT"):
                self.names.append(words[at + 1])
                self.above.append(held[-1] if held else -1)
            elif word == "End":
                self.names.append(self.names[held[-1]] + "End")
                self.above.append(held[-1])
                channels.append([])
            elif word == "{":
                held.append(len(self.names) - 1)
            elif word == "}":
                held.pop()
            elif word == "OFFSET":
                self.offsets.append([float(w) for w in words[at + 1 : at + 4]])
            elif word == "CHANNELS":
                count = int(words[at + 1])
                channels.append(words[at + 2 : at + 2 + count])
            at += 1
        self.offsets = np.array(self.offsets) / 100
        frames = int(words[at + 2])
        values = np.array(words[at + 6 :], "f8").reshape(frames, -1)
        self.places, self.turns = np.zeros((frames, len(self.names), 3)), np.zeros((frames, len(self.names), 3, 3))
        column = 0
        for j, own in enumerate(channels):
            offset, by = np.broadcast_to(self.offsets[j], (frames, 3)).copy(), np.broadcast_to(np.eye(3), (frames, 3, 3))
            for channel in own:
                value = values[:, column]
                column += 1
                if channel.endswith("position"):
                    offset[:, "XYZ".index(channel[0])] = value / 100
                else:
                    by = by @ _turned(channel[0], value)
            up = self.above[j]
            if up < 0:
                self.places[:, j], self.turns[:, j] = offset, by
            else:
                self.places[:, j] = self.places[:, up] + np.einsum("nij,nj->ni", self.turns[:, up], offset)
                self.turns[:, j] = self.turns[:, up] @ by
        # Recorded facing Z, and the street's people face -Z.
        about = np.diag([-1.0, 1.0, -1.0])
        self.offsets, self.places, self.turns = self.offsets @ about, self.places @ about, about @ self.turns @ about

    def of(self, joint, side):
        return self.names.index(joint if joint in self.names else {"l": "Left", "r": "Right"}[side] + joint)

    def lies(self, joint, after, side):
        """The way from `joint` to `after` at rest."""
        return self.offsets[self.of(after, side)]


def _upright(turns):
    """The rotations nearest `turns`, which were mixed."""
    x = turns[..., 0] / np.linalg.norm(turns[..., 0], axis=-1, keepdims=True)
    y = turns[..., 1] - x * (x * turns[..., 1]).sum(-1, keepdims=True)
    y /= np.linalg.norm(y, axis=-1, keepdims=True)
    return np.stack([x, y, np.cross(x, y)], -1)


def _running_mean(values, over):
    padded = np.concatenate([values[:1].repeat(over, 0), values, values[-1:].repeat(over, 0)])
    sums = np.concatenate([np.zeros((1, *values.shape[1:])), np.cumsum(padded, 0)])
    return (sums[2 * over + 1 :] - sums[: -2 * over - 1])[: len(values)] / (2 * over + 1)


class Walk:
    """The straightest few seconds of `recording` whose end looks like their beginning."""

    def __init__(self, recording: Recording, least=2.0, most=5.5, first=400, last=None, blended=14):
        r = recording
        hips = r.places[:, 0]
        steady = _running_mean(np.gradient(hips, axis=0) * 60, 36)
        heading = np.unwrap(np.arctan2(-steady[:, 0], -steady[:, 2]))
        speed = np.hypot(steady[:, 0], steady[:, 2])
        about = _turned("Y", np.degrees(-heading))
        # What a pose looks like whichever way the walk goes, and how it is changing.
        looks = np.einsum("nij,nkj->nki", about, r.places - hips[:, None])[:, 1:]
        looks = np.concatenate([looks, hips[:, None, 1:2].repeat(3, 2)], 1)
        looks = np.concatenate([looks, 8 * np.gradient(looks, axis=0)], 1).reshape(len(hips), -1)
        best = (np.inf, 0, 0)
        for start in range(first, min(last or len(hips), len(hips)) - int(60 * most) - 30, 3):
            ends = np.arange(start + int(60 * least), start + int(60 * most))
            off = np.linalg.norm(looks[ends] - looks[start], axis=1)
            for end in ends[np.argsort(off)[:6]]:
                bent = np.ptp(heading[start:end])
                uneven = np.ptp(speed[start:end]) / max(speed[start:end].mean(), 0.1)
                cost = off[end - ends[0]] + 1.6 * bent + 0.8 * uneven - 0.05 * (end - start) / 60
                if speed[start:end].mean() > 0.4 and cost < best[0]:
                    best = (cost, start, end)
        self.cost, start, end = best
        going = hips[end] - hips[start]
        back = _turned("Y", np.degrees(-np.arctan2(-going[0], -going[2])))
        self.seconds = (end - start) / 60
        self.speed = float(np.hypot(going[0], going[2])) / self.seconds
        share = np.linspace(0, 1, blended + 2)[1:-1, None, None, None]
        turns = back @ r.turns[start:end]
        turns[-blended:] = _upright((1 - share) * turns[-blended:] + share * (back @ r.turns[start - blended : start]))
        along = np.arange(-blended, end - start)[:, None] / 60 * np.array([0, 0, -self.speed])
        hips = (hips[start - blended : end] - hips[start] * [1, 0, 1]) @ back.T - along
        before, hips = hips[:blended], hips[blended:]
        hips[-blended:] += share[:, :, 0, 0] * (before - hips[-blended:])
        self.turns, self.hips = turns[::EVERY], hips[::EVERY] - hips.mean(0) * [1, 0, 1]
        self.recording = r


def _between(a, b):
    """The least turn that takes each of `a` to the same of `b`."""
    a, b = (v / np.linalg.norm(v, axis=-1, keepdims=True) for v in np.broadcast_arrays(a, b))
    axis, c = np.cross(a, b), (a * b).sum(-1)[..., None, None]
    none = np.zeros(axis.shape[:-1])
    k = np.stack([np.stack([none, -axis[..., 2], axis[..., 1]], -1), np.stack([axis[..., 2], none, -axis[..., 0]], -1), np.stack([-axis[..., 1], axis[..., 0], none], -1)], -2)
    return np.eye(3) + k + k @ k / (1 + np.maximum(c, -0.9999))


def _calmer(forearm, arm, lies, arm_lies):
    """The turns of a `forearm`, which lies along `lies` at rest and the `arm` along `arm_lies`, kept nearer the
    middle of how the walk holds it beside the arm where the elbow bends by more than it may."""
    ways = [turns @ (way / np.linalg.norm(way)) for turns, way in ((forearm, lies), (arm, arm_lies))]
    bends = np.ptp(np.degrees(np.arccos(np.clip((ways[0] * ways[1]).sum(-1), -1, 1))))
    if bends <= ELBOW_BENDS:
        return forearm
    beside = np.swapaxes(arm, -1, -2) @ forearm
    middle = _upright(beside.mean(0))
    return arm @ _upright(middle + ELBOW_BENDS / bends * (beside - middle))


def _pointing_ahead(foot, lies):
    """The turn about the vertical that has a `foot`, whose toes lie along `lies` of it at rest, point no further
    outward or inward than feet do while it stands, which is while it is flat. Its walk goes along -Z."""
    flat = foot[:, 1, 1] >= np.quantile(foot[:, 1, 1], 0.6)
    way = (foot[flat] @ (lies / np.linalg.norm(lies))).mean(0)
    outward = np.sign(lies[0])
    out = np.degrees(np.arctan2(way[0] * outward, -way[2]))
    return _turned("Y", (out - np.clip(out, *TOES_OUT)) * outward)


def walked(walk: Walk, joints: dict, parents: dict, held=None):
    """How each joint of a person is turned from rest and where it is, at each pose of `walk`, and how large
    they are beside whoever walked it. The hand on the side `held` holds an umbrella: it goes with the
    shoulders in place of the walk's own arm."""
    r = walk.recording
    turns, places, ahead = {}, {}, {}
    length = lambda of, *names: sum(np.linalg.norm(np.subtract(of(a), of(b))) for a, b in zip(names, names[1:]))
    mine = length(joints.get, "l leg", "l knee", "l foot")
    size = mine / sum(np.linalg.norm(r.lies(a, b, "l")) for a, b in (("Hip", "Knee"), ("Knee", "Ankle")))
    stood = -(r.lies("Hips", "Hip", "l") + r.lies("Hip", "Knee", "l") + r.lies("Knee", "Ankle", "l") + r.lies("Ankle", "Toe", "l") + r.lies("Toe", "ToeEnd", "l"))[1]
    for joint in joints:
        side, _, plain = joint.rpartition(" ")
        up = parents.get(joint)
        if plain in FOLLOWS:
            source, after = FOLLOWS[plain]
            turn = walk.turns[:, r.of(source, side)]
            if after:
                end = {"arm": "forearm", "forearm": "hand", "leg": "knee", "knee": "foot"}[plain]
                turn = turn @ _between(joints[f"{side} {end}"] - joints[joint], r.lies(source, after, side))
            if plain == "forearm":
                turn = _calmer(turn, turns[up], joints[f"{side} hand"] - joints[joint], joints[joint] - joints[up])
            if plain == "foot":
                ahead[side] = _pointing_ahead(turn, joints[f"{side} toes"] - joints[joint])
            if plain in ("foot", "toes"):
                turn = ahead[side] @ turn
        else:
            turn = turns[up]
        turns[joint] = turn
        if up is None:
            places[joint] = joints[joint] + (walk.hips - [0, stood, 0]) * size
        else:
            places[joint] = places[up] + turns[up] @ (joints[joint] - joints[up])
    if held is not None:
        arm, forearm, hand = (f"{held} {j}" for j in ("arm", "forearm", "hand"))
        to = joints[hand] + (places[arm] - joints[arm]) * [0.8, 1.0, 1.0]
        a, first, second = places[arm], np.linalg.norm(joints[forearm] - joints[arm]), np.linalg.norm(joints[hand] - joints[forearm])
        way = to - a
        far = np.minimum(np.linalg.norm(way, axis=1, keepdims=True), 0.998 * (first + second))
        way /= np.linalg.norm(way, axis=1, keepdims=True)
        bent = np.broadcast_to(joints[forearm] - joints[arm], way.shape)
        bent = bent - way * (bent * way).sum(1, keepdims=True)
        bent /= np.linalg.norm(bent, axis=1, keepdims=True)
        along = (first**2 - second**2 + far**2) / (2 * far)
        elbow = a + way * along + bent * np.sqrt(np.maximum(first**2 - along**2, 0))
        turns[arm] = _between(joints[forearm] - joints[arm], elbow - a)
        places[forearm] = elbow
        places[hand] = a + way * far
        turns[forearm] = _between(joints[hand] - joints[forearm], places[hand] - elbow)
        turns[hand] = np.broadcast_to(np.eye(3), turns[arm].shape)
    return turns, places, size
