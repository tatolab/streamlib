// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A texture a helper acquires to draw into with a renderer of its own.

use super::batches_held_back_under_test::SIDE;
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestAcquireTexture;

/// The process id of a helper other than this process.
pub(super) const ANOTHER_HELPERS_PROCESS_ID: u32 = u32::MAX;

/// The surface id of a render target acquired by the helper of `registry`,
/// which runs in the process `helper_process_id`.
pub(super) fn a_texture_acquired_by_the_helper(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    helper_process_id: u32,
) -> String {
    let what_the_node_reaches = WhatAHelperPlacedNodeReaches {
        process_id_of_the_helper: Some(helper_process_id),
        ..Default::default()
    };
    let acquired = handle_escalate_op(
        sandbox,
        registry,
        &what_the_node_reaches,
        EscalateRequest::AcquireTexture(EscalateRequestAcquireTexture {
            depth: None,
            mip_level_count: None,
            texture_shape: None,
            request_id: "acquired-texture".to_string(),
            width: SIDE,
            height: SIDE,
            format: TextureFormat::Rgba8Unorm.wire_name().to_string(),
            node_output_pool: None,
            copied_into_by_a_frame_program: false,
            stays_in_the_node: false,
            usage: vec!["render_attachment".to_string(), "copy_src".to_string()],
        }),
    );
    match acquired {
        Some(EscalateResponse::Ok(acquired)) => acquired.handle_id,
        refused => panic!("acquire_texture was refused: {refused:?}"),
    }
}
