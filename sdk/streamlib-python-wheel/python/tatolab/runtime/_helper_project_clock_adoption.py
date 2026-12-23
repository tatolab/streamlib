# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""This helper's adoption of its project's clock: the board it reads the clock off, whether that
clock may step, and the wake a node that waits for a step or a beat tick takes on each publish
of it."""

from __future__ import annotations

from dataclasses import dataclass
from typing import Any, Optional

from tatolab.sdk import NodeLinkDataAccess


@dataclass(frozen=True)
class ProjectClockAHelperAdopted:
    """The project clock a helper adopted at setup; the default is none adopted."""

    board_service_name: Optional[str] = None
    may_step: bool = False

    @staticmethod
    def adopted_off(
        link_data_access: NodeLinkDataAccess,
        project_clock: "dict[str, Any]",
        paced_by_real_time: bool,
    ) -> "ProjectClockAHelperAdopted":
        """Adopt the board `project_clock`, as setup names it, names; none when it names none,
        as only a stand-in parent sends. A node paced by real time follows no step."""
        board_service_name = project_clock.get("board_service_name")
        if board_service_name is None:
            return ProjectClockAHelperAdopted()
        link_data_access.adopt_the_project_clock_board(board_service_name)
        return ProjectClockAHelperAdopted(
            board_service_name=board_service_name,
            may_step=project_clock.get("mode") in ("stepped", "scaled") and not paced_by_real_time,
        )

    def listen_for_each_publish_when_the_node_waits_on_the_clock(
        self, link_data_access: NodeLinkDataAccess, execution_mode: str
    ) -> None:
        """Have a node that waits on its project's clock wake on each publish of it: a step or a
        step's wave opening, or a tick a beat source's frame brings. A continuous node waits on
        any clock; a reactive node waits on one that may step, where it follows the steps of the
        continuous nodes feeding it."""
        waits_on_the_clock = execution_mode == "continuous" or (
            execution_mode == "reactive" and self.may_step
        )
        if (
            waits_on_the_clock
            and self.board_service_name is not None
            and link_data_access.project_clock_board_publish_listener_fd() is None
        ):
            link_data_access.listen_for_each_project_clock_board_publish(self.board_service_name)
