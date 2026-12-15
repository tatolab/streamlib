// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A retained program's imported pixel buffer on a storage-buffer binding is
//! refused at declare, naming the pass, the binding and the resource,
//! whether the binding names it or a selector names it as a candidate: a
//! storage-buffer binding binds only a tensor storage buffer the graph
//! holds, which no pixel buffer is. A copy takes an imported pixel buffer.

use super::super::super::pass_lists::resolve_a_frame_program;
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestCopyPass, EscalateRequestDeclareFrameProgram, EscalateRequestDispatchPass,
    EscalateRequestDispatchPassBinding, EscalateRequestFrameProgramResource,
    EscalateRequestFrameProgramSelector, EscalateRequestImportedKind,
    EscalateRequestImportedPerFrame, EscalateRequestPass, EscalateRequestSelectedBinding,
    EscalateRequestSelectorChooses,
};

/// A kernel writing one value into each element of the tensor it binds.
const FILL_TENSOR_SLANG: &str = "\
[[vk::binding(0, 0)]] RWStructuredBuffer<float> filled_tensor;
[numthreads(64, 1, 1)]
void main(uint3 invocation : SV_DispatchThreadID) {
    filled_tensor[invocation.x] = 1.0;
}
";

/// An imported slot of a `bgra32` pixel buffer.
fn an_imported_pixel_buffer() -> EscalateRequestFrameProgramResource {
    EscalateRequestFrameProgramResource::Imported(EscalateRequestImportedPerFrame {
        kind: EscalateRequestImportedKind::PixelBuffer,
        format: "bgra32".to_string(),
        usage: Vec::new(),
        shape: Vec::new(),
    })
}

/// The retained program `program` of `resources`, `passes` and `selectors`.
fn a_retained_program(
    program: &str,
    resources: Vec<EscalateRequestFrameProgramResource>,
    passes: Vec<EscalateRequestPass>,
    selectors: Vec<EscalateRequestFrameProgramSelector>,
) -> EscalateRequestDeclareFrameProgram {
    EscalateRequestDeclareFrameProgram {
        program: Some(program.to_string()),
        resources,
        passes,
        selectors,
        extent: None,
        frame_number: None,
        request_id: format!("declare {program}"),
    }
}

/// The dispatch `tensor pass` of `kernel_id`, its `filled_tensor` storage
/// buffer bound to the resource at `resource`.
fn filling_the_tensor_at(kernel_id: &str, resource: u32) -> EscalateRequestPass {
    EscalateRequestPass::Dispatch(EscalateRequestDispatchPass {
        name: Some("tensor pass".to_string()),
        kernel_id: kernel_id.to_string(),
        bindings: vec![EscalateRequestDispatchPassBinding {
            kind: EscalateComputeBindingKind::StorageBuffer,
            name: "filled_tensor".to_string(),
            resource,
        }],
        group_count_x: 1,
        group_count_y: 1,
        group_count_z: 1,
        push_constants_hex: String::new(),
        enable_bit: None,
        slots: Default::default(),
    })
}

/// The refusal of `declaration`, which must be refused.
fn refusal_of_resolving(
    sandbox: &GpuContextLimitedAccess,
    declaration: EscalateRequestDeclareFrameProgram,
) -> String {
    match resolve_a_frame_program(sandbox, &EscalateHandleRegistry::new(), declaration) {
        Ok(_) => panic!("the declaration was resolved"),
        Err(refusal) => refusal.to_string(),
    }
}

/// A storage-buffer binding naming an imported pixel buffer is refused at
/// declare, naming the pass, the binding and the resource.
///
/// Red with the check reverted: the declaration is resolved, and every tick
/// enabling the pass resolves the binding through the parent-wide buffer
/// map, which holds no pixel buffer, and is refused.
#[test]
fn a_storage_buffer_binding_naming_an_imported_pixel_buffer_is_refused() {
    let sandbox = a_gpu_sandbox();
    let fill_tensor = register_slang_kernel(&sandbox, FILL_TENSOR_SLANG);
    let refusal = refusal_of_resolving(
        &sandbox,
        a_retained_program(
            "pixel buffer as a tensor",
            vec![an_imported_pixel_buffer()],
            vec![filling_the_tensor_at(&fill_tensor, 0)],
            Vec::new(),
        ),
    );
    assert_eq!(
        refusal,
        "GPU operation failed: tensor pass: GPU operation failed: binding `filled_tensor` names resource 0, which is \
         a pixel buffer, and the storage buffer it is bound to binds only a tensor storage buffer \
         the graph holds"
    );
}

/// A selector naming an imported pixel buffer as a candidate of a
/// storage-buffer binding is refused at declare, naming the selector, the
/// pass and the candidate.
///
/// Red with the check reverted: the declaration is resolved, and every tick
/// choosing the pixel buffer is refused as the binding resolves it.
#[test]
fn a_selector_s_imported_pixel_buffer_candidate_for_a_storage_buffer_is_refused() {
    let sandbox = a_gpu_sandbox();
    let fill_tensor = register_slang_kernel(&sandbox, FILL_TENSOR_SLANG);
    let refusal = refusal_of_resolving(
        &sandbox,
        a_retained_program(
            "choosing a pixel buffer as a tensor",
            vec![
                EscalateRequestFrameProgramResource::SurfaceId("a-tensor".to_string()),
                an_imported_pixel_buffer(),
            ],
            vec![filling_the_tensor_at(&fill_tensor, 0)],
            vec![EscalateRequestFrameProgramSelector {
                name: "tensor".to_string(),
                pass: 0,
                chooses: EscalateRequestSelectorChooses::Binding(EscalateRequestSelectedBinding {
                    name: "filled_tensor".to_string(),
                    element: 0,
                }),
                candidates: vec![0, 1],
            }],
        ),
    );
    assert_eq!(
        refusal,
        "GPU operation failed: tensor pass: GPU operation failed: selector `tensor` names resource 1 as a candidate, \
         which is a pixel buffer, and the storage buffer it chooses for binds only a tensor \
         storage buffer the graph holds"
    );
}

/// A copy from an imported pixel buffer is resolved: a copy takes a pixel
/// buffer as its source.
///
/// Red with the storage-buffer refusal reaching every pass: the copy, which
/// binds nothing, is refused.
#[test]
fn a_copy_from_an_imported_pixel_buffer_is_resolved() {
    let sandbox = a_gpu_sandbox();
    let resolved = resolve_a_frame_program(
        &sandbox,
        &EscalateHandleRegistry::new(),
        a_retained_program(
            "copying a pixel buffer",
            vec![
                an_imported_pixel_buffer(),
                EscalateRequestFrameProgramResource::SurfaceId("copy-destination".to_string()),
            ],
            vec![EscalateRequestPass::Copy(EscalateRequestCopyPass {
                name: Some("copy pass".to_string()),
                source: 0,
                destination: 1,
                enable_bit: None,
            })],
            Vec::new(),
        ),
    );
    if let Err(refusal) = resolved {
        panic!("the copy from an imported pixel buffer was refused: {refusal}");
    }
}
