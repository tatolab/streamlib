// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Every builder a declaration adds to a pass list's, sent as the engine's
//! wire reads it, and every setter a frame adds, written at the reply's
//! places.

use streamlib::sdk::iceoryx2::{FrameProgramDeltaImportedSlot, FrameProgramTickOutcome};

use super::tests::{
    A_FRAME_THIS_HELPER_READ, StandInEngine, THE_SLOT_OF_A_FRAME_THIS_HELPER_READ, answered,
    run_against_a_stand_in_parent, words_at,
};

/// A declaration naming a texture, an export and a history following the
/// program's extent, a fixed history, an imported slot, a selector between
/// a previous view and the import, both fallbacks of a previous view,
/// per-frame group counts and a per-frame viewport and scissor, a
/// dispatch, a draw and a copy; a mip-chain fill of a transient is refused
/// at its line, as a pass list's is.
const DECLARE_WITH_EVERY_BUILDER: &str = r#"
replies.append(retained(
    epoch=1,
    arena_bytes=57,
    slots=[slot(0, "group_count", 0, 12), slot(1, "viewport_scissor", 16, 40)],
    selectors=[{"name": "trail-or-camera", "offset": 56, "candidates": 2}],
    histories=["trail", "glow"],
    imports=[4],
))
with program.declare(extent=(64, 32)) as declaration:
    exported = declaration.export_of_the_extent(ring)
    half = declaration.transient_of_the_extent("half", "rgba16_float", ["storage_binding", "texture_binding"], shift=1)
    glow_previous, glow_current = declaration.temporal_history_of_the_extent("glow", "rgba16_float", ["texture_binding"])
    declaration.when_never_written(glow_previous, clear=[0.0, 0.0, 0.0, 1.0])
    trail_previous, trail_current = declaration.temporal_history("trail", 64, 32, "rgba8_unorm", ["texture_binding", "render_attachment"])
    camera = declaration.imported("camera", "texture", "rgba8_unorm", ["texture_binding"])
    groups = declaration.per_frame_group_count("groups", (8, 4, 1))
    viewport = declaration.per_frame_viewport_scissor("viewport")
    trail_or_camera = declaration.selector("trail-or-camera", [trail_previous, camera])
    declaration.when_never_written(trail_previous, selector=trail_or_camera, reads=camera)
    declaration.dispatch(compute, bindings={"destination": half}, group_count=groups, name="downsample", enabled_by="bloom")
    declaration.draw(
        lit,
        bindings={"source_image": trail_or_camera, "values": bytes(16)},
        color_targets=[trail_current],
        extent=(64, 32),
        vertex_count=3,
        push_constants=bytes(16),
        viewport_scissor=viewport,
        name="trail",
    )
    declaration.copy(trail_current, exported, enabled_by="bloom")
    unfilled = raised(lambda: declaration.fill_mip_chain(half, enabled_by="bloom"))
    assert isinstance(unfilled, TypeError), repr(unfilled)
"#;

/// Each builder is sent in the shape the engine's wire reads: the textures
/// following the extent with an `of_the_extent` rule, the export through
/// its ring, the import by its kind, format and usage, each previous view
/// with what it reads when never written, the dispatch's per-frame group
/// counts and the draw's per-frame viewport and scissor among its slots,
/// the selector by the places its candidates took; the textures the engine
/// holds that a pass names come first, in the order declared. A frame then writes each
/// value it sets at the reply's place, the extent, the history reset, the
/// imported frame and the enable bit it turns off.
#[test]
fn every_builder_is_sent_as_the_engine_reads_it_and_every_setter_lands_at_its_place() {
    let engine = StandInEngine::answering_each(FrameProgramTickOutcome::Submitted);
    run_against_a_stand_in_parent(
        &engine,
        &format!(
            r#"{DECLARE_WITH_EVERY_BUILDER}
op = sent[-1]
assert op["extent"] == {{"width": 64, "height": 32}}, op
resources = op["resources"]
assert resources[0] == {{"export": {{
    "output_pool_key": "node-output-texture-ring-of-a-test",
    "rotation_depth": 3,
    "shape": {{"extent_rule": {{"of_the_extent": {{"shift": 0}}}}, "format": "rgba8_unorm", "usage": ["render_attachment", "texture_binding"]}},
}}}}, resources[0]
assert resources[1] == {{"transient": {{
    "name": "half",
    "shape": {{"extent_rule": {{"of_the_extent": {{"shift": 1}}}}, "format": "rgba16_float", "usage": ["storage_binding", "texture_binding"]}},
}}}}, resources[1]
assert resources[2] == {{"history": {{
    "name": "trail",
    "shape": {{"extent_rule": {{"fixed": {{"width": 64, "height": 32}}}}, "format": "rgba8_unorm", "usage": ["texture_binding", "render_attachment"]}},
    "view": {{"previous": {{"when_never_written": {{"selector_candidate": {{"selector": "trail-or-camera", "resource": 4}}}}}}}},
}}}}, resources[2]
assert resources[3]["history"]["view"] == "current", resources[3]
assert resources[4] == {{"imported": {{"kind": "texture", "format": "rgba8_unorm", "usage": ["texture_binding"]}}}}, resources[4]
assert resources[5] == {{"history": {{
    "name": "glow",
    "shape": {{"extent_rule": {{"of_the_extent": {{"shift": 0}}}}, "format": "rgba16_float", "usage": ["texture_binding"]}},
    "view": {{"previous": {{"when_never_written": {{"clear": [0.0, 0.0, 0.0, 1.0]}}}}}},
}}}}, resources[5]
assert len(resources) == 6, resources

dispatch, draw, copy = op["passes"]
assert (dispatch["kind"], dispatch["name"], dispatch["enable_bit"]) == ("dispatch", "downsample", 0), dispatch
assert [binding["resource"] for binding in dispatch["bindings"]] == [1], dispatch
assert (dispatch["group_count_x"], dispatch["group_count_y"], dispatch["group_count_z"]) == (8, 4, 1), dispatch
assert dispatch["slots"] == {{"group_count": 0}}, dispatch["slots"]
assert draw["slots"] == {{"viewport_scissor": 1}}, draw["slots"]
assert draw["viewport"] == {{"x": 0.0, "y": 0.0, "width": 64.0, "height": 32.0, "min_depth": 0.0, "max_depth": 1.0}}, draw
assert draw["scissor"] == {{"x": 0, "y": 0, "width": 64, "height": 32}}, draw
assert draw["render_area"] == {{"fixed": {{"width": 64, "height": 32}}}}, draw
assert "enable_bit" not in draw, draw
assert {{key: copy[key] for key in ("kind", "source", "destination", "enable_bit")}} == {{"kind": "copy", "source": 3, "destination": 0, "enable_bit": 0}}, copy
assert op["selectors"] == [{{
    "name": "trail-or-camera",
    "pass": 1,
    "chooses": {{"binding": {{"name": "source_image", "element": 0}}}},
    "candidates": [2, 4],
}}], op["selectors"]

with program.frame() as frame:
    frame.set_group_count(groups, (16, 8, 1))
    frame.set_viewport_scissor(viewport, (1.0, 2.0, 30.0, 20.0, 0.0, 1.0), (1, 2, 30, 20))
    frame.set_extent(48, 24)
    frame.choose(trail_or_camera, camera)
    frame.reset_history("glow")
    frame.import_frame(camera, "camera-slot-3#7")
    frame.enable("bloom", False)
"#
        ),
    );

    let delta = engine.next_delta();
    assert_eq!(delta.extent, [48, 24], "the extent it set");
    assert_eq!(
        words_at(&delta, 0, 3),
        vec![16, 8, 1],
        "the group counts it set"
    );
    let viewport: Vec<f32> = delta.arena[16..40]
        .chunks(4)
        .map(|word| f32::from_le_bytes(word.try_into().unwrap()))
        .collect();
    assert_eq!(viewport, vec![1.0, 2.0, 30.0, 20.0, 0.0, 1.0]);
    assert_eq!(
        words_at(&delta, 40, 4),
        vec![1, 2, 30, 20],
        "the scissor it set"
    );
    assert_eq!(delta.arena[56], 1, "the selector chose the import");
    assert_eq!(
        delta.history_reset,
        1 << 1,
        "the second history the reply names"
    );
    assert_eq!(
        delta.imported[0], THE_SLOT_OF_A_FRAME_THIS_HELPER_READ,
        "the frame it imported"
    );
    assert!(!delta.pass_enabled.enables(0), "the flag it turned off");
}

/// A frame naming no frame for an import is sent, that slot all zero and
/// each slot after it at its own place: here the first of two imports is
/// left unnamed and the second names the frame this helper read.
///
/// Red with a frame naming no frame for an import refused: the frame raises
/// `FrameProgramRefused` and no delta is sent. Red with the named frames
/// written one after another past an unnamed slot: the second import's
/// frame lands in the first slot.
#[test]
fn a_frame_naming_no_frame_for_an_import_is_sent_with_its_slot_all_zero() {
    let engine = StandInEngine::answering_each(FrameProgramTickOutcome::Submitted);
    run_against_a_stand_in_parent(
        &engine,
        &format!(
            r#"
replies.append(retained(epoch=1, arena_bytes=0, slots=[], imports=[0, 1]))
with program.declare() as declaration:
    video = declaration.imported("video", "texture", "rgba8_unorm", ["texture_binding"])
    mask = declaration.imported("mask", "texture", "rgba8_unorm", ["texture_binding"])
with program.frame() as frame:
    frame.import_frame(mask, "{A_FRAME_THIS_HELPER_READ}")
"#
        ),
    );

    let delta = engine.next_delta();
    assert_eq!(
        delta.imported[0],
        FrameProgramDeltaImportedSlot::NONE,
        "the import the frame names no frame for"
    );
    assert_eq!(
        delta.imported[1], THE_SLOT_OF_A_FRAME_THIS_HELPER_READ,
        "the frame the second import names, at its own place"
    );
}

/// A frame that ran says which frame each import read, by the surface id it is
/// published under: the one it named, or the one before where the engine
/// answers that, and none for an import it named no frame for or before it ran.
///
/// Red with the frame named answered back: the second frame says it read the
/// frame the GPU still writes.
#[test]
fn a_frame_that_ran_says_which_frame_each_import_read() {
    let engine = StandInEngine::answering(|delta| {
        let mut answered = answered(delta, FrameProgramTickOutcome::Submitted);
        answered.imports_read = delta.imported;
        if delta.tick == 2 {
            answered.imports_read[1].generation -= 1;
        }
        answered
    });
    run_against_a_stand_in_parent(
        &engine,
        &format!(
            r#"
replies.append(retained(epoch=1, arena_bytes=0, slots=[], imports=[0, 1]))
with program.declare() as declaration:
    video = declaration.imported("video", "texture", "rgba8_unorm", ["texture_binding"])
    mask = declaration.imported("mask", "texture", "rgba8_unorm", ["texture_binding"])
    held = declaration.transient("held", 8, 8, "rgba8_unorm", ["texture_binding"])
with program.frame() as frame:
    frame.import_frame(mask, "{A_FRAME_THIS_HELPER_READ}")
    assert frame.surface_id_read_by(mask) is None, "it has not run"
assert frame.surface_id_read_by(mask) == "{A_FRAME_THIS_HELPER_READ}"
assert frame.surface_id_read_by(video) is None
with program.frame() as behind:
    behind.import_frame(mask, "{A_FRAME_THIS_HELPER_READ}")
assert behind.surface_id_read_by(mask) == "camera-slot-3#6", behind.surface_id_read_by(mask)
no_import = raised(lambda: behind.surface_id_read_by(held))
assert isinstance(no_import, ValueError), repr(no_import)
"#
        ),
    );
}

/// An imported storage buffer is sent by its kind, element type and shape,
/// and a frame imports into it a `TensorGpuAttribute` a read returned, by
/// the pooled frame its surface id names; anything else naming a
/// `surface_id`, such as a Texture read, is refused as a binding of no
/// surface is.
///
/// Red with only textures and pixel buffers imported: the declaration
/// raises `ValueError` naming the kind. Red with a Tensor's attribute not
/// taken: `import_frame` raises `TypeError`. Red with any object's
/// `surface_id` taken: the stand-in for a Texture read is imported.
#[test]
fn a_storage_buffer_import_is_sent_and_takes_a_tensor_attribute_a_read_returned() {
    let engine = StandInEngine::answering_each(FrameProgramTickOutcome::Submitted);
    run_against_a_stand_in_parent(
        &engine,
        &format!(
            r#"
import sys
if {sdk_root:?} not in sys.path:
    sys.path.insert(0, {sdk_root:?})
from tatolab.sdk.array_frame import TensorGpuAttribute

class TensorGpuAttributeReadWithNoClaim(TensorGpuAttribute):
    def __init__(self, surface_id, dtype, shape):
        object.__setattr__(self, "surface_id", surface_id)
        object.__setattr__(self, "dtype", dtype)
        object.__setattr__(self, "shape", tuple(shape))

replies.append(retained(epoch=1, arena_bytes=0, slots=[], imports=[0]))
with program.declare() as declaration:
    points = declaration.imported("points", "storage_buffer", "float32", shape=[478, 3])
assert sent[-1]["resources"] == [{{"imported": {{"kind": "storage_buffer", "format": "float32", "shape": [478, 3]}}}}], sent[-1]

def importing_a_texture_read():
    with program.frame() as frame:
        frame.import_frame(points, types.SimpleNamespace(surface_id="{A_FRAME_THIS_HELPER_READ}"))
refused = raised(importing_a_texture_read)
assert isinstance(refused, TypeError), repr(refused)

with program.frame() as frame:
    frame.import_frame(points, TensorGpuAttributeReadWithNoClaim("{A_FRAME_THIS_HELPER_READ}", "float32", (478, 3)))
"#,
            sdk_root = concat!(env!("CARGO_MANIFEST_DIR"), "/../tatolab-sdk"),
        ),
    );

    let delta = engine.next_delta();
    assert_eq!(
        delta.imported[0], THE_SLOT_OF_A_FRAME_THIS_HELPER_READ,
        "the pooled frame the Tensor's attribute names"
    );
}

/// A frame of none of the kinds `import_frame` takes is refused with a
/// `TypeError` naming each of them, a `TensorGpuAttribute` among them.
///
/// Red with the binding's own refusal raised: the message names only a
/// GpuSurfaceHandle, a PassListTexture and a surface id string.
#[test]
fn import_frame_refuses_a_frame_naming_every_kind_it_takes() {
    let engine = StandInEngine::answering_each(FrameProgramTickOutcome::Submitted);
    run_against_a_stand_in_parent(
        &engine,
        &format!(
            r#"
import sys
if {sdk_root:?} not in sys.path:
    sys.path.insert(0, {sdk_root:?})

replies.append(retained(epoch=1, arena_bytes=0, slots=[], imports=[0]))
with program.declare() as declaration:
    points = declaration.imported("points", "storage_buffer", "float32", shape=[478, 3])

def importing_a_number():
    with program.frame() as frame:
        frame.import_frame(points, 42)
refused = raised(importing_a_number)
assert isinstance(refused, TypeError), repr(refused)
assert str(refused) == (
    "import_frame takes a GpuSurfaceHandle, a PassListTexture, a surface id string or a "
    "TensorGpuAttribute, not int"
), str(refused)
"#,
            sdk_root = concat!(env!("CARGO_MANIFEST_DIR"), "/../tatolab-sdk"),
        ),
    );
}
