# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Rust function nodes, declared from the module's native half, and what it does from native code."""

from tatolab.sdk import node

from rust_function_node_fixture import _rust_function_node_fixture_native

ScaleAndOffset = node.rust_function(_rust_function_node_fixture_native.ScaleAndOffset)
CountsItsOwnCalls = node.rust_function(_rust_function_node_fixture_native.CountsItsOwnCalls)
RustGate = node.rust_function(_rust_function_node_fixture_native.RustGate)

mark_until_its_node_stops = _rust_function_node_fixture_native.mark_until_its_node_stops

ask_the_engine_with_the_interpreter_released = (
    _rust_function_node_fixture_native.ask_the_engine_with_the_interpreter_released
)

__all__ = [
    "CountsItsOwnCalls",
    "RustGate",
    "ScaleAndOffset",
    "ask_the_engine_with_the_interpreter_released",
    "mark_until_its_node_stops",
]
