// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A retained program's tick may leave an imported slot all zero, naming no
//! frame for it: the tick imports nothing for the slot, and runs where no
//! pass it runs reads the slot, each pass naming it disabled or reading
//! another candidate its selector chooses. A pass the tick runs that reads
//! the slot is refused, naming the pass and the slot.

use super::super::super::pass_lists::{FrameProgramTick, handle_one_tick, resolve_a_frame_program};
use super::retained_frame_program_under_test::{
    CYAN_RGBA, HelperDeclaringPrograms, RED, RED_RGBA, a_delta_of, a_draw, a_draw_pass,
    a_fixed_square, a_program, a_registered_texture, a_surface, an_imported_texture, choosing,
    enabled_by, refusal_of,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_sandbox_test_fixture::a_gpu;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestDeclareFrameProgram, EscalateRequestFrameProgramSelector,
    EscalateRequestSelectedBinding, EscalateRequestSelectorChooses,
};
use crate::core::test_support::LiveSurfaceShareServiceForATest;
use crate::iceoryx2::{
    FrameProgramDeltaImportedSlot, FrameProgramPassEnableBits, FrameProgramTickOutcome,
    FrameProgramTickRefusal,
};

const SIDE: u32 = 64;

/// The program `name` of resource 0 imported and resource 1 `seen`: pass
/// 0, `"paint seen"`, paints `seen` red, and pass 1, `"invert the import"`,
/// run by enable bit 0, samples the import into `seen` inverted.
fn a_program_reading_the_import_when_enabled(
    helper: &HelperDeclaringPrograms,
    name: &str,
    seen: &str,
) -> EscalateRequestDeclareFrameProgram {
    let mut paint = a_draw(&helper.paint, 1, None, Some(RED), a_fixed_square(SIDE));
    paint.name = Some("paint seen".to_string());
    let mut invert = enabled_by(
        a_draw(&helper.invert, 1, Some(0), None, a_fixed_square(SIDE)),
        0,
    );
    invert.name = Some("invert the import".to_string());
    a_program(
        name,
        vec![an_imported_texture("rgba8_unorm"), a_surface(seen)],
        vec![a_draw_pass(paint), a_draw_pass(invert)],
        Vec::new(),
    )
}

/// A tick naming no frame for an import runs where the pass reading it is
/// disabled, leaving what the passes it runs draw; enabled, the pass is
/// refused, naming it and the import.
///
/// Red with every slot claimed: the all-zero slot is refused as a frame no
/// claim table publishes, naming the import, and the tick runs nothing. Red
/// with the read answered as any refused run: the refusal names the pass
/// and no import.
#[test]
fn a_tick_naming_no_frame_for_an_import_runs_unless_a_pass_it_runs_reads_it() {
    let gpu = a_gpu();
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let helper = HelperDeclaringPrograms::of_the_node_over(
        "unnamed_import_reader",
        GpuContextLimitedAccess::new(gpu),
    );
    let _seen = a_registered_texture(&helper.sandbox, "unnamed-import-seen", SIDE);
    let kept = helper.declare_ok(a_program_reading_the_import_when_enabled(
        &helper,
        "unnamed import reader",
        "unnamed-import-seen",
    ));

    let mut disabled = a_delta_of(&kept, 1);
    assert_eq!(disabled.imported[0], FrameProgramDeltaImportedSlot::NONE);
    disabled.pass_enabled = FrameProgramPassEnableBits::default();
    helper.tick_ran(&disabled);
    helper.assert_every_pixel_of_is(
        "unnamed-import-seen",
        RED_RGBA,
        "the paint ran, and the disabled pass reading the import did not",
    );

    let enabled = a_delta_of(&kept, 2);
    let refused = helper.tick(&enabled);
    assert_eq!(refused.outcome(), Some(FrameProgramTickOutcome::Refused));
    assert_eq!(
        (
            refusal_of(&refused),
            refused.refused_pass,
            refused.refused_subject
        ),
        (
            Some(FrameProgramTickRefusal::ImportedSlotNamesNoFrame),
            1,
            0
        ),
        "the pass reading the import the tick names no frame for is refused, naming the import"
    );
}

/// The refusal of a pass reading an import the tick names no frame for
/// names the pass and the imported slot.
///
/// Red with an unnamed slot refused as the list's resources resolve: the
/// refusal names the resource and no pass. Red with the slot resolved to a
/// surface id naming it: the refusal is a failed lookup of that id.
#[test]
fn a_pass_reading_an_import_the_tick_names_no_frame_for_is_refused_naming_both() {
    let gpu = a_gpu();
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let helper = HelperDeclaringPrograms::of_the_node_over(
        "unnamed_import_named",
        GpuContextLimitedAccess::new(gpu),
    );
    let _seen = a_registered_texture(&helper.sandbox, "unnamed-import-named-seen", SIDE);
    let mut resolved = resolve_a_frame_program(
        &helper.sandbox,
        &helper.registry,
        a_program_reading_the_import_when_enabled(
            &helper,
            "unnamed import named",
            "unnamed-import-named-seen",
        ),
    )
    .expect("the program resolves");

    let response = handle_one_tick(
        &helper.sandbox,
        &helper.registry,
        "unnamed-import-named".to_string(),
        &mut resolved,
        FrameProgramTick::default(),
    );

    let EscalateResponse::Err(refusal) = response else {
        panic!("a pass reading an import no frame is named for ran: {response:?}");
    };
    assert!(
        refusal.message.contains("invert the import")
            && refusal
                .message
                .contains("the tick names no frame for the imported resource 0"),
        "the refusal names the pass and the slot: {}",
        refusal.message
    );
    assert!(
        !refusal.message.contains("resolve to a device texture"),
        "the refusal is the slot's, not a failed lookup of a surface: {}",
        refusal.message
    );
}

/// A tick naming no frame for an import runs where the selector of the pass
/// reading it chooses its other candidate.
///
/// Red with every slot claimed: the all-zero slot is refused as a frame no
/// claim table publishes, and the tick runs nothing.
#[test]
fn a_tick_naming_no_frame_for_an_import_its_selector_does_not_choose_runs() {
    let gpu = a_gpu();
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let helper = HelperDeclaringPrograms::of_the_node_over(
        "unnamed_import_unchosen",
        GpuContextLimitedAccess::new(gpu),
    );
    let _seen = a_registered_texture(&helper.sandbox, "unnamed-import-unchosen-seen", SIDE);
    let _red = a_registered_texture(&helper.sandbox, "unnamed-import-unchosen-red", SIDE);
    let paint = a_draw(&helper.paint, 2, None, Some(RED), a_fixed_square(SIDE));
    let invert = a_draw(&helper.invert, 1, Some(0), None, a_fixed_square(SIDE));
    let kept = helper.declare_ok(a_program(
        "unnamed import unchosen",
        vec![
            an_imported_texture("rgba8_unorm"),
            a_surface("unnamed-import-unchosen-seen"),
            a_surface("unnamed-import-unchosen-red"),
        ],
        vec![a_draw_pass(paint), a_draw_pass(invert)],
        vec![EscalateRequestFrameProgramSelector {
            name: "import or red".to_string(),
            pass: 1,
            chooses: EscalateRequestSelectorChooses::Binding(EscalateRequestSelectedBinding {
                name: "source_image".to_string(),
                element: 0,
            }),
            candidates: vec![0, 2],
        }],
    ));

    let mut delta = a_delta_of(&kept, 1);
    choosing(&mut delta, &kept, "import or red", 1);
    helper.tick_ran(&delta);
    helper.assert_every_pixel_of_is(
        "unnamed-import-unchosen-seen",
        CYAN_RGBA,
        "the red the selector chose in place of the import, inverted",
    );
}
