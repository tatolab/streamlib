// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a list's resources are refused for as the list declares them, before
//! the engine allocates or releases anything for them.

use super::resources_of_a_list::declared_resources_of_a_list;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestExtent, EscalateRequestExtentRule, EscalateRequestFrameProgramResource,
    EscalateRequestHistoryView, EscalateRequestImportedKind, EscalateRequestImportedPerFrame,
    EscalateRequestTemporalHistoryView, EscalateRequestTextureHeldByTheEngine,
    EscalateRequestTextureShapeDeclared,
};

/// An rgba8 shape a draw renders into and samples, `width` by 64.
fn a_shape_of_width(width: u32) -> EscalateRequestTextureShapeDeclared {
    EscalateRequestTextureShapeDeclared {
        extent_rule: EscalateRequestExtentRule::Fixed(EscalateRequestExtent { width, height: 64 }),
        format: "rgba8_unorm".to_string(),
        usage: vec![
            "render_attachment".to_string(),
            "texture_binding".to_string(),
        ],
    }
}

fn a_transient(name: &str, width: u32) -> EscalateRequestFrameProgramResource {
    EscalateRequestFrameProgramResource::Transient(EscalateRequestTextureHeldByTheEngine {
        name: name.to_string(),
        shape: a_shape_of_width(width),
    })
}

fn a_history_view(
    name: &str,
    view: EscalateRequestHistoryView,
) -> EscalateRequestFrameProgramResource {
    EscalateRequestFrameProgramResource::History(EscalateRequestTemporalHistoryView {
        name: name.to_string(),
        shape: a_shape_of_width(64),
        view,
    })
}

/// A transient and a temporal history of one name are refused naming both
/// declarations, as the list declares them, so neither is allocated and the
/// texture the first holds is never released under the list.
///
/// Mental-revert: declaring the history after the transient replaces the
/// transient's texture, and a pass naming it fails to resolve its surface.
#[test]
fn a_transient_and_a_temporal_history_of_one_name_are_refused_naming_both() {
    let resources = [
        a_transient("trail", 64),
        a_history_view("trail", EscalateRequestHistoryView::Current),
    ];

    let refusal = match declared_resources_of_a_list(resources.to_vec(), None) {
        Ok(_) => panic!("one name declared as a transient and as a temporal history"),
        Err(refusal) => refusal.to_string(),
    };

    assert!(
        refusal.contains("resource 0 of the list declares `trail` a transient of 64x64")
            && refusal.contains("resource 1 declares it a temporal history of 64x64"),
        "the refusal names both declarations: {refusal}"
    );
}

/// One name declared as a transient in two shapes is refused naming both.
#[test]
fn a_transient_declared_in_two_shapes_is_refused_naming_both() {
    let resources = [a_transient("between", 64), a_transient("between", 32)];

    let refusal = match declared_resources_of_a_list(resources.to_vec(), None) {
        Ok(_) => panic!("one name declared in two shapes"),
        Err(refusal) => refusal.to_string(),
    };

    assert!(
        refusal.contains("a transient of 64x64") && refusal.contains("a transient of 32x64"),
        "the refusal names both shapes: {refusal}"
    );
}

/// Both views of one temporal history, and one transient named twice in one
/// shape, are one declaration each.
#[test]
fn both_views_of_a_history_and_a_transient_named_twice_are_declared() {
    let resources = [
        a_history_view("trail", EscalateRequestHistoryView::Current),
        a_history_view(
            "trail",
            EscalateRequestHistoryView::Previous {
                when_never_written: None,
            },
        ),
        a_transient("between", 64),
        a_transient("between", 64),
    ];

    assert!(declared_resources_of_a_list(resources.to_vec(), None).is_ok());
}

/// An imported slot of `kind`, `format`, `usage` and `shape`.
fn an_imported(
    kind: EscalateRequestImportedKind,
    format: &str,
    usage: &[&str],
    shape: &[u64],
) -> EscalateRequestFrameProgramResource {
    EscalateRequestFrameProgramResource::Imported(EscalateRequestImportedPerFrame {
        kind,
        format: format.to_string(),
        usage: usage.iter().map(|usage| usage.to_string()).collect(),
        shape: shape.to_vec(),
    })
}

/// An imported slot names a usage only as a texture and a shape only as a
/// storage buffer, and a storage buffer names its shape: anything else is
/// refused as the list declares it, naming the kind.
///
/// Red with the shape read only for a storage buffer: a texture naming a
/// shape is declared, the shape dropped.
#[test]
fn an_imported_slot_names_a_usage_only_as_a_texture_and_a_shape_only_as_a_storage_buffer() {
    use EscalateRequestImportedKind::{PixelBuffer, StorageBuffer, Texture};
    for (imported, refused_for) in [
        (
            an_imported(PixelBuffer, "bgra32", &["texture_binding"], &[]),
            "an imported pixel buffer names the usage",
        ),
        (
            an_imported(StorageBuffer, "float32", &["texture_binding"], &[3]),
            "an imported storage buffer names the usage",
        ),
        (
            an_imported(Texture, "rgba8_unorm", &["texture_binding"], &[3]),
            "an imported texture names the shape [3]",
        ),
        (
            an_imported(StorageBuffer, "float32", &[], &[]),
            "needs at least one dimension",
        ),
        (
            an_imported(StorageBuffer, "float64", &[], &[3]),
            "unknown tensor dtype \"float64\"",
        ),
    ] {
        let refusal = match declared_resources_of_a_list(vec![imported], None) {
            Ok(_) => panic!("the slot was declared; expected a refusal naming {refused_for:?}"),
            Err(refusal) => refusal.to_string(),
        };
        assert!(refusal.contains(refused_for), "{refusal}");
    }
    assert!(
        declared_resources_of_a_list(
            vec![an_imported(StorageBuffer, "float32", &[], &[478, 3])],
            None
        )
        .is_ok()
    );
}
