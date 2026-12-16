// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A uniform buffer a draw takes as bytes declared once, with a per-frame
//! value written into them at offsets: the draw is sent with the bytes and
//! the value's first bytes at each offset, its slot naming the value and
//! where it is written, one number for every draw writing it; a frame
//! setting it writes the value once; offsets the value would not fit at are
//! refused in the node.

use streamlib::sdk::iceoryx2::FrameProgramTickOutcome;

use super::tests::{StandInEngine, run_against_a_stand_in_parent};

/// Two draws of `lit` whose uniform buffer `values` is 64 bytes declared
/// once with the per-frame `eye`, 12 bytes, written into it: the first at
/// bytes 16 and 48, the second at byte 16; the reply lays the eye out once.
const DECLARE_TWO_DRAWS_PATCHED_WITH_THE_EYE: &str = r#"
replies.append(retained(
    epoch=1,
    arena_bytes=12,
    slots=[
        slot(0, "uniform_buffer", 0, 12, uniform_buffer="values"),
        slot(1, "uniform_buffer", 0, 12, uniform_buffer="values"),
    ],
))
declared = bytes(range(64))
with program.declare() as declaration:
    eye = declaration.per_frame_bytes("eye", bytes([9] * 12))
    for at in ([16, 48], [16]):
        declaration.draw(
            lit,
            bindings={"source_image": "surface-a", "values": declaration.patched(declared, eye, at)},
            color_targets=["target"],
            extent=(8, 8),
            vertex_count=3,
            push_constants=bytes(16),
        )
"#;

/// Each draw is sent with the declared bytes and the eye's first bytes at
/// each of its offsets, its slot naming the eye's one number and where it
/// is written; a frame setting the eye writes it at its one place.
///
/// Red with no patched binding: a declaration has no `patched`.
#[test]
fn a_value_patched_into_declared_bytes_is_sent_with_its_offsets_and_written_once() {
    let engine = StandInEngine::answering_each(FrameProgramTickOutcome::Submitted);
    run_against_a_stand_in_parent(
        &engine,
        &format!(
            r#"{DECLARE_TWO_DRAWS_PATCHED_WITH_THE_EYE}
first, second = sent[-1]["passes"]
assert first["slots"] == {{
    "uniform_buffers": [{{"name": "values", "per_frame_value_number": 0, "patched_at_offsets": {{"offsets": [16, 48], "bytes": 12}}}}],
}}, first["slots"]
assert second["slots"] == {{
    "uniform_buffers": [{{"name": "values", "per_frame_value_number": 0, "patched_at_offsets": {{"offsets": [16], "bytes": 12}}}}],
}}, second["slots"]
patched = bytearray(declared)
patched[16:28] = bytes([9] * 12)
patched[48:60] = bytes([9] * 12)
assert first["uniform_buffers"] == [{{"name": "values", "bytes_hex": bytes(patched).hex()}}], first["uniform_buffers"]

with program.frame() as frame:
    frame.set(eye, bytes([7] * 12))
"#
        ),
    );

    let delta = engine.next_delta();
    assert_eq!(delta.arena_bytes_used, 12);
    assert_eq!(&delta.arena[0..12], &[7u8; 12], "the eye, written once");
}

/// Offsets past the declared bytes, none at all, offsets the value would
/// overlap itself at, a value of no bytes, and a value of another kind than
/// bytes are refused in the node, naming the binding's value.
#[test]
fn a_patch_the_declared_bytes_cannot_hold_is_refused_in_the_node() {
    let engine = StandInEngine::answering_each(FrameProgramTickOutcome::Submitted);
    run_against_a_stand_in_parent(
        &engine,
        r#"
replies.append(retained(epoch=1, arena_bytes=0, slots=[]))
with program.declare() as declaration:
    eye = declaration.per_frame_bytes("eye", bytes(12))
    counts = declaration.per_frame_draw_counts("counts")
    past = raised(lambda: declaration.patched(bytes(16), eye, [8]))
    assert isinstance(past, ValueError), repr(past)
    assert "per-frame value \"eye\" of 12 bytes at byte 8 ends at byte 20, past the 16 bytes it is written into" in str(past), str(past)
    nowhere = raised(lambda: declaration.patched(bytes(16), eye, []))
    assert isinstance(nowhere, ValueError) and "at no offset" in str(nowhere), str(nowhere)
    overlapping = raised(lambda: declaration.patched(bytes(64), eye, [0, 8]))
    assert isinstance(overlapping, ValueError), repr(overlapping)
    assert "per-frame value \"eye\" of 12 bytes at bytes 0 and 8 overlaps itself" in str(overlapping), str(overlapping)
    nothing = declaration.per_frame_bytes("nothing", b"")
    no_bytes = raised(lambda: declaration.patched(bytes(16), nothing, [0]))
    assert isinstance(no_bytes, ValueError), repr(no_bytes)
    assert "per-frame value \"nothing\" is 0 bytes" in str(no_bytes), str(no_bytes)
    not_bytes = raised(lambda: declaration.patched(bytes(64), counts, [0]))
    assert isinstance(not_bytes, ValueError), repr(not_bytes)
"#,
    );
}
