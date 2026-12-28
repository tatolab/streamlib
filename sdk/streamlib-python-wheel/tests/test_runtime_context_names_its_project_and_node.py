# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A helper's context names the project and node it hosts, as its parent named them at spawn.

GPU-free: the context is opened directly on a data plane with no link wired.
"""

import pytest

from tatolab.runtime import _engine

pytestmark = pytest.mark.usefixtures(
    "private_iceoryx2_domain_for_this_test_process",
    "log_records_this_process_sends_its_stand_in_parent",
)


def test_both_contexts_name_the_project_and_node_the_parent_named(
    monkeypatch: pytest.MonkeyPatch,
):
    monkeypatch.setenv("STREAMLIB_NODE_NAME", "desk-camera")
    monkeypatch.setenv("STREAMLIB_NODE_UUID", "5e5e5e5e-5e5e-4e5e-8e5e-5e5e5e5e5e5e")
    monkeypatch.setenv("STREAMLIB_PROJECT_ID", "rig-project-0a1b2c")
    monkeypatch.setenv("STREAMLIB_PROJECT_DIRECTORY", "/home/someone/apps/desk")
    full_access_context = _engine.open_runtime_context_full_access_for_helper_process(
        _engine.open_node_link_data_access_for_helper_process(),
        "runtime-under-test",
        "node-under-test",
    )
    limited_access_context = _engine.limited_access_view_of_runtime_context_for_helper_process(
        full_access_context
    )

    for context in (full_access_context, limited_access_context):
        assert (context.node_name, context.project_id, context.project_directory) == (
            "desk-camera",
            "rig-project-0a1b2c",
            "/home/someone/apps/desk",
        )
        assert context.node_id == "node-under-test"
        assert context.node_uuid == "5e5e5e5e-5e5e-4e5e-8e5e-5e5e5e5e5e5e"


def test_a_context_no_parent_spawned_names_nothing(monkeypatch: pytest.MonkeyPatch):
    for variable in (
        "STREAMLIB_NODE_NAME",
        "STREAMLIB_NODE_UUID",
        "STREAMLIB_PROJECT_ID",
        "STREAMLIB_PROJECT_DIRECTORY",
    ):
        monkeypatch.delenv(variable, raising=False)
    context = _engine.open_runtime_context_full_access_for_helper_process(
        _engine.open_node_link_data_access_for_helper_process(),
        "runtime-under-test",
        "node-under-test",
    )

    assert (context.node_name, context.project_id, context.project_directory) == ("", "", "")
    assert context.node_uuid == ""
