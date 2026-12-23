// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a frame's answer names of the pixel buffers the GPU still copies out
//! of, against a stand-in engine: a CPU write of one asks the parent to wait
//! for the copy, by the surface id the declaration or the frame named it by,
//! and asks nothing once a later answer carries the tick's GPU time.

use std::sync::Arc;

use pyo3::prelude::*;
use pyo3::types::{PyCFunction, PyDict, PyTuple};
use streamlib::sdk::iceoryx2::{
    FrameProgramAnsweredGpuTime, FrameProgramDeltaImportedSlot, FrameProgramTickOutcome,
    FrameProgramTickRefusal,
};

use super::PythonFrameProgram;
use super::imports_read_tests::let_the_source_acquire_a_generation;
use super::pixel_buffers_read::TICKS_READING_PIXEL_BUFFERS_KEPT;
use super::tests::{
    A_FRAME_THIS_HELPER_READ, StandInEngine, answered, let_the_next_tick_wait_a_moment,
    run_against_a_stand_in_parent_preparing,
};
use crate::python_helper_process_pixel_exchange::PIXEL_BUFFERS_KEPT_WITH_THEIR_BATCH;

/// A program copying the import `camera` and the surface `cpu-pixels`, each
/// into a picture of its own: their places are 0 and 2.
const DECLARE_TWO_COPIES: &str = r#"
replies.append(retained(epoch=3, arena_bytes=0, slots=[], imports=[0]))
with program.declare() as declaration:
    camera = declaration.imported("camera", "pixel_buffer", "rgba32")
    declaration.copy(camera, "camera-picture")
    declaration.copy("cpu-pixels", "cpu-picture")
assert [resource.get("surface_id") for resource in sent[-1]["resources"]] == [
    None, "camera-picture", "cpu-pixels", "cpu-picture",
], sent[-1]["resources"]

def waits_a_write_asks(surface_id):
    asked_before = len(sent)
    replies.append({"handle_id": surface_id})
    write_the_pixel_buffer(surface_id)
    asked = sent[asked_before:]
    if not asked:
        replies.pop()
    return [(op["op"], op["surface_id"]) for op in asked]
"#;

/// Run `source` behind [`DECLARE_TWO_COPIES`] with `write_the_pixel_buffer`
/// in its globals: what a CPU write of the pixel buffer of a surface id waits
/// for first.
fn run_with_writes_of_pixel_buffers(engine: &StandInEngine, source: &str) {
    run_against_a_stand_in_parent_preparing(
        engine,
        &format!("{DECLARE_TWO_COPIES}{source}"),
        |exchange_client, globals| {
            let reading_client = Arc::clone(exchange_client);
            let exchange_client = Arc::clone(exchange_client);
            let write = PyCFunction::new_closure(
                globals.py(),
                None,
                None,
                move |arguments: &Bound<'_, PyTuple>, _: Option<&Bound<'_, PyDict>>| {
                    let surface_id: String = arguments.get_item(0)?.extract()?;
                    let python = arguments.py();
                    exchange_client
                        .writes_wait_for_the_gpu_reads(python)
                        .wait_for_the_reads_of(python, &surface_id)
                },
            )
            .unwrap();
            globals.set_item("write_the_pixel_buffer", write).unwrap();
            let_the_next_tick_wait_a_moment(globals);
            let_the_source_acquire_a_generation(&reading_client, globals);
            let records_kept = PyCFunction::new_closure(
                globals.py(),
                None,
                None,
                move |arguments: &Bound<'_, PyTuple>,
                      _: Option<&Bound<'_, PyDict>>|
                      -> PyResult<(usize, usize)> {
                    let program: Py<PythonFrameProgram> = arguments.get_item(0)?.extract()?;
                    let ticks = program.get().state.lock().ticks_reading_pixel_buffers.len();
                    Ok((ticks, reading_client.pixel_buffers_kept_with_their_batch()))
                },
            )
            .unwrap();
            globals.set_item("records_kept", records_kept).unwrap();
        },
    );
}

/// A write of a pixel buffer a tick's answer names asks the parent to wait
/// once: a surface by the id the declaration named, an import by the id of
/// the frame that tick read. One it does not name asks nothing.
///
/// Red with an answer's pixel buffers left unnoted: no write asks anything.
/// Red with an import noted by its stand-in: the write of the camera's frame
/// asks nothing.
#[test]
fn a_write_of_a_pixel_buffer_a_tick_still_reads_waits_for_the_engine_once() {
    let engine = StandInEngine::answering(|delta| {
        let mut answer = answered(delta, FrameProgramTickOutcome::Submitted);
        answer.imports_read = delta.imported;
        answer.pixel_buffers_read_after_the_answer[..2].copy_from_slice(&[2, 0]);
        answer
    });
    run_with_writes_of_pixel_buffers(
        &engine,
        &format!(
            r#"
assert waits_a_write_asks("cpu-pixels") == [], "no frame ran yet"
with program.frame() as frame:
    frame.import_frame(camera, "{A_FRAME_THIS_HELPER_READ}")
for surface_id in ("cpu-pixels", "{A_FRAME_THIS_HELPER_READ}"):
    asked = waits_a_write_asks(surface_id)
    assert asked == [("wait_for_the_gpu_reads_of_a_pixel_buffer", surface_id)], asked
    assert waits_a_write_asks(surface_id) == [], "the reads were waited for"
assert waits_a_write_asks("cpu-picture") == []
"#
        ),
    );
}

/// A write asks nothing once a later answer carries the GPU time of the tick
/// that read the pixel buffer, which the GPU has run by then.
///
/// Red with the ticks an answer finds complete left unread: the write waits
/// for a copy long done.
#[test]
fn a_write_after_an_answer_finds_the_reading_tick_complete_asks_nothing() {
    let engine = StandInEngine::answering(|delta| {
        let mut answer = answered(delta, FrameProgramTickOutcome::Submitted);
        answer.batch_number = 100 + delta.tick;
        if delta.tick == 1 {
            answer.pixel_buffers_read_after_the_answer[0] = 2;
        } else {
            answer.gpu_times[0] = FrameProgramAnsweredGpuTime::of_the_whole_tick(1, 1_000_000, 0);
            answer.gpu_times_count = 1;
        }
        answer
    });
    run_with_writes_of_pixel_buffers(
        &engine,
        r#"
with program.frame():
    pass
with program.frame():
    pass
assert waits_a_write_asks("cpu-pixels") == []
"#,
    );
}

/// A write asks nothing once an answer carries the GPU time of a later tick
/// that read a pixel buffer too, though the time of the one that read this
/// pixel buffer never comes.
///
/// Red with only the tick a time is of taken for complete: the write waits for
/// a copy long done.
#[test]
fn a_write_after_a_later_tick_completed_asks_nothing_though_the_reading_ticks_time_never_came() {
    let engine = StandInEngine::answering(|delta| {
        let mut answer = answered(delta, FrameProgramTickOutcome::Submitted);
        answer.imports_read = delta.imported;
        answer.batch_number = 100 + delta.tick;
        match delta.tick {
            1 => answer.pixel_buffers_read_after_the_answer[0] = 2,
            2 | 3 => answer.pixel_buffers_read_after_the_answer[0] = 0,
            4 => {
                answer.gpu_times[0] =
                    FrameProgramAnsweredGpuTime::of_the_whole_tick(2, 1_000_000, 0);
                answer.gpu_times_count = 1;
            }
            _ => {}
        }
        answer
    });
    run_with_writes_of_pixel_buffers(
        &engine,
        &format!(
            r#"
for _ in range(4):
    with program.frame() as frame:
        frame.import_frame(camera, "{A_FRAME_THIS_HELPER_READ}")
assert waits_a_write_asks("cpu-pixels") == [], "tick 1 read it, and tick 2 completed"
asked = waits_a_write_asks("{A_FRAME_THIS_HELPER_READ}")
assert asked == [
    ("wait_for_the_gpu_reads_of_a_pixel_buffer", "{A_FRAME_THIS_HELPER_READ}")
], f"tick 3 read it, and may still run: {{asked}}"
"#
        ),
    );
}

/// A tick that submitted nothing is named complete by its own answer, with a
/// time of zero, while the tick before it still copies: a write still waits,
/// whether the empty tick is the same program's or another's.
///
/// Red with a tick that read no pixel buffer counted: the write asks nothing.
#[test]
fn a_write_after_an_empty_tick_completed_still_waits_for_the_tick_before_it() {
    const THE_OTHER_PROGRAM: u64 = 42;
    for (the_empty_ticks_program, program_id) in [("program", 41), ("other", THE_OTHER_PROGRAM)] {
        let engine = StandInEngine::answering(move |delta| {
            let mut answer = answered(delta, FrameProgramTickOutcome::Submitted);
            if delta.program_id != THE_OTHER_PROGRAM && delta.tick == 1 {
                answer.batch_number = 101;
                answer.pixel_buffers_read_after_the_answer[0] = 2;
            } else {
                assert_eq!(delta.program_id, program_id);
                answer.batch_number = 102;
                answer.gpu_times[0] =
                    FrameProgramAnsweredGpuTime::of_the_whole_tick(delta.tick, 0, 0);
                answer.gpu_times_count = 1;
            }
            answer
        });
        run_with_writes_of_pixel_buffers(
            &engine,
            &format!(
                r#"
other = gpu.frame_program("other")
replies.append(retained(epoch=1, arena_bytes=0, slots=[], program_id={THE_OTHER_PROGRAM}))
with other.declare() as declaration:
    declaration.copy("other-source", "other-destination")
with program.frame():
    pass
with {the_empty_ticks_program}.frame():
    pass
asked = waits_a_write_asks("cpu-pixels")
assert asked == [("wait_for_the_gpu_reads_of_a_pixel_buffer", "cpu-pixels")], asked
"#
            ),
        );
    }
}

/// A tick that submitted nothing ends no read of a pixel buffer let go of
/// either, past all that are kept.
///
/// Red with a tick that read no pixel buffer counted: the write of the first
/// asks nothing.
#[test]
fn an_empty_tick_completed_ends_no_read_let_go_of() {
    let ticks_reading = PIXEL_BUFFERS_KEPT_WITH_THEIR_BATCH as u64 + 20;
    let engine = StandInEngine::answering(move |delta| {
        let mut answer = answered(delta, FrameProgramTickOutcome::Submitted);
        answer.imports_read = delta.imported;
        answer.batch_number = delta.tick;
        if delta.tick <= ticks_reading {
            answer.pixel_buffers_read_after_the_answer[0] = 0;
        } else {
            answer.gpu_times[0] = FrameProgramAnsweredGpuTime::of_the_whole_tick(delta.tick, 0, 0);
            answer.gpu_times_count = 1;
        }
        answer
    });
    run_with_writes_of_pixel_buffers(
        &engine,
        &format!(
            r#"
for generation in range(10, 11 + {ticks_reading}):
    acquire_generation(generation)
    with program.frame() as frame:
        frame.import_frame(camera, f"camera-slot-3#{{generation}}")
for generation in (10, 9 + {ticks_reading}):
    surface_id = f"camera-slot-3#{{generation}}"
    asked = waits_a_write_asks(surface_id)
    assert asked == [("wait_for_the_gpu_reads_of_a_pixel_buffer", surface_id)], asked
"#
        ),
    );
}

/// A tick whose run is refused may have been submitted first, as one whose
/// wait ran out is, and its answer names no pixel buffer: a write of each it
/// named asks the parent to wait once. One refused before it ran leaves a
/// write nothing to ask.
///
/// Red with a refused run noting nothing: no write asks anything.
#[test]
fn a_write_of_a_pixel_buffer_a_refused_run_named_waits_for_the_engine_once() {
    for (refusal, waits) in [
        (FrameProgramTickRefusal::RunRefused, 1),
        (FrameProgramTickRefusal::ImportedFrameRetired, 0),
    ] {
        let engine = StandInEngine::answering(move |delta| {
            answered(delta, FrameProgramTickOutcome::Refused).refusing(refusal, None, None)
        });
        run_with_writes_of_pixel_buffers(
            &engine,
            &format!(
                r#"
def run_a_frame():
    with program.frame() as frame:
        frame.import_frame(camera, "{A_FRAME_THIS_HELPER_READ}")

refused = raised(run_a_frame)
assert isinstance(refused, FrameProgramRefused), repr(refused)
for surface_id in ("cpu-pixels", "{A_FRAME_THIS_HELPER_READ}"):
    asked = waits_a_write_asks(surface_id)
    assert asked == [
        ("wait_for_the_gpu_reads_of_a_pixel_buffer", surface_id)
    ] * {waits}, asked
    assert waits_a_write_asks(surface_id) == [], "the reads were waited for"
"#
            ),
        );
    }
}

/// A tick the engine never answered may still copy out of what it named, so a
/// write of each asks the parent to wait once: a surface by its own id, an
/// import by its frame's.
///
/// Red with an unanswered tick noting nothing: no write asks anything.
#[test]
fn a_write_of_a_pixel_buffer_an_unanswered_tick_named_waits_for_the_engine_once() {
    let engine = StandInEngine::answering_some(|_| None);
    run_with_writes_of_pixel_buffers(
        &engine,
        &format!(
            r#"
def run_a_frame():
    with program.frame() as frame:
        frame.import_frame(camera, "{A_FRAME_THIS_HELPER_READ}")

the_next_tick_waits_a_moment(program)
unanswered = raised(run_a_frame)
assert isinstance(unanswered, FrameProgramRefused), repr(unanswered)
for surface_id in ("cpu-pixels", "{A_FRAME_THIS_HELPER_READ}"):
    asked = waits_a_write_asks(surface_id)
    assert asked == [("wait_for_the_gpu_reads_of_a_pixel_buffer", surface_id)], asked
    assert waits_a_write_asks(surface_id) == [], "the reads were waited for"
"#
        ),
    );
}

/// A tick naming one frame for an import may read the one named before it, and
/// a write of the frame its answer says it read waits, one of the frame it
/// named asking nothing. An answer naming the pixel buffer and no frame leaves
/// a write of either to wait.
///
/// Red with the frame the tick named taken for the one read: the write of the
/// earlier frame asks nothing.
#[test]
fn a_write_of_the_earlier_frame_an_import_read_waits_for_the_engine_once() {
    for (says_which_frame, waits_of_the_frame_named) in [(true, 0), (false, 1)] {
        let the_first_ticks_frame = std::cell::Cell::new(FrameProgramDeltaImportedSlot::NONE);
        let engine = StandInEngine::answering(move |delta| {
            let mut answer = answered(delta, FrameProgramTickOutcome::Submitted);
            if delta.tick == 1 {
                the_first_ticks_frame.set(delta.imported[0]);
                answer.imports_read = delta.imported;
            } else {
                answer.pixel_buffers_read_after_the_answer[0] = 0;
                if says_which_frame {
                    answer.imports_read[0] = the_first_ticks_frame.get();
                }
            }
            answer
        });
        run_with_writes_of_pixel_buffers(
            &engine,
            &format!(
                r#"
with program.frame() as frame:
    frame.import_frame(camera, "{A_FRAME_THIS_HELPER_READ}")
assert waits_a_write_asks("{A_FRAME_THIS_HELPER_READ}") == [], "no answer named it yet"
acquire_generation(9)
with program.frame() as behind:
    behind.import_frame(camera, "camera-slot-3#9")
for surface_id, waits in (
    ("{A_FRAME_THIS_HELPER_READ}", 1), ("camera-slot-3#9", {waits_of_the_frame_named})
):
    asked = waits_a_write_asks(surface_id)
    assert asked == [("wait_for_the_gpu_reads_of_a_pixel_buffer", surface_id)] * waits, asked
    assert waits_a_write_asks(surface_id) == [], "the reads were waited for"
"#
            ),
        );
    }
}

/// A tick the engine never answered, or refused as it ran, may have read the
/// frame named before the one it named, so a write of either waits.
///
/// Red with the frame the tick named alone noted: the write of the earlier
/// frame asks nothing.
#[test]
fn a_write_of_an_earlier_frame_a_tick_may_have_read_waits_for_the_engine_once() {
    for refusal in [None, Some(FrameProgramTickRefusal::RunRefused)] {
        let engine = StandInEngine::answering_some(move |delta| {
            if delta.tick == 1 {
                let mut answer = answered(delta, FrameProgramTickOutcome::Submitted);
                answer.imports_read = delta.imported;
                return Some(answer);
            }
            refusal.map(|refusal| {
                answered(delta, FrameProgramTickOutcome::Refused).refusing(refusal, None, None)
            })
        });
        let (shorten_the_wait, was_not_answered) = match refusal {
            None => ("the_next_tick_waits_a_moment(program)", "True"),
            Some(_) => ("", "False"),
        };
        run_with_writes_of_pixel_buffers(
            &engine,
            &format!(
                r#"
def name(surface_id):
    with program.frame() as frame:
        frame.import_frame(camera, surface_id)

name("{A_FRAME_THIS_HELPER_READ}")
assert waits_a_write_asks("{A_FRAME_THIS_HELPER_READ}") == [], "no answer named it yet"
acquire_generation(9)
{shorten_the_wait}
refused = raised(lambda: name("camera-slot-3#9"))
assert isinstance(refused, FrameProgramRefused), repr(refused)
assert ("was not answered" in str(refused)) is {was_not_answered}, repr(refused)
for surface_id in ("{A_FRAME_THIS_HELPER_READ}", "camera-slot-3#9"):
    asked = waits_a_write_asks(surface_id)
    assert asked == [("wait_for_the_gpu_reads_of_a_pixel_buffer", surface_id)], asked
    assert waits_a_write_asks(surface_id) == [], "the reads were waited for"
"#
            ),
        );
    }
}

/// Answers that never carry a GPU time, as on a queue writing no timestamps,
/// name a new pixel buffer read each tick: what the helper keeps of them stays
/// bounded, and a write of any of them still waits, the first let go of long
/// before.
///
/// Red with nothing let go of: the ticks and the pixel buffers kept grow with
/// each tick. Red with one let go of taken for read: the write of the first
/// asks nothing.
#[test]
fn a_queue_writing_no_timestamps_bounds_what_is_kept_and_a_write_still_waits() {
    let engine = StandInEngine::answering(|delta| {
        let mut answer = answered(delta, FrameProgramTickOutcome::Submitted);
        answer.imports_read = delta.imported;
        answer.batch_number = delta.tick;
        answer.pixel_buffers_read_after_the_answer[0] = 0;
        answer
    });
    run_with_writes_of_pixel_buffers(
        &engine,
        &format!(
            r#"
past_every_record = {PIXEL_BUFFERS_KEPT_WITH_THEIR_BATCH} + 20
for generation in range(10, 10 + past_every_record):
    acquire_generation(generation)
    with program.frame() as frame:
        frame.import_frame(camera, f"camera-slot-3#{{generation}}")
assert records_kept(program) == (
    {TICKS_READING_PIXEL_BUFFERS_KEPT}, {PIXEL_BUFFERS_KEPT_WITH_THEIR_BATCH}
), records_kept(program)
for generation in (10, 9 + past_every_record):
    surface_id = f"camera-slot-3#{{generation}}"
    asked = waits_a_write_asks(surface_id)
    assert asked == [("wait_for_the_gpu_reads_of_a_pixel_buffer", surface_id)], asked
"#
        ),
    );
}
