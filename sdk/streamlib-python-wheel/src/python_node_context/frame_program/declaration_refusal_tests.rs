// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a declaration refuses, leaving what it recorded as it was: a pass
//! the list refuses leaves its selectors unnamed, an enable flag past the
//! last refuses its pass whole, a texture named again under another extent
//! rule or an import under another kind is refused, and a declaration is
//! entered once and refuses every builder once it was sent.

use streamlib::sdk::iceoryx2::FrameProgramTickOutcome;

use super::tests::{StandInEngine, run_against_a_stand_in_parent};

/// A pass the list refuses leaves the selector it named unnamed, so the
/// pass recorded in its place names it, and the declaration sends that
/// pass's place.
#[test]
fn a_pass_the_list_refuses_leaves_its_selector_unnamed() {
    let engine = StandInEngine::answering_each(FrameProgramTickOutcome::Submitted);
    run_against_a_stand_in_parent(
        &engine,
        r#"
replies.append(retained(epoch=1, arena_bytes=1, slots=[], selectors=[{"name": "source", "offset": 0, "candidates": 2}]))
with program.declare() as declaration:
    source = declaration.selector("source", ["surface-a", "surface-b"])
    declaration.draw(paint, bindings={}, color_targets=["target"], extent=(8, 8), vertex_count=3, push_constants=bytes(16))
    refused = raised(lambda: declaration.draw(lit, bindings={"source_image": source, "values": bytes(16)}, color_targets=["target"], extent=(8, 8), vertex_count=3, push_constants=bytes(8)))
    assert not isinstance(refused, AssertionError), repr(refused)
    declaration.draw(lit, bindings={"source_image": source, "values": bytes(16)}, color_targets=["target"], extent=(8, 8), vertex_count=3, push_constants=bytes(16))
selectors = sent[-1]["selectors"]
assert [(selector["name"], selector["pass"]) for selector in selectors] == [("source", 1)], selectors
"#,
    );
}

/// An enable flag past the most a program names refuses its pass, as a
/// `FrameProgramRefused` naming why, before the list records it, so the
/// declaration sends only the passes it kept.
///
/// Red with the flag refused as a `ValueError`: the refusal is not the
/// program's.
#[test]
fn an_enable_flag_past_the_last_refuses_its_pass_before_the_list_records_it() {
    let engine = StandInEngine::answering_each(FrameProgramTickOutcome::Submitted);
    run_against_a_stand_in_parent(
        &engine,
        r#"
replies.append(retained(epoch=1, arena_bytes=0, slots=[]))
with program.declare() as declaration:
    for flag in range(128):
        declaration.copy("surface-a", "target", enabled_by=f"flag-{flag}")
    past_the_last = raised(lambda: declaration.copy("surface-a", "target", name="past", enabled_by="flag-128"))
    assert isinstance(past_the_last, FrameProgramRefused), repr(past_the_last)
    assert "at most 128" in past_the_last.reason and past_the_last.refused_resource is None, repr(past_the_last)
passes = sent[-1]["passes"]
assert len(passes) == 128, len(passes)
assert all(entry.get("name") != "past" for entry in passes)
"#,
    );
}

/// A texture named again in one declaration under another extent rule, a
/// fixed extent and then the program's or the program's and then a fixed
/// one of the same size, is refused rather than taken as the first.
#[test]
fn a_texture_named_again_under_another_extent_rule_is_refused() {
    let engine = StandInEngine::answering_each(FrameProgramTickOutcome::Submitted);
    run_against_a_stand_in_parent(
        &engine,
        r#"
def fixed_then_following():
    with program.declare(extent=(64, 32)) as declaration:
        declaration.transient("half", 32, 16, "rgba16_float", ["storage_binding"])
        declaration.transient_of_the_extent("half", "rgba16_float", ["storage_binding"], shift=1)
def following_then_fixed():
    with program.declare(extent=(64, 32)) as declaration:
        declaration.transient_of_the_extent("half", "rgba16_float", ["storage_binding"], shift=1)
        declaration.transient("half", 32, 16, "rgba16_float", ["storage_binding"])
def following_by_two_shifts():
    with program.declare(extent=(1, 1)) as declaration:
        declaration.transient_of_the_extent("half", "rgba16_float", ["storage_binding"], shift=0)
        declaration.transient_of_the_extent("half", "rgba16_float", ["storage_binding"], shift=1)
for declare in (fixed_then_following, following_then_fixed, following_by_two_shifts):
    refused = raised(declare)
    assert isinstance(refused, ValueError), (declare.__name__, repr(refused))
    assert "another extent rule" in str(refused), (declare.__name__, str(refused))
assert sent == [], sent
"#,
    );
}

/// An imported slot named again as another kind is refused rather than
/// taken as the first.
#[test]
fn an_imported_slot_named_again_as_another_kind_is_refused() {
    let engine = StandInEngine::answering_each(FrameProgramTickOutcome::Submitted);
    run_against_a_stand_in_parent(
        &engine,
        r#"
def declare_two_kinds():
    with program.declare() as declaration:
        declaration.imported("camera", "texture", "rgba8_unorm", ["texture_binding"])
        declaration.imported("camera", "pixel_buffer", "rgba8_unorm", ["texture_binding"])
refused = raised(declare_two_kinds)
assert isinstance(refused, ValueError) and "already named" in str(refused), repr(refused)
"#,
    );
}

/// A storage-buffer slot named again in another shape is refused, naming
/// both shapes, rather than declared in the first shape alone.
///
/// Red with the shape left out of the comparison: the second naming is the
/// slot already held, and frames of the second shape are refused at their
/// claim.
#[test]
fn a_storage_buffer_slot_named_again_in_another_shape_is_refused_naming_both() {
    let engine = StandInEngine::answering_each(FrameProgramTickOutcome::Submitted);
    run_against_a_stand_in_parent(
        &engine,
        r#"
def declare_two_shapes():
    with program.declare() as declaration:
        declaration.imported("points", "storage_buffer", "float32", shape=[478, 3])
        declaration.imported("points", "storage_buffer", "float32", shape=[468, 3])
refused = raised(declare_two_shapes)
assert isinstance(refused, ValueError), repr(refused)
assert "(shape [478, 3], then [468, 3])" in str(refused), str(refused)

def declare_two_element_types():
    with program.declare() as declaration:
        declaration.imported("points", "storage_buffer", "float32", shape=[478, 3])
        declaration.imported("points", "storage_buffer", "float16", shape=[478, 3])
refused = raised(declare_two_element_types)
assert isinstance(refused, ValueError) and "already named" in str(refused), repr(refused)
"#,
    );
}

/// A declaration is entered once: entering it again inside its own scope is
/// refused, and once its scope is left every builder is refused, as is
/// entering it again.
#[test]
fn a_declaration_is_entered_once_and_refuses_every_builder_once_sent() {
    let engine = StandInEngine::answering_each(FrameProgramTickOutcome::Submitted);
    run_against_a_stand_in_parent(
        &engine,
        r#"
replies.append(retained(epoch=1, arena_bytes=0, slots=[]))
with program.declare() as declaration:
    nested = raised(lambda: declaration.__enter__())
    assert isinstance(nested, RuntimeError) and "already entered" in str(nested), repr(nested)
    declaration.draw(paint, bindings={}, color_targets=["target"], extent=(8, 8), vertex_count=3, push_constants=bytes(16))
assert program.epoch == 1
for builder in (
    lambda: declaration.per_frame_bytes("late", bytes(4)),
    lambda: declaration.selector("late", ["surface-a"]),
    lambda: declaration.__enter__(),
):
    late = raised(builder)
    assert isinstance(late, RuntimeError) and "was sent or discarded" in str(late), repr(late)
"#,
    );
}
