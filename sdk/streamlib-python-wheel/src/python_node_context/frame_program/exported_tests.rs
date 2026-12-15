// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The handle `exported` answers for a ring: the frame the latest frame
//! published through that ring under the declaration that frame ran, of
//! the extent that frame ran at, made again once closed, and kept for the
//! frame it was made of alone.

use std::sync::Arc;

use pyo3::prelude::*;
use pyo3::types::PyDict;
use streamlib::sdk::context::{GpuPoolClaimTableSharedRows, GpuPoolSlotFrameDescriptorBody};
use streamlib::sdk::iceoryx2::{FrameProgramAnsweredExportedFrame, FrameProgramTickOutcome};
use streamlib_surface_client::{GpuPoolClaimTableHandOver, GpuPoolClaimTableRowLeasedToASlot};

use super::PythonFrameProgram;
use super::tests::{StandInEngine, answered, run_against_a_stand_in_parent_preparing};
use crate::python_helper_process_pixel_exchange::HelperProcessGpuExchangeClient;

/// The pool every frame the stand-in engine exports is of.
const THE_EXPORTS_POOL: [u8; 16] = [9; 16];

/// The row of the pool's claim table every exported frame is of.
const THE_EXPORTS_ROW: u32 = 3;

/// A stand-in engine answering each tick as submitted, publishing through
/// the program's first resource the frame of generation `tick` of the slot
/// [`THE_EXPORTS_ROW`] of [`THE_EXPORTS_POOL`] is leased to.
fn an_engine_exporting_each_ticks_frame() -> StandInEngine {
    StandInEngine::answering(|delta| {
        let mut answer = answered(delta, FrameProgramTickOutcome::Submitted);
        answer.exported[0] = FrameProgramAnsweredExportedFrame::of(
            0,
            &GpuPoolSlotFrameDescriptorBody {
                pool: THE_EXPORTS_POOL,
                slot: THE_EXPORTS_ROW,
                generation: delta.tick,
                timeline_value: 0,
                image_layout: 0,
            },
        );
        answer.exported_count = 1;
        answer
    })
}

/// Hand `exchange_client` the claim table of [`THE_EXPORTS_POOL`], its row
/// [`THE_EXPORTS_ROW`] leased to the slot `slot-of-the-ring`, answering the
/// engine's side of the table, which the test holds while it runs.
fn the_exports_claim_table_handed_to(
    exchange_client: &Arc<HelperProcessGpuExchangeClient>,
) -> GpuPoolClaimTableSharedRows {
    let engine_side = GpuPoolClaimTableSharedRows::create("frame-program-exports")
        .expect("the engine's side of the claim table");
    let row_lease_number = engine_side.rows()[THE_EXPORTS_ROW as usize].begin_a_lease();
    exchange_client
        .adopt_a_claim_table_hand_over_of_a_test(
            THE_EXPORTS_POOL,
            &engine_side,
            GpuPoolClaimTableHandOver {
                claimant_column_index: 2,
                rows_leased_to_slots: vec![GpuPoolClaimTableRowLeasedToASlot {
                    row_index: THE_EXPORTS_ROW,
                    pool_slot_key: "slot-of-the-ring".to_string(),
                    row_lease_number,
                }],
            },
        )
        .expect("the helper adopts the claim table");
    engine_side
}

/// Run `source` against [`an_engine_exporting_each_ticks_frame`], the
/// exports' claim table handed to the helper, then `prepare` handed the
/// program `"blur"` and the globals the source runs in.
fn run_exporting(
    source: &str,
    prepare: impl FnOnce(&Bound<'_, PythonFrameProgram>, &Bound<'_, PyDict>),
) {
    let engine = an_engine_exporting_each_ticks_frame();
    let mut claim_table = None;
    run_against_a_stand_in_parent_preparing(&engine, source, |exchange_client, globals| {
        claim_table = Some(the_exports_claim_table_handed_to(exchange_client));
        let program = globals
            .get_item("program")
            .unwrap()
            .unwrap()
            .cast_into::<PythonFrameProgram>()
            .unwrap();
        prepare(&program, globals);
    });
    drop(claim_table);
}

/// A program drawing into the texture it exports through `ring`, of the
/// program's extent, 64 by 32, shifted right by one.
const DECLARE_AN_EXPORT_OF_THE_EXTENT: &str = r#"
replies.append(retained(epoch=1, arena_bytes=0, slots=[]))
with program.declare(extent=(64, 32)) as declaration:
    exported = declaration.export_of_the_extent(ring, shift=1)
    declaration.draw(paint, bindings={}, color_targets=[exported], extent=declaration.of_the_extent(shift=1), vertex_count=3, push_constants=bytes(16))
"#;

/// The handle of an export following the program's extent is of the
/// extent the frame that published it ran at, not the declaration's.
#[test]
fn an_export_following_the_extent_is_handed_over_at_the_extent_its_frame_ran_at() {
    run_exporting(
        &format!(
            r#"{DECLARE_AN_EXPORT_OF_THE_EXTENT}
with program.frame() as frame:
    frame.set_extent(48, 24)
handle = program.exported(ring)
assert handle.surface_id == "slot-of-the-ring#1", handle.surface_id
assert (handle.width, handle.height) == (24, 12), (handle.width, handle.height)
"#
        ),
        |_, _| {},
    );
}

/// The handle `exported` answered is answered again until it is closed;
/// once closed, a new handle of the same frame is made.
#[test]
fn a_closed_export_handle_is_made_again() {
    run_exporting(
        &format!(
            r#"{DECLARE_AN_EXPORT_OF_THE_EXTENT}
with program.frame():
    pass
handle = program.exported(ring)
assert program.exported(ring) is handle
handle.close()
made_again = program.exported(ring)
assert made_again is not handle
assert made_again.surface_id == "slot-of-the-ring#1"
assert (made_again.width, made_again.height) == (32, 16), (made_again.width, made_again.height)
"#
        ),
        |_, _| {},
    );
}

/// Declared again, the program names no frame its earlier declaration
/// exported: a ring its first resource now exports through, and the ring
/// that resource exported through before, each answer nothing until a
/// frame of the new declaration runs.
#[test]
fn a_program_declared_again_hands_over_no_frame_an_earlier_declaration_exported() {
    run_exporting(
        &format!(
            r#"{DECLARE_AN_EXPORT_OF_THE_EXTENT}
with program.frame():
    pass
assert program.exported(ring).surface_id == "slot-of-the-ring#1"
moved_to = types.SimpleNamespace(
    output_pool_key="another-node-output-texture-ring",
    depth=3,
    texture_format="rgba8_unorm",
    texture_usage=["render_attachment", "texture_binding"],
)
replies.append(retained(epoch=2, arena_bytes=0, slots=[]))
with program.declare() as declaration_again:
    moved = declaration_again.export(moved_to, 16, 16)
    declaration_again.draw(paint, bindings={{}}, color_targets=[moved], extent=(16, 16), vertex_count=3, push_constants=bytes(16))
for asked_for in (moved_to, ring):
    nothing = raised(lambda: program.exported(asked_for))
    assert isinstance(nothing, RuntimeError) and "exported nothing" in str(nothing), repr(nothing)
with program.frame():
    pass
assert program.exported(moved_to).surface_id == "slot-of-the-ring#2"
"#
        ),
        |_, _| {},
    );
}

/// A handle made of the frame tick 1 exported, while tick 2 ran, is
/// answered to the call that asked for it, and never for tick 2's frame.
#[test]
fn a_handle_made_while_a_later_frame_ran_is_not_kept_for_the_later_frame() {
    run_exporting(
        &format!(
            r#"{DECLARE_AN_EXPORT_OF_THE_EXTENT}
with program.frame():
    pass
named_while_tick_2_ran = program.exported(ring)
assert named_while_tick_2_ran.surface_id == "slot-of-the-ring#1", named_while_tick_2_ran.surface_id
latest = program.exported(ring)
assert latest.surface_id == "slot-of-the-ring#2", latest.surface_id
"#
        ),
        |program, globals| {
            let globals = globals.clone().unbind();
            program
                .get()
                .while_the_next_export_is_named
                .set(Box::new(move || {
                    Python::attach(|python| {
                        python
                            .run(
                                c"with program.frame():\n    pass\n",
                                Some(globals.bind(python)),
                                None,
                            )
                            .expect("tick 2 runs while tick 1's export is named");
                    });
                }));
        },
    );
}
