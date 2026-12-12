# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The `@graph_generator` function `test_stream_facts.py` runs from the suite project."""

from tatolab.sdk import CompBuilder, graph_generator

from stream_facts_probes import (
    DeclaresItsFrameRateAndWritesRecords,
    ReplacesItsStreamFactsOnItsFirstTick,
    ReportsItsUpstreamsStreamFacts,
)

DECLARING_SOURCE_NAME = "declarer"
REPLACING_SOURCE_NAME = "replacer"


@graph_generator
def a_declaring_source_and_a_replacing_one_read_downstream(comp_builder: CompBuilder) -> None:
    """The replacing source feeds a reader; the declaring source feeds none."""
    comp_builder.add(DeclaresItsFrameRateAndWritesRecords, name=DECLARING_SOURCE_NAME)
    replacer = comp_builder.add(ReplacesItsStreamFactsOnItsFirstTick, name=REPLACING_SOURCE_NAME)
    reader = comp_builder.add(ReportsItsUpstreamsStreamFacts)
    comp_builder.connect(replacer.output("encoded"), reader.input("encoded_from_upstream"))
