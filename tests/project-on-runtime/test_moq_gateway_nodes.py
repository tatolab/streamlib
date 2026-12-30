# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Gateway nodes carry a port off its project and back, through a relay the test starts, and a
track renamed, a relay moved to or a receive's content type chosen while the project plays
carries it on with no node rebuilt."""

from __future__ import annotations

import time
from collections.abc import Callable
from pathlib import Path
from typing import Any

import pytest

from conftest import TatolabdUnderTest
from fixture_moq_relay import (  # noqa: F401  (`fixture_moq_relay_url` is a pytest fixture)
    a_fixture_relay_serving,
    fixture_moq_relay_url,
)
from helper_process_observation import helper_process_ids_started_in
from local_api_client import LocalApiClient
from moq_gateway_nodes import RECORD_RECEIVED_THROUGH_THE_RELAY_MARKER
from moq_gateway_projects import (
    COUNT_TRACK,
    FIXTURE_RELAY_URL_ENVIRONMENT_VARIABLE,
    RENAMED_COUNT_TRACK,
    UNLINKED_RECEIVE,
    a_receive_reading_the_count_track_alone,
    counting_records_sent_to_the_relay_and_read_back,
)

pytestmark = pytest.mark.requires_gpu

#: Records read back before the test trusts the order: well past the first group.
RECORDS_READ_BACK = 20

#: A gateway's dial, the broadcast's announce and the receive's subscribe come first.
FIRST_RECORD_BUDGET_SECONDS = 60.0


def test_a_records_port_sent_through_a_gateway_reads_back_in_order_at_the_relay(
    start_tatolabd_running_project: Callable[..., TatolabdUnderTest],
    fixture_moq_relay_url: str,  # noqa: F811
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setenv(FIXTURE_RELAY_URL_ENVIRONMENT_VARIABLE, fixture_moq_relay_url)
    tatolabd = start_tatolabd_running_project(counting_records_sent_to_the_relay_and_read_back)
    tatolabd.project_runs[-1].await_loaded()

    first_count = tatolabd.await_marker(
        RECORD_RECEIVED_THROUGH_THE_RELAY_MARKER, timeout=FIRST_RECORD_BUDGET_SECONDS
    )["count"]
    counts_read_back = [first_count] + [
        tatolabd.await_marker(RECORD_RECEIVED_THROUGH_THE_RELAY_MARKER, occurrence=occurrence)[
            "count"
        ]
        for occurrence in range(2, RECORDS_READ_BACK + 1)
    ]

    assert counts_read_back == sorted(counts_read_back), counts_read_back
    assert len(set(counts_read_back)) == RECORDS_READ_BACK, counts_read_back
    tatolabd.interrupt()
    tatolabd.await_clean_exit()


#: How long the records still in flight to the receive may take to drain after its track goes away,
#: and the edit to reach a machine busy with other work.
RECORDS_IN_FLIGHT_DRAIN_BUDGET_SECONDS = 30.0

#: How long the test watches for a record that should not arrive: the source writes one every
#: 20 ms, so a track still carried shows dozens in it.
QUIET_WATCH_SECONDS = 3.0

#: Records read back after an edit before the test trusts that the project carries on.
RECORDS_READ_AFTER_AN_EDIT = 5

#: A new relay session's dial, announce and subscribe come first after an edit.
RECORDS_AFTER_AN_EDIT_BUDGET_SECONDS = 60.0


def the_records_read_back(tatolabd: TatolabdUnderTest) -> int:
    """How many records the sink has reported so far."""
    return len(tatolabd.marker_payloads(RECORD_RECEIVED_THROUGH_THE_RELAY_MARKER))


def the_records_read_back_once_none_arrive(tatolabd: TatolabdUnderTest) -> int:
    """How many records the sink has reported once none arrives for `QUIET_WATCH_SECONDS`, which
    never comes while the track read is still written."""
    deadline = time.monotonic() + RECORDS_IN_FLIGHT_DRAIN_BUDGET_SECONDS
    read_before = the_records_read_back(tatolabd)
    while True:
        time.sleep(QUIET_WATCH_SECONDS)
        read_now = the_records_read_back(tatolabd)
        if read_now == read_before:
            return read_now
        assert time.monotonic() < deadline, f"the renamed track no longer carries records on `{COUNT_TRACK}`"
        read_before = read_now


def await_more_records(tatolabd: TatolabdUnderTest, read_before: int) -> "list[int]":
    """Wait for `RECORDS_READ_AFTER_AN_EDIT` more records past the `read_before` the sink had
    reported, and answer their counts."""
    return [
        tatolabd.await_marker(
            RECORD_RECEIVED_THROUGH_THE_RELAY_MARKER,
            occurrence=read_before + offset,
            timeout=RECORDS_AFTER_AN_EDIT_BUDGET_SECONDS,
        )["count"]
        for offset in range(1, RECORDS_READ_AFTER_AN_EDIT + 1)
    ]


def set_input_values_while_playing(
    local_api: LocalApiClient,
    project_id: str,
    sets: "list[tuple[str, str, Any]]",
    *,
    each_node_takes_its_own_at_once: bool = False,
) -> None:
    """Set each `(node name, input, value)` of `sets` in one `transact` on the playing project: saved,
    a node taking its values one by one, which a run of it may fall between, or set live, unsaved,
    where `each_node_takes_its_own_at_once`."""
    node_ids = {node["name"]: node["id"] for node in local_api.graph(project=project_id)["nodes"]}
    local_api.call_tool(
        "transact",
        {
            "operations": [
                {
                    "operation": "set_node_input_value",
                    "comp": local_api.the_comp_placed_alone(project_id),
                    "node": node_ids[node_name],
                    "input": input_name,
                    "value": value,
                }
                for node_name, input_name, value in sets
            ],
            "mode": "live" if each_node_takes_its_own_at_once else "commit",
        },
    )


#: How long a project may show a node's computed value building its first value, which a
#: gateway dialing its relay or a receive opening its track does for a moment after the project
#: loads, before it runs healthy.
FIRST_BUILDS_SETTLE_BUDGET_SECONDS = 10.0


def assert_the_project_still_runs_on_its_first_helpers(
    tatolabd: TatolabdUnderTest, local_api: LocalApiClient, project_id: str, helpers: "list[int]"
) -> None:
    """Fail when a helper started since `helpers`, which a node rebuilt starts, or the project no
    longer runs, or does not run healthy once the first builds of its nodes' computed values
    have settled."""
    assert helper_process_ids_started_in(tatolabd.stderr_text) == helpers, (
        f"no node was rebuilt, so no helper started:\n{tatolabd.recent_stderr()}"
    )
    deadline = time.monotonic() + FIRST_BUILDS_SETTLE_BUDGET_SECONDS
    while True:
        (listed,) = [listed for listed in local_api.list_open_projects() if listed["project_id"] == project_id]
        assert listed["state"] == "running", listed
        if listed["condition"]["health"] == "healthy" or time.monotonic() >= deadline:
            break
        time.sleep(0.2)
    assert listed["condition"]["health"] == "healthy", listed


def test_a_track_renamed_while_playing_carries_the_records_on_the_new_track_restarting_nothing(
    start_tatolabd_running_project: Callable[..., TatolabdUnderTest],
    fixture_moq_relay_url: str,  # noqa: F811
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """Mental-revert: a `MoqTrack` whose `track` is read only when it is set up is rebuilt, in a
    new helper, or goes on writing the old track, so records never stop when it is renamed; a
    receive whose new track is not read never reads the renamed one."""
    monkeypatch.setenv(FIXTURE_RELAY_URL_ENVIRONMENT_VARIABLE, fixture_moq_relay_url)
    tatolabd = start_tatolabd_running_project(counting_records_sent_to_the_relay_and_read_back)
    project_id = tatolabd.await_the_latest_project_loaded()
    tatolabd.await_marker(RECORD_RECEIVED_THROUGH_THE_RELAY_MARKER, timeout=FIRST_RECORD_BUDGET_SECONDS)
    local_api = tatolabd.local_api_client()
    helpers = helper_process_ids_started_in(tatolabd.stderr_text)

    set_input_values_while_playing(local_api, project_id, [("count_track", "track", RENAMED_COUNT_TRACK)])
    read_once_drained = the_records_read_back_once_none_arrive(tatolabd)

    set_input_values_while_playing(local_api, project_id, [("receive", "track", RENAMED_COUNT_TRACK)])
    counts_on_the_renamed_track = await_more_records(tatolabd, read_once_drained)

    assert counts_on_the_renamed_track == sorted(counts_on_the_renamed_track), counts_on_the_renamed_track
    assert_the_project_still_runs_on_its_first_helpers(tatolabd, local_api, project_id, helpers)
    tatolabd.interrupt()
    tatolabd.await_clean_exit()


def test_gateways_moved_to_another_relay_while_playing_carry_the_records_through_it_restarting_nothing(
    start_tatolabd_running_project: Callable[..., TatolabdUnderTest],
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """Mental-revert: a gateway whose `relay_url` is read only when it is set up is rebuilt, in a
    new helper, or stays on the first relay, so stopping that relay stops the records."""
    with (
        a_fixture_relay_serving(tmp_path / "first-moq-relay") as first_relay,
        a_fixture_relay_serving(tmp_path / "second-moq-relay") as second_relay,
    ):
        monkeypatch.setenv(FIXTURE_RELAY_URL_ENVIRONMENT_VARIABLE, first_relay.url)
        tatolabd = start_tatolabd_running_project(counting_records_sent_to_the_relay_and_read_back)
        project_id = tatolabd.await_the_latest_project_loaded()
        tatolabd.await_marker(
            RECORD_RECEIVED_THROUGH_THE_RELAY_MARKER, timeout=FIRST_RECORD_BUDGET_SECONDS
        )
        local_api = tatolabd.local_api_client()
        helpers = helper_process_ids_started_in(tatolabd.stderr_text)

        set_input_values_while_playing(
            local_api,
            project_id,
            [
                ("sending_gateway", "relay_url", second_relay.url),
                ("receiving_gateway", "relay_url", second_relay.url),
            ],
        )
        first_relay.stop()
        counts_through_the_second_relay = await_more_records(
            tatolabd, the_records_read_back(tatolabd)
        )

        assert counts_through_the_second_relay == sorted(counts_through_the_second_relay)
        assert_the_project_still_runs_on_its_first_helpers(tatolabd, local_api, project_id, helpers)
        tatolabd.interrupt()
        tatolabd.await_clean_exit()


#: The type a test chooses for the unlinked receive's `content` while the project plays.
H264_VIDEO = {"type": "encoded_video", "codecs": ["h264"]}

#: How long the retyped pin may take to show in the running graph.
RETYPED_PIN_BUDGET_SECONDS = 15.0


def test_a_receive_whose_content_type_is_chosen_while_playing_retypes_its_output_restarting_nothing(
    start_tatolabd_running_project: Callable[..., TatolabdUnderTest],
    fixture_moq_relay_url: str,  # noqa: F811
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """Mental-revert: refuse a `PinTypeChoice` input on a node function, or read it only when the
    node is set up, and choosing `content_type` rebuilds the receive in a new helper, or leaves
    `content` typed as it was."""
    monkeypatch.setenv(FIXTURE_RELAY_URL_ENVIRONMENT_VARIABLE, fixture_moq_relay_url)
    tatolabd = start_tatolabd_running_project(a_receive_reading_the_count_track_alone)
    project_id = tatolabd.await_the_latest_project_loaded()
    local_api = tatolabd.local_api_client()
    local_api.await_every_node_running(project=project_id, timeout=FIRST_RECORD_BUDGET_SECONDS)
    helpers = helper_process_ids_started_in(tatolabd.stderr_text)

    set_input_values_while_playing(local_api, project_id, [(UNLINKED_RECEIVE, "content_type", H264_VIDEO)])

    def the_content_pin_type() -> Any:
        (receive,) = [
            node for node in local_api.graph(project=project_id)["nodes"] if node["name"] == UNLINKED_RECEIVE
        ]
        (content,) = [port for port in receive["ports"]["outputs"] if port["name"] == "content"]
        return content.get("pin_type")

    deadline = time.monotonic() + RETYPED_PIN_BUDGET_SECONDS
    while the_content_pin_type() != H264_VIDEO and time.monotonic() < deadline:
        time.sleep(0.2)
    assert the_content_pin_type() == H264_VIDEO, f"`content` is retyped:\n{tatolabd.recent_stderr()}"
    assert_the_project_still_runs_on_its_first_helpers(tatolabd, local_api, project_id, helpers)
    tatolabd.interrupt()
    tatolabd.await_clean_exit()
