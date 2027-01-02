// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Registering a graphics kernel, and the registration and draw requests the
//! handlers refuse.

use std::sync::Arc;

use super::*;

/// Both hex fields are decoded before the escalate hop, so a malformed
/// one is refused without touching the GPU at all.
#[test]
fn register_with_invalid_vertex_hex_returns_err() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("register_with_invalid_vertex_hex: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let response = handle_escalate_op(
        &sandbox,
        &registry,
        &WhatAHelperPlacedNodeReaches::default(),
        EscalateRequest::RegisterGraphicsKernel(make_register_req(
            "req-bad-v",
            "xyz123",
            "cafebabe",
        )),
    )
    .expect("must produce a response");
    match response {
        EscalateResponse::Err(err) => {
            assert_eq!(err.request_id, "req-bad-v");
            assert!(
                err.message.contains("vertex_spv_hex"),
                "got: {}",
                err.message
            );
        }
        other => panic!("expected Err for malformed vertex hex, got {other:?}"),
    }
}

#[test]
fn register_with_invalid_fragment_hex_returns_err() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("register_with_invalid_fragment_hex: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let response = handle_escalate_op(
        &sandbox,
        &registry,
        &WhatAHelperPlacedNodeReaches::default(),
        EscalateRequest::RegisterGraphicsKernel(make_register_req("req-bad-f", "deadbeef", "qq")),
    )
    .expect("must produce a response");
    match response {
        EscalateResponse::Err(err) => {
            assert_eq!(err.request_id, "req-bad-f");
            assert!(
                err.message.contains("fragment_spv_hex"),
                "got: {}",
                err.message
            );
        }
        other => panic!("expected Err for malformed fragment hex, got {other:?}"),
    }
}

#[test]
fn run_with_invalid_push_constants_hex_returns_err() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("run_with_invalid_push_constants_hex: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let mut req = make_run_req("req-bad-push", "kernel-x", "surface-y");
    req.push_constants_hex = "xyz".to_string();
    let response = handle_escalate_op(
        &sandbox,
        &registry,
        &WhatAHelperPlacedNodeReaches::default(),
        batch_of_one(req),
    )
    .expect("must produce a response");
    match response {
        EscalateResponse::Err(err) => {
            assert_eq!(err.request_id, "req-bad-push");
            assert!(
                err.message.contains("push_constants_hex"),
                "got: {}",
                err.message
            );
        }
        other => panic!("expected Err for malformed push hex, got {other:?}"),
    }
}

/// A target's clear value is the target's own kind, four values for a color
/// target, and is named only where the target is cleared; anything else is
/// refused by name before anything is recorded.
#[test]
fn a_target_cleared_to_a_value_of_another_kind_or_loaded_with_one_is_refused() {
    use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
        EscalateRequestPass, EscalateRequestTargetLoadOp,
    };
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_target_cleared_to_a_value_of_another_kind: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let kernel_id = register_graphics_kernel_or_panic(
        &sandbox,
        &registry,
        register_from_slang("reg-clear-value", &frame_number_fragment_slang(1)),
    )
    .handle_id;
    let held =
        super::graphics_draw_rendering_and_synchronization_tests::registered_draw_source_and_target(
            &sandbox,
            "clear-source",
            "clear-target",
        );
    let refusal_of = |load, clear_value: Option<Vec<f32>>| {
        let mut request = batch_of_one(make_run_req("req-clear", &kernel_id, "clear-target"));
        if let EscalateRequest::DeclareFrameProgram(list) = &mut request
            && let EscalateRequestPass::Draw(draw) = &mut list.passes[0]
        {
            draw.color_targets[0].load = load;
            draw.color_targets[0].clear_value = clear_value;
        }
        refusal_message(
            handle_escalate_op(
                &sandbox,
                &registry,
                &WhatAHelperPlacedNodeReaches::default(),
                request,
            )
            .expect("must produce a response"),
        )
    };
    let message = refusal_of(EscalateRequestTargetLoadOp::Clear, Some(vec![1.0]));
    assert!(
        message.contains("color target 0 clears to 1 value(s); a color texture clears to 4"),
        "got: {message}"
    );
    let message = refusal_of(EscalateRequestTargetLoadOp::Load, Some(vec![0.0; 4]));
    assert!(
        message.contains("color target 0 names a clear value and is not cleared"),
        "got: {message}"
    );
    drop(held);
}

#[test]
fn drawing_with_an_unregistered_kernel_id_is_refused() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("drawing_with_an_unregistered_kernel_id: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let message = refusal_message(
        handle_escalate_op(
            &sandbox,
            &registry,
            &WhatAHelperPlacedNodeReaches::default(),
            batch_of_one(make_run_req("req-bad-id", "never-registered", "surface-y")),
        )
        .expect("must produce a response"),
    );
    assert!(
        message.contains("no kernel registered under id") && message.contains("never-registered"),
        "got: {message}"
    );
}

/// A stage mask is a bitfield the caller writes by hand, and a bit
/// outside vertex|fragment names a stage a graphics pipeline has no
/// module for at all.
#[test]
fn a_binding_declared_for_a_stage_no_graphics_pipeline_has_is_refused() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_binding_declared_for_an_unowned_stage: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let mut req = register_from_slang("req-stage", INVERT_SAMPLED_INPUT_FRAGMENT_SLANG);
    req.bindings = vec![EscalateRequestRegisterGraphicsKernelBinding {
        kind: EscalateGraphicsBindingKind::SampledTexture,
        name: "source_image".to_string(),
        stages: 0b100,
    }];
    let message = refusal_message(
        handle_escalate_op(
            &sandbox,
            &registry,
            &WhatAHelperPlacedNodeReaches::default(),
            EscalateRequest::RegisterGraphicsKernel(req),
        )
        .expect("must produce a response"),
    );
    assert!(
        message.contains("no graphics stage owns"),
        "must say the bit belongs to no stage, got: {message}"
    );
}

/// Slang where bytes used to go: the engine compiles each stage itself,
/// and what it hands the pipeline is a module rather than the text.
#[test]
fn slang_for_each_stage_reaches_the_engine_as_compiled_spirv() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("slang_for_each_stage_reaches_the_engine: no GPU — skipping");
        return;
    };
    for (field_prefix, source, stage) in [
        (
            "vertex_",
            FULL_SCREEN_TRIANGLE_VERTEX_SLANG,
            ShaderCompilationTargetStage::Vertex,
        ),
        (
            "fragment_",
            INVERT_SAMPLED_INPUT_FRAGMENT_SLANG,
            ShaderCompilationTargetStage::Fragment,
        ),
    ] {
        let compiled = registered_shader_stage_source(field_prefix, source, "", stage, "")
            .expect("Slang alone is one of the two alternatives")
            .spirv(&sandbox, "invert")
            .expect("the engine compiles it");
        assert_eq!(
            compiled.get(..4),
            Some(&SPIRV_MAGIC_LE[..]),
            "the {stage:?} stage reached the pipeline as something other than SPIR-V"
        );
    }
}

/// Registration hands back the shape a draw needs: the shaders' own
/// names, each with the kind only the shaders know. No bridge is
/// installed — graphics is a capability the context always has.
#[test]
fn registration_answers_with_the_shaders_binding_names_and_kinds() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("registration_answers_with_the_shaders_bindings: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let ok = register_graphics_kernel_or_panic(
        &sandbox,
        &registry,
        register_from_slang("reg", INVERT_SAMPLED_INPUT_FRAGMENT_SLANG),
    );
    let bindings = ok.bindings.expect("a register response carries the shape");
    assert_eq!(
        bindings
            .iter()
            .map(|binding| (binding.name.as_str(), binding.kind.as_str()))
            .collect::<Vec<_>>(),
        vec![("source_image", "sampled_texture")],
        "the fragment shader's own binding, named and kinded as it declares it"
    );
}

/// Re-registering an identical kernel is free and keeps its id; a
/// different fragment stage is a different pipeline and gets its own, and so
/// does the same one under another label.
#[test]
fn an_identical_registration_keeps_its_kernel_id_and_a_different_one_gets_its_own() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("an_identical_registration_keeps_its_kernel_id: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let first = register_graphics_kernel_or_panic(
        &sandbox,
        &registry,
        register_from_slang("a", INVERT_SAMPLED_INPUT_FRAGMENT_SLANG),
    )
    .handle_id;
    let second = register_graphics_kernel_or_panic(
        &sandbox,
        &registry,
        register_from_slang("b", INVERT_SAMPLED_INPUT_FRAGMENT_SLANG),
    )
    .handle_id;
    assert_eq!(
        first, second,
        "an identical descriptor must produce the same kernel_id"
    );

    let mut labeled_otherwise = register_from_slang("c", INVERT_SAMPLED_INPUT_FRAGMENT_SLANG);
    labeled_otherwise.label.push_str(" 2");
    let under_another_label =
        register_graphics_kernel_or_panic(&sandbox, &registry, labeled_otherwise).handle_id;
    assert_ne!(
        first, under_another_label,
        "a second kernel of the same shaders draws as often again in a pass list"
    );

    let other = register_graphics_kernel_or_panic(
        &sandbox,
        &registry,
        register_from_slang("d", HALVE_SAMPLED_INPUT_FRAGMENT_SLANG),
    )
    .handle_id;
    assert_ne!(
        first, other,
        "a different fragment stage must produce a different kernel_id"
    );

    let held = sandbox
        .escalate(|full| {
            Ok((
                full.graphics_kernel_by_id(&first)
                    .map(|kernel| Arc::as_ptr(&kernel)),
                full.graphics_kernel_by_id(&second)
                    .map(|kernel| Arc::as_ptr(&kernel)),
            ))
        })
        .expect("the cache answers inside an escalate scope");
    // Compared by address once each handle is let go: a cached kernel lives as
    // long as the context, so the address still names it.
    let (a, b) = (held.0.expect("cached"), held.1.expect("cached"));
    assert!(
        std::ptr::eq(a, b),
        "the second registration must reuse the first kernel, not build another"
    );
}

/// The cache key covers the shaders and the pipeline, not the caller's
/// assertion — so a wrong declaration refuses identically whether or
/// not somebody registered this kernel first.
#[test]
fn a_wrong_declaration_is_refused_even_when_the_kernel_is_cached() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_wrong_declaration_is_refused_when_cached: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    register_graphics_kernel_or_panic(
        &sandbox,
        &registry,
        register_from_slang("warm", INVERT_SAMPLED_INPUT_FRAGMENT_SLANG),
    );

    let mut req = register_from_slang("reg-wrong", INVERT_SAMPLED_INPUT_FRAGMENT_SLANG);
    req.bindings = vec![EscalateRequestRegisterGraphicsKernelBinding {
        kind: EscalateGraphicsBindingKind::StorageBuffer,
        name: "sharpen_amount".to_string(),
        stages: 0,
    }];
    let message = refusal_message(
        handle_escalate_op(
            &sandbox,
            &registry,
            &WhatAHelperPlacedNodeReaches::default(),
            EscalateRequest::RegisterGraphicsKernel(req),
        )
        .expect("must produce a response"),
    );
    assert!(
        message.contains("`sharpen_amount`") && message.contains("`source_image`"),
        "the refusal must name the bogus binding and the shaders' own: {message}"
    );
}

/// A draw whose binding and color target are one texture is refused: a
/// pass cannot sample a texture it is drawing into.
#[test]
fn a_draw_binding_its_own_color_target_is_refused() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_draw_binding_its_own_color_target: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let kernel_id = register_graphics_kernel_or_panic(
        &sandbox,
        &registry,
        register_from_slang("reg-alias", INVERT_SAMPLED_INPUT_FRAGMENT_SLANG),
    )
    .handle_id;
    let held = sandbox
        .escalate(|full| {
            let texture = full.host_inner().acquire_texture(
                &TexturePoolDescriptor::new(64, 64, TextureFormat::Rgba8Unorm)
                    .with_usage(TextureUsages::TEXTURE_BINDING | TextureUsages::RENDER_ATTACHMENT),
            )?;
            full.register_texture("alias-surface", texture.texture().clone());
            Ok(texture)
        })
        .expect("one texture to name twice");

    let mut run = make_run_req("run-alias", &kernel_id, "alias-surface");
    run.bindings = vec![DrawBindingUnderTest {
        element: 0,
        kind: EscalateGraphicsBindingKind::SampledTexture,
        name: "source_image".to_string(),
        surface_uuid: "alias-surface".to_string(),
    }];
    run.extent_width = 64;
    run.extent_height = 64;
    let message = refusal_message(
        handle_escalate_op(
            &sandbox,
            &registry,
            &WhatAHelperPlacedNodeReaches::default(),
            batch_of_one(run),
        )
        .expect("must produce a response"),
    );
    assert!(
        message.contains("a pass cannot sample a texture it is drawing into"),
        "must say why the alias is refused, got: {message}"
    );
    drop(held);
}

/// A graphics kernel registration as the wire carries it is tagged with the op
/// the bridge answers on its kernel build worker.
///
/// Fail-without-fix: rename the variant's serde tag alone and every graphics
/// build queues ahead of the frames' draws again, unnoticed.
#[test]
fn a_graphics_kernel_registration_is_tagged_with_the_op_built_on_the_kernel_build_worker() {
    let frame = crate::core::compiler::compiler_ops::subprocess_escalate::envelope_request(
        EscalateRequest::RegisterGraphicsKernel(make_register_req("r-build", "", "")),
    );
    assert_eq!(
        frame["op"],
        crate::core::compiler::compiler_ops::subprocess_escalate::ESCALATE_OP_BUILDING_A_GRAPHICS_KERNEL
    );
}

/// A driver may take seconds to build a pipeline, and a tick that allocates
/// enters the escalate gate, so a registration never enters it.
#[test]
fn a_graphics_kernel_is_registered_while_the_escalate_gate_is_held() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_graphics_kernel_is_registered_while_the_gate_is_held: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    super::super::super::run_frames_with_the_escalate_gate_held(&sandbox, "registration", |_| {
        handle_escalate_op(
            &sandbox,
            &registry,
            &WhatAHelperPlacedNodeReaches::default(),
            EscalateRequest::RegisterGraphicsKernel(register_from_slang(
                "gateless-registration",
                INVERT_SAMPLED_INPUT_FRAGMENT_SLANG,
            )),
        )
        .expect("must produce a response")
    });
}
