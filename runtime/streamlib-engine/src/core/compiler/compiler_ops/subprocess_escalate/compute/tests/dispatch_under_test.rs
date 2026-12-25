// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The dispatches a test describes by surface id, and the
//! `declare_frame_program` ops they become, run as a helper's
//! `kernel.dispatch()` and a pass list of dispatches run.

use super::super::super::FrameProgramEpochsOfOneNode;
use super::super::super::handle_lifecycle::EscalateHandleRegistry;
use super::super::super::pass_lists::handle_declare_frame_program;
use super::super::compute_kernel_ops::SuppliedComputeBinding;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateResponse;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateComputeBindingKind, EscalateRequestDeclareFrameProgram, EscalateRequestDispatchPass,
    EscalateRequestDispatchPassBinding, EscalateRequestFrameProgramResource, EscalateRequestPass,
};
use crate::core::context::GpuContextLimitedAccess;

/// One resource a test's dispatch binds, by surface id.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct DispatchBindingUnderTest {
    pub(super) kind: EscalateComputeBindingKind,
    pub(super) name: String,
    pub(super) target_id: String,
}

/// One dispatch of a list a test describes.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct BatchedDispatchUnderTest {
    pub(super) bindings: Vec<DispatchBindingUnderTest>,
    pub(super) group_count_x: u32,
    pub(super) group_count_y: u32,
    pub(super) group_count_z: u32,
    pub(super) kernel_id: String,
    pub(super) push_constants_hex: String,
}

/// A list of dispatches a test sends as one `declare_frame_program` op.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct DispatchBatchUnderTest {
    pub(super) dispatches: Vec<BatchedDispatchUnderTest>,
    pub(super) request_id: String,
}

/// One dispatch a test sends on its own, as a list of it alone.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct OneDispatchUnderTest {
    pub(super) bindings: Vec<DispatchBindingUnderTest>,
    pub(super) group_count_x: u32,
    pub(super) group_count_y: u32,
    pub(super) group_count_z: u32,
    pub(super) kernel_id: String,
    pub(super) push_constants_hex: String,
    pub(super) request_id: String,
}

/// `bindings` as the binding planner takes them.
pub(super) fn supplied_of(
    bindings: &[DispatchBindingUnderTest],
) -> Vec<SuppliedComputeBinding<&str, &str>> {
    bindings
        .iter()
        .map(|binding| SuppliedComputeBinding {
            name: binding.name.as_str(),
            kind: binding.kind,
            target: binding.target_id.as_str(),
        })
        .collect()
}

/// `dispatches` as the one `declare_frame_program` op they are, every surface
/// named once in the list's resources.
pub(super) fn frame_program_of(
    request_id: String,
    dispatches: Vec<BatchedDispatchUnderTest>,
) -> EscalateRequestDeclareFrameProgram {
    let mut surface_ids: Vec<String> = Vec::new();
    let mut resource_of = |surface_id: &str| {
        let index = surface_ids
            .iter()
            .position(|named| named == surface_id)
            .unwrap_or_else(|| {
                surface_ids.push(surface_id.to_string());
                surface_ids.len() - 1
            });
        u32::try_from(index).expect("a test names a handful of surfaces")
    };
    let passes = dispatches
        .into_iter()
        .map(|dispatch| {
            EscalateRequestPass::Dispatch(EscalateRequestDispatchPass {
                name: None,
                kernel_id: dispatch.kernel_id,
                bindings: dispatch
                    .bindings
                    .iter()
                    .map(|binding| EscalateRequestDispatchPassBinding {
                        kind: binding.kind,
                        name: binding.name.clone(),
                        resource: resource_of(&binding.target_id),
                    })
                    .collect(),
                group_count_x: dispatch.group_count_x,
                group_count_y: dispatch.group_count_y,
                group_count_z: dispatch.group_count_z,
                push_constants_hex: dispatch.push_constants_hex,
                enable_bit: None,
                slots: Default::default(),
            })
        })
        .collect();
    EscalateRequestDeclareFrameProgram {
        resources: surface_ids
            .into_iter()
            .map(EscalateRequestFrameProgramResource::SurfaceId)
            .collect(),
        passes,
        selectors: Vec::new(),
        extent: None,
        frame_number: None,
        request_id,
        program: None,
    }
}

/// Run `dispatch` alone, as a helper's `kernel.dispatch()` sends it.
pub(super) fn run_one_dispatch(
    sandbox: &GpuContextLimitedAccess,
    rid: String,
    dispatch: OneDispatchUnderTest,
) -> EscalateResponse {
    run_one_dispatch_of_the_helper(sandbox, &EscalateHandleRegistry::new(), rid, dispatch)
}

/// Run `dispatch` alone, as `helper`'s `kernel.dispatch()` sends it.
pub(super) fn run_one_dispatch_of_the_helper(
    sandbox: &GpuContextLimitedAccess,
    helper: &EscalateHandleRegistry,
    rid: String,
    dispatch: OneDispatchUnderTest,
) -> EscalateResponse {
    let OneDispatchUnderTest {
        bindings,
        group_count_x,
        group_count_y,
        group_count_z,
        kernel_id,
        push_constants_hex,
        request_id,
    } = dispatch;
    handle_declare_frame_program(
        sandbox,
        helper,
        &FrameProgramEpochsOfOneNode::default(),
        rid,
        frame_program_of(
            request_id,
            vec![BatchedDispatchUnderTest {
                bindings,
                group_count_x,
                group_count_y,
                group_count_z,
                kernel_id,
                push_constants_hex,
            }],
        ),
    )
}

/// Run `batch` as one pass list of dispatches.
pub(super) fn run_a_dispatch_batch(
    sandbox: &GpuContextLimitedAccess,
    rid: String,
    batch: DispatchBatchUnderTest,
) -> EscalateResponse {
    handle_declare_frame_program(
        sandbox,
        &EscalateHandleRegistry::new(),
        &FrameProgramEpochsOfOneNode::default(),
        rid,
        frame_program_of(batch.request_id, batch.dispatches),
    )
}
