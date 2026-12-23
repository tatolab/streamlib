// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a project's step coordinator does once the process's GPU is lost.

use std::sync::Weak;

use super::NextStepOpening;
use crate::core::Error;
use crate::core::context::GpuContext;
use crate::core::descriptors::PinType;
use crate::core::graph::{GraphNode, GraphNodeWithComponents, StateComponent};
use crate::core::runtime::LoadedProjectInThisRuntime;

/// The process's GPU is lost, told in the words that name it: every wait of the
/// coordinator ends with it, and the project is shut down once, for it.
#[derive(Debug)]
pub(super) struct GpuLost(String);

impl GpuLost {
    /// The loss `refusal` tells.
    pub(super) fn told_by(refusal: Error) -> Self {
        Self(refusal.to_string())
    }

    /// The loss a step was not opened for, in the `words` that name the GPU.
    pub(super) fn in_words(words: String) -> Self {
        Self(words)
    }
}

/// Why no step opens where reading the project's frames failed with
/// `gpu_failure`: the GPU is lost, or taken for hung.
pub(super) fn no_step_opens_after(project_gpu: &GpuContext, gpu_failure: Error) -> NextStepOpening {
    match project_gpu.device().refuse_where_it_is_lost() {
        Err(lost) => NextStepOpening::TheGpuIsLost(lost.to_string()),
        Ok(()) => NextStepOpening::TheGpuFailed(gpu_failure.to_string()),
    }
}

/// Fail each node of the project that works on the GPU for `lost`, then ask for
/// the project's shutdown for it, which ends the waits of its helper
/// processes on what the lost GPU never signals.
pub(super) fn shut_the_project_down_for_the_lost_gpu(
    project: &Weak<LoadedProjectInThisRuntime>,
    GpuLost(lost): &GpuLost,
) {
    let Some(project) = project.upgrade() else {
        return;
    };
    project.compiler.scope_reading(|graph| {
        for node in graph.traversal().v(()).iter() {
            if let Some(state) = node
                .get::<StateComponent>()
                .map(StateComponent::clone_inner)
                && (state.whether_it_works_on_the_gpu().it_does()
                    || has_a_port_carrying_a_texture(node))
            {
                state.fail_for_the_lost_gpu(lost);
            }
        }
    });
    tracing::error!("the project is shut down: {lost}");
    project.ask_for_this_projects_shutdown(lost);
}

/// Whether `node` reads or writes a Texture, which its helper process may map
/// on the GPU without asking the engine for anything.
fn has_a_port_carrying_a_texture(node: &GraphNode) -> bool {
    node.ports
        .inputs
        .iter()
        .chain(&node.ports.outputs)
        .filter_map(|port| port.pin.as_ref())
        .any(|pin| matches!(pin.pin_type, PinType::Texture { .. }))
}
