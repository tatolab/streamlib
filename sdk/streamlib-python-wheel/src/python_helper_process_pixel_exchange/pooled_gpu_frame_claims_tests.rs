// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use pyo3::types::{PyDict, PyList};
use streamlib::sdk::context::GpuPoolSlotFrameDescriptorBody;

use super::*;
use crate::python_surface_share_service_for_tests::SurfaceShareUnderTest;

/// A run's reply names, for each texture it bound, the layout it left it in
/// and, for one it wrote with a completion timeline, the value its submission
/// signals as a decimal string: both land on the descriptor of the acquired
/// frame the helper then writes. An entry naming no value leaves the frame's
/// value as it was.
#[test]
fn a_runs_reply_stamps_its_layout_and_completion_value_on_the_acquired_frame() {
    let share = SurfaceShareUnderTest::start("run-reply-stamps");
    let exchange_client = share.exchange_client_labeled("run-reply-stamps-under-test");
    let frame = GpuPoolSlotFrameDescriptorBody {
        pool: [4; 16],
        slot: 0,
        generation: 2,
        timeline_value: 0,
        image_layout: 0,
    };
    exchange_client
        .gpu_pool_claim_tables
        .note_an_acquired_pooled_frame("slot-a#2", frame);
    exchange_client
        .gpu_pool_claim_tables
        .note_an_acquired_pooled_frame("slot-b#2", frame);

    Python::attach(|python| {
        let written_with_a_value = PyDict::new(python);
        written_with_a_value
            .set_item("surface_id", "slot-a#2")
            .unwrap();
        written_with_a_value.set_item("image_layout", 2).unwrap();
        written_with_a_value
            .set_item("timeline_value", "18446744073709551615")
            .unwrap();
        let bound_with_none = PyDict::new(python);
        bound_with_none.set_item("surface_id", "slot-b#2").unwrap();
        bound_with_none.set_item("image_layout", 5).unwrap();
        let run_response = PyDict::new(python);
        run_response
            .set_item(
                "texture_layouts_after_the_run",
                PyList::new(python, [written_with_a_value, bound_with_none]).unwrap(),
            )
            .unwrap();
        exchange_client.note_the_texture_layouts_a_run_left(run_response.as_any());
    });

    let written = exchange_client
        .descriptor_of_the_pooled_gpu_frame_named("slot-a#2")
        .expect("the written frame is known");
    assert_eq!(
        (written.image_layout, written.timeline_value),
        (2, u64::MAX)
    );
    let bound = exchange_client
        .descriptor_of_the_pooled_gpu_frame_named("slot-b#2")
        .expect("the bound frame is known");
    assert_eq!((bound.image_layout, bound.timeline_value), (5, 0));
}
