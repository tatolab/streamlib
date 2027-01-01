# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Feet that stand where they are put: a recording's steps are walked by someone with other legs, along another way and
up a curb, so each foot is held to the ground from when it lands until it lifts, and the legs and hips reach for it."""

from __future__ import annotations

import numpy as np
from street_parts import CURB, CURB_HEIGHT
from street_walks import _between

#: How far a sole presses into the ground: it is soft, and so is the ground's own roughness, in meters.
PRESSED = 0.003
#: A foot that goes slower than this share of its walk stands.
SLOW = 0.6


def _smooth(x, over):
    by = np.hanning(2 * over + 3)[1:-1]
    return np.convolve(np.pad(x, over, "edge"), by / by.sum(), "valid")


def _most_near(x, over):
    return np.max(np.lib.stride_tricks.sliding_window_view(np.pad(x, over, "edge"), 2 * over + 1), 1)


def _runs(on, least, gap):
    """The first and last frame of each run of `on`, over gaps this short, that is at least this long."""
    on = on.copy()
    edges = np.flatnonzero(np.diff(on.astype(int)))
    for a, b in zip(edges, edges[1:]):
        if not on[a + 1] and b - a <= gap:
            on[a + 1 : b + 1] = True
    edges = np.flatnonzero(np.diff(np.concatenate([[0], on.astype(int), [0]])))
    return [(a, b - 1) for a, b in zip(edges[::2], edges[1::2]) if b - a >= least]


def _across(d, stands):
    """`d`, known at the frames of `stands`, eased from the end of each to the start of the next."""
    out = d.copy()
    out[: stands[0][0]], out[stands[-1][1] :] = d[stands[0][0]], d[stands[-1][1]]
    for (_, a), (b, _) in zip(stands, stands[1:]):
        s = np.linspace(0, 1, b - a + 1)
        s = s * s * (3 - 2 * s)
        out[a : b + 1] = d[a] + (d[b] - d[a]) * (s[:, None] if d.ndim > 1 else s)
    return out


def ground(x):
    return np.where(np.abs(x) > CURB, CURB_HEIGHT, 0.0)


class Soles:
    """The corners of each shoe of someone, which of them are under it, and which of its two joints each follows."""

    def __init__(self, bodies, joints, places):
        points = np.concatenate([b.held[0] for b in bodies.values()])
        joint, share = (np.concatenate([b.follows[i] for b in bodies.values()]) for i in (0, 1))
        self.of, self.under = {}, {}
        for side in "lr":
            both = [joints.index(f"{side} {j}") for j in ("foot", "toes")]
            by = np.stack([(share * (joint == j)).sum(1) for j in both], 1)
            mine = (by.sum(1) > 0.8) & (points[:, 1] < 0.12)
            self.under[side] = points[mine, 1] < 0.03
            self.of[side] = points[mine] - places[both[0]], points[mine] - places[both[1]], by[mine] / by[mine].sum(1, keepdims=True), both

    def at(self, side, turns, places):
        """Where they are at each frame."""
        *offs, by, both = self.of[side]
        return sum(by[None, :, i, None] * (np.einsum("fij,nj->fni", turns[:, j], offs[i]) + places[:, None, j]) for i, j in enumerate(both))


def _leveled(turns, places, foot, toes, over):
    """Turns a foot and its toes by as much as they are off level while they stand: another's ankles are bent another
    way as they do."""
    # They stand while their ankle stays where it is.
    still = _smooth(np.hypot(*np.gradient(places[:, foot, ::2], axis=0).T) + np.abs(np.gradient(places[:, foot, 1])), over)
    flat = still < np.quantile(still, 0.3)
    for joint in (foot, toes):
        up = turns[flat, joint][:, 1].mean(0)
        turns[:, joint] = turns[:, joint] @ _between(np.array([0.0, 1.0, 0.0]), up / np.linalg.norm(up))


def _laid_down(turns, foot, toes, stands, step):
    """Lays each foot of `stands` flat soon after its heel lands, and keeps its toes down as its heel lifts."""
    n = len(turns)
    after, before = np.zeros(n), np.zeros(n)
    for a, b in stands:
        f = np.arange(a, b + 1)
        # The shot begins and ends in the middle of a step.
        after[a : b + 1] = np.clip((f - a) * step / 0.13, 0, 1) if a else 1.0
        before[a : b + 1] = np.clip((b - f) * step / 0.10, 0, 1) if b < n - 1 else 1.0
    after, before = (x * x * (3 - 2 * x) for x in (after, before))
    raised = np.clip(1 - turns[:, foot, 1, 2] / 0.06, 0, 1)
    for joint, share in ((foot, after * raised), (toes, after * before)):
        lies = turns[:, joint, :, 1]
        turns[:, joint] = _between(lies, lies + share[:, None] * (np.array([0.0, 1.0, 0.0]) - lies)) @ turns[:, joint]


def _seen(soles, side, turns, places, root, size):
    """Where a shoe is and what is under it, how low, and how far what touches the ground goes in each frame."""
    shoe = soles.at(side, turns, (places - root[:, None]) / size) * size + root[:, None]
    at = shoe[:, soles.under[side]]
    # As high as they are over the ground their middle is on.
    high = at[..., 1] - root[:, 1:2]
    low = high.min(1)
    weigh = np.exp(-(high - low[:, None]) / 0.004)
    weigh /= weigh.sum(1, keepdims=True)
    going = np.zeros((len(at), 2))
    going[:-1] = np.einsum("fn,fni->fi", (weigh[:-1] + weigh[1:]) / 2, np.diff(at, axis=0)[..., ::2])
    return shoe, at, low, going


def planted(soles: Soles, joints, turns, places, root, yaw, size, speed, step):
    """How the joints are turned and where they are so that no foot slides, floats or sinks, and when each foot lands:
    the frame and whether it is the right one. `root` and `yaw`, in radians, are where someone `size` times the model
    is on the street and turned to at each frame, `step` seconds apart, going `speed` meters a second."""
    c, s, one, none = np.cos(yaw), np.sin(yaw), np.ones_like(yaw), np.zeros_like(yaw)
    about = np.stack([np.stack([c, none, s], -1), np.stack([none, one, none], -1), np.stack([-s, none, c], -1)], -2)
    turns = np.einsum("fij,fnjk->fnik", about, turns)
    places = np.einsum("fij,fnj->fni", about, places) * size + root[:, None]
    n, landed, moved = len(turns), [], {}
    turns = turns.copy()
    index = {j: i for i, j in enumerate(joints)}
    for side in "lr":
        _leveled(turns, places, index[f"{side} foot"], index[f"{side} toes"], round(0.05 / step))
    for side in "lr":
        shoe, at, low, going = _seen(soles, side, turns, places, root, size)
        slow = np.hypot(*going.T) / step < SLOW * speed
        stands = _runs(slow & (low < np.quantile(low, 0.25) + 0.03), round(0.18 / step), round(0.08 / step))
        _laid_down(turns, index[f"{side} foot"], index[f"{side} toes"], stands, step)
        shoe, at, low, going = _seen(soles, side, turns, places, root, size)
        off = np.zeros((n, 3))
        for a, b in stands:
            slid = np.concatenate([[[0, 0]], -np.cumsum(going[a:b], 0)])
            mean = slid.mean(0)
            off[a : b + 1, ::2] = slid - mean
            x = shoe[(a + b) // 2, :, 0] + off[(a + b) // 2, 0]
            over = np.abs(x) > CURB
            if over.mean() > 0.45:
                stood = CURB_HEIGHT
            else:
                stood = 0.0
                if over.any():
                    # Its toes stop short of the curb.
                    off[a : b + 1, 0] -= np.sign(x[over][0]) * (np.abs(x).max() - CURB + 0.03)
            off[a : b + 1, 1] = stood - PRESSED - at[a : b + 1, :, 1].min(1)
        # A step begun before the shot or ended after it lands as it does.
        off = _across(off, stands)
        now = shoe + off[:, None]
        # It swings clear of the ground and the curb's edge, and is lifted in time for it.
        swings, over = np.ones(n, bool), np.zeros(n)
        for a, b in stands:
            swings[a : b + 1] = False
        for (_, a), (b, _) in zip(stands, stands[1:]):
            over[a : b + 1] = 0.018 * np.sin(np.linspace(0, np.pi, b - a + 1))
        lift = np.maximum((ground(now[..., 0]) + np.where(swings, over, -PRESSED)[:, None] - now[..., 1]).max(1), 0)
        if lift.any():
            eased = _smooth(_most_near(lift, 3), 3)
            for a, b in stands:
                eased[a : b + 1] = 0
            # No sudden lift as it leaves the ground or comes down on it.
            off[:, 1] += np.maximum(eased, lift)
        moved[side] = off
        landed += [(a, side == "r") for a, _ in stands if a > 0]
    # The hips go up the curb between the feet, and down as far as the longer reach asks.
    up = _smooth((moved["l"][:, 1] + moved["r"][:, 1]) / 2, round(0.16 / step))
    legs = {side: [index[f"{side} {j}"] for j in ("leg", "knee", "foot")] for side in "lr"}
    goals = {side: places[:, legs[side][2]] + moved[side] for side in "lr"}
    need = np.zeros(n)
    for side, (hip, knee, foot) in legs.items():
        long = 0.997 * (np.linalg.norm(places[0, knee] - places[0, hip]) + np.linalg.norm(places[0, foot] - places[0, knee]))
        way = goals[side] - places[:, hip] - np.stack([none, up, none], 1)
        below = np.sqrt(np.maximum(long**2 - way[:, 0] ** 2 - way[:, 2] ** 2, 0.01))
        need = np.maximum(need, -way[:, 1] - below)
    over = round(0.07 / step)
    up -= _smooth(_most_near(need, over), over)
    before = places
    places = places + np.stack([none, up, none], 1)[:, None]
    for side, (hip, knee, foot) in legs.items():
        first, second = (np.linalg.norm(before[:, b] - before[:, a], axis=1, keepdims=True) for a, b in ((hip, knee), (knee, foot)))
        way = goals[side] - places[:, hip]
        far = np.linalg.norm(way, axis=1, keepdims=True)
        way /= far
        far = np.minimum(far, 0.9995 * (first + second))
        bent = before[:, knee] - before[:, hip]
        bent = bent - way * (bent * way).sum(1, keepdims=True)
        bent /= np.linalg.norm(bent, axis=1, keepdims=True)
        along = (first**2 - second**2 + far**2) / (2 * far)
        at_knee = places[:, hip] + way * along + bent * np.sqrt(np.maximum(first**2 - along**2, 0))
        turns[:, hip] = _between(before[:, knee] - before[:, hip], at_knee - places[:, hip]) @ turns[:, hip]
        turns[:, knee] = _between(before[:, foot] - before[:, knee], goals[side] - at_knee) @ turns[:, knee]
        toes = index[f"{side} toes"]
        places[:, toes] = before[:, toes] + moved[side]
        places[:, knee], places[:, foot] = at_knee, goals[side]
    back = np.swapaxes(about, 1, 2)
    return np.einsum("fij,fnjk->fnik", back, turns), np.einsum("fij,fnj->fni", back, places - root[:, None]) / size, sorted(landed)
