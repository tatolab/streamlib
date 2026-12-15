// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a frame program's declaration is refused for before any pass is
//! resolved, each refusal naming its subject in full, and what a one-shot
//! declares: each selector's binding or target reading its first candidate,
//! and each pass's enable bit and each history fallback recorded.

use super::frame_program_declared::{
    FrameProgramDeclared, PassKindDeclared, SelectorDeclared, TemporalHistoryFallback,
    WhenNeverWritten, declared_frame_program_of,
};
use super::resources_of_a_list::ResourceDeclared;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateComputeBindingKind, EscalateRequestCopyPass, EscalateRequestDeclareFrameProgram,
    EscalateRequestDispatchPass, EscalateRequestDispatchPassBinding, EscalateRequestDrawPass,
    EscalateRequestDrawPassDraw, EscalateRequestDrawPassDrawKind, EscalateRequestDrawPassScissor,
    EscalateRequestDrawPassViewport, EscalateRequestExportedTexture, EscalateRequestExtent,
    EscalateRequestExtentRule, EscalateRequestExtentShifted, EscalateRequestFillMipChainPass,
    EscalateRequestFrameProgramResource, EscalateRequestFrameProgramSelector,
    EscalateRequestHistoryView, EscalateRequestHistoryWhenNeverWritten, EscalateRequestPass,
    EscalateRequestPassTarget, EscalateRequestSelectedBinding, EscalateRequestSelectorCandidate,
    EscalateRequestSelectorChooses, EscalateRequestTargetLoadOp, EscalateRequestTargetStoreOp,
    EscalateRequestTemporalHistoryView, EscalateRequestTextureHeldByTheEngine,
    EscalateRequestTextureShapeDeclared,
};
use crate::core::context::pass_declaration::ClearValue;

/// The usage every color texture these tests declare is created with.
fn drawn_and_sampled() -> Vec<String> {
    vec![
        "render_attachment".to_string(),
        "texture_binding".to_string(),
    ]
}

/// A fixed extent rule of `width` by `height`.
fn fixed(width: u32, height: u32) -> EscalateRequestExtentRule {
    EscalateRequestExtentRule::Fixed(EscalateRequestExtent { width, height })
}

/// The extent rule following the program's extent shifted right by `shift`.
fn of_the_extent(shift: u32) -> EscalateRequestExtentRule {
    EscalateRequestExtentRule::OfTheExtent(EscalateRequestExtentShifted { shift })
}

/// An rgba16 shape drawn and sampled, by `extent_rule`.
fn a_color_shape(extent_rule: EscalateRequestExtentRule) -> EscalateRequestTextureShapeDeclared {
    EscalateRequestTextureShapeDeclared {
        extent_rule,
        format: "rgba16_float".to_string(),
        usage: drawn_and_sampled(),
    }
}

fn a_surface(surface_id: &str) -> EscalateRequestFrameProgramResource {
    EscalateRequestFrameProgramResource::SurfaceId(surface_id.to_string())
}

fn a_transient_of(
    name: &str,
    extent_rule: EscalateRequestExtentRule,
) -> EscalateRequestFrameProgramResource {
    EscalateRequestFrameProgramResource::Transient(EscalateRequestTextureHeldByTheEngine {
        name: name.to_string(),
        shape: a_color_shape(extent_rule),
    })
}

/// A view of the 64x32 color temporal history `name`.
fn a_history_view(
    name: &str,
    view: EscalateRequestHistoryView,
) -> EscalateRequestFrameProgramResource {
    a_history_view_in(name, a_color_shape(fixed(64, 32)), view)
}

fn a_history_view_in(
    name: &str,
    shape: EscalateRequestTextureShapeDeclared,
    view: EscalateRequestHistoryView,
) -> EscalateRequestFrameProgramResource {
    EscalateRequestFrameProgramResource::History(EscalateRequestTemporalHistoryView {
        name: name.to_string(),
        shape,
        view,
    })
}

/// The previous view of a history reading `when_never_written` when no
/// frame has written it.
fn previous(
    when_never_written: Option<EscalateRequestHistoryWhenNeverWritten>,
) -> EscalateRequestHistoryView {
    EscalateRequestHistoryView::Previous { when_never_written }
}

/// The fallback to the candidate `resource` of the selector `selector`.
fn falls_back_to(selector: &str, resource: u32) -> Option<EscalateRequestHistoryWhenNeverWritten> {
    Some(EscalateRequestHistoryWhenNeverWritten::SelectorCandidate(
        EscalateRequestSelectorCandidate {
            selector: selector.to_string(),
            resource,
        },
    ))
}

/// A dispatch called `name` binding `source` and `destination`, each to the
/// resource at the place it names.
fn a_dispatch(name: &str, source: u32, destination: u32) -> EscalateRequestPass {
    EscalateRequestPass::Dispatch(EscalateRequestDispatchPass {
        name: Some(name.to_string()),
        kernel_id: "a kernel no test resolves".to_string(),
        bindings: vec![
            EscalateRequestDispatchPassBinding {
                kind: EscalateComputeBindingKind::SampledTexture,
                name: "source".to_string(),
                resource: source,
            },
            EscalateRequestDispatchPassBinding {
                kind: EscalateComputeBindingKind::StorageImage,
                name: "destination".to_string(),
                resource: destination,
            },
        ],
        group_count_x: 1,
        group_count_y: 1,
        group_count_z: 1,
        push_constants_hex: String::new(),
        enable_bit: None,
        slots: Default::default(),
    })
}

/// A draw called `paint` into the color target at `target`, rendering over
/// `render_area`.
fn a_draw(target: u32, render_area: EscalateRequestExtentRule) -> EscalateRequestDrawPass {
    EscalateRequestDrawPass {
        name: Some("paint".to_string()),
        kernel_id: "a kernel no test resolves".to_string(),
        bindings: Vec::new(),
        color_targets: vec![EscalateRequestPassTarget {
            resource: target,
            mip_level: 0,
            array_layer: 0,
            load: EscalateRequestTargetLoadOp::Clear,
            clear_value: None,
            store: EscalateRequestTargetStoreOp::Store,
        }],
        depth_target: None,
        vertex_buffers: Vec::new(),
        index_buffer: None,
        draw: EscalateRequestDrawPassDraw {
            first_index: 0,
            first_instance: 0,
            first_vertex: 0,
            index_count: 0,
            instance_count: 1,
            kind: EscalateRequestDrawPassDrawKind::Draw,
            vertex_count: 3,
            vertex_offset: 0,
        },
        render_area,
        push_constants_hex: String::new(),
        uniform_buffers: Vec::new(),
        scissor: None,
        viewport: None,
        enable_bit: None,
        slots: Default::default(),
    }
}

/// A selector called `name` choosing among `candidates` for the binding
/// `source` of pass 0.
fn a_selector_of_the_source(
    name: &str,
    candidates: Vec<u32>,
) -> EscalateRequestFrameProgramSelector {
    EscalateRequestFrameProgramSelector {
        name: name.to_string(),
        pass: 0,
        chooses: EscalateRequestSelectorChooses::Binding(EscalateRequestSelectedBinding {
            name: "source".to_string(),
            element: 0,
        }),
        candidates,
    }
}

/// A one-shot of `resources` and `passes`, naming no program.
fn a_one_shot(
    resources: Vec<EscalateRequestFrameProgramResource>,
    passes: Vec<EscalateRequestPass>,
) -> EscalateRequestDeclareFrameProgram {
    EscalateRequestDeclareFrameProgram {
        program: None,
        resources,
        passes,
        selectors: Vec::new(),
        extent: None,
        frame_number: None,
        request_id: "declare".to_string(),
    }
}

/// A one-shot of a source and a destination surface brightened by one
/// dispatch, choosing its source by `selectors`.
fn a_brightening_choosing_by(
    selectors: Vec<EscalateRequestFrameProgramSelector>,
) -> EscalateRequestDeclareFrameProgram {
    let mut request = a_one_shot(
        vec![a_surface("source"), a_surface("destination")],
        vec![a_dispatch("brighten", 0, 1)],
    );
    request.selectors = selectors;
    request
}

/// A one-shot of a draw into a surface over `render_area` in a declaration
/// of `extent`.
fn a_painting_over(
    render_area: EscalateRequestExtentRule,
    extent: Option<EscalateRequestExtent>,
) -> EscalateRequestDeclareFrameProgram {
    let mut request = a_one_shot(
        vec![a_surface("picture")],
        vec![EscalateRequestPass::Draw(Box::new(a_draw(0, render_area)))],
    );
    request.extent = extent;
    request
}

/// A 1920x1080 extent.
fn full_hd() -> Option<EscalateRequestExtent> {
    Some(EscalateRequestExtent {
        width: 1920,
        height: 1080,
    })
}

/// Assert `request` is refused with `refusal`, the whole of what a refusal
/// of the declaration says.
#[track_caller]
fn assert_refused_with(request: EscalateRequestDeclareFrameProgram, refusal: &str) {
    match declared_frame_program_of(request) {
        Ok(_) => panic!("the declaration was declared; it is refused with: {refusal}"),
        Err(refused) => assert_eq!(
            refused.to_string(),
            format!("GPU operation failed: {refusal}")
        ),
    }
}

/// A declaration naming a program to keep is refused naming it.
///
/// Mental-revert: running a named program as a one-shot answers Ok and keeps
/// nothing, so the helper's later ticks name a program the engine never
/// held.
#[test]
fn a_declaration_naming_a_program_is_refused_naming_it() {
    let mut request = a_brightening_choosing_by(Vec::new());
    request.program = Some("bloom chain".to_string());

    assert_refused_with(
        request,
        "frame program `bloom chain`: retained frame programs are not offered by this engine",
    );
}

/// Each selector of a program is refused naming it, for a name left empty
/// or taken by another, a pass outside the program, no candidate, a
/// candidate outside the program's resources, and a binding another
/// selector chooses for.
///
/// Mental-revert: dropping any one check accepts a declaration whose
/// retained program binds a pass or a resource it does not hold, or two
/// selectors fighting over one binding.
#[test]
fn a_selector_is_refused_naming_it_for_each_way_it_names_what_the_program_does_not_hold() {
    let source_of = a_selector_of_the_source;
    for (selectors, refusal) in [
        (
            vec![source_of("", vec![0])],
            "selector 0 has no name; each selector of a program is named",
        ),
        (
            vec![source_of("lit", vec![0]), source_of("lit", vec![1])],
            "selector `lit` is declared twice; each selector of a program has its own name",
        ),
        (
            vec![EscalateRequestFrameProgramSelector {
                pass: 3,
                ..source_of("lit", vec![0])
            }],
            "selector `lit` chooses for pass 3, and the program holds 1 pass(es)",
        ),
        (
            vec![source_of("lit", Vec::new())],
            "selector `lit` names no candidate",
        ),
        (
            vec![source_of("lit source", vec![0, 5])],
            "selector `lit source` names resource 5 as a candidate, which is not in the \
             program's resources, which hold 2",
        ),
        (
            vec![source_of("lit", vec![0]), source_of("unlit", vec![1])],
            "selector `unlit` chooses for binding `source` of pass `brighten`, which selector \
             `lit` chooses for",
        ),
        (
            vec![EscalateRequestFrameProgramSelector {
                chooses: EscalateRequestSelectorChooses::Binding(EscalateRequestSelectedBinding {
                    name: "lights".to_string(),
                    element: 0,
                }),
                ..source_of("lit source", vec![0])
            }],
            "selector `lit source` chooses for binding `lights` of pass `brighten`, which it \
             does not hold",
        ),
        (
            vec![EscalateRequestFrameProgramSelector {
                chooses: EscalateRequestSelectorChooses::Binding(EscalateRequestSelectedBinding {
                    name: "source".to_string(),
                    element: 1,
                }),
                ..source_of("lit", vec![0])
            }],
            "selector `lit` chooses for element 1 of binding `source` of pass `brighten`, which \
             it does not hold",
        ),
    ] {
        assert_refused_with(a_brightening_choosing_by(selectors), refusal);
    }
}

/// Two selectors choosing for one color target of a draw are refused naming
/// both and the target.
#[test]
fn two_selectors_choosing_for_one_target_are_refused_naming_both() {
    let mut request = a_painting_over(fixed(8, 8), None);
    request.resources.push(a_surface("other picture"));
    let of_the_target = |name: &str| EscalateRequestFrameProgramSelector {
        name: name.to_string(),
        pass: 0,
        chooses: EscalateRequestSelectorChooses::ColorTarget(0),
        candidates: vec![0, 1],
    };
    request.selectors = vec![of_the_target("first"), of_the_target("second")];

    assert_refused_with(
        request,
        "selector `second` chooses for color target 0 of pass `paint`, which selector `first` \
         chooses for",
    );
}

/// A selector choosing for a copy or a mip-chain fill, which hold no binding
/// or target, is refused naming the pass.
#[test]
fn a_selector_choosing_for_a_copy_or_a_mip_chain_fill_is_refused_naming_the_pass() {
    for (pass, refusal) in [
        (
            EscalateRequestPass::Copy(EscalateRequestCopyPass {
                name: Some("move".to_string()),
                source: 0,
                destination: 1,
                enable_bit: None,
            }),
            "selector `lit` chooses for binding `source` of pass `move`, which it does not hold",
        ),
        (
            EscalateRequestPass::FillMipChain(EscalateRequestFillMipChainPass {
                name: Some("shrink".to_string()),
                resource: 0,
                enable_bit: None,
            }),
            "selector `lit` chooses for binding `source` of pass `shrink`, which it does not \
             hold",
        ),
    ] {
        let mut request = a_one_shot(
            vec![a_surface("source"), a_surface("destination")],
            vec![pass],
        );
        request.selectors = vec![a_selector_of_the_source("lit", vec![0])];
        assert_refused_with(request, refusal);
    }
}

/// A transient or an export following the program's extent in a declaration
/// carrying none is refused naming the resource, as is one shifted 32 bits
/// or more.
///
/// Mental-revert: reading a missing extent as zero hands the allocator a
/// texture of no pixels, refused far from the rule that asked for it.
#[test]
fn an_extent_rule_following_an_extent_it_cannot_is_refused_naming_it() {
    let export = EscalateRequestFrameProgramResource::Export(EscalateRequestExportedTexture {
        output_pool_key: "the picture".to_string(),
        rotation_depth: 3,
        shape: EscalateRequestTextureShapeDeclared {
            format: "rgba8_unorm".to_string(),
            ..a_color_shape(of_the_extent(0))
        },
    });
    let mut shifted_past_the_bits =
        a_one_shot(vec![a_transient_of("bloom", of_the_extent(32))], Vec::new());
    shifted_past_the_bits.extent = full_hd();

    assert_refused_with(
        a_one_shot(vec![a_transient_of("bloom", of_the_extent(1))], Vec::new()),
        "resource 0 of the list: the transient `bloom` follows the program's extent, and the \
         declaration carries no extent",
    );
    assert_refused_with(
        a_one_shot(vec![export], Vec::new()),
        "resource 0 of the list: the export through `the picture` follows the program's \
         extent, and the declaration carries no extent",
    );
    assert_refused_with(
        shifted_past_the_bits,
        "resource 0 of the list: the transient `bloom` follows the program's extent shifted \
         right by 32 bits; a shift is below 32",
    );
}

/// A declaration's extent holding no pixel is refused naming it, and so is
/// one that no texture and no render area follows.
///
/// Mental-revert: accepting an extent nothing follows lets a helper believe
/// a resize resizes something; one of no pixels sizes every follower to one.
#[test]
fn a_declarations_extent_of_no_pixel_or_sizing_nothing_is_refused_naming_it() {
    let mut no_pixel = a_one_shot(vec![a_transient_of("bloom", of_the_extent(1))], Vec::new());
    no_pixel.extent = Some(EscalateRequestExtent {
        width: 0,
        height: 1080,
    });
    let mut sizing_nothing = a_one_shot(vec![a_transient_of("bloom", fixed(7, 9))], Vec::new());
    sizing_nothing.extent = full_hd();

    assert_refused_with(no_pixel, "the declaration's extent 0x1080 holds no pixel");
    assert_refused_with(
        sizing_nothing,
        "the declaration's extent 1920x1080 sizes nothing: no texture's extent rule and no \
         draw's render area follows it",
    );
}

/// A transient following the program's extent is declared in that extent
/// shifted, at least one pixel a side, and a fixed one in its own.
#[test]
fn an_extent_rule_comes_to_the_programs_extent_shifted_or_its_own() {
    let mut request = a_one_shot(
        vec![
            a_transient_of("half", of_the_extent(1)),
            a_transient_of("far below a pixel", of_the_extent(12)),
            a_transient_of("fixed", fixed(7, 9)),
        ],
        Vec::new(),
    );
    request.extent = full_hd();

    let FrameProgramDeclared { resources, .. } =
        declared_frame_program_of(request).expect("the declaration is declared");

    let extents: Vec<(u32, u32)> = resources
        .iter()
        .map(|resource| match resource {
            ResourceDeclared::Transient { descriptor, .. } => (descriptor.width, descriptor.height),
            _ => panic!("every resource is a transient"),
        })
        .collect();
    assert_eq!(extents, vec![(960, 540), (1, 1), (7, 9)]);
}

/// A draw's render area following the program's extent is refused naming
/// the pass in a declaration carrying no extent, and where it names a
/// viewport or a scissor; a fixed one keeps both, and one following the
/// extent names neither.
///
/// Mental-revert: accepting a viewport on a render area that follows the
/// extent leaves it at the old size after the extent changes.
#[test]
fn a_render_area_following_the_extent_is_refused_naming_the_pass_where_it_cannot() {
    let viewport = EscalateRequestDrawPassViewport {
        height: 8.0,
        max_depth: 1.0,
        min_depth: 0.0,
        width: 8.0,
        x: 0.0,
        y: 0.0,
    };
    let scissor = EscalateRequestDrawPassScissor {
        height: 8,
        width: 8,
        x: 0,
        y: 0,
    };
    let with = |render_area, viewport: Option<_>, scissor: Option<_>| {
        let mut request = a_painting_over(render_area, full_hd());
        if let EscalateRequestPass::Draw(draw) = &mut request.passes[0] {
            draw.viewport = viewport;
            draw.scissor = scissor;
        }
        request
    };

    assert_refused_with(
        a_painting_over(of_the_extent(1), None),
        "the render area of pass `paint` follows the program's extent, and the declaration \
         carries no extent",
    );
    assert_refused_with(
        with(of_the_extent(0), Some(viewport.clone()), None),
        "pass `paint` names a viewport, and its render area follows the program's extent; such \
         a draw renders over the whole of its render area",
    );
    assert_refused_with(
        with(of_the_extent(0), None, Some(scissor.clone())),
        "pass `paint` names a scissor, and its render area follows the program's extent; such a \
         draw renders over the whole of its render area",
    );
    let mut fixed_with_both = with(fixed(8, 8), Some(viewport), Some(scissor));
    fixed_with_both.extent = None;
    assert!(declared_frame_program_of(fixed_with_both).is_ok());
    assert!(declared_frame_program_of(with(of_the_extent(1), None, None)).is_ok());
}

/// Both views of one temporal history declaring it by different extent
/// rules are refused naming both, even where the rules come to one extent.
///
/// Mental-revert: comparing only the extent each rule comes to accepts the
/// pair, and the history's views part ways once the extent changes.
#[test]
fn two_views_of_a_history_by_different_extent_rules_are_refused_naming_both() {
    let mut request = a_one_shot(
        vec![
            a_history_view_in(
                "trail",
                a_color_shape(fixed(960, 540)),
                EscalateRequestHistoryView::Current,
            ),
            a_history_view_in("trail", a_color_shape(of_the_extent(1)), previous(None)),
        ],
        Vec::new(),
    );
    request.extent = full_hd();

    assert_refused_with(
        request,
        "resource 0 of the list declares `trail` a temporal history of 960x540 rgba16_float \
         texture (usage copy_src|copy_dst|texture_binding|render_attachment) at a fixed \
         extent, and resource 1 declares it a temporal history of 960x540 rgba16_float texture \
         (usage copy_src|copy_dst|texture_binding|render_attachment) following the program's \
         extent shifted right by 1; a list declares each name it holds a texture under one way",
    );
}

/// Two previous views of one history reading different values when never
/// written are refused naming both.
///
/// Mental-revert: keeping both fallbacks clears the one texture both views
/// name and binds a selector's other candidate in the same tick.
#[test]
fn two_previous_views_of_a_history_reading_different_fallbacks_are_refused_naming_both() {
    let clear = |value: f32| {
        Some(EscalateRequestHistoryWhenNeverWritten::Clear(vec![
            value;
            4
        ]))
    };
    for (first, second) in [(clear(0.0), clear(1.0)), (clear(0.0), None)] {
        let request = a_one_shot(
            vec![
                a_history_view("trail", previous(first)),
                a_history_view("trail", previous(second)),
            ],
            Vec::new(),
        );
        assert_refused_with(
            request,
            "resources 0 and 1, each the previous view of the temporal history `trail`, read \
             different values when never written; the views are one texture, which reads one",
        );
    }
    let alike = a_one_shot(
        vec![
            a_history_view("trail", previous(clear(0.5))),
            a_history_view("trail", previous(clear(0.5))),
        ],
        Vec::new(),
    );
    assert!(declared_frame_program_of(alike).is_ok());
}

/// A previous view clearing to a value its texture does not take is refused
/// naming the history and the values a texture of its aspect takes.
#[test]
fn a_clear_fallback_of_the_wrong_width_is_refused_naming_the_history() {
    let depth = EscalateRequestTextureShapeDeclared {
        extent_rule: fixed(64, 32),
        format: "depth32_float".to_string(),
        usage: vec!["depth_attachment".to_string()],
    };
    let clear = |values: Vec<f32>| Some(EscalateRequestHistoryWhenNeverWritten::Clear(values));

    assert_refused_with(
        a_one_shot(
            vec![a_history_view("trail", previous(clear(vec![0.0; 3])))],
            Vec::new(),
        ),
        "resource 0, the previous view of the temporal history `trail`, when never written, \
         clears to 3 value(s); a color texture clears to 4",
    );
    assert_refused_with(
        a_one_shot(
            vec![a_history_view_in(
                "nearness",
                depth,
                previous(clear(vec![1.0; 4])),
            )],
            Vec::new(),
        ),
        "resource 0, the previous view of the temporal history `nearness`, when never \
         written, clears to 4 value(s); a depth texture clears to 1",
    );
}

/// A history fallback naming a selector the program does not declare, one
/// that does not choose among the previous view, or a resource that is not
/// another of its candidates is refused naming the history, the selector
/// and the resource.
///
/// Mental-revert: accepting any of them lets a never-written history read a
/// texture its binding was never checked against.
#[test]
fn a_history_fallback_naming_what_its_selector_does_not_choose_among_is_refused_naming_it() {
    let trail_falling_back_to = |selector: &str, resource: u32, candidates: Vec<u32>| {
        let mut request = a_one_shot(
            vec![
                a_history_view("trail", previous(falls_back_to(selector, resource))),
                a_surface("destination"),
                a_surface("black"),
                a_surface("gray"),
            ],
            vec![a_dispatch("accumulate", 0, 1)],
        );
        request.selectors = vec![a_selector_of_the_source("trail or black", candidates)];
        request
    };

    assert_refused_with(
        trail_falling_back_to("nowhere", 2, vec![0, 2]),
        "resource 0, the previous view of the temporal history `trail`, falls back to a \
         candidate of selector `nowhere`, which the program does not declare",
    );
    assert_refused_with(
        trail_falling_back_to("trail or black", 2, vec![2, 3]),
        "resource 0, the previous view of the temporal history `trail`, falls back to a \
         candidate of selector `trail or black`, which does not choose among it; its \
         candidates are [2, 3]",
    );
    assert_refused_with(
        trail_falling_back_to("trail or black", 2, vec![0, 3]),
        "resource 0, the previous view of the temporal history `trail`, falls back to resource \
         2, which is not another candidate of selector `trail or black`; its candidates are [0, \
         3]",
    );
}

/// A history fallback to a candidate that is itself a previous view, of
/// another history or of its own by another place, is refused naming both
/// resources.
///
/// Mental-revert: accepting it binds, in a frame no frame before has written
/// either history, a texture nothing wrote.
#[test]
fn a_history_fallback_to_a_previous_view_is_refused_naming_both() {
    let falling_back_to = |candidate: EscalateRequestFrameProgramResource| {
        let mut request = a_one_shot(
            vec![
                a_history_view("trail", previous(falls_back_to("trail or other", 2))),
                a_surface("destination"),
                candidate,
            ],
            vec![a_dispatch("accumulate", 0, 1)],
        );
        request.selectors = vec![a_selector_of_the_source("trail or other", vec![0, 2])];
        request
    };

    assert_refused_with(
        falling_back_to(a_history_view("glow", previous(None))),
        "resource 0, the previous view of the temporal history `trail`, falls back to resource \
         2, the previous view of the temporal history `glow`, which no frame may have written \
         either; a fallback reads a texture that holds what was written",
    );
    assert_refused_with(
        falling_back_to(a_history_view(
            "trail",
            previous(falls_back_to("trail or other", 2)),
        )),
        "resource 0, the previous view of the temporal history `trail`, falls back to resource \
         2, the previous view of the temporal history `trail`, which no frame may have written \
         either; a fallback reads a texture that holds what was written",
    );
}

/// Two history fallbacks through one selector are refused naming both
/// resources.
///
/// Mental-revert: accepting them leaves the selector reading whichever
/// fallback a tick finds first, while the other history's previous view
/// reads a texture nothing wrote.
#[test]
fn two_history_fallbacks_through_one_selector_are_refused_naming_both() {
    let mut request = a_one_shot(
        vec![
            a_history_view("trail", previous(falls_back_to("source", 2))),
            a_history_view("glow", previous(falls_back_to("source", 2))),
            a_surface("black"),
            a_surface("destination"),
        ],
        vec![a_dispatch("accumulate", 0, 3)],
    );
    request.selectors = vec![a_selector_of_the_source("source", vec![0, 1, 2])];

    assert_refused_with(
        request,
        "resource 1, the previous view of the temporal history `glow`, falls back through \
         selector `source`, which resource 0, the previous view of the temporal history \
         `trail`, falls back through; a selector reads one history's fallback",
    );

    let mut one_history_twice = a_one_shot(
        vec![
            a_history_view("trail", previous(falls_back_to("source", 2))),
            a_history_view("trail", previous(falls_back_to("source", 2))),
            a_surface("black"),
            a_surface("destination"),
        ],
        vec![a_dispatch("accumulate", 0, 3)],
    );
    one_history_twice.selectors = vec![a_selector_of_the_source("source", vec![0, 1, 2])];
    assert!(
        declared_frame_program_of(one_history_twice).is_ok(),
        "two places of one history's previous view fall back through one selector alike"
    );
}

/// A previous view falling back through a selector, which another pass
/// reads directly, is refused naming that pass and the resource.
///
/// Mental-revert: accepting it leaves the pass reading the view directly in
/// a frame no frame before has written it, a texture nothing wrote, while
/// only the selector's place reads the fallback.
#[test]
fn a_previous_view_read_other_than_through_its_selector_is_refused_naming_the_pass() {
    let mut request = a_one_shot(
        vec![
            a_history_view("trail", previous(falls_back_to("trail or black", 2))),
            a_surface("destination"),
            a_surface("black"),
        ],
        vec![
            a_dispatch("through the selector", 2, 1),
            a_dispatch("directly", 0, 1),
        ],
    );
    request.selectors = vec![a_selector_of_the_source("trail or black", vec![0, 2])];

    assert_refused_with(
        request,
        "pass `directly` names resource 0, the previous view of the temporal history `trail`, \
         other than through selector `trail or black`, which it falls back through when never \
         written; there it reads a texture no frame may have written",
    );
}

/// A one-shot's selector sets the binding it chooses for to its first
/// candidate, whatever resource the binding named, and its enable bits and
/// history fallbacks are recorded as declared.
///
/// Mental-revert: leaving the binding at the resource it named binds the
/// gray surface where the selector's first candidate is the trail.
#[test]
fn a_one_shot_reads_each_selectors_first_candidate_and_records_what_it_declares() {
    let mut dispatch = a_dispatch("accumulate", 3, 1);
    if let EscalateRequestPass::Dispatch(dispatch) = &mut dispatch {
        dispatch.enable_bit = Some(5);
    }
    let mut request = a_one_shot(
        vec![
            a_history_view("trail", previous(falls_back_to("trail or black", 2))),
            a_surface("destination"),
            a_surface("black"),
            a_surface("gray"),
            a_history_view(
                "glow",
                previous(Some(EscalateRequestHistoryWhenNeverWritten::Clear(vec![
                    0.0, 0.0, 0.0, 1.0,
                ]))),
            ),
        ],
        vec![
            dispatch,
            EscalateRequestPass::Copy(EscalateRequestCopyPass {
                name: None,
                source: 4,
                destination: 1,
                enable_bit: Some(127),
            }),
        ],
    );
    request.selectors = vec![a_selector_of_the_source("trail or black", vec![0, 2])];

    let FrameProgramDeclared {
        passes,
        selectors,
        history_fallbacks,
        ..
    } = declared_frame_program_of(request).expect("the declaration is declared");

    let PassKindDeclared::Dispatch(accumulate) = &passes[0].pass else {
        panic!("pass 0 is the dispatch");
    };
    assert_eq!(
        accumulate.bindings[0].resource, 0,
        "the binding reads the selector's first candidate"
    );
    assert_eq!(
        passes
            .iter()
            .map(|pass| (pass.name.as_str(), pass.enable_bit))
            .collect::<Vec<_>>(),
        vec![("accumulate", Some(5)), ("copy 0 of this batch", Some(127))]
    );
    assert_eq!(
        selectors,
        vec![SelectorDeclared {
            name: "trail or black".to_string(),
            pass: 0,
            chooses: EscalateRequestSelectorChooses::Binding(EscalateRequestSelectedBinding {
                name: "source".to_string(),
                element: 0,
            }),
            first_candidate: 0,
            later_candidates: vec![2],
        }]
    );
    assert_eq!(
        history_fallbacks,
        vec![
            TemporalHistoryFallback {
                resource: 0,
                history: "trail".to_string(),
                when_never_written: WhenNeverWritten::SelectorCandidate {
                    selector: 0,
                    resource: 2,
                },
            },
            TemporalHistoryFallback {
                resource: 4,
                history: "glow".to_string(),
                when_never_written: WhenNeverWritten::Clear(ClearValue::Color([
                    0.0, 0.0, 0.0, 1.0,
                ])),
            },
        ]
    );
}

/// A pass naming an enable bit past those a program holds is refused naming
/// the pass and the bit.
#[test]
fn an_enable_bit_past_those_a_program_holds_is_refused_naming_the_pass() {
    let mut request = a_brightening_choosing_by(Vec::new());
    if let EscalateRequestPass::Dispatch(dispatch) = &mut request.passes[0] {
        dispatch.enable_bit = Some(128);
    }

    assert_refused_with(
        request,
        "pass `brighten` names enable bit 128; a frame program's enable bits are below 128",
    );
}
