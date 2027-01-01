# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Tells the parent what a node does in the background, off every thread of the node's own, so
reporting costs its frames no round trip and a node that runs no frame is heard too."""

from __future__ import annotations

import json
import threading
import time
from collections.abc import Callable
from typing import Any

from tatolab.runtime._parent_process_bridge import EscalateRequestError
from tatolab.sdk import log

SECONDS_BETWEEN_TWO_TELLINGS = 0.25
"""The least time between two tellings: a client reads the graph no more often than about twice a
second, and a node may report its progress every frame."""


class BackgroundWorkToldToTheParent:
    """Tells the newest report through `request_from_parent`, on a daemon thread of its own."""

    def __init__(self, request_from_parent: Callable[[dict[str, Any]], Any]) -> None:
        self._request_from_parent = request_from_parent
        self._reported = threading.Condition()
        self._newest_report = 0
        self._newest_pieces_json = "[]"
        self._thread: threading.Thread | None = None

    def tell(self, report_number: int, pieces_json: str) -> None:
        """Take report `report_number` to tell, unless a newer one was taken. Never waits."""
        with self._reported:
            if report_number <= self._newest_report:
                return
            self._newest_report = report_number
            self._newest_pieces_json = pieces_json
            if self._thread is None:
                self._thread = threading.Thread(
                    target=self._tell_each_change, name="background-work-reports", daemon=True
                )
                self._thread.start()
            self._reported.notify()

    def _tell_each_change(self) -> None:
        told: str | None = "[]"
        refused_last_time = False
        while True:
            with self._reported:
                while self._newest_pieces_json == told:
                    self._reported.wait()
                newest = self._newest_pieces_json
            try:
                self._request_from_parent(
                    {"op": "set_node_background_work", "background_work": json.loads(newest)}
                )
                told = newest
                refused_last_time = False
            except EscalateRequestError as refusal:
                # One that timed out may have been taken, so what the parent holds isn't known.
                told = None
                if not refused_last_time:
                    log.error(
                        "the parent did not take what this node does in the background; it is told again",
                        error=str(refusal),
                    )
                refused_last_time = True
            time.sleep(SECONDS_BETWEEN_TWO_TELLINGS)
