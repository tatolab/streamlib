# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The echo of a street: what comes back from its walls first, then all of it dying away, made from noise."""

from __future__ import annotations

import math

import numpy

from .sound_bands import SAMPLE_RATE, Samples

#: How long the echo is heard, and how long it takes to fall by 60 decibels.
ECHO_SECONDS = 1.6
DIES_AWAY_IN_SECONDS = 1.5

#: What comes back first: how many seconds late, how loud, and how far to the right, from -1 to 1.
FIRST_BACK = ((0.021, 0.42, -0.7), (0.034, 0.36, 0.8), (0.047, 0.30, -0.4), (0.068, 0.26, 0.5), (0.089, 0.2, -0.9), (0.121, 0.17, 0.9))

#: How many samples the echo is worked out for at once, which it is late by.
PART = 960


def street_impulse() -> Samples:
    """What each ear hears of one click, a row each."""
    noise = numpy.random.default_rng(7)
    length = round(ECHO_SECONDS * SAMPLE_RATE)
    seconds = numpy.arange(length) / SAMPLE_RATE
    tail = noise.standard_normal((2, length))
    # The walls and the air take the highs first: from bright to dull as it dies away.
    frequencies = numpy.fft.rfftfreq(length, 1.0 / SAMPLE_RATE)
    spectrum = numpy.fft.rfft(tail) * (frequencies / (frequencies + 120.0))
    bright = numpy.fft.irfft(spectrum / (1.0 + (frequencies / 6_000.0) ** 2), length)
    dull = numpy.fft.irfft(spectrum / (1.0 + (frequencies / 1_400.0) ** 2), length)
    bright, dull = bright / bright.std(), dull / dull.std()
    share = numpy.exp(-seconds / 0.18)
    fades = numpy.exp(-math.log(1000.0) * seconds / DIES_AWAY_IN_SECONDS) * numpy.clip((seconds - 0.03) / 0.08, 0.0, 1.0)
    impulse = (bright * share + dull * (1.0 - share)) * fades * numpy.clip((ECHO_SECONDS - seconds) / 0.1, 0.0, 1.0)
    impulse /= numpy.sqrt((impulse**2).sum(1, keepdims=True))
    late = PART
    for back, loud, right in FIRST_BACK:
        at = round(back * SAMPLE_RATE) - late
        impulse[0, at] += loud * math.sqrt((1.0 - right) / 2.0)
        impulse[1, at] += loud * math.sqrt((1.0 + right) / 2.0)
    return impulse


class StreetEcho:
    """`street_impulse` heard after whatever is sent to it, in blocks of any length."""

    def __init__(self) -> None:
        impulse = street_impulse()
        parts = math.ceil(impulse.shape[1] / PART)
        padded = numpy.zeros((2, parts * PART))
        padded[:, : impulse.shape[1]] = impulse
        self._parts = numpy.fft.rfft(padded.reshape(2, parts, PART), 2 * PART).astype(numpy.complex64)
        self._sent = numpy.zeros((parts, PART + 1), numpy.complex64)
        self._newest = 0
        self._last = numpy.zeros(PART)
        self._coming = numpy.zeros(0)
        self._ready = numpy.zeros((2, PART))

    def of(self, sent: Samples) -> Samples:
        """What comes back while `sent` is sent, left and right."""
        self._coming = numpy.concatenate([self._coming, sent])
        while len(self._coming) >= PART:
            part, self._coming = self._coming[:PART], self._coming[PART:]
            self._ready = numpy.concatenate([self._ready, self._worked_out(part)], 1)
        heard, self._ready = self._ready[:, : len(sent)], self._ready[:, len(sent) :]
        return heard

    def _worked_out(self, part: Samples) -> Samples:
        self._newest = (self._newest - 1) % len(self._sent)
        self._sent[self._newest] = numpy.fft.rfft(numpy.concatenate([self._last, part])).astype(numpy.complex64)
        self._last = part
        split = len(self._sent) - self._newest
        spectrum = numpy.einsum("epf,pf->ef", self._parts[:, :split], self._sent[self._newest :])
        spectrum += numpy.einsum("epf,pf->ef", self._parts[:, split:], self._sent[: self._newest])
        return numpy.fft.irfft(spectrum)[:, PART:]
