// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a frame's answer names of the pixel buffers the GPU still copies out
//! of, against a stand-in engine: a CPU write of one asks the parent to wait
//! for the copy, by the surface id the declaration or the frame named it by,
//! and asks nothing once a later answer carries the tick's GPU time.

use std::sync::Arc;

use pyo3::prelude::*;
use pyo3::types::{PyCFunction, PyDict, PyTuple};
use streamlib::sdk::iceoryx2::{FrameProgramAnsweredGpuTime, FrameProgramTickOutcome};

use super::tests::{
    A_FRAME_THIS_HELPER_READ, StandInEngine, answered, let_the_next_tick_wait_a_moment,
    run_against_a_stand_in_parent_preparing,
};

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
