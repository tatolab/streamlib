# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A scene's sound files held for the mixer: at one sample rate, and split in three bands, so that what a head or
the air dulls is a gain on each."""

from __future__ import annotations

import math
import mmap
from collections.abc import Iterable, Sequence

import numpy

from . import _native

SAMPLE_RATE = 48_000
"""The samples a second everything is mixed at."""

BANDS = 3
"""Below `LOW_BELOW_HZ`, up to `HIGH_ABOVE_HZ`, and above it."""

LOW_BELOW_HZ = 500.0
HIGH_ABOVE_HZ = 3_500.0

#: How many times fewer samples hold the two lower bands than the highest.
DULL_STEP = 2

#: How many silent samples each held channel starts with, read for what is outside its file.
SILENT_LEAD = 2

#: What the highest sample of a band is held as.
_FULL_SCALE = 32_000.0

type Samples = numpy.ndarray


def at_the_sample_rate(samples: Samples, rate: int) -> Samples:
    """`samples`, each row a channel at `rate`, at `SAMPLE_RATE`: whole and even in length, going round again
    without a step where the file does."""
    length = max(round(samples.shape[1] * SAMPLE_RATE / rate / DULL_STEP), 1) * DULL_STEP
    if length == samples.shape[1]:
        return samples
    spectrum = numpy.fft.rfft(samples)
    kept = numpy.zeros((samples.shape[0], length // 2 + 1), spectrum.dtype)
    shared = min(kept.shape[1], spectrum.shape[1])
    kept[:, :shared] = spectrum[:, :shared]
    return numpy.fft.irfft(kept, length) * (length / samples.shape[1])


def _share_below(frequencies: Samples, crossover: float) -> Samples:
    """How much of each frequency is below `crossover`: all of it an octave down, none an octave up."""
    octaves = numpy.log2(numpy.maximum(frequencies, 1e-3) / crossover)
    return 0.5 - 0.5 * numpy.sin(0.5 * math.pi * numpy.clip(octaves, -1.0, 1.0))


class SoundInBands:
    """One file's channels, each split in three bands, which add up to it. Each of `heard` is the ear its channel is
    for, or `None` for all its channels as one: only those rows are held."""

    def __init__(self, path: str, heard: "Iterable[int | None]") -> None:
        rate, channels, decoded = _native.sound_samples(path)
        samples = numpy.frombuffer(decoded, "<f4").reshape(-1, channels).T.astype(numpy.float64)
        self._channels = channels
        rows = numpy.concatenate([samples, samples.mean(0, keepdims=True)]) if channels > 1 else samples
        rows = at_the_sample_rate(rows, rate)
        self.length = rows.shape[1]
        spectrum = numpy.fft.rfft(rows)
        frequencies = numpy.fft.rfftfreq(self.length, 1.0 / SAMPLE_RATE)
        below_low, below_high = _share_below(frequencies, LOW_BELOW_HZ), _share_below(frequencies, HIGH_ABOVE_HZ)
        shares = (below_low, below_high - below_low)
        dull = [
            numpy.fft.irfft(spectrum[:, : self.length // DULL_STEP // 2 + 1] * share[: self.length // DULL_STEP // 2 + 1],
                            self.length // DULL_STEP) / DULL_STEP
            for share in shares
        ]  # fmt: skip
        bright = numpy.fft.irfft(spectrum * (1.0 - below_high), self.length)
        bands = (*dull, bright)
        #: How loud each band gets in any of its rows.
        self.peaks = [max(float(numpy.abs(band).max()), 1e-9) for band in bands]
        #: Each held row's bands: silence, the samples, and the first again, to go round to.
        self.held = {row: [self._as_held(band[row], peak) for band, peak in zip(bands, self.peaks)]
                     for row in sorted({self.row_of(ear) for ear in heard})}  # fmt: skip

    @staticmethod
    def _as_held(samples: Samples, peak: float) -> Samples:
        # Mapped alone, it goes back to the system when let go of. Among the allocator's blocks it would leave a hole.
        mapped = mmap.mmap(-1, (SILENT_LEAD + len(samples) + 1) * numpy.dtype(numpy.int16).itemsize)
        held = numpy.frombuffer(mapped, numpy.int16)
        held[SILENT_LEAD:-1] = numpy.rint(samples * (_FULL_SCALE / peak))
        held[-1] = held[SILENT_LEAD]
        return held

    def row_of(self, ear: "int | None") -> int:
        """The row an ear hears, or with `None` the one of all its channels together."""
        if self._channels == 1:
            return 0
        return self._channels if ear is None else min(ear, self._channels - 1)

    def holds(self, heard: "Iterable[int | None]") -> bool:
        """Whether it holds every row of `heard`."""
        return all(self.row_of(ear) in self.held for ear in heard)


class SoundsHeld:
    """Every row a set of files holds, end to end, read at any places between samples at once."""

    def __init__(self, files: "Iterable[SoundInBands]", channels: "Sequence[tuple[SoundInBands, int]]") -> None:
        """Takes over what `files` hold, which then look into it, so that each sample is in memory once. `channels`
        are the ones read: a file's sound and which of its rows."""
        rows = [(sound, row) for sound in files for row in sound.held]
        where = {channel: at for at, channel in enumerate(rows)}
        self._bands = [self._end_to_end(rows, band) for band in range(BANDS)]
        #: What a held number of each channel's bands stands for.
        self.scales = numpy.array(
            [[peak / _FULL_SCALE for peak in sound.peaks] for sound, _ in channels], numpy.float32
        ).reshape(-1, BANDS)
        self.lengths = numpy.array([sound.length for sound, _ in channels], numpy.int64)
        lengths = numpy.array([sound.length for sound, _ in rows], numpy.int64).reshape(-1, 1)
        sizes = lengths // numpy.array([DULL_STEP, 1], numpy.int64) + SILENT_LEAD + 1
        starts = numpy.concatenate([numpy.zeros((1, 2), numpy.int64), numpy.cumsum(sizes, 0)])
        self._starts = starts[[where[channel] for channel in channels]].reshape(-1, 2)

    @staticmethod
    def _end_to_end(rows: "Sequence[tuple[SoundInBands, int]]", band: int) -> Samples:
        together = numpy.empty(sum(len(sound.held[row][band]) for sound, row in rows) or 1, numpy.int16)
        begins = 0
        for sound, row in rows:
            here = together[begins : begins + len(sound.held[row][band])]
            here[:] = sound.held[row][band]
            # Each is let go of as it is copied, so no more than one is ever held twice.
            sound.held[row][band] = here
            begins += len(here)
        return together

    def read(self, which: Samples, loops: Samples, first: Samples, last: Samples, ramp: Samples) -> "list[Samples]":
        """The three bands of the channels `which`, each read from its sample number `first` towards `last` by `ramp`:
        past its end one that `loops` starts over, and any other is silent."""
        read: "list[Samples]" = []
        for held, step in enumerate((DULL_STEP, 1)):
            begins, long = first / step, (last - first) / step
            base = numpy.floor(numpy.minimum(begins, begins + long))
            # Counted from the first sample read, 32 bits place each finely enough.
            at = numpy.multiply.outer(long.astype(numpy.float32), ramp)
            at += (begins - base).astype(numpy.float32)[:, None]
            index = at.astype(numpy.int32)
            at -= index
            length = self.lengths[which] // step
            base = base.astype(numpy.int64)
            base = numpy.where(loops, base % length, base)
            starts = self._starts[which, held] + SILENT_LEAD
            crosses = numpy.flatnonzero((base < 0) | (base + numpy.ceil(numpy.abs(long)) + 1 >= length - 1))
            index = index.astype(numpy.int64)
            if len(crosses):
                there = index[crosses] + base[crosses, None]
                its_length = length[crosses, None]
                outside = (there < 0) | (there >= its_length - 1)
                there = numpy.where(loops[crosses, None], there % its_length, numpy.where(outside, -SILENT_LEAD, there))
                index[crosses] = there
                base[crosses] = 0
            index += (base + starts)[:, None]
            for band in (0, 1) if held == 0 else (2,):
                here = self._bands[band].take(index, mode="clip").astype(numpy.float32)
                index += 1
                after = self._bands[band].take(index, mode="clip").astype(numpy.float32)
                index -= 1
                after -= here
                after *= at
                after += here
                read.append(after)
        return read
