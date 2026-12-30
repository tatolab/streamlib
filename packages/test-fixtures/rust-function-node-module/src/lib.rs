// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The native half of `rust-function-node-fixture`, imported as
//! `rust_function_node_fixture._rust_function_node_fixture_native`: a stateless, a stateful and a gating
//! Rust function node, each handed to the Python half as its declaration, and a thread that marks
//! blocks and values of its node.

use std::time::Duration;

use pyo3::prelude::*;
use tatolab_module_sdk::ModuleHost;
use tatolab_module_sdk::function_node::{
    FunctionNodeRecord, State, Stateful, UnreadMessage, function_node,
};

#[function_node]
#[meta(description = "`x` scaled by `gain`, then moved by `offset`.")]
fn scale_and_offset(x: f64, #[pin_default(0.5)] gain: f64, #[pin_default(0.5)] offset: f64) -> f64 {
    x * gain + offset
}

/// How far a `CountsItsOwnCalls` has counted.
#[derive(Clone, Copy, Default, FunctionNodeRecord)]
struct CallsCountedSoFar {
    calls: f64,
}

/// How much a `CountsItsOwnCalls` counts each call by.
#[derive(Clone, Copy, FunctionNodeRecord)]
struct CountsItsOwnCallsConfig {
    step: f64,
}

impl Default for CountsItsOwnCallsConfig {
    fn default() -> Self {
        Self { step: 1.0 }
    }
}

#[function_node]
#[meta(description = "The number of times it was called, counted by the config's `step`.")]
fn counts_its_own_calls(
    config: CountsItsOwnCallsConfig,
    previous: State<CallsCountedSoFar>,
) -> Stateful<f64, CallsCountedSoFar> {
    let calls = previous.calls + config.step;
    (calls, CallsCountedSoFar { calls })
}

#[function_node]
#[meta(description = "`value` handed on unread while `open`, and nothing while closed.")]
fn rust_gate(value: UnreadMessage, #[pin_default(true)] open: bool) -> Option<UnreadMessage> {
    open.then_some(value)
}

/// Mark, on a thread of its own as a sound device's callback has, a block inside another and a
/// value every few milliseconds, until the node whose module host table `module_host_table` is
/// stops.
#[pyfunction]
fn mark_until_its_node_stops(module_host_table: &Bound<'_, PyAny>) -> PyResult<()> {
    let module_host = ModuleHost::from_python_module_host_table_capsule(module_host_table)?;
    std::thread::spawn(move || {
        while !module_host.stop_requested() {
            let _outer = module_host.timed_block("fill the device");
            let _inner = module_host.timed_block("convert");
            module_host.report_value("samples waiting", 480.5);
            std::thread::sleep(Duration::from_millis(5));
        }
    });
    Ok(())
}

#[pymodule]
fn _rust_function_node_fixture_native(module: &Bound<'_, PyModule>) -> PyResult<()> {
    let python = module.py();
    module.add(
        "ScaleAndOffset",
        scale_and_offset_function_node_declaration().to_python_declaration(python)?,
    )?;
    module.add(
        "CountsItsOwnCalls",
        counts_its_own_calls_function_node_declaration().to_python_declaration(python)?,
    )?;
    module.add(
        "RustGate",
        rust_gate_function_node_declaration().to_python_declaration(python)?,
    )?;
    module.add_function(wrap_pyfunction!(mark_until_its_node_stops, module)?)?;
    Ok(())
}
