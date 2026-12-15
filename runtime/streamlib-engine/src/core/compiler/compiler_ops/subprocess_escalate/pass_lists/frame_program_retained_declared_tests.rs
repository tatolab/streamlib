// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a declaration naming a program declares beyond a one-shot: the
//! temporal histories a delta's reset bits number, and what such a
//! declaration is refused for before any pass is resolved: a frame number,
//! and more passes, histories or exports than a delta and its answer carry.
//! A selector's candidate is checked against the target it chooses for.

use super::frame_program_declared::declared_frame_program_of;
use super::frame_program_declared_tests::{
    a_brightening_choosing_by, a_color_shape, a_dispatch, a_history_view, a_one_shot, a_surface,
    assert_refused_with, fixed, previous,
};
use super::frame_program_resolved::WhatASelectorsPlaceTakes;
use super::resources_of_a_list::ResourceKnownAtDeclaration;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestCopyPass, EscalateRequestDeclareFrameProgram, EscalateRequestExportedTexture,
    EscalateRequestFrameProgramResource, EscalateRequestHistoryView, EscalateRequestPass,
};
use crate::core::rhi::{TextureFormat, TextureUsages};

/// `request` naming the program `name`.
fn named(
    mut request: EscalateRequestDeclareFrameProgram,
    name: &str,
) -> EscalateRequestDeclareFrameProgram {
    request.program = Some(name.to_string());
    request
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
/// first name it.
///
/// Red with the refusal of a named declaration restored: the declaration is
/// refused naming the program.
#[test]
fn a_declaration_naming_a_program_records_its_histories() {
    let request = named(
        a_one_shot(
            vec![
                a_surface("source"),
                a_history_view("trail", EscalateRequestHistoryView::Current),
                a_surface("destination"),
                a_history_view("glow", previous(None)),
                a_history_view("trail", previous(None)),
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

/// A retained program holding more passes than a delta's enable bits
/// number, more temporal histories than its reset bits number, or more
/// exports than an answer carries is refused naming the first past each; one
/// at each limit is declared.
///
/// Red with each check reverted: the program past the limit is declared,
/// and a delta cannot run its last pass or reset its last history, or an
/// answer carry its last export.
#[test]
fn a_retained_program_past_what_a_delta_holds_is_refused_naming_the_first_past_it() {
    let program_of = |resources: Vec<EscalateRequestFrameProgramResource>, passes: usize| {
        named(
            a_one_shot(resources, (0..passes).map(|_| a_copy()).collect()),
            "past",
        )
    };
    let surfaces = || vec![a_surface("source"), a_surface("destination")];

    if let Err(refusal) = declared_frame_program_of(program_of(surfaces(), 128)) {
        panic!("128 passes are declared: {refusal}");
    }
    assert_refused_with(
        program_of(surfaces(), 129),
        "pass 128 is past the 128 passes a retained program holds; the program declares 129",
    );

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
        depth_target.why_it_does_not_take(ResourceKnownAtDeclaration::Texture {
            format: TextureFormat::Depth32Float,
            usage: TextureUsages::DEPTH_ATTACHMENT,
        }),
        None
    );
    let why = depth_target
        .why_it_does_not_take(ResourceKnownAtDeclaration::Texture {
            format: TextureFormat::Depth32Float,
            usage: TextureUsages::COPY_SRC,
        })
        .expect("a depth texture not created to be a depth attachment is refused");
    assert!(
        why.contains("not created to be drawn into as a depth attachment"),
        "{why}"
    );
    assert!(
        depth_target
            .why_it_does_not_take(ResourceKnownAtDeclaration::Texture {
                format: TextureFormat::Rgba8Unorm,
                usage: TextureUsages::DEPTH_ATTACHMENT,
            })
            .is_some_and(|why| why.contains("draws depth32_float")),
        "a texture of another format is refused naming the depth format"
    );
}
