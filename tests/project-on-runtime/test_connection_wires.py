# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A connection on a running project: a hub's connection output wired into a spoke's connection
field reaches the spoke as the hub, straight and through Set Variable and Get Variable."""

import pytest

import connection_wire_projects
from tatolab.sdk._exposed_name_cast import cast_exposed_name_to_url_safe

pytestmark = pytest.mark.requires_gpu


def test_a_hub_wired_into_a_spoke_reaches_it_straight_and_through_a_variable(
    start_tatolabd_running_project,
):
    """Fail-without-fix: a connection holds no stored value, so the runtime hands the spoke's
    field nothing and it stays `None`, and neither marker is logged."""
    tatolabd = start_tatolabd_running_project(
        connection_wire_projects.a_hub_wired_into_one_spoke_and_through_a_variable_into_another
    )
    reads = tatolabd.await_every_marker("CONNECTION_REACHED_WIRED", "CONNECTION_REACHED_VARIABLE")
    tatolabd.interrupt()
    tatolabd.await_clean_exit()

    # The hub runs in the comp its function writes, so a spoke reads it by the cast of its path
    # there, the name it runs under.
    hub_as_it_runs = cast_exposed_name_to_url_safe(
        f"{connection_wire_projects.a_hub_wired_into_one_spoke_and_through_a_variable_into_another.__name__}"
        f"/{connection_wire_projects.HUB_NAME}"
    )
    assert reads == {
        "CONNECTION_REACHED_WIRED": {"hub": hub_as_it_runs},
        "CONNECTION_REACHED_VARIABLE": {"hub": hub_as_it_runs},
    }, reads
