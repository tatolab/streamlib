// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A retained frame program as a test declares it and feeds it deltas: its
//! declaration through the escalate op, each tick's delta built from the
//! reply's layout, and its pixels read back.

use std::sync::Arc;

use super::super::super::pass_lists::run_a_frame_program_tick;
use super::a_resolved_list_runs_ticks_with_new_values_tests::bytes_of_the_color;
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::FrameProgramEpochsOfOneNode;
use crate::core::context::{FrameProgramTickTurnToSubmit, ProjectClock, ProjectClockSpec};
use crate::core::performance_recording::PerformanceRecordingsOfThisRuntime;
use crate::core::performance_recording::tests::recordings_saved_in;
use crate::core::runtime::LoadedProjectTag;
use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_sandbox_test_fixture::a_gpu_sandbox;
use crate::core::compiler::compiler_ops::subprocess_escalate::registered_texture_readback_test_fixture::bytes_of_a_registered_texture;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestCopyPass, EscalateRequestDeclareFrameProgram, EscalateRequestDrawPass,
    EscalateRequestDrawPassBinding,
    EscalateRequestDrawPassSlots, EscalateRequestDrawPassUniformBuffer, EscalateRequestExtent,
    EscalateRequestPerFrameUniformBuffer, PerFrameValueNumber,
    EscalateRequestExportedTexture, EscalateRequestExtentRule, EscalateRequestExtentShifted,
    EscalateRequestFrameProgramResource, EscalateRequestRegisterComputeKernel,
    EscalateRequestFrameProgramSelector, EscalateRequestImportedKind,
    EscalateRequestImportedPerFrame, EscalateRequestPass, EscalateRequestPassTarget,
    EscalateRequestTargetLoadOp, EscalateRequestTargetStoreOp,
    EscalateRequestTextureShapeDeclared,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::{
    EscalateResponseFrameProgramRetained, EscalateResponseFrameProgramSlotKind,
    EscalateResponseGpuPoolSlotFrame, EscalateResponseOk,
};
use crate::iceoryx2::{
    FrameProgramDelta, FrameProgramDeltaImportedSlot, FrameProgramPassEnableBits,
    FrameProgramTickAnswered,
    FrameProgramTickOutcome, FrameProgramTickRefusal,
};

/// The colors the tests paint.
pub(super) const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
pub(super) const GREEN: [f32; 4] = [0.0, 1.0, 0.0, 1.0];
pub(super) const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
pub(super) const RED_RGBA: [u8; 4] = [255, 0, 0, 255];
pub(super) const GREEN_RGBA: [u8; 4] = [0, 255, 0, 255];
pub(super) const BLUE_RGBA: [u8; 4] = [0, 0, 255, 255];
/// Red, green and blue inverted, as the inverting kernel leaves them.
pub(super) const CYAN_RGBA: [u8; 4] = [0, 255, 255, 255];
pub(super) const MAGENTA_RGBA: [u8; 4] = [255, 0, 255, 255];
pub(super) const YELLOW_RGBA: [u8; 4] = [255, 255, 0, 255];
pub(super) const WHITE_RGBA: [u8; 4] = [255, 255, 255, 255];

/// One node's helper declaring retained programs: the GPU, the helper's
/// registry, what its node reaches, a kernel painting its uniform buffer's
/// color and one inverting what it samples.
pub(super) struct HelperDeclaringPrograms {
    pub(super) sandbox: GpuContextLimitedAccess,
    pub(super) registry: Arc<EscalateHandleRegistry>,
    pub(super) what_the_node_reaches: WhatAHelperPlacedNodeReaches,
    pub(super) paint: String,
    pub(super) invert: String,
}

impl HelperDeclaringPrograms {
    /// A helper of the node `node` over `sandbox`, its kernels registered.
    pub(super) fn of_the_node_over(node: &str, sandbox: GpuContextLimitedAccess) -> Self {
        Self::of_the_node_keeping_its_handles_in(node, sandbox, EscalateHandleRegistry::new())
    }

    /// A helper of the node `node` over `sandbox` whose handles `registry`
    /// keeps, its kernels registered.
    pub(super) fn of_the_node_keeping_its_handles_in(
        node: &str,
        sandbox: GpuContextLimitedAccess,
        registry: Arc<EscalateHandleRegistry>,
    ) -> Self {
        let (paint, _) = super::a_resolved_list_runs_ticks_with_new_values_tests::register_the_uniform_color_kernel(
            &sandbox, &registry,
        );
        let invert = register_graphics_kernel_or_panic(
            &sandbox,
            &registry,
            register_from_slang("retained-invert", INVERT_SAMPLED_INPUT_FRAGMENT_SLANG),
        )
        .handle_id;
        Self {
            sandbox,
            registry,
            what_the_node_reaches: WhatAHelperPlacedNodeReaches {
                frame_program_epochs: Arc::new(FrameProgramEpochsOfOneNode::of_the_node(
                    Some(1),
                    node.to_string(),
                )),
                ..WhatAHelperPlacedNodeReaches::default()
            },
            paint,
            invert,
        }
    }

    /// A helper of the node `node` over this machine's GPU.
    pub(super) fn of_the_node(node: &str) -> Self {
        Self::of_the_node_over(node, a_gpu_sandbox())
    }

    /// A kernel painting its uniform buffer's color, as [`Self::paint`]
    /// does, whose descriptor ring holds `slots` slots.
    pub(super) fn a_paint_kernel_whose_ring_holds(&self, slots: u32) -> String {
        let mut registration = register_from_slang(
            "paint-uniform-color-of-a-ring",
            super::a_resolved_list_runs_ticks_with_new_values_tests::PAINT_THE_UNIFORM_COLOR_FRAGMENT_SLANG,
        );
        registration.descriptor_sets_in_flight = slots;
        register_graphics_kernel_or_panic(&self.sandbox, &self.registry, registration).handle_id
    }

    /// Declare `request`, answered with the program it kept, or the
    /// refusal's message.
    pub(super) fn declare(
        &self,
        request: EscalateRequestDeclareFrameProgram,
    ) -> std::result::Result<EscalateResponseFrameProgramRetained, String> {
        match handle_escalate_op(
            &self.sandbox,
            &self.registry,
            &self.what_the_node_reaches,
            EscalateRequest::DeclareFrameProgram(request),
        )
        .expect("the op is answered")
        {
            EscalateResponse::Ok(ok) => Ok(ok
                .frame_program
                .expect("a declaration naming a program is answered with it")),
            EscalateResponse::Err(refusal) => Err(refusal.message),
        }
    }

    /// Declare `request`, which must be kept.
    pub(super) fn declare_ok(
        &self,
        request: EscalateRequestDeclareFrameProgram,
    ) -> EscalateResponseFrameProgramRetained {
        self.declare(request)
            .unwrap_or_else(|refusal| panic!("the program was refused: {refusal}"))
    }

    /// Run the tick `delta` hands over.
    pub(super) fn tick(&self, delta: &FrameProgramDelta) -> FrameProgramTickAnswered {
        run_a_frame_program_tick(
            &self.sandbox,
            &self.registry,
            delta,
            FrameProgramTickTurnToSubmit::of_a_tick_run_alone(),
            &mut |_answered_at_its_collection| {},
        )
    }

    /// Run the tick `delta` hands over, which must run.
    #[track_caller]
    pub(super) fn tick_ran(&self, delta: &FrameProgramDelta) -> FrameProgramTickAnswered {
        let answered = self.tick(delta);
        assert!(
            matches!(
                answered.outcome(),
                Some(FrameProgramTickOutcome::Submitted | FrameProgramTickOutcome::Completed)
            ),
            "tick {} did not run: {:?} for {:?}, pass {}, subject {}",
            delta.tick,
            answered.outcome(),
            refusal_of(&answered),
            answered.refused_pass,
            answered.refused_subject
        );
        answered
    }

    /// Every pixel of the texture registered as `surface_id`.
    pub(super) fn pixels_of(&self, surface_id: &str) -> Vec<u8> {
        bytes_of_a_registered_texture(self.sandbox.host_inner(), surface_id, 4)
    }

    /// Assert every pixel of the texture registered as `surface_id` is
    /// `expected`, within one step of eight bits.
    #[track_caller]
    pub(super) fn assert_every_pixel_of_is(&self, surface_id: &str, expected: [u8; 4], why: &str) {
        let pixels = self.pixels_of(surface_id);
        assert!(!pixels.is_empty(), "{surface_id} holds no pixel");
        for (pixel_index, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
            let off_by = pixel
                .iter()
                .zip(expected)
                .map(|(got, want)| got.abs_diff(want))
                .max();
            assert!(
                off_by <= Some(1),
                "pixel {pixel_index} of {surface_id} is {pixel:?}, not {expected:?}: {why}"
            );
        }
    }
}

/// The refusal an answer names.
pub(super) fn refusal_of(answered: &FrameProgramTickAnswered) -> Option<FrameProgramTickRefusal> {
    answered.refusal()
}

/// A `side`² rgba8 texture registered under `surface_id`, drawn into,
/// sampled, copied from and into.
pub(super) fn a_registered_texture(
    sandbox: &GpuContextLimitedAccess,
    surface_id: &str,
    side: u32,
) -> crate::core::context::PooledTextureHandle {
    a_registered_texture_of_levels(sandbox, surface_id, side, 1)
}

/// One of `mip_level_count` levels, registered as [`a_registered_texture`]
/// registers it.
pub(super) fn a_registered_texture_of_levels(
    sandbox: &GpuContextLimitedAccess,
    surface_id: &str,
    side: u32,
    mip_level_count: u32,
) -> crate::core::context::PooledTextureHandle {
    sandbox
        .escalate(|full| {
            let texture = full.host_inner().acquire_texture(
                &TexturePoolDescriptor::new(side, side, TextureFormat::Rgba8Unorm)
                    .with_mip_level_count(mip_level_count)
                    .with_usage(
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

/// A fixed extent rule of `side`².
pub(super) fn a_fixed_square(side: u32) -> EscalateRequestExtentRule {
    EscalateRequestExtentRule::Fixed(EscalateRequestExtent {
        width: side,
        height: side,
    })
}

/// The extent rule following the program's extent shifted right by `shift`.
pub(super) fn of_the_extent(shift: u32) -> EscalateRequestExtentRule {
    EscalateRequestExtentRule::OfTheExtent(EscalateRequestExtentShifted { shift })
}

/// An rgba8 shape drawn into, sampled and copied from, by `extent_rule`.
pub(super) fn a_drawn_sampled_and_copied_shape(
    extent_rule: EscalateRequestExtentRule,
) -> EscalateRequestTextureShapeDeclared {
    EscalateRequestTextureShapeDeclared {
        extent_rule,
        format: "rgba8_unorm".to_string(),
        usage: vec![
            "render_attachment".to_string(),
            "texture_binding".to_string(),
            "copy_src".to_string(),
        ],
    }
}

pub(super) fn a_surface(surface_id: &str) -> EscalateRequestFrameProgramResource {
    EscalateRequestFrameProgramResource::SurfaceId(surface_id.to_string())
}

/// A draw of `kernel_id` into the resource at `target`, cleared first,
/// over `render_area`, sampling the one at `source` as `source_image` where
/// it names one, filling `shade` with `color` where it names one.
pub(super) fn a_draw(
    kernel_id: &str,
    target: u32,
    source: Option<u32>,
    color: Option<[f32; 4]>,
    render_area: EscalateRequestExtentRule,
) -> EscalateRequestDrawPass {
    EscalateRequestDrawPass {
        draws: Vec::new(),
        name: None,
        kernel_id: kernel_id.to_string(),
        bindings: source
            .map(|resource| EscalateRequestDrawPassBinding {
                kind: EscalateGraphicsBindingKind::SampledTexture,
                name: "source_image".to_string(),
                resource,
                element: 0,
            })
            .into_iter()
            .collect(),
        color_targets: vec![EscalateRequestPassTarget {
            resource: target,
            mip_level: 0,
            array_layer: 0,
            load: EscalateRequestTargetLoadOp::Clear,
            clear_value: None,
            store: EscalateRequestTargetStoreOp::Store,
        }],
        depth_target: None,
        shading_rates: None,
        vertex_buffers: Vec::new(),
        index_buffer: None,
        index_ranges: None,
        draw: EscalateRequestDrawPassDraw {
            kind: EscalateRequestDrawPassDrawKind::Draw,
            vertex_count: 3,
            index_count: 0,
            instance_count: 1,
            first_vertex: 0,
            first_instance: 0,
            first_index: 0,
            vertex_offset: 0,
            first_range: 0,
            range_count: 0,
        },
        render_area,
        push_constants_hex: String::new(),
        uniform_buffers: color
            .map(|color| EscalateRequestDrawPassUniformBuffer {
                name: "shade".to_string(),
                bytes_hex: hex_of(&bytes_of_the_color(color)),
            })
            .into_iter()
            .collect(),
        scissor: None,
        viewport: None,
        enable_bit: None,
        slots: EscalateRequestDrawPassSlots::default(),
    }
}

/// `draw` taking its uniform buffer `shade` per frame.
pub(super) fn taking_its_color_per_frame(
    mut draw: EscalateRequestDrawPass,
) -> EscalateRequestDrawPass {
    draw.slots.uniform_buffers = vec![EscalateRequestPerFrameUniformBuffer {
        name: "shade".to_string(),
        per_frame_value_number: PerFrameValueNumber(0),
        patched_at_offsets: None,
    }];
    draw
}

/// `draw` run by the enable bit `bit`.
pub(super) fn enabled_by(mut draw: EscalateRequestDrawPass, bit: u32) -> EscalateRequestDrawPass {
    draw.enable_bit = Some(bit);
    draw
}

pub(super) fn a_draw_pass(draw: EscalateRequestDrawPass) -> EscalateRequestPass {
    EscalateRequestPass::Draw(Box::new(draw))
}

/// An imported slot of a texture of `format`, created to be sampled.
pub(super) fn an_imported_texture(format: &str) -> EscalateRequestFrameProgramResource {
    an_imported_texture_created_for(format, &["texture_binding"])
}

/// An imported slot of a texture of `format`, created for at least `usage`.
pub(super) fn an_imported_texture_created_for(
    format: &str,
    usage: &[&str],
) -> EscalateRequestFrameProgramResource {
    EscalateRequestFrameProgramResource::Imported(EscalateRequestImportedPerFrame {
        kind: EscalateRequestImportedKind::Texture,
        format: format.to_string(),
        usage: usage.iter().map(|usage| usage.to_string()).collect(),
        shape: Vec::new(),
    })
}

/// The program `name` of `resources`, `passes` and `selectors`.
pub(super) fn a_program(
    name: &str,
    resources: Vec<EscalateRequestFrameProgramResource>,
    passes: Vec<EscalateRequestPass>,
    selectors: Vec<EscalateRequestFrameProgramSelector>,
) -> EscalateRequestDeclareFrameProgram {
    EscalateRequestDeclareFrameProgram {
        program: Some(name.to_string()),
        resources,
        passes,
        selectors,
        extent: None,
        frame_number: None,
        request_id: format!("declare-{name}"),
    }
}

/// The delta of tick `tick` of the program `retained` names, run on that tick
/// of the beat, every pass enabled, its arena as long as the layout's and all zero.
pub(super) fn a_delta_of(
    retained: &EscalateResponseFrameProgramRetained,
    tick: u64,
) -> Box<FrameProgramDelta> {
    let mut delta = Box::new(FrameProgramDelta::zeroed());
    delta.program_id = retained.program_id;
    delta.epoch = retained.epoch;
    delta.layout_version = retained.layout_version;
    delta.tick = tick;
    delta.name_the_beat_tick(Some(tick as i64));
    delta.arena_bytes_used = retained.arena_bytes;
    delta.pass_enabled = FrameProgramPassEnableBits::ALL;
    delta
}

/// Put `color` in the arena of `delta` as the uniform buffer `shade` of the
/// pass at `pass`, where `retained`'s layout lays it out.
pub(super) fn with_the_color(
    delta: &mut FrameProgramDelta,
    retained: &EscalateResponseFrameProgramRetained,
    pass: u32,
    color: [f32; 4],
) {
    let slot = retained
        .slots
        .iter()
        .find(|slot| {
            slot.pass == pass
                && slot.kind == EscalateResponseFrameProgramSlotKind::UniformBuffer
                && slot.uniform_buffer.as_deref() == Some("shade")
        })
        .unwrap_or_else(|| panic!("pass {pass} takes `shade` per frame: {retained:?}"));
    let bytes = bytes_of_the_color(color);
    assert_eq!(bytes.len(), slot.size as usize);
    let offset = slot.offset as usize;
    delta.arena[offset..offset + bytes.len()].copy_from_slice(&bytes);
}

/// Choose the candidate at `index` of the selector `name` in the arena of
/// `delta`, where `retained`'s layout lays its choice out.
pub(super) fn choosing(
    delta: &mut FrameProgramDelta,
    retained: &EscalateResponseFrameProgramRetained,
    name: &str,
    index: u8,
) {
    let selector = retained
        .selectors
        .iter()
        .find(|selector| selector.name == name)
        .unwrap_or_else(|| panic!("the program declares selector `{name}`: {retained:?}"));
    delta.arena[selector.offset as usize] = index;
}

/// Recordings saved in `directory`, and the helper of the node `node`, shown as "painter", of the
/// project "show" that they record, whose clock tells a run's tick while it is held.
pub(super) fn recordings_and_the_helper_of(
    node: &str,
    directory: &std::path::Path,
) -> (
    PerformanceRecordingsOfThisRuntime,
    HelperDeclaringPrograms,
    Arc<ProjectClock>,
) {
    let recordings = recordings_saved_in(directory);
    let recorder = recordings.recorder_of_the_project("show");
    recorder.row_of_the_node(&node.into(), None, "painter");
    let project_clock = Arc::new(ProjectClock::starting_now(ProjectClockSpec::real()));
    recorder.tell_the_helpers_reading(&project_clock);
    let gpu = a_gpu_sandbox().host_inner().view_for_one_loaded_project(
        LoadedProjectTag::numbered_for_a_test(1),
        None,
        directory,
        recorder,
    );
    let helper = HelperDeclaringPrograms::of_the_node_over(node, GpuContextLimitedAccess::new(gpu));
    (recordings, helper, project_clock)
}

/// The side of the frames [`a_camera_frame_painted`] paints.
pub(super) const CAMERA_FRAME_SIDE: u32 = 64;

/// The reply to a one-shot painting `color` into `target`, its one
/// resource, over a `side`² render area; panics where it is refused.
pub(super) fn paint_once(
    helper: &HelperDeclaringPrograms,
    target: EscalateRequestFrameProgramResource,
    color: [f32; 4],
    side: u32,
) -> EscalateResponseOk {
    let mut one_shot = a_program(
        "unused",
        vec![target],
        vec![a_draw_pass(a_draw(
            &helper.paint,
            0,
            None,
            Some(color),
            a_fixed_square(side),
        ))],
        Vec::new(),
    );
    one_shot.program = None;
    match answered(
        &helper.sandbox,
        &helper.registry,
        EscalateRequest::DeclareFrameProgram(one_shot),
    ) {
        EscalateResponse::Ok(ok) => ok,
        refused => panic!("painting {color:?} was refused: {refused:?}"),
    }
}

/// A copy of the resource at `source` into the one at `destination`, run by
/// `enable_bit` where it names one.
pub(super) fn a_copy(
    source: u32,
    destination: u32,
    enable_bit: Option<u32>,
) -> EscalateRequestPass {
    EscalateRequestPass::Copy(EscalateRequestCopyPass {
        name: None,
        source,
        destination,
        enable_bit,
    })
}

/// The frame of the node output pool `camera` a one-shot painting `color`
/// into it published, as its reply names it.
pub(super) fn a_camera_frame_painted(
    helper: &HelperDeclaringPrograms,
    color: [f32; 4],
) -> EscalateResponseGpuPoolSlotFrame {
    let camera = EscalateRequestFrameProgramResource::Export(EscalateRequestExportedTexture {
        output_pool_key: "camera".to_string(),
        rotation_depth: 1,
        shape: EscalateRequestTextureShapeDeclared {
            extent_rule: a_fixed_square(CAMERA_FRAME_SIDE),
            format: "rgba8_unorm".to_string(),
            usage: vec![
                "render_attachment".to_string(),
                "texture_binding".to_string(),
            ],
        },
    });
    paint_once(helper, camera, color, CAMERA_FRAME_SIDE)
        .exported_frames
        .and_then(|mut frames| frames.pop())
        .and_then(|frame| frame.gpu_pool_slot_frame)
        .expect("a frame of a pool whose slots lease claim-table rows names its row")
}

/// The imported slot naming `frame`, its generation `generation`.
pub(super) fn importing(
    frame: &EscalateResponseGpuPoolSlotFrame,
    generation: u64,
) -> FrameProgramDeltaImportedSlot {
    FrameProgramDeltaImportedSlot {
        pool: streamlib_surface_client::gpu_pool_uuid_of_its_wire_name(&frame.pool)
            .expect("a pool's wire name"),
        slot: frame.slot,
        ready_or_previous: 0,
        generation,
    }
}

/// The generation `frame` names.
pub(super) fn generation_of(frame: &EscalateResponseGpuPoolSlotFrame) -> u64 {
    frame.generation.parse().expect("a decimal generation")
}

/// The compute kernel of `source`, registered for `helper`.
pub(super) fn a_compute_kernel(helper: &HelperDeclaringPrograms, source: &str) -> String {
    let response = answered(
        &helper.sandbox,
        &helper.registry,
        EscalateRequest::RegisterComputeKernel(EscalateRequestRegisterComputeKernel {
            samplers: Vec::new(),
            bindings: Vec::new(),
            push_constant_size: 0,
            request_id: "register a compute kernel".to_string(),
            source: source.to_string(),
            stage: "compute".to_string(),
            entry_point: String::new(),
            spv_hex: String::new(),
        }),
    );
    let EscalateResponse::Ok(ok) = response else {
        panic!("registering a compute kernel was refused: {response:?}");
    };
    ok.handle_id
}
