# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The `@graph_generator` functions `test_node_run_identity.py` runs from the suite project."""

from identity_stable_node import IdentityStableNode
from second_identity_stable_node import SecondIdentityStableNode
from tatolab.sdk import CompBuilder, graph_generator


@graph_generator
def two_identity_stable_nodes(comp_builder: CompBuilder) -> None:
    """Both nodes, in one project."""
    comp_builder.add(IdentityStableNode)
    comp_builder.add(SecondIdentityStableNode)
