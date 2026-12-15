// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A temporal history's previous view no list has written reads what the
//! declaration names for it: the texture cleared to a value before any pass
//! reads it, or another candidate of the selector choosing among it; once a
//! list has written the history's current view and it flipped, the previous
//! view reads what that list wrote.

use super::a_resolved_list_runs_ticks_with_new_values_tests::{
    SIDE, assert_every_pixel_is, bytes_of_the_color, register_the_uniform_color_kernel,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestDeclareFrameProgram, EscalateRequestDrawPass, EscalateRequestDrawPassBinding,
    EscalateRequestDrawPassUniformBuffer, EscalateRequestExtent, EscalateRequestExtentRule,
    EscalateRequestFrameProgramResource, EscalateRequestFrameProgramSelector,
    EscalateRequestHistoryView, EscalateRequestHistoryWhenNeverWritten, EscalateRequestPass,
    EscalateRequestSelectedBinding, EscalateRequestSelectorCandidate,
    EscalateRequestSelectorChooses, EscalateRequestTemporalHistoryView,
    EscalateRequestTextureShapeDeclared,
};

const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const GREEN: [f32; 4] = [0.0, 1.0, 0.0, 1.0];
const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
/// Red, green and blue inverted, as the inverting kernel leaves them.
const CYAN_RGBA: [u8; 4] = [0, 255, 255, 255];
const MAGENTA_RGBA: [u8; 4] = [255, 0, 255, 255];
const YELLOW_RGBA: [u8; 4] = [255, 255, 0, 255];

/// The kernels the tests draw with: one painting its uniform buffer's
/// color, and one inverting what it samples at `source_image`.
struct Kernels {
    paint: String,
    invert: String,
}

fn registered_kernels(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
) -> Kernels {
    let (paint, _) = register_the_uniform_color_kernel(sandbox, registry);
    let invert = register_graphics_kernel_or_panic(
        sandbox,
        registry,
        register_from_slang("fallback-invert", INVERT_SAMPLED_INPUT_FRAGMENT_SLANG),
    )
    .handle_id;
    Kernels { paint, invert }
}

/// A `SIDE`² rgba8 texture registered under `surface_id`, drawn into,
/// sampled and read back.
fn a_registered_texture(
    sandbox: &GpuContextLimitedAccess,
    surface_id: &str,
) -> crate::core::context::PooledTextureHandle {
    sandbox
        .escalate(|full| {
            let texture = full.host_inner().acquire_texture(
                &TexturePoolDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm).with_usage(
                    TextureUsages::RENDER_ATTACHMENT
                        | TextureUsages::TEXTURE_BINDING
                        | TextureUsages::COPY_SRC
                        | TextureUsages::COPY_DST,
                ),
            )?;
            full.register_texture(surface_id, texture.texture().clone());
            Ok(texture)
        })
        .expect("a registered texture")
}

/// A view of the `SIDE`² rgba8 temporal history `trail`.
fn the_trail(view: EscalateRequestHistoryView) -> EscalateRequestFrameProgramResource {
    EscalateRequestFrameProgramResource::History(EscalateRequestTemporalHistoryView {
        name: "trail".to_string(),
        shape: EscalateRequestTextureShapeDeclared {
            extent_rule: EscalateRequestExtentRule::Fixed(EscalateRequestExtent {
                width: SIDE,
                height: SIDE,
            }),
            format: "rgba8_unorm".to_string(),
            usage: vec![
                "render_attachment".to_string(),
                "texture_binding".to_string(),
            ],
        },
        view,
    })
}

/// A draw of `kernel_id` into the resource at `target`, sampling the one at
/// `source` where it names one, filling `shade` with `color` where it names
/// one.
fn a_draw(
    kernel_id: &str,
    target: u32,
    source: Option<u32>,
    color: Option<[f32; 4]>,
) -> EscalateRequestPass {
    let mut draw = the_list_of(frame_program_of(batch_under_test_of(
        "fallback-draw",
        vec![make_run_req("fallback-draw", kernel_id, "stand-in")],
    )))
    .passes
    .remove(0);
    let EscalateRequestPass::Draw(wire) = &mut draw else {
        unreachable!("a draw under test is a draw")
    };
    let EscalateRequestDrawPass {
        color_targets,
        bindings,
        uniform_buffers,
        render_area,
        ..
    } = wire.as_mut();
    color_targets[0].resource = target;
    *render_area = EscalateRequestExtentRule::Fixed(EscalateRequestExtent {
        width: SIDE,
        height: SIDE,
    });
    *bindings = source
        .map(|resource| EscalateRequestDrawPassBinding {
            kind: EscalateGraphicsBindingKind::SampledTexture,
            name: "source_image".to_string(),
            resource,
            element: 0,
        })
        .into_iter()
        .collect();
    *uniform_buffers = color
        .map(|color| EscalateRequestDrawPassUniformBuffer {
            name: "shade".to_string(),
            bytes_hex: hex_of(&bytes_of_the_color(color)),
        })
        .into_iter()
        .collect();
    draw
}

/// The list `request` is, as a `declare_frame_program` op carries it.
fn the_list_of(request: EscalateRequest) -> EscalateRequestDeclareFrameProgram {
    let EscalateRequest::DeclareFrameProgram(list) = request else {
        unreachable!("a list under test is a declare_frame_program op")
    };
    list
}

/// A one-shot of `resources` and `passes`.
fn a_one_shot(
    resources: Vec<EscalateRequestFrameProgramResource>,
    passes: Vec<EscalateRequestPass>,
    selectors: Vec<EscalateRequestFrameProgramSelector>,
) -> EscalateRequest {
    EscalateRequest::DeclareFrameProgram(EscalateRequestDeclareFrameProgram {
        program: None,
        resources,
        passes,
        selectors,
        extent: None,
        frame_number: None,
        request_id: "fallback".to_string(),
    })
}

/// Answer `request`, which must be answered Ok.
fn run_ok(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    request: EscalateRequest,
) {
    let response = answered(sandbox, registry, request);
    assert!(
        matches!(response, EscalateResponse::Ok(_)),
        "the one-shot was refused: {response:?}"
    );
}

/// The first one-shot naming a history reads its never-written previous
/// view cleared to the red it falls back to, and paints the current view
/// green; the second reads the green the first wrote.
///
/// Mental-revert: dropping the clear of a never-written previous view leaves
/// the first one-shot sampling a texture nothing wrote, never cyan.
#[test]
fn a_never_written_previous_view_reads_the_value_it_clears_to_then_what_was_written() {
    let sandbox = a_gpu_sandbox();
    let registry = EscalateHandleRegistry::new();
    let kernels = registered_kernels(&sandbox, &registry);
    let first_read = a_registered_texture(&sandbox, "clear-fallback-first-read");
    let second_read = a_registered_texture(&sandbox, "clear-fallback-second-read");
    let a_frame_reading_into = |read_into: &str| {
        a_one_shot(
            vec![
                the_trail(EscalateRequestHistoryView::Previous {
                    when_never_written: Some(EscalateRequestHistoryWhenNeverWritten::Clear(
                        RED.to_vec(),
                    )),
                }),
                the_trail(EscalateRequestHistoryView::Current),
                EscalateRequestFrameProgramResource::SurfaceId(read_into.to_string()),
            ],
            vec![
                a_draw(&kernels.invert, 2, Some(0), None),
                a_draw(&kernels.paint, 1, None, Some(GREEN)),
            ],
            Vec::new(),
        )
    };

    run_ok(
        &sandbox,
        &registry,
        a_frame_reading_into("clear-fallback-first-read"),
    );
    run_ok(
        &sandbox,
        &registry,
        a_frame_reading_into("clear-fallback-second-read"),
    );

    assert_every_pixel_is(
        &sandbox,
        first_read.texture(),
        CYAN_RGBA,
        "the never-written previous view reads the red it is cleared to",
    );
    assert_every_pixel_is(
        &sandbox,
        second_read.texture(),
        MAGENTA_RGBA,
        "the previous view reads the green the first frame wrote",
    );
}

/// The first one-shot naming a history reads, through the selector choosing
/// among its never-written previous view, the selector's other candidate,
/// a blue surface; the second, once a frame wrote the green, reads the
/// previous view the selector names first.
///
/// Mental-revert: leaving the selector at its first candidate in the first
/// frame samples a texture nothing wrote, never yellow.
#[test]
fn a_never_written_previous_view_reads_its_selectors_fallback_then_what_was_written() {
    let sandbox = a_gpu_sandbox();
    let registry = EscalateHandleRegistry::new();
    let kernels = registered_kernels(&sandbox, &registry);
    let _blue = a_registered_texture(&sandbox, "selector-fallback-blue");
    let first_read = a_registered_texture(&sandbox, "selector-fallback-first-read");
    let second_read = a_registered_texture(&sandbox, "selector-fallback-second-read");
    run_ok(
        &sandbox,
        &registry,
        a_one_shot(
            vec![EscalateRequestFrameProgramResource::SurfaceId(
                "selector-fallback-blue".to_string(),
            )],
            vec![a_draw(&kernels.paint, 0, None, Some(BLUE))],
            Vec::new(),
        ),
    );
    let a_frame_reading_into = |read_into: &str| {
        a_one_shot(
            vec![
                the_trail(EscalateRequestHistoryView::Previous {
                    when_never_written: Some(
                        EscalateRequestHistoryWhenNeverWritten::SelectorCandidate(
                            EscalateRequestSelectorCandidate {
                                selector: "trail or blue".to_string(),
                                resource: 1,
                            },
                        ),
                    ),
                }),
                EscalateRequestFrameProgramResource::SurfaceId(
                    "selector-fallback-blue".to_string(),
                ),
                the_trail(EscalateRequestHistoryView::Current),
                EscalateRequestFrameProgramResource::SurfaceId(read_into.to_string()),
            ],
            vec![
                a_draw(&kernels.invert, 3, Some(1), None),
                a_draw(&kernels.paint, 2, None, Some(GREEN)),
            ],
            vec![EscalateRequestFrameProgramSelector {
                name: "trail or blue".to_string(),
                pass: 0,
                chooses: EscalateRequestSelectorChooses::Binding(EscalateRequestSelectedBinding {
                    name: "source_image".to_string(),
                    element: 0,
                }),
                candidates: vec![0, 1],
            }],
        )
    };

    run_ok(
        &sandbox,
        &registry,
        a_frame_reading_into("selector-fallback-first-read"),
    );
    run_ok(
        &sandbox,
        &registry,
        a_frame_reading_into("selector-fallback-second-read"),
    );

    assert_every_pixel_is(
        &sandbox,
        first_read.texture(),
        YELLOW_RGBA,
        "the never-written previous view's selector reads its other candidate, the blue",
    );
    assert_every_pixel_is(
        &sandbox,
        second_read.texture(),
        MAGENTA_RGBA,
        "the selector reads the previous view, holding the green the first frame wrote",
    );
}

/// A one-shot whose never-written previous view is cleared replies with a
/// GPU time for each pass it declares, by its name and in its order, and
/// none for the clear the engine records ahead of them.
///
/// Mental-revert: marking a GPU time after the clear names a leading time
/// the helper never declared, which a reader of times by name in list order
/// takes for its first pass's.
#[test]
fn a_one_shot_clearing_a_never_written_previous_view_times_only_the_passes_it_declares() {
    let sandbox = a_gpu_sandbox();
    let registry = EscalateHandleRegistry::new();
    let kernels = registered_kernels(&sandbox, &registry);
    let _read = a_registered_texture(&sandbox, "timed-clear-fallback-read");
    let named = |name: &str, mut pass: EscalateRequestPass| {
        if let EscalateRequestPass::Draw(draw) = &mut pass {
            draw.name = Some(name.to_string());
        }
        pass
    };
    let declared_names = ["invert the trail", "paint the trail"];
    let response = answered(
        &sandbox,
        &registry,
        a_one_shot(
            vec![
                the_trail(EscalateRequestHistoryView::Previous {
                    when_never_written: Some(EscalateRequestHistoryWhenNeverWritten::Clear(
                        RED.to_vec(),
                    )),
                }),
                the_trail(EscalateRequestHistoryView::Current),
                EscalateRequestFrameProgramResource::SurfaceId(
                    "timed-clear-fallback-read".to_string(),
                ),
            ],
            vec![
                named(declared_names[0], a_draw(&kernels.invert, 2, Some(0), None)),
                named(
                    declared_names[1],
                    a_draw(&kernels.paint, 1, None, Some(GREEN)),
                ),
            ],
            Vec::new(),
        ),
    );
    let EscalateResponse::Ok(ok) = response else {
        panic!("the one-shot was refused: {response:?}");
    };

    // A queue may write no timestamps, which leaves the times out.
    if let Some(times) =
        &gpu_times_a_later_reply_carries_for(&sandbox, &registry, &ok).gpu_time_of_each_pass
    {
        let names: Vec<&str> = times.iter().map(|pass| pass.name.as_str()).collect();
        assert_eq!(
            names, declared_names,
            "one GPU time per declared pass, by its name, in its order: {times:?}"
        );
    }
}
