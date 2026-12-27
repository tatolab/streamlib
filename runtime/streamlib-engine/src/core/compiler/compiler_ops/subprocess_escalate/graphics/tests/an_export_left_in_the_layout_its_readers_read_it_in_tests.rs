// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A list that draws into a texture the engine exports for it leaves the
//! texture in the layout its readers read it in, so a reader recorded before
//! the list is submitted knows the layout it will find.

use super::graphics_draw_rendering_and_synchronization_tests::sampled_pass_draw_req;
use super::textures_the_engine_holds_for_a_list_tests::{
    an_export_through, inverting_set_up, run_ok, with_the_engine_holding,
};
use super::*;

/// An export drawn into is answered resting in `SHADER_READ_ONLY_OPTIMAL`,
/// the layout a draw samples it in, among the layouts the run leaves; a later
/// list sampling it by its id reads what was drawn.
///
/// Red without the list's closing barrier: the export is answered in
/// `COLOR_ATTACHMENT_OPTIMAL`, where the draw left it.
#[test]
fn an_export_drawn_into_is_answered_in_the_layout_a_draw_samples_it_in() {
    let Some(set_up) = inverting_set_up("export-layout") else {
        println!("an export's layout for its readers: no GPU — skipping");
        return;
    };
    if crate::core::test_support::skipped_for_want_of_memory_export(set_up.sandbox.host_inner()) {
        return;
    }
    let read_in = streamlib_consumer_rhi::VulkanLayout::SHADER_READ_ONLY_OPTIMAL.0;
    let exported = run_ok(
        &set_up.sandbox,
        &set_up.registry,
        with_the_engine_holding(
            batch_of_one(sampled_pass_draw_req(
                "",
                &set_up.inverting,
                &set_up.source_id,
                "exported",
            )),
            &[("exported", an_export_through("export-layout-pool"))],
        ),
    );
    let frames = exported
        .exported_frames
        .expect("the reply names the exported frame");
    let frame = &frames[0];
    let layouts = exported
        .texture_layouts_after_the_run
        .expect("the reply names the layouts the run leaves");
    let layout_of_the_frame = layouts
        .iter()
        .find(|layout| layout.surface_id == frame.handle_id)
        .map(|layout| layout.image_layout);
    assert_eq!(
        layout_of_the_frame,
        Some(read_in),
        "the export rests in the layout its readers sample it in"
    );

    run_ok(
        &set_up.sandbox,
        &set_up.registry,
        batch_of_one(sampled_pass_draw_req(
            "",
            &set_up.inverting,
            &frame.handle_id,
            &set_up.target_id,
        )),
    );
    set_up.assert_the_target_holds_the_seed("the export read back in the layout it rests in");
}
