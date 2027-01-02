// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The native half of `rust-function-node-fixture`, imported as
//! `rust_function_node_fixture._rust_function_node_fixture_native`: a stateless, a stateful and a gating
//! Rust function node, each handed to the Python half as its declaration, and a thread that marks
//! blocks and values of its node.

use std::time::Duration;

use pyo3::prelude::*;
use tatolab_module_sdk::function_node::{
    FunctionNodeRecord, State, Stateful, UnreadMessage, function_node,
};
use tatolab_module_sdk::{ModuleHost, ModuleHostNodeOutputTextureRequest};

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

/// Whether the C library gave this thread the thread locals of the library the running engine is
/// in, which it allocates as a thread first touches one; always false off Linux.
fn this_thread_has_the_engines_thread_locals() -> bool {
    #[cfg(target_os = "linux")]
    {
        unsafe extern "C" fn look_at_a_library(
            library: *mut libc::dl_phdr_info,
            _size: libc::size_t,
            has_them: *mut std::ffi::c_void,
        ) -> std::ffi::c_int {
            // SAFETY: the C library hands a live description, whose name ends with a zero byte or
            // is null, and `has_them` is the caller's.
            unsafe {
                let name = (*library).dlpi_name;
                let is_the_engine = !name.is_null()
                    && std::ffi::CStr::from_ptr(name)
                        .to_bytes()
                        .windows(b"/_engine.".len())
                        .any(|part| part == b"/_engine.");
                if is_the_engine && !(*library).dlpi_tls_data.is_null() {
                    *has_them.cast::<bool>() = true;
                }
            }
            0
        }
        let mut has_them = false;
        // SAFETY: the callback writes the `bool` it is handed, live for the call.
        unsafe {
            libc::dl_iterate_phdr(Some(look_at_a_library), (&raw mut has_them).cast());
        }
        has_them
    }
    #[cfg(not(target_os = "linux"))]
    false
}

/// Mark, on a thread of its own as a sound device's callback has, a block inside another and a
/// value every few milliseconds, until the node whose module host table `module_host_table` is
/// stops. Another value says whether marking had the thread allocated the engine's thread locals.
/// Another thread asks the engine for a texture as often, which does allocate them.
#[pyfunction]
fn mark_until_its_node_stops(module_host_table: &Bound<'_, PyAny>) -> PyResult<()> {
    let module_host = ModuleHost::from_python_module_host_table_capsule(module_host_table)?;
    let asking_host = ModuleHost::from_python_module_host_table_capsule(module_host_table)?;
    std::thread::spawn(move || {
        while !asking_host.stop_requested() {
            ask_the_engine_for_a_texture(&asking_host);
            std::thread::sleep(Duration::from_millis(5));
        }
    });
    std::thread::spawn(move || {
        while !module_host.stop_requested() {
            let _outer = module_host.timed_block("fill the device");
            let _inner = module_host.timed_block("convert");
            module_host.report_value("samples waiting", 480.5);
            module_host.report_value(
                "has the engine's thread locals",
                f64::from(u8::from(this_thread_has_the_engines_thread_locals())),
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    });
    Ok(())
}

/// Ask the engine for a texture on the thread that called, the interpreter released meanwhile.
#[pyfunction]
fn ask_the_engine_with_the_interpreter_released(
    python: Python<'_>,
    module_host_table: &Bound<'_, PyAny>,
) -> PyResult<()> {
    let module_host = ModuleHost::from_python_module_host_table_capsule(module_host_table)?;
    python.detach(|| ask_the_engine_for_a_texture(&module_host));
    Ok(())
}

fn ask_the_engine_for_a_texture(module_host: &ModuleHost) {
    module_host
        .acquire_texture_from_node_output_pool(&ModuleHostNodeOutputTextureRequest {
            pool_key: "filled",
            rotation_depth: 2,
            width: 16,
            height: 16,
            texture_format: "rgba8_unorm",
            usage: &["texture_binding", "copy_dst"],
        })
        .expect("the engine has a texture");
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
    module.add_function(wrap_pyfunction!(
        ask_the_engine_with_the_interpreter_released,
        module
    )?)?;
    Ok(())
}
