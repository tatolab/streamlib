// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::handle_lifecycle::EscalateHandleRegistry;
use super::{
    ESCALATE_OP_ANSWERED_BY_NOTHING, ESCALATE_OP_BUILDING_A_COMPUTE_KERNEL, ESCALATE_REQUEST_RPC,
    envelope_request, envelope_response, handle_id_of_an_enveloped_ok_response, parse_op_for_tests,
    request_id, try_parse_escalate_request, *,
};
use crate::core::compiler::compiler_ops::subprocess_escalate::WhatAHelperPlacedNodeReaches;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestAcquirePixelBuffer, EscalateRequestAcquireTexture, EscalateRequestReleaseHandle,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::EscalateResponseOk;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::{
    EscalateRequest, EscalateResponse,
};

#[test]
fn try_parse_rejects_lifecycle_traffic() {
    let lifecycle = serde_json::json!({"rpc": "ready"});
    assert!(try_parse_escalate_request(&lifecycle).is_none());
}

#[test]
fn try_parse_accepts_acquire_pixel_buffer() {
    let msg = serde_json::json!({
        "rpc": "escalate_request",
        "op": "acquire_pixel_buffer",
        "request_id": "r-1",
        "width": 640,
        "height": 480,
        "format": "bgra",
    });
    let op = parse_op_for_tests(&msg).expect("decodes");
    match op {
        EscalateRequest::AcquirePixelBuffer(p) => {
            assert_eq!(p.request_id, "r-1");
            assert_eq!(p.width, 640);
            assert_eq!(p.height, 480);
            assert_eq!(p.format, "bgra");
        }
        _ => panic!("wrong variant"),
    }
}

#[test]
fn try_parse_accepts_the_surface_export_staging_ops() {
    for (op_name, expected_variant) in [
        ("open_device_export_staging", "open"),
        ("open_cpu_readback_staging", "open cpu readback"),
        ("refill_device_export_staging", "refill"),
        ("copy_device_export_staging_back_to_surface", "publish"),
    ] {
        let msg = serde_json::json!({
            "rpc": "escalate_request",
            "op": op_name,
            "request_id": "r-device",
            "surface_id": "surface-7",
        });
        let op = parse_op_for_tests(&msg)
            .unwrap_or_else(|failure| panic!("{op_name} decodes: {failure}"));
        let seen = match &op {
            EscalateRequest::OpenDeviceExportStaging(p) => {
                assert_eq!(p.surface_id, "surface-7");
                "open"
            }
            EscalateRequest::OpenCpuReadbackStaging(p) => {
                assert_eq!(p.surface_id, "surface-7");
                "open cpu readback"
            }
            EscalateRequest::RefillDeviceExportStaging(p) => {
                assert_eq!(p.surface_id, "surface-7");
                "refill"
            }
            EscalateRequest::CopyDeviceExportStagingBackToSurface(p) => {
                assert_eq!(p.surface_id, "surface-7");
                "publish"
            }
            _ => panic!("{op_name} decoded as the wrong variant"),
        };
        assert_eq!(seen, expected_variant);
        // Every one is request/response: a device export that lost
        // its reply would leave the child waiting on a deadline.
        assert_eq!(request_id(&op), Some("r-device"));
    }
}

#[test]
fn try_parse_accepts_release_handle() {
    let msg = serde_json::json!({
        "rpc": "escalate_request",
        "op": "release_handle",
        "request_id": "r-2",
        "handle_id": "h-abc",
    });
    let op = parse_op_for_tests(&msg).expect("decodes");
    match op {
        EscalateRequest::ReleaseHandle(p) => {
            assert_eq!(p.request_id, "r-2");
            assert_eq!(p.handle_id, "h-abc");
        }
        _ => panic!("wrong variant"),
    }
}

#[test]
fn try_parse_surfaces_error_with_request_id() {
    let msg = serde_json::json!({
        "rpc": "escalate_request",
        "op": "acquire_pixel_buffer",
        "request_id": "r-3",
        // missing width / height / format
    });
    let parsed = try_parse_escalate_request(&msg).expect("escalate-shaped");
    let err = parsed.expect_err("missing fields");
    assert_eq!(err.request_id.as_deref(), Some("r-3"));
    assert!(err.message.contains("failed to decode"));
}

/// The `op` tag the bridge dispatches on its reader decodes as
/// [`EscalateRequest::Log`]. Fail-without-fix: rename the variant's serde
/// tag alone and log records queue behind GPU work again, unnoticed.
#[test]
fn log_frame_parses_as_escalate_request_log_variant() {
    let log_frame = serde_json::json!({
        "rpc": "escalate_request",
        "op": ESCALATE_OP_ANSWERED_BY_NOTHING,
        "source": "python",
        "source_seq": "1",
        "source_ts": "1970-01-01T00:00:00Z",
        "level": "info",
        "message": "hello from subprocess",
        "intercepted": false,
        "channel": serde_json::Value::Null,
        "pipeline_id": serde_json::Value::Null,
        "node_run_id": "p-1",
        "attrs": {},
    });
    assert_eq!(
        log_frame.get("rpc").and_then(|v| v.as_str()),
        Some(ESCALATE_REQUEST_RPC),
        "log frames must carry the escalate-request rpc tag"
    );
    let parsed = match try_parse_escalate_request(&log_frame).expect("escalate-shaped") {
        Ok(op) => op,
        Err(e) => panic!("log frame must decode: {}", e.message),
    };
    assert!(matches!(parsed, EscalateRequest::Log(_)));
}

/// The `op` tag the bridge answers on its kernel build worker decodes as
/// [`EscalateRequest::RegisterComputeKernel`]. Fail-without-fix: rename the
/// variant's serde tag alone and every build queues ahead of the frames'
/// dispatches again, unnoticed.
#[test]
fn the_op_built_on_the_kernel_build_worker_parses_as_a_compute_kernel_registration() {
    let build_frame = serde_json::json!({
        "rpc": ESCALATE_REQUEST_RPC,
        "op": ESCALATE_OP_BUILDING_A_COMPUTE_KERNEL,
        "request_id": "r-build",
        "source": "[numthreads(1, 1, 1)] void main() {}",
        "bindings": [],
        "push_constant_size": 0,
    });
    let parsed = match try_parse_escalate_request(&build_frame).expect("escalate-shaped") {
        Ok(op) => op,
        Err(e) => panic!("a kernel build frame must decode: {}", e.message),
    };
    assert!(matches!(parsed, EscalateRequest::RegisterComputeKernel(_)));
}

/// A request the bridge makes of its own dispatch decodes as the op it was
/// built from. Fail-without-fix: leave the `rpc` tag off and the dispatch
/// passes the frame over as no escalate request at all.
#[test]
fn an_enveloped_request_decodes_as_the_request_it_wraps() {
    let release = EscalateRequest::ReleaseHandle(EscalateRequestReleaseHandle {
        handle_id: "kernel-1".to_string(),
        request_id: "r-release".to_string(),
    });
    let enveloped = envelope_request(release.clone());
    let parsed = match try_parse_escalate_request(&enveloped).expect("escalate-shaped") {
        Ok(op) => op,
        Err(e) => panic!("an enveloped request must decode: {}", e.message),
    };
    assert_eq!(parsed, release);
}

#[test]
fn an_enveloped_ok_response_names_its_handle_and_an_err_names_none() {
    let ok = envelope_response(EscalateResponse::Ok(EscalateResponseOk {
        request_id: "r-1".to_string(),
        handle_id: "kernel-1".to_string(),
        ..Default::default()
    }));
    assert_eq!(
        handle_id_of_an_enveloped_ok_response(&ok).as_deref(),
        Some("kernel-1")
    );
    let err = envelope_response(EscalateResponse::Err(EscalateResponseErr {
        request_id: "r-2".to_string(),
        message: "refused".to_string(),
    }));
    assert_eq!(handle_id_of_an_enveloped_ok_response(&err), None);
}

#[test]
fn envelope_response_tags_rpc() {
    let resp = EscalateResponse::Ok(EscalateResponseOk {
        request_id: "r-1".into(),
        handle_id: "h-1".into(),
        width: Some(16),
        height: Some(16),
        format: Some("bgra32".into()),
        ..Default::default()
    });
    let env = envelope_response(resp);
    assert_eq!(
        env.get("rpc").and_then(|v| v.as_str()),
        Some("escalate_response")
    );
    assert_eq!(env.get("result").and_then(|v| v.as_str()), Some("ok"));
    assert_eq!(env.get("width").and_then(|v| v.as_u64()), Some(16));
}

#[test]
fn handle_escalate_op_end_to_end() {
    use crate::core::context::{GpuContext, GpuContextLimitedAccess};

    let gpu = match GpuContext::init_for_platform_sync() {
        Ok(g) => g,
        Err(_) => {
            println!("handle_escalate_op_end_to_end: no GPU device — skipping");
            return;
        }
    };
    if crate::core::test_support::skipped_for_want_of_memory_export(&gpu) {
        return;
    }
    let sandbox = GpuContextLimitedAccess::new(gpu);
    let registry = EscalateHandleRegistry::new();

    let acquire = EscalateRequest::AcquirePixelBuffer(EscalateRequestAcquirePixelBuffer {
        request_id: "req-1".to_string(),
        width: 320,
        height: 240,
        format: "bgra".to_string(),
    });
    let response = handle_escalate_op(
        &sandbox,
        &registry,
        &WhatAHelperPlacedNodeReaches::default(),
        acquire,
    )
    .expect("acquire_pixel_buffer must produce a response");
    let buffer_handle_id = match response {
        EscalateResponse::Ok(ref ok) => {
            assert_eq!(ok.request_id, "req-1");
            assert_eq!(ok.width, Some(320));
            assert_eq!(ok.height, Some(240));
            assert_eq!(ok.format.as_deref(), Some("bgra32"));
            assert!(ok.usage.is_none(), "pixel buffers have no usage field");
            assert!(!ok.handle_id.is_empty(), "handle id should not be empty");
            ok.handle_id.clone()
        }
        EscalateResponse::Err(err) => {
            panic!("acquire_pixel_buffer escalate failed: {}", err.message);
        }
    };
    assert_eq!(registry.handle_count(), 1);

    let acquire_tex = EscalateRequest::AcquireTexture(EscalateRequestAcquireTexture {
        depth: None,
        mip_level_count: None,
        request_id: "req-tex".to_string(),
        width: 256,
        height: 128,
        format: "rgba8_unorm".to_string(),
        node_output_pool: None,
        copied_into_by_a_frame_program: false,
        stays_in_the_node: false,
        texture_shape: None,
        usage: vec!["texture_binding".to_string(), "copy_src".to_string()],
    });
    let response = handle_escalate_op(
        &sandbox,
        &registry,
        &WhatAHelperPlacedNodeReaches::of_a_helper_answered_in_this_process(),
        acquire_tex,
    )
    .expect("acquire_texture must produce a response");
    let texture_handle_id = match response {
        EscalateResponse::Ok(ref ok) => {
            assert_eq!(ok.request_id, "req-tex");
            assert_eq!(ok.width, Some(256));
            assert_eq!(ok.height, Some(128));
            assert_eq!(ok.format.as_deref(), Some("rgba8_unorm"));
            let usage = ok.usage.as_deref().expect("acquire_texture sets usage");
            assert!(usage.iter().any(|u| u == "texture_binding"));
            assert!(usage.iter().any(|u| u == "copy_src"));
            assert!(
                !ok.handle_id.is_empty(),
                "texture handle id should not be empty"
            );
            assert_ne!(
                ok.handle_id, buffer_handle_id,
                "texture and buffer should get distinct handle ids"
            );
            ok.handle_id.clone()
        }
        EscalateResponse::Err(err) => {
            panic!("acquire_texture escalate failed: {}", err.message);
        }
    };
    assert_eq!(registry.handle_count(), 2);

    let release_tex = EscalateRequest::ReleaseHandle(EscalateRequestReleaseHandle {
        request_id: "req-tex-rel".to_string(),
        handle_id: texture_handle_id.clone(),
    });
    match handle_escalate_op(
        &sandbox,
        &registry,
        &WhatAHelperPlacedNodeReaches::default(),
        release_tex,
    )
    .expect("release_handle must produce a response")
    {
        EscalateResponse::Ok(ok) => {
            assert_eq!(ok.request_id, "req-tex-rel");
            assert_eq!(ok.handle_id, texture_handle_id);
        }
        EscalateResponse::Err(err) => {
            panic!("release_handle (texture) failed: {}", err.message)
        }
    }
    assert_eq!(registry.handle_count(), 1);

    let release = EscalateRequest::ReleaseHandle(EscalateRequestReleaseHandle {
        request_id: "req-2".to_string(),
        handle_id: buffer_handle_id.clone(),
    });
    let response = handle_escalate_op(
        &sandbox,
        &registry,
        &WhatAHelperPlacedNodeReaches::default(),
        release,
    )
    .expect("release_handle must produce a response");
    match response {
        EscalateResponse::Ok(ok) => {
            assert_eq!(ok.request_id, "req-2");
            assert_eq!(ok.handle_id, buffer_handle_id);
        }
        EscalateResponse::Err(err) => panic!("release_handle failed: {}", err.message),
    }
    assert_eq!(registry.handle_count(), 0);

    let release_unknown = EscalateRequest::ReleaseHandle(EscalateRequestReleaseHandle {
        request_id: "req-3".to_string(),
        handle_id: "never-existed".to_string(),
    });
    match handle_escalate_op(
        &sandbox,
        &registry,
        &WhatAHelperPlacedNodeReaches::default(),
        release_unknown,
    )
    .expect("release_handle must produce a response")
    {
        EscalateResponse::Err(err) => {
            assert_eq!(err.request_id, "req-3");
            assert!(err.message.contains("not found"));
        }
        EscalateResponse::Ok(_) => panic!("unknown handle should not succeed"),
    }
}

#[cfg(target_os = "macos")]
#[test]
fn every_staging_op_and_acquire_image_refuse_on_macos_naming_the_reason() {
    use crate::core::context::{GpuContext, GpuContextLimitedAccess};

    let Ok(gpu) = GpuContext::init_for_platform_sync() else {
        println!("staging refusals on macOS: no GPU device — skipping");
        return;
    };
    let sandbox = GpuContextLimitedAccess::new(gpu);
    let registry = EscalateHandleRegistry::new();
    let surface_op = |op_name: &str| {
        serde_json::json!({
            "rpc": "escalate_request",
            "op": op_name,
            "request_id": op_name,
            "surface_id": "surface-7",
        })
    };
    let frames = [
        surface_op("open_device_export_staging"),
        surface_op("open_cpu_readback_staging"),
        surface_op("refill_device_export_staging"),
        surface_op("copy_device_export_staging_back_to_surface"),
        serde_json::json!({
            "rpc": "escalate_request",
            "op": "run_cpu_readback_copy",
            "request_id": "run_cpu_readback_copy",
            "surface_id": "surface-7",
            "direction": "image_to_buffer",
        }),
        serde_json::json!({
            "rpc": "escalate_request",
            "op": "acquire_image",
            "request_id": "acquire_image",
            "width": 64,
            "height": 64,
            "format": "bgra8_unorm",
        }),
    ];
    for frame in frames {
        let op_name = frame["op"].as_str().unwrap_or_default().to_string();
        let op = parse_op_for_tests(&frame)
            .unwrap_or_else(|failure| panic!("{op_name} decodes: {failure}"));
        let response = handle_escalate_op(
            &sandbox,
            &registry,
            &WhatAHelperPlacedNodeReaches::default(),
            op,
        )
        .unwrap_or_else(|| panic!("{op_name} is request/response"));
        let EscalateResponse::Err(refusal) = response else {
            panic!("{op_name} must refuse on macOS, got {response:?}");
        };
        assert_eq!(refusal.request_id, op_name);
        assert!(
            refusal.message.starts_with(&op_name),
            "{op_name}: the refusal names the op: {}",
            refusal.message
        );
        assert!(
            refusal.message.contains("not needed on macOS")
                && refusal.message.contains("IOSurface"),
            "{op_name}: the refusal names the reason: {}",
            refusal.message
        );
        assert!(
            !refusal.message.contains("only available on Linux"),
            "{op_name}: the refusal names the reason, not the platform: {}",
            refusal.message
        );
    }
    assert_eq!(registry.handle_count(), 0);
}

/// Fail-without-fix: take a helper no process is recorded for to run in the engine's own, and it is
/// answered with a texture its renderer is then refused.
#[test]
fn a_texture_asked_for_by_a_helper_no_process_is_recorded_for_is_refused_by_name() {
    let Ok(gpu) = crate::core::context::GpuContext::init_for_platform_sync() else {
        println!("no GPU — skipping");
        return;
    };
    let sandbox = crate::core::context::GpuContextLimitedAccess::new(gpu);
    let registry = EscalateHandleRegistry::new();
    let asked = EscalateRequest::AcquireTexture(EscalateRequestAcquireTexture {
        depth: None,
        mip_level_count: None,
        request_id: "req-no-process".to_string(),
        width: 64,
        height: 64,
        format: "rgba8_unorm".to_string(),
        node_output_pool: None,
        copied_into_by_a_frame_program: false,
        stays_in_the_node: false,
        texture_shape: None,
        usage: vec!["texture_binding".to_string()],
    });
    let answered = handle_escalate_op(
        &sandbox,
        &registry,
        &WhatAHelperPlacedNodeReaches::default(),
        asked,
    );
    let Some(EscalateResponse::Err(refusal)) = answered else {
        panic!("the texture is acquired for no process: {answered:?}");
    };
    assert!(
        refusal
            .message
            .contains("recorded no process for the helper"),
        "refused for another reason: {}",
        refusal.message
    );
    assert_eq!(registry.handle_count(), 0);
}

/// A helper's first request of the GPU marks its node as working on it, a compute kernel's as a
/// drawing's; what it says of itself does not.
///
/// Fail-without-fix: mark no node, and a compute-only node of a lost GPU is never failed.
#[test]
fn a_helpers_compute_kernel_marks_its_node_as_working_on_the_gpu() {
    let Ok(gpu) = crate::core::context::GpuContext::init_for_platform_sync() else {
        println!("no GPU — skipping");
        return;
    };
    let sandbox = crate::core::context::GpuContextLimitedAccess::new(gpu);
    let registry = EscalateHandleRegistry::new();
    let what_the_node_reaches = WhatAHelperPlacedNodeReaches::default();
    let marked_after = |op: serde_json::Value| {
        let op = try_parse_escalate_request(&op)
            .expect("escalate-shaped")
            .unwrap_or_else(|refusal| panic!("the request must decode: {}", refusal.message));
        handle_escalate_op(&sandbox, &registry, &what_the_node_reaches, op);
        what_the_node_reaches.works_on_the_gpu.it_does()
    };
    assert!(!marked_after(serde_json::json!({
        "rpc": ESCALATE_REQUEST_RPC,
        "op": "set_not_ready_because",
        "request_id": "r-not-ready",
        "not_ready_because": "it warms up",
    })));
    assert!(marked_after(serde_json::json!({
        "rpc": ESCALATE_REQUEST_RPC,
        "op": ESCALATE_OP_BUILDING_A_COMPUTE_KERNEL,
        "request_id": "r-build",
        "source": "[numthreads(1, 1, 1)] void main() {}",
        "bindings": [],
        "push_constant_size": 0,
    })));
}
