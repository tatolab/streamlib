# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The `@graph_generator` functions `test_audio_window_stage.py` runs from the suite project."""

from tatolab.microphone import MicrophoneSource
from tatolab.sdk import CompBuilder, graph_generator

from audio_window_probes import (
    DeclaredMonoWindowProbe,
    ExactWindowProbe,
    RollingWindowProbe,
    SourceFollowingWindowProbe,
    StereoToneSource,
)


def _microphone_into(comp_builder: CompBuilder, probe_class: type) -> None:
    microphone = comp_builder.add(MicrophoneSource)
    probe = comp_builder.add(probe_class)
    comp_builder.connect(microphone.output("audio"), probe.input("audio_from_upstream"))


@graph_generator
def microphone_into_an_exact_window_probe(comp_builder: CompBuilder) -> None:
    _microphone_into(comp_builder, ExactWindowProbe)


@graph_generator
def microphone_into_a_rolling_window_probe(comp_builder: CompBuilder) -> None:
    _microphone_into(comp_builder, RollingWindowProbe)


@graph_generator
def one_stereo_source_into_both_window_probes(comp_builder: CompBuilder) -> None:
    """One stated-format source into two consumers: one that declares no
    channel count and one that declares mono.

    A Python source rather than the microphone, because what is under test is
    that the count follows *the source* — which needs a source whose count the
    test knows.
    """
    source = comp_builder.add(StereoToneSource)
    following = comp_builder.add(SourceFollowingWindowProbe)
    declared_mono = comp_builder.add(DeclaredMonoWindowProbe)
    comp_builder.connect(source.output("audio"), following.input("audio_from_upstream"))
    comp_builder.connect(source.output("audio"), declared_mono.input("audio_from_upstream"))
