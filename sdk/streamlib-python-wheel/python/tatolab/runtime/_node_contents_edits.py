# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A node's edit of what it holds inside it, asked by the parent: the editor the node named is
called with the edit, and its answer is checked into the frame the parent waits on."""

from __future__ import annotations

import json
from typing import Any, Callable

from tatolab.stream import RuntimeContextFullAccess

from tatolab.runtime._engine import contents_editor_on_runtime_context


def a_contents_edit_refused(reason: str) -> "dict[str, Any]":
    """The answer refusing a contents edit for `reason`."""
    return {"rpc": "contents_edit_refused", "reason": reason}


def the_answer_to_a_contents_edit(
    full_access_context: RuntimeContextFullAccess,
    edit: Any,
    call_as_a_frame: "Callable[[Callable[[], Any]], Any]",
) -> "dict[str, Any]":
    """The answer to the parent's `edit` of what the node of `full_access_context` holds: the
    new value of each input its editor keeps the edit in, or why it was refused. The editor is
    called through `call_as_a_frame`, so it reads the node's inputs as a frame does."""
    editor = contents_editor_on_runtime_context(full_access_context)
    if editor is None:
        return a_contents_edit_refused("the node edits nothing it holds inside it")
    if not isinstance(edit, dict):
        return a_contents_edit_refused("the edit is not an object")
    try:
        input_values = call_as_a_frame(lambda: editor(edit))
    except Exception as refusal:
        return a_contents_edit_refused(str(refusal) or type(refusal).__name__)
    if not isinstance(input_values, dict) or not all(isinstance(name, str) for name in input_values):
        return a_contents_edit_refused("the node answered the edit with no `{input: value}` dict to keep it in")
    try:
        json.dumps(input_values, allow_nan=False)
    except (TypeError, ValueError) as not_json:
        return a_contents_edit_refused(f"the node answered the edit with values that are not JSON: {not_json}")
    return {"rpc": "contents_edited", "input_values": input_values}
