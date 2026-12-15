// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A declaration's reply kept only while no later declaration of the
//! program was kept, and a builder refused while another builder of the
//! same declaration runs, so a pass recorded from inside another's
//! arguments takes neither its enable bit nor its selector.

use pyo3::prelude::*;

use streamlib::sdk::iceoryx2::FrameProgramTickOutcome;

use super::PythonFrameProgram;
use super::tests::{
    StandInEngine, run_against_a_stand_in_parent, run_against_a_stand_in_parent_preparing,
};

/// A declaration whose reply is kept after a later declaration of the
/// program was kept is refused as superseded, and the program runs the
/// later one.
#[test]
fn a_reply_kept_after_a_later_declaration_was_kept_is_refused_as_superseded() {
    let engine = StandInEngine::answering_each(FrameProgramTickOutcome::Submitted);
    run_against_a_stand_in_parent_preparing(
        &engine,
        r#"
def declare_with(epoch, color):
    replies.append(retained(epoch=epoch, arena_bytes=16, slots=[slot(0, "push_constants", 0, 16)]))
    with program.declare() as declaration:
        tint = declaration.per_frame_bytes("tint", bytes([color] * 16))
        declaration.draw(paint, bindings={}, color_targets=["target"], extent=(8, 8), vertex_count=3, push_constants=tint)
def declare_again():
    declare_with(3, 3)
superseded = raised(lambda: declare_with(2, 2))
assert isinstance(superseded, FrameProgramRefused), repr(superseded)
assert "superseded" in str(superseded), str(superseded)
assert program.epoch == 3, program.epoch
with program.frame():
    pass
"#,
        |_, globals| {
            let program = globals
                .get_item("program")
                .unwrap()
                .unwrap()
                .cast_into::<PythonFrameProgram>()
                .unwrap();
            let globals = globals.clone().unbind();
            program
                .get()
                .while_the_next_declaration_is_kept
                .set(Box::new(move || {
                    Python::attach(|python| {
                        python
                            .run(c"declare_again()\n", Some(globals.bind(python)), None)
                            .expect("a later declaration is kept first");
                    });
                }));
        },
    );

    let delta = engine.next_delta();
    assert_eq!(delta.epoch, 3, "the frame runs the later declaration");
    assert_eq!(&delta.arena[..16], &[3u8; 16]);
}

/// A draw recorded while the color targets of another draw are read is
/// refused naming both, so it never claims the outer draw's selector, and
/// the declaration sends the outer draw alone, naming the selector.
#[test]
fn a_draw_recorded_while_another_draws_targets_are_read_is_refused() {
    let engine = StandInEngine::answering_each(FrameProgramTickOutcome::Submitted);
    run_against_a_stand_in_parent(
        &engine,
        r#"
replies.append(retained(epoch=1, arena_bytes=1, slots=[], selectors=[{"name": "source", "offset": 0, "candidates": 2}]))
caught = []
with program.declare() as declaration:
    source = declaration.selector("source", ["surface-a", "surface-b"])
    def targets_recording_an_inner_draw():
        caught.append(raised(lambda: declaration.draw(lit, bindings={"source_image": source, "values": bytes(16)}, color_targets=["target"], extent=(8, 8), vertex_count=3, push_constants=bytes(16))))
        yield "target"
    declaration.draw(lit, bindings={"source_image": source, "values": bytes(16)}, color_targets=targets_recording_an_inner_draw(), extent=(8, 8), vertex_count=3, push_constants=bytes(16))
assert len(caught) == 1 and isinstance(caught[0], RuntimeError), caught
assert "`draw`" in str(caught[0]) and "while `draw` runs" in str(caught[0]), str(caught[0])
op = sent[-1]
assert len(op["passes"]) == 1, op["passes"]
assert [(selector["name"], selector["pass"]) for selector in op["selectors"]] == [("source", 0)], op["selectors"]
"#,
    );
}

/// A copy recorded while another draw's vertex buffers are read is refused
/// naming both, so it takes no enable bit the outer draw takes too.
#[test]
fn a_copy_recorded_while_another_draws_vertex_buffers_are_read_is_refused() {
    let engine = StandInEngine::answering_each(FrameProgramTickOutcome::Submitted);
    run_against_a_stand_in_parent(
        &engine,
        r#"
import collections.abc
replies.append(retained(epoch=1, arena_bytes=0, slots=[]))
caught = []
with program.declare() as declaration:
    class VertexBuffersRecordingAnInnerCopy(collections.abc.Sequence):
        def __len__(self):
            return 0
        def __getitem__(self, place):
            raise IndexError(place)
        def __iter__(self):
            caught.append(raised(lambda: declaration.copy("surface-a", "target", enabled_by="inner")))
            yield from ()
    declaration.draw(paint, bindings={}, color_targets=["target"], extent=(8, 8), vertex_count=3, push_constants=bytes(16), vertex_buffers=VertexBuffersRecordingAnInnerCopy(), enabled_by="outer")
assert len(caught) == 1 and isinstance(caught[0], RuntimeError), caught
assert "`copy`" in str(caught[0]) and "while `draw` runs" in str(caught[0]), str(caught[0])
passes = sent[-1]["passes"]
assert [(entry["kind"], entry.get("enable_bit")) for entry in passes] == [("draw", 0)], passes
"#,
    );
}

/// A declaration the engine answers with the epoch the program runs, as it
/// answers one identical to the latest, is kept, and the next frame runs
/// from its arena.
#[test]
fn a_reply_of_the_epoch_the_program_runs_is_kept() {
    let engine = StandInEngine::answering_each(FrameProgramTickOutcome::Submitted);
    run_against_a_stand_in_parent(
        &engine,
        r#"
def declare_with(color):
    replies.append(retained(epoch=1, arena_bytes=16, slots=[slot(0, "push_constants", 0, 16)]))
    with program.declare() as declaration:
        tint = declaration.per_frame_bytes("tint", bytes([color] * 16))
        declaration.draw(paint, bindings={}, color_targets=["target"], extent=(8, 8), vertex_count=3, push_constants=tint)
declare_with(1)
declare_with(2)
assert program.epoch == 1, program.epoch
with program.frame():
    pass
"#,
    );

    let delta = engine.next_delta();
    assert_eq!(delta.epoch, 1);
    assert_eq!(
        &delta.arena[..16],
        &[2u8; 16],
        "the frame runs the second declaration's arena"
    );
}

/// The declaration's scope left from what a draw reads of its arguments is
/// refused naming the draw, so the draw is recorded and sent with the
/// declaration once its scope is left.
#[test]
fn a_declaration_left_while_a_draw_reads_its_arguments_is_refused() {
    let engine = StandInEngine::answering_each(FrameProgramTickOutcome::Submitted);
    run_against_a_stand_in_parent(
        &engine,
        r#"
replies.append(retained(epoch=1, arena_bytes=0, slots=[]))
caught = []
declaration = program.declare()
declaration.__enter__()
def targets_leaving_the_scope():
    caught.append(raised(lambda: declaration.__exit__(None, None, None)))
    yield "target"
declaration.draw(paint, bindings={}, color_targets=targets_leaving_the_scope(), extent=(8, 8), vertex_count=3, push_constants=bytes(16))
declaration.__exit__(None, None, None)
assert len(caught) == 1 and isinstance(caught[0], RuntimeError), caught
assert "while `draw` runs" in str(caught[0]), str(caught[0])
assert len(sent) == 1 and len(sent[0]["passes"]) == 1, sent
"#,
    );
}
