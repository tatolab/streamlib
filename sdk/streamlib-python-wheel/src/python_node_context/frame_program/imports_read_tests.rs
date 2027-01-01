// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The frame each import of a frame that ran read, by the surface id it is
//! published under: one this helper acquired from its own pool, and one a
//! message brought it, whatever became of the frame's slot since.

use std::sync::Arc;

use pyo3::prelude::*;
use pyo3::types::{PyCFunction, PyDict};
use streamlib::sdk::iceoryx2::{FrameProgramDeltaImportedSlot, FrameProgramTickOutcome};

use super::tests::{
    A_FRAME_THIS_HELPER_READ, StandInEngine, answered, let_the_next_tick_wait_a_moment,
    run_against_a_stand_in_parent_preparing,
};
use crate::python_helper_process_pixel_exchange::HelperProcessGpuExchangeClient;
use crate::python_helper_scheduling_loop::{
    a_picture_was_left_undrawn, run_as_the_next_call_of_the_per_frame_function,
};

/// The source declaring the program every test here runs: a `video` and a
/// `mask` it imports, and a `held` texture that is no import.
const DECLARE_TWO_IMPORTS: &str = r#"
replies.append(retained(epoch=1, arena_bytes=0, slots=[], imports=[0, 1]))
with program.declare() as declaration:
    video = declaration.imported("video", "texture", "rgba8_unorm", ["texture_binding"])
    mask = declaration.imported("mask", "texture", "rgba8_unorm", ["texture_binding"])
    held = declaration.transient("held", 8, 8, "rgba8_unorm", ["texture_binding"])
"#;

/// A stand-in engine reading what each tick names, but for its second tick,
/// in which `mask` reads the frame its first named, as where the GPU still
/// writes the second.
fn an_engine_reading_the_first_ticks_mask_twice() -> StandInEngine {
    let masks_first_frame = std::cell::Cell::new(FrameProgramDeltaImportedSlot::NONE);
    StandInEngine::answering(move |delta| {
        let mut answer = answered(delta, FrameProgramTickOutcome::Submitted);
        answer.imports_read = delta.imported;
        if delta.tick == 1 {
            masks_first_frame.set(delta.imported[1]);
        } else if delta.tick == 2 {
            answer.imports_read[1] = masks_first_frame.get();
        }
        answer
    })
}

/// Set `acquire_generation(generation)` in `globals`: it has the helper
/// acquire that frame of the slot [`A_FRAME_THIS_HELPER_READ`] is of.
pub(super) fn let_the_source_acquire_a_generation(
    exchange_client: &Arc<HelperProcessGpuExchangeClient>,
    globals: &Bound<'_, PyDict>,
) {
    let python = globals.py();
    let acquiring_client = Arc::clone(exchange_client);
    let acquire_generation = PyCFunction::new_closure(
        python,
        None,
        None,
        move |arguments, _keywords| -> PyResult<()> {
            let generation: u64 = arguments.get_item(0)?.extract()?;
            let acquired = PyDict::new(arguments.py());
            acquired.set_item("pool", "0102030405060708090a0b0c0d0e0f10")?;
            acquired.set_item("slot", 3)?;
            acquired.set_item("generation", generation.to_string())?;
            acquiring_client.note_the_pooled_frame_an_acquire_answered(
                &format!("camera-slot-3#{generation}"),
                Some(acquired.as_any()),
            )
        },
    )
    .unwrap();
    globals
        .set_item("acquire_generation", acquire_generation)
        .unwrap();
}

/// A frame that ran says which frame of this helper's own pool each import
/// read: the one it named, or the one named before where the engine read
/// that, though the slot was handed out again for a newer one since; and none
/// for an import it named no frame for, or before it ran.
///
/// Red with the id looked up in the claim tables this helper was handed: a
/// frame it acquired is in none, so the first frame says `None`. Red with the
/// id of the newest frame of the slot, or of the frame named, answered: the
/// second frame says it read generation 9.
#[test]
fn a_frame_that_ran_says_which_acquired_frame_each_import_read() {
    let engine = an_engine_reading_the_first_ticks_mask_twice();
    run_against_a_stand_in_parent_preparing(
        &engine,
        &format!(
            r#"{DECLARE_TWO_IMPORTS}
with program.frame() as frame:
    frame.import_frame(mask, "{A_FRAME_THIS_HELPER_READ}")
    assert frame.surface_id_read_by(mask) is None, "it has not run"
assert frame.surface_id_read_by(mask) == "{A_FRAME_THIS_HELPER_READ}", frame.surface_id_read_by(mask)
assert frame.surface_id_read_by(video) is None

acquire_generation(9)
with program.frame() as behind:
    behind.import_frame(mask, "camera-slot-3#9")
assert behind.surface_id_read_by(mask) == "{A_FRAME_THIS_HELPER_READ}", behind.surface_id_read_by(mask)
with program.frame() as caught_up:
    caught_up.import_frame(mask, "camera-slot-3#9")
assert caught_up.surface_id_read_by(mask) == "camera-slot-3#9", caught_up.surface_id_read_by(mask)

no_import = raised(lambda: behind.surface_id_read_by(held))
assert isinstance(no_import, ValueError), repr(no_import)
"#
        ),
        let_the_source_acquire_a_generation,
    );
}

/// A tick the engine ran and never answered in time still had it await the
/// frame the tick named, which a later tick reads: the third tick here says it
/// read generation 9, which only the unanswered second one named.
///
/// Red with an unanswered tick noting nothing: the third tick reads a frame
/// nobody named, and asking which raises.
#[test]
fn a_frame_only_an_unanswered_tick_named_is_known_once_a_later_one_reads_it() {
    let the_second_ticks_mask = std::cell::Cell::new(FrameProgramDeltaImportedSlot::NONE);
    let engine = StandInEngine::answering_some(move |delta| {
        if delta.tick == 2 {
            the_second_ticks_mask.set(delta.imported[1]);
            return None;
        }
        let mut answer = answered(delta, FrameProgramTickOutcome::Submitted);
        answer.imports_read = delta.imported;
        if delta.tick == 3 {
            answer.imports_read[1] = the_second_ticks_mask.get();
        }
        Some(answer)
    });
    run_against_a_stand_in_parent_preparing(
        &engine,
        &format!(
            r#"{DECLARE_TWO_IMPORTS}
def name(surface_id):
    with program.frame() as frame:
        frame.import_frame(mask, surface_id)
    return frame

name("{A_FRAME_THIS_HELPER_READ}")
acquire_generation(9)
the_next_tick_waits_a_moment(program)
unanswered = raised(lambda: name("camera-slot-3#9"))
assert isinstance(unanswered, FrameProgramRefused), repr(unanswered)
acquire_generation(11)
later = name("camera-slot-3#11")
assert later.surface_id_read_by(mask) == "camera-slot-3#9", later.surface_id_read_by(mask)
"#
        ),
        |exchange_client, globals| {
            let_the_source_acquire_a_generation(exchange_client, globals);
            let_the_next_tick_wait_a_moment(globals);
        },
    );
}

/// A frame the engine says an import read, and this node named in no frame,
/// raises where it is asked for, and leaves the frame that ran and its other
/// import as they are.
///
/// Red with `None` answered for it: the node takes it for an import it named
/// no frame for.
#[test]
fn a_frame_nobody_named_raises_where_it_is_asked_for() {
    let engine = StandInEngine::answering(|delta| {
        let mut answer = answered(delta, FrameProgramTickOutcome::Submitted);
        answer.imports_read = delta.imported;
        answer.imports_read[1].generation = 99;
        answer
    });
    run_against_a_stand_in_parent_preparing(
        &engine,
        &format!(
            r#"{DECLARE_TWO_IMPORTS}
with program.frame() as frame:
    frame.import_frame(video, "{A_FRAME_THIS_HELPER_READ}")
    frame.import_frame(mask, "{A_FRAME_THIS_HELPER_READ}")
assert frame.tick == 1, frame.tick
assert frame.surface_id_read_by(video) == "{A_FRAME_THIS_HELPER_READ}", frame.surface_id_read_by(video)
nobody_named = raised(lambda: frame.surface_id_read_by(mask))
assert isinstance(nobody_named, RuntimeError), repr(nobody_named)
for part in ("0102030405060708090a0b0c0d0e0f10", "slot 3", "generation 99", "'blur'", "tick 1"):
    assert part in str(nobody_named).replace('"', "'"), str(nobody_named)
"#
        ),
        |_, _| {},
    );
}

/// Set `a_message_brings(pool_slot_key, generation)` in `globals`: it leases the
/// camera's row to that slot, publishes the frame through it and has the helper
/// read it, as a message carrying the frame does.
#[cfg(any(target_os = "linux", target_os = "windows"))]
fn let_a_message_bring_a_frame(
    exchange_client: &Arc<HelperProcessGpuExchangeClient>,
    globals: &Bound<'_, PyDict>,
) {
    use streamlib::sdk::context::{GpuPoolClaimTableSharedRows, GpuPoolSlotFrameDescriptorBody};
    use streamlib_surface_client::{GpuPoolClaimTableHandOver, GpuPoolClaimTableRowLeasedToASlot};

    const THE_CAMERAS_POOL: [u8; 16] = [7; 16];
    const THE_CAMERAS_ROW: u32 = 5;

    let python = globals.py();
    let reading_client = Arc::clone(exchange_client);
    let cameras_side = GpuPoolClaimTableSharedRows::create("frame-program-imports-read")
        .expect("the camera's side of the claim table");
    let a_message_brings = PyCFunction::new_closure(
        python,
        None,
        None,
        move |arguments, _keywords| -> PyResult<()> {
            let pool_slot_key: String = arguments.get_item(0)?.extract()?;
            let generation: u64 = arguments.get_item(1)?.extract()?;
            let row = &cameras_side.rows()[THE_CAMERAS_ROW as usize];
            let row_lease_number = row.begin_a_lease();
            row.publish_generation(generation);
            reading_client
                .adopt_a_claim_table_hand_over_of_a_test(
                    THE_CAMERAS_POOL,
                    &cameras_side,
                    GpuPoolClaimTableHandOver {
                        claimant_column_index: 2,
                        rows_leased_to_slots: vec![GpuPoolClaimTableRowLeasedToASlot {
                            row_index: THE_CAMERAS_ROW,
                            pool_slot_key,
                            row_lease_number,
                        }],
                    },
                )
                .expect("the helper adopts the claim table");
            let brought = GpuPoolSlotFrameDescriptorBody {
                pool: THE_CAMERAS_POOL,
                slot: THE_CAMERAS_ROW,
                generation,
                timeline_value: 0,
                image_layout: 0,
            };
            let claimed =
                reading_client.note_and_claim_the_pooled_gpu_frame_a_read_carries(brought)?;
            assert!(claimed.is_some(), "the claim table covers the frame");
            reading_client.note_the_message_that_brought_a_pooled_gpu_frame(&brought, None);
            Ok(())
        },
    )
    .unwrap();
    globals
        .set_item("a_message_brings", a_message_brings)
        .unwrap();
}

/// A frame a message brought is answered by the id it was read under, though
/// its claim table row was leased to another slot since.
///
/// Red with only the frames this helper acquired remembered: the first frame
/// says `None`. Red with the id made from the slot its row is leased to now:
/// the second frame says it read generation 4 of `slot-after`, a frame that
/// was never published.
#[cfg(any(target_os = "linux", target_os = "windows"))]
#[test]
fn a_frame_that_ran_says_which_frame_a_message_brought_each_import_read() {
    let engine = an_engine_reading_the_first_ticks_mask_twice();
    run_against_a_stand_in_parent_preparing(
        &engine,
        &format!(
            r#"{DECLARE_TWO_IMPORTS}
a_message_brings("slot-before", 4)
with program.frame() as frame:
    frame.import_frame(mask, "slot-before#4")
assert frame.surface_id_read_by(mask) == "slot-before#4", frame.surface_id_read_by(mask)

a_message_brings("slot-after", 6)
with program.frame() as behind:
    behind.import_frame(mask, "slot-after#6")
assert behind.surface_id_read_by(mask) == "slot-before#4", behind.surface_id_read_by(mask)
"#
        ),
        let_a_message_bring_a_frame,
    );
}

/// Run `script` against `engine`, `as_the_next_run(run)` in its globals beside
/// [`let_the_source_acquire_a_generation`]'s: it calls `run` as the node's next
/// run and says whether that left something undrawn.
fn run_a_nodes_runs_against(engine: &StandInEngine, script: &str) {
    run_against_a_stand_in_parent_preparing(engine, script, |exchange_client, globals| {
        let_the_source_acquire_a_generation(exchange_client, globals);
        let as_the_next_run = PyCFunction::new_closure(
            globals.py(),
            None,
            None,
            |arguments, _keywords| -> PyResult<bool> {
                let run = arguments.get_item(0)?;
                run_as_the_next_call_of_the_per_frame_function(|| run.call0().map(drop))?;
                Ok(a_picture_was_left_undrawn())
            },
        )
        .unwrap();
        globals
            .set_item("as_the_next_run", as_the_next_run)
            .unwrap();
    });
}

/// A frame that read an earlier picture than the one it named has its node run
/// again though no input arrives; one that read the picture it named does not.
///
/// Red without the note: a node whose inputs fall silent then never draws the
/// newest picture it was handed.
#[test]
fn a_picture_the_gpu_still_wrote_has_its_node_run_again() {
    run_a_nodes_runs_against(
        &an_engine_reading_the_first_ticks_mask_twice(),
        &format!(
            r#"{DECLARE_TWO_IMPORTS}
def left_undrawn_by_a_run_naming(surface_id):
    def run():
        with program.frame() as frame:
            frame.import_frame(mask, surface_id)
    return as_the_next_run(run)

assert not left_undrawn_by_a_run_naming("{A_FRAME_THIS_HELPER_READ}")
acquire_generation(9)
assert left_undrawn_by_a_run_naming("camera-slot-3#9"), "it read the one before"
assert not left_undrawn_by_a_run_naming("camera-slot-3#9"), "it caught up"
"#
        ),
    );
}

/// A frame on a thread the node started leaves nothing its node running again
/// would draw.
#[test]
fn a_frame_on_a_thread_of_the_nodes_own_does_not_have_its_node_run_again() {
    run_a_nodes_runs_against(
        &an_engine_reading_the_first_ticks_mask_twice(),
        &format!(
            r#"import threading
{DECLARE_TWO_IMPORTS}
read = []
def naming_on_a_thread(surface_id):
    def draw():
        with program.frame() as frame:
            frame.import_frame(mask, surface_id)
        read.append(frame.surface_id_read_by(mask))
    def run():
        drawing = threading.Thread(target=draw)
        drawing.start()
        drawing.join()
    return run

assert not as_the_next_run(naming_on_a_thread("{A_FRAME_THIS_HELPER_READ}"))
acquire_generation(9)
assert not as_the_next_run(naming_on_a_thread("camera-slot-3#9"))
assert read == ["{A_FRAME_THIS_HELPER_READ}"] * 2, read
"#
        ),
    );
}

/// A dropped frame has its node run again whether it named a picture or drew
/// from values alone, as text it was handed.
#[test]
fn a_dropped_frame_that_named_no_picture_has_its_node_run_again() {
    run_a_nodes_runs_against(
        &StandInEngine::answering(|delta| {
            answered(
                delta,
                if delta.tick == 1 {
                    FrameProgramTickOutcome::DroppedAtTheFramesInFlightBudget
                } else {
                    FrameProgramTickOutcome::Submitted
                },
            )
        }),
        &format!(
            r#"{DECLARE_TWO_IMPORTS}
dropped = []
def run():
    try:
        with program.frame():
            pass
    except BaseException as drop:
        dropped.append(type(drop).__name__)

assert as_the_next_run(run)
assert dropped == ["FrameDroppedAtTheFramesInFlightBudget"], dropped
assert not as_the_next_run(run)
assert len(dropped) == 1, dropped
"#
        ),
    );
}

/// A delta names the message that brought each frame, so the engine copies a
/// pixel buffer sent again under its id once more; and none for a frame this
/// node acquired, or wrote in place since a message brought it, which is copied
/// every tick: written through its own mapping, or by a conversion, a copy or a
/// staged edit it has the engine run.
///
/// Red with one number for every message: the frame sent again is taken for the
/// one copied before. Red with any of the four writes noting nothing: the tick
/// after it names the message whose pixels this node wrote over. Red with the
/// message looked up as the frame is named: a frame named and then written in one
/// tick still names it. Red with the writes not counted: a slot reading the frame
/// before is not known to need its copy again.
#[cfg(any(target_os = "linux", target_os = "windows"))]
#[test]
fn a_delta_names_the_message_that_brought_each_frame() {
    let engine = StandInEngine::answering_each(FrameProgramTickOutcome::Submitted);
    run_against_a_stand_in_parent_preparing(
        &engine,
        &format!(
            r#"{DECLARE_TWO_IMPORTS}
def tick():
    with program.frame() as frame:
        frame.import_frame(video, "{A_FRAME_THIS_HELPER_READ}")
        frame.import_frame(mask, "slot-before#4")

a_message_brings("slot-before", 4)
tick()
tick()
for door in ("mapping", "conversion", "copy", "staged edit"):
    a_message_brings("slot-before", 4)
    tick()
    replies.append({{"handle_id": "slot-before#4", "gpu_times_of_completed_batches": []}})
    this_node_writes("slot-before#4", door)
    replies.clear()
    tick()
a_message_brings("slot-before", 4)
with program.frame() as frame:
    frame.import_frame(mask, "slot-before#4")
    this_node_writes("slot-before#4", "mapping")
"#
        ),
        |exchange_client, globals| {
            let_a_message_bring_a_frame(exchange_client, globals);
            let writing_client = Arc::clone(exchange_client);
            let this_node_writes = PyCFunction::new_closure(
                globals.py(),
                None,
                None,
                move |arguments, _keywords| -> PyResult<()> {
                    let (written, door): (String, String) = arguments.extract()?;
                    let python = arguments.py();
                    match door.as_str() {
                        "mapping" => writing_client
                            .writes_wait_for_the_gpu_reads(python)
                            .wait_for_the_reads_of(python, &written),
                        "conversion" => {
                            writing_client.convert_surface_into(python, "nv12", &written, None)
                        }
                        "copy" => {
                            writing_client.copy_surface_to_surface(python, "picture", &written)
                        }
                        _ => writing_client
                            .copy_a_staged_edit_back_with_no_timeline_of_a_test(python, &written),
                    }
                },
            )
            .unwrap();
            globals
                .set_item("this_node_writes", this_node_writes)
                .unwrap();
        },
    );

    let writes_counted = std::cell::Cell::new(0);
    let messages_named = || {
        let delta = engine.next_delta();
        writes_counted.set(delta.writes_of_brought_frames);
        let messages = delta.message_that_brought_each_import;
        [messages[0], messages[1]]
    };
    let first = messages_named();
    assert_eq!(first[0], 0, "no message brought the frame it acquired");
    assert_ne!(first[1], 0, "a message brought the mask");
    assert_eq!(messages_named(), first, "the same message's frame");
    assert_eq!(writes_counted.get(), 0, "this node wrote nothing yet");
    let mut before = first[1];
    for door in ["mapping", "conversion", "copy", "staged edit"] {
        let sent_again = messages_named()[1];
        assert!(sent_again > before, "sent again before the {door}");
        before = sent_again;
        assert_eq!(messages_named(), [0, 0], "written through the {door}");
    }
    assert_eq!(messages_named(), [0, 0], "written once it was named");
    assert_eq!(writes_counted.get(), 5, "one for each write");
}
