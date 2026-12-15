// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A selector on a dispatch's storage-buffer binding chooses, tick by tick,
//! between an imported storage buffer and a tensor the node holds, with no
//! declaration between: a tick choosing the node's tensor names no frame for
//! the import, and one choosing the import names the frame it reads.

use super::a_retained_program_s_imported_storage_buffer_tests::{
    DOUBLE_THE_POINTS_SLANG, ELEMENTS, a_dispatch, a_doubled_tensor, a_points_frame_filled,
    elements_of,
};
use super::retained_frame_program_under_test::{
    HelperDeclaringPrograms, a_compute_kernel, a_delta_of, a_program, choosing, generation_of,
    importing,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_sandbox_test_fixture::a_gpu;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestFrameProgramResource, EscalateRequestFrameProgramSelector,
    EscalateRequestImportedKind, EscalateRequestImportedPerFrame, EscalateRequestSelectedBinding,
    EscalateRequestSelectorChooses,
};
use crate::core::test_support::LiveSurfaceShareServiceForATest;
use crate::iceoryx2::FrameProgramTickOutcome;

/// Each element of the tensor the node holds in the import's place.
const HELD_BY_THE_NODE: f32 = 7.0;

/// The selector choosing what `source_points` reads.
const POINTS_OR_THE_NODE_S: &str = "points or the node's";

/// The import, at candidate 0, read the tick it is chosen, and the node's
/// tensor, at candidate 1, read the ticks it is, in turn across four ticks
/// of one declaration.
///
/// Red with the selector refused on a storage-buffer binding, or with a tick
/// choosing the node's tensor refused for the import it names no frame for.
#[test]
fn a_selector_on_a_storage_buffer_binding_chooses_an_import_or_a_tensor_the_node_holds() {
    let gpu = a_gpu();
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let helper = HelperDeclaringPrograms::of_the_node_over(
        "points_or_the_node_s",
        GpuContextLimitedAccess::new(gpu),
    );
    let points = a_points_frame_filled(&helper);
    let held = a_doubled_tensor(&helper, "held-by-the-node");
    let held_elements = vec![HELD_BY_THE_NODE; ELEMENTS];
    // SAFETY: a host-visible storage buffer is mapped for its lifetime, and
    // nothing has been submitted that reads or writes it yet.
    unsafe {
        std::ptr::copy_nonoverlapping(
            held_elements.as_ptr(),
            held.mapped_ptr() as *mut f32,
            ELEMENTS,
        )
    };
    let doubled = a_doubled_tensor(&helper, "doubled-points-or-the-node-s");
    let double = a_compute_kernel(&helper, DOUBLE_THE_POINTS_SLANG);
    let kept = helper.declare_ok(a_program(
        "points or the node's",
        vec![
            EscalateRequestFrameProgramResource::Imported(EscalateRequestImportedPerFrame {
                kind: EscalateRequestImportedKind::StorageBuffer,
                format: "float32".to_string(),
                usage: Vec::new(),
                shape: vec![ELEMENTS as u64],
            }),
            EscalateRequestFrameProgramResource::SurfaceId("held-by-the-node".to_string()),
            EscalateRequestFrameProgramResource::SurfaceId(
                "doubled-points-or-the-node-s".to_string(),
            ),
        ],
        vec![a_dispatch(
            &double,
            &[("source_points", 0), ("doubled_points", 2)],
        )],
        vec![EscalateRequestFrameProgramSelector {
            name: POINTS_OR_THE_NODE_S.to_string(),
            pass: 0,
            chooses: EscalateRequestSelectorChooses::Binding(EscalateRequestSelectedBinding {
                name: "source_points".to_string(),
                element: 0,
            }),
            candidates: vec![0, 1],
        }],
    ));

    let the_points_doubled: Vec<f32> = (0..ELEMENTS)
        .map(|index| (index as f32 + 0.5) * 2.0)
        .collect();
    let the_node_s_doubled = vec![HELD_BY_THE_NODE * 2.0; ELEMENTS];
    for (tick, reads_the_import) in [(1, false), (2, true), (3, false), (4, true)] {
        let mut delta = a_delta_of(&kept, tick);
        if reads_the_import {
            delta.imported[0] = importing(&points, generation_of(&points));
        }
        choosing(
            &mut delta,
            &kept,
            POINTS_OR_THE_NODE_S,
            u8::from(!reads_the_import),
        );
        let ran = helper.tick_ran(&delta);
        assert_eq!(ran.outcome(), Some(FrameProgramTickOutcome::Completed));
        let expected = if reads_the_import {
            &the_points_doubled
        } else {
            &the_node_s_doubled
        };
        assert_eq!(
            &elements_of(&doubled),
            expected,
            "tick {tick} reads {}",
            if reads_the_import {
                "the imported points"
            } else {
                "the node's tensor"
            }
        );
    }
}
