# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What this helper answers its parent of a node's computed value builds and of a setup that
raised."""

from __future__ import annotations

import traceback
from typing import Any, Optional

from tatolab.runtime._engine import BuildsOfANodeScopeComputedValue
from tatolab.sdk import DeviceRefused


def computed_value_builds_on_the_escalate_wire(
    builds: BuildsOfANodeScopeComputedValue,
) -> "dict[str, Any]":
    """How the builds of one computed value stand, as `set_computed_value_builds`
    carries them: its latest build's failure by its own kind, `None` while none
    failed."""
    last_build = builds.last_build
    latest_build_failed: "Optional[dict[str, Any]]" = None
    if last_build.state == "failed":
        latest_build_failed = {"kind": last_build.failure}
        if last_build.failure != "read_a_computed_value_not_yet_built":
            latest_build_failed["why"] = last_build.why
    return {
        "declared": builds.declared,
        "has_a_value": builds.has_a_value,
        "building_again": builds.building_again,
        "latest_build_failed": latest_build_failed,
    }


def setup_refusal_reply_for(setup_failure: Exception) -> "dict[str, Any]":
    """The parent's answer to a `setup()` that raised `setup_failure`: its words and traceback,
    and, for a `tatolab.sdk.DeviceRefused`, why the device refused and the device's own words,
    so the node shows the device's kind rather than a refused setup."""
    reply: "dict[str, Any]" = {
        "rpc": "error",
        "error": f"{setup_failure}\n{traceback.format_exc()}",
    }
    if isinstance(setup_failure, DeviceRefused):
        reply["device_refused"] = setup_failure.why
        reply["device_refused_words"] = setup_failure.words
    return reply
