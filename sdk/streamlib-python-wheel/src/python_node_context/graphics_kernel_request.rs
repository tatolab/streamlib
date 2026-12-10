// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A graphics kernel a node asked for in its frame, built off the frame thread: the frame gets the
//! request back at once and draws with the kernel once it is ready.

use std::sync::{Arc, Mutex, MutexGuard};

use pyo3::create_exception;
use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use pyo3::types::PyDict;

use crate::python_helper_process_pixel_exchange::HelperProcessGpuExchangeClient;
use crate::python_node_context::kernels::{PythonGraphicsKernel, ReflectedKernelBinding};

create_exception!(
    tatolab.runtime._engine,
    GraphicsKernelNotReady,
    PyRuntimeError,
    "The graphics kernel is still being built; draw with it once `state` is \"ready\"."
);
create_exception!(
    tatolab.runtime._engine,
    GraphicsKernelRefused,
    PyRuntimeError,
    "The engine refused to build the graphics kernel; `refusal` says why."
);

/// Where a requested graphics kernel's build is.
enum GraphicsKernelBuild {
    /// The engine is building it.
    Building,
    /// The engine built it; no frame has taken it yet.
    Built {
        kernel_id: String,
        reflected_binding_kinds: Vec<ReflectedKernelBinding>,
    },
    /// A frame took it, and every frame after takes the same kernel.
    Ready(Py<PythonGraphicsKernel>),
    /// The engine refused it, in these words.
    Refused(String),
}

/// A graphics kernel asked for in a frame, built off the frame thread.
///
/// `state` is `"building"` until the engine has built the kernel, then `"ready"`, or
/// `"refused"` with `refusal` saying why. `kernel()` hands back the kernel once it is ready, the
/// same object every time, and raises `GraphicsKernelNotReady` while it is building and
/// `GraphicsKernelRefused` once it was refused, so a frame polls `state` and draws something
/// else meanwhile. A graphics kernel lives as long as the GPU context, so a request dropped while
/// building owes nothing.
#[pyclass(name = "GraphicsKernelRequest", module = "tatolab.stream", frozen)]
pub(crate) struct PythonGraphicsKernelRequest {
    build: Arc<Mutex<GraphicsKernelBuild>>,
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        expect(dead_code, reason = "only the Linux and macOS builds use it")
    )]
    push_constant_size: u32,
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        expect(dead_code, reason = "only the Linux and macOS builds use it")
    )]
    helper_process_exchange_client: Arc<HelperProcessGpuExchangeClient>,
}

fn locked(build: &Mutex<GraphicsKernelBuild>) -> MutexGuard<'_, GraphicsKernelBuild> {
    build
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl PythonGraphicsKernelRequest {
    /// Start building the kernel `registration` names on a thread of its own, and hand back the
    /// request at once. The thread waits on the parent's answer with the interpreter released, as
    /// any escalate round trip does, and the parent builds it on its kernel build worker, so
    /// neither the frame nor its draws wait for the compile.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn building(
        registration: Py<PyDict>,
        push_constant_size: u32,
        helper_process_exchange_client: Arc<HelperProcessGpuExchangeClient>,
    ) -> Self {
        let build = Arc::new(Mutex::new(GraphicsKernelBuild::Building));
        let answered = Arc::clone(&build);
        let client = Arc::clone(&helper_process_exchange_client);
        let spawned = std::thread::Builder::new()
            .name("graphics-kernel-build".to_owned())
            .spawn(move || {
                let built =
                    crate::python_attached_from_any_thread::attached_from_any_thread(|python| {
                        client
                            .registered_graphics_kernel(python, registration.bind(python))
                            .map_err(|refusal| refusal.to_string())
                    })
                    .unwrap_or_else(|| Err("the Python interpreter is shutting down".to_owned()));
                *locked(&answered) = match built {
                    Ok((kernel_id, reflected_binding_kinds)) => GraphicsKernelBuild::Built {
                        kernel_id,
                        reflected_binding_kinds,
                    },
                    Err(words) => GraphicsKernelBuild::Refused(words),
                };
            });
        if let Err(failure) = spawned {
            *locked(&build) = GraphicsKernelBuild::Refused(format!(
                "no thread could be started to build the graphics kernel: {failure}"
            ));
        }
        Self {
            build,
            push_constant_size,
            helper_process_exchange_client,
        }
    }
}

#[pymethods]
impl PythonGraphicsKernelRequest {
    /// `"building"`, `"ready"` or `"refused"`.
    #[getter]
    fn state(&self) -> &'static str {
        match &*locked(&self.build) {
            GraphicsKernelBuild::Building => "building",
            GraphicsKernelBuild::Built { .. } | GraphicsKernelBuild::Ready(_) => "ready",
            GraphicsKernelBuild::Refused(_) => "refused",
        }
    }

    /// Why the engine refused to build the kernel, or `None` while it builds or once it is ready.
    #[getter]
    fn refusal(&self) -> Option<String> {
        match &*locked(&self.build) {
            GraphicsKernelBuild::Refused(words) => Some(words.clone()),
            _ => None,
        }
    }

    /// The kernel, once it is ready: the same object every time.
    fn kernel(&self, python: Python<'_>) -> PyResult<Py<PythonGraphicsKernel>> {
        let mut build = locked(&self.build);
        let kernel = match std::mem::replace(&mut *build, GraphicsKernelBuild::Building) {
            GraphicsKernelBuild::Building => {
                return Err(GraphicsKernelNotReady::new_err(
                    "the graphics kernel is still being built; draw with it once `state` is \
                     \"ready\"",
                ));
            }
            GraphicsKernelBuild::Refused(words) => {
                let refused = GraphicsKernelRefused::new_err(words.clone());
                *build = GraphicsKernelBuild::Refused(words);
                return Err(refused);
            }
            GraphicsKernelBuild::Ready(kernel) => kernel,
            GraphicsKernelBuild::Built {
                kernel_id,
                reflected_binding_kinds,
            } => Py::new(
                python,
                PythonGraphicsKernel {
                    kernel_id,
                    push_constant_size: self.push_constant_size,
                    reflected_binding_kinds,
                    helper_process_exchange_client: Arc::clone(
                        &self.helper_process_exchange_client,
                    ),
                },
            )?,
        };
        *build = GraphicsKernelBuild::Ready(kernel.clone_ref(python));
        Ok(kernel)
    }
}
