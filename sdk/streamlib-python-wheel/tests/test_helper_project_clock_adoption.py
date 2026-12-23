# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Which of a project's nodes wake on each publish of its clock."""

from typing import Any, Optional, cast

import pytest

from tatolab.runtime._helper_project_clock_adoption import ProjectClockAHelperAdopted
from tatolab.sdk import NodeLinkDataAccess

_BOARD_SERVICE_NAME = "a-projects-clock-board"


class _LinkDataAccessNotingItsListeners:
    """The part of a helper's link data access that adopts the project's clock and listens."""

    def __init__(self) -> None:
        self.listens_on: "list[str]" = []

    def adopt_the_project_clock_board(self, service_name: str) -> None:
        assert service_name == _BOARD_SERVICE_NAME

    def project_clock_board_publish_listener_fd(self) -> Optional[int]:
        return 7 if self.listens_on else None

    def listen_for_each_project_clock_board_publish(self, service_name: str) -> None:
        self.listens_on.append(service_name)


def _listeners_of_a_node(
    execution_mode: str, project_clock: "dict[str, Any]", paced_by_real_time: bool = False
) -> "list[str]":
    """What a node listens on once its scheduling loop was run twice."""
    noting = _LinkDataAccessNotingItsListeners()
    link_data_access = cast(NodeLinkDataAccess, noting)
    adopted = ProjectClockAHelperAdopted.adopted_off(
        link_data_access, project_clock, paced_by_real_time
    )
    for _ in range(2):
        adopted.listen_for_each_publish_when_the_node_waits_on_the_clock(
            link_data_access, execution_mode
        )
    return noting.listens_on


@pytest.mark.parametrize(
    ("execution_mode", "clock_mode"),
    [
        ("reactive", "stepped"),
        ("reactive", "scaled"),
        ("continuous", "stepped"),
        ("continuous", "scaled"),
        ("continuous", "real"),
    ],
)
def test_a_node_that_waits_on_its_projects_clock_wakes_on_each_publish(
    execution_mode: str, clock_mode: str
) -> None:
    """A reactive node following the steps waits for its wave as a continuous node waits for a
    step.

    Fail-without-fix: listen for a continuous node alone, and a reactive node finds each step's
    wave only once its wait of 100 ms ran out."""
    clock = {"mode": clock_mode, "board_service_name": _BOARD_SERVICE_NAME}
    assert _listeners_of_a_node(execution_mode, clock) == [_BOARD_SERVICE_NAME]


def test_a_node_that_never_waits_on_its_projects_clock_listens_for_nothing() -> None:
    real = {"mode": "real", "board_service_name": _BOARD_SERVICE_NAME}
    stepped = {"mode": "stepped", "board_service_name": _BOARD_SERVICE_NAME}
    assert _listeners_of_a_node("reactive", real) == []
    assert _listeners_of_a_node("reactive", stepped, paced_by_real_time=True) == []
    assert _listeners_of_a_node("manual", stepped) == []
    assert _listeners_of_a_node("continuous", {}) == []
