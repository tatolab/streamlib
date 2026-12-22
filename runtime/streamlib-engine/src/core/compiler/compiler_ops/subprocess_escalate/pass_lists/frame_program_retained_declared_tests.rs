// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a declaration naming a program declares beyond a one-shot: the
//! temporal histories a delta's reset bits number and the imported slots it
//! names frames for, and what such a declaration is refused for before any
//! pass is resolved: a frame number, and more histories, imported slots or
//! exports than a delta and its answer carry; it holds any number of passes.
//! A one-shot naming an imported slot is refused.

use super::frame_program_declared::declared_frame_program_of;
use super::frame_program_declared_tests::{
    a_brightening_choosing_by, a_color_shape, a_dispatch, a_history_view, a_one_shot, a_surface,
    assert_refused_with, fixed, previous,
};
use super::resources_of_a_list::ResourceKnownAtDeclaration;
use super::what_a_selectors_place_takes::{HowThePlaceNamesIt, WhatASelectorsPlaceTakes};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestCopyPass, EscalateRequestDeclareFrameProgram, EscalateRequestExportedTexture,
    EscalateRequestFrameProgramResource, EscalateRequestHistoryView, EscalateRequestImportedKind,
    EscalateRequestImportedPerFrame, EscalateRequestPass,
};
use crate::core::rhi::{
    PixelFormat, TensorElementType, TensorStorageBufferLayout, TextureFormat, TextureUsages,
};

/// `request` naming the program `name`.
fn named(
    mut request: EscalateRequestDeclareFrameProgram,
    name: &str,
) -> EscalateRequestDeclareFrameProgram {
    request.program = Some(name.to_string());
    request
}

/// An imported slot of an rgba8 texture sampled each frame.
fn an_imported_texture() -> EscalateRequestFrameProgramResource {
    EscalateRequestFrameProgramResource::Imported(EscalateRequestImportedPerFrame {
        kind: EscalateRequestImportedKind::Texture,
        format: "rgba8_unorm".to_string(),
        usage: vec!["texture_binding".to_string()],
        shape: Vec::new(),
    })
}

/// An export through the pool `output_pool_key`.
fn an_export_through(output_pool_key: &str) -> EscalateRequestFrameProgramResource {
    EscalateRequestFrameProgramResource::Export(EscalateRequestExportedTexture {
        output_pool_key: output_pool_key.to_string(),
        rotation_depth: 2,
        shape: a_color_shape(fixed(64, 32)),
    })
}

/// A copy of the resource at 0 into the one at 1.
fn a_copy() -> EscalateRequestPass {
    EscalateRequestPass::Copy(EscalateRequestCopyPass {
        name: None,
        source: 0,
        destination: 1,
        enable_bit: None,
    })
}

/// A declaration naming a program is declared, not refused, and records its
/// name, each temporal history it names once in the order its resources
/// first name it, and the place of each imported slot in order with what
/// every frame it reads is checked to be, each by its own declaration
/// whatever resources come between them.
///
/// Red with the refusal of a named declaration restored: the declaration is
/// refused naming the program.
#[test]
fn a_declaration_naming_a_program_records_its_histories_and_imported_slots() {
    let request = named(
        a_one_shot(
            vec![
                an_imported_texture(),
                a_history_view("trail", EscalateRequestHistoryView::Current),
                a_surface("destination"),
                a_history_view("glow", previous(None)),
                a_history_view("trail", previous(None)),
                EscalateRequestFrameProgramResource::Imported(EscalateRequestImportedPerFrame {
                    kind: EscalateRequestImportedKind::PixelBuffer,
                    format: "bgra32".to_string(),
                    usage: Vec::new(),
                    shape: Vec::new(),
                }),
            ],
            vec![a_dispatch("brighten", 0, 2)],
        ),
        "bloom chain",
    );

    let declared = match declared_frame_program_of(request) {
        Ok(declared) => declared,
        Err(refusal) => panic!("the named declaration was refused: {refusal}"),
    };

    assert_eq!(declared.program.as_deref(), Some("bloom chain"));
    assert_eq!(declared.histories, vec!["trail", "glow"]);
    let [
        (
            0,
            ResourceKnownAtDeclaration::Texture {
                format: TextureFormat::Rgba8Unorm,
                usage,
            },
        ),
        (
            5,
            ResourceKnownAtDeclaration::PixelBuffer {
                format: PixelFormat::Bgra32,
            },
        ),
    ] = declared.imports[..]
    else {
        panic!(
            "the imported slots are each resource 0's texture and resource 5's pixel buffer: {:?}",
            declared.imports
        );
    };
    assert!(usage.contains(TextureUsages::TEXTURE_BINDING));
}

/// A one-shot naming an imported slot is refused naming the slot's place:
/// only a retained program's delta names the frame it reads.
///
/// Red with the check reverted: the one-shot is declared, and its tick
/// finds no frame for the slot.
#[test]
fn a_one_shot_naming_an_imported_slot_is_refused_naming_it() {
    assert_refused_with(
        a_one_shot(
            vec![a_surface("source"), an_imported_texture()],
            vec![a_dispatch("brighten", 0, 1)],
        ),
        "resource 1 is an imported slot, and the declaration names no program; only a retained \
         program's delta names the frame an imported slot reads",
    );
}

/// A retained program naming a frame number is refused naming it: it runs
/// no tick as it is declared.
///
/// Red with the check reverted: the frame number is declared and never
/// counted against the budget.
#[test]
fn a_retained_program_naming_a_frame_number_is_refused_naming_it() {
    let mut request = named(a_brightening_choosing_by(Vec::new()), "bloom chain");
    request.frame_number = Some(7);
    assert_refused_with(
        request,
        "frame program `bloom chain` names frame 7; a retained program runs no tick as it is \
         declared, and each delta names its own frame",
    );
}

/// A retained program holding more temporal histories than a delta's reset
/// bits number, more imported slots than it names frames for, or more
/// exports than an answer carries is refused naming the first past each;
/// one at each limit is declared, and one of more passes than a delta's
/// enable bits number is declared, the bits numbering enable flags.
///
/// Red with each check reverted: the program past the limit is declared,
/// and a delta cannot reset its last history, name its last import or an
/// answer carry its last export. Red with the passes counted against the
/// enable bits: the program of 200 passes is refused.
#[test]
fn a_retained_program_past_what_a_delta_holds_is_refused_naming_the_first_past_it() {
    let program_of = |resources: Vec<EscalateRequestFrameProgramResource>, passes: usize| {
        named(
            a_one_shot(resources, (0..passes).map(|_| a_copy()).collect()),
            "past",
        )
    };
    let surfaces = || vec![a_surface("source"), a_surface("destination")];

    if let Err(refusal) = declared_frame_program_of(program_of(surfaces(), 200)) {
        panic!("200 passes are declared: {refusal}");
    }

    let histories = |count: usize| {
        surfaces()
            .into_iter()
            .chain((0..count).map(|history| {
                a_history_view(
                    &format!("history {history}"),
                    EscalateRequestHistoryView::Current,
                )
            }))
            .collect::<Vec<_>>()
    };
    if let Err(refusal) = declared_frame_program_of(program_of(histories(64), 1)) {
        panic!("64 histories are declared: {refusal}");
    }
    assert_refused_with(
        program_of(histories(65), 1),
        "resource 66, the temporal history `history 64`, is history 65 of the program, past the \
         64 a delta's reset bits number",
    );

    let imports = |count: usize| {
        surfaces()
            .into_iter()
            .chain((0..count).map(|_| an_imported_texture()))
            .collect::<Vec<_>>()
    };
    if let Err(refusal) = declared_frame_program_of(program_of(imports(16), 1)) {
        panic!("16 imported slots are declared: {refusal}");
    }
    assert_refused_with(
        program_of(imports(17), 1),
        "resource 18, imported slot 17 of the program, is past the 16 a delta names frames for",
    );

    let exports = |count: usize| {
        surfaces()
            .into_iter()
            .chain((0..count).map(|export| an_export_through(&format!("pool {export}"))))
            .collect::<Vec<_>>()
    };
    if let Err(refusal) = declared_frame_program_of(program_of(exports(8), 1)) {
        panic!("8 exports are declared: {refusal}");
    }
    assert_refused_with(
        program_of(exports(9), 1),
        "resource 10, the export through `pool 8`, is export 9 of the program, past the 8 an \
         answer carries frames for",
    );
}

/// An imported pixel buffer naming a usage is refused naming the resource:
/// only a texture is created for one.
#[test]
fn an_imported_pixel_buffer_naming_a_usage_is_refused_naming_it() {
    let request = named(
        a_one_shot(
            vec![
                a_surface("source"),
                EscalateRequestFrameProgramResource::Imported(EscalateRequestImportedPerFrame {
                    kind: EscalateRequestImportedKind::PixelBuffer,
                    format: "bgra32".to_string(),
                    usage: vec!["texture_binding".to_string()],
                    shape: Vec::new(),
                }),
            ],
            vec![a_dispatch("brighten", 0, 1)],
        ),
        "camera",
    );
    assert_refused_with(
        request,
        "resource 1 of the list: an imported pixel buffer names the usage [\"texture_binding\"]; \
         only a texture names one",
    );
}

/// A selector's depth-target candidate is taken only as a texture of the
/// kernel's depth format created to be a depth attachment, as a color
/// target's is only as one of its color format created to be drawn into.
///
/// Red with the depth target's usage unchecked: a depth texture created only
/// to be copied is taken as the depth the draw tests against.
#[test]
fn a_depth_target_s_candidate_not_created_to_be_a_depth_attachment_is_refused() {
    let depth_target = WhatASelectorsPlaceTakes::DepthTarget(Some(TextureFormat::Depth32Float));
    assert_eq!(
        depth_target.why_it_does_not_take(
            &ResourceKnownAtDeclaration::Texture {
                format: TextureFormat::Depth32Float,
                usage: TextureUsages::DEPTH_ATTACHMENT,
            },
            HowThePlaceNamesIt::AsASelectorsCandidate
        ),
        None
    );
    let why = depth_target
        .why_it_does_not_take(
            &ResourceKnownAtDeclaration::Texture {
                format: TextureFormat::Depth32Float,
                usage: TextureUsages::COPY_SRC,
            },
            HowThePlaceNamesIt::AsASelectorsCandidate,
        )
        .expect("a depth texture not created to be a depth attachment is refused");
    assert!(
        why.contains("not created to be drawn into as a depth attachment"),
        "{why}"
    );
    assert!(
        depth_target
            .why_it_does_not_take(
                &ResourceKnownAtDeclaration::Texture {
                    format: TextureFormat::Rgba8Unorm,
                    usage: TextureUsages::DEPTH_ATTACHMENT,
                },
                HowThePlaceNamesIt::AsASelectorsCandidate
            )
            .is_some_and(|why| why.contains("draws depth32_float")),
        "a texture of another format is refused naming the depth format"
    );
}

/// A storage buffer takes no pixel buffer, whether a selector names it as a
/// candidate or a binding names it: a storage-buffer binding binds only a
/// tensor storage buffer the graph holds, which no pixel buffer is.
///
/// Red with a pixel buffer taken by a storage buffer: no reason is given,
/// and the binding is refused at every tick that resolves it.
#[test]
fn a_storage_buffer_takes_no_pixel_buffer() {
    let pixel_buffer = ResourceKnownAtDeclaration::PixelBuffer {
        format: PixelFormat::Bgra32,
    };
    for (how_named, relative_clause) in [
        (HowThePlaceNamesIt::AsASelectorsCandidate, "it chooses for"),
        (HowThePlaceNamesIt::AsTheResourceItBinds, "it is bound to"),
    ] {
        assert_eq!(
            WhatASelectorsPlaceTakes::StorageBuffer.why_it_does_not_take(&pixel_buffer, how_named),
            Some(format!(
                "is a pixel buffer, and the storage buffer {relative_clause} binds only a tensor \
                 storage buffer the graph holds"
            ))
        );
    }
}

/// An imported storage buffer is taken by a storage buffer alone: every
/// place taking a texture refuses it, naming its element type.
///
/// Red with a storage buffer taken by every place: no reason is given, and a
/// sampled binding or a target resolves a tensor as a texture at every tick.
#[test]
fn a_storage_buffer_is_taken_by_a_storage_buffer_alone() {
    let storage_buffer = ResourceKnownAtDeclaration::StorageBuffer(
        TensorStorageBufferLayout::new(vec![478, 3], TensorElementType::Float32)
            .expect("a layout of two dimensions"),
    );
    let how_named = HowThePlaceNamesIt::AsTheResourceItBinds;
    for (place, named) in [
        (WhatASelectorsPlaceTakes::SampledTexture, "sampled binding"),
        (WhatASelectorsPlaceTakes::StorageImage, "storage image"),
        (
            WhatASelectorsPlaceTakes::ColorTarget(TextureFormat::Rgba8Unorm),
            "color target",
        ),
        (
            WhatASelectorsPlaceTakes::DepthTarget(Some(TextureFormat::Depth32Float)),
            "depth target",
        ),
    ] {
        assert_eq!(
            place.why_it_does_not_take(&storage_buffer, how_named),
            Some(format!(
                "is a float32 storage buffer, and the {named} it is bound to takes a texture"
            ))
        );
    }
    assert_eq!(
        WhatASelectorsPlaceTakes::StorageBuffer.why_it_does_not_take(&storage_buffer, how_named),
        None
    );
}
