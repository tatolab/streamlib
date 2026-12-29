// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The verbs a module calls through a table it loaded: ports, messages,
//! surfaces, host memory and leases, and the node host's clock, stop flag,
//! wait, log, capabilities and the node's own failure.

use super::*;

#[test]
fn the_surface_verbs_carry_their_requests_and_a_surface_is_released_once_when_it_drops() {
    let node_host = stood_up_node_host();
    let table = v1_20_table_over(node_host);
    let module_host = unsafe { ModuleHost::from_module_host_table_pointer(&table) }.unwrap();

    let imported = module_host
        .import_dma_buf(&ModuleHostForeignDmaBuf {
            fd: 9,
            width: 64,
            height: 16,
            pixel_format: "nv12_full_range",
            allocation_byte_size: 3_456,
            plane_offsets_bytes: &[0, 2_304],
            plane_strides_bytes: &[128, 128],
            drm_format_modifier: 0,
        })
        .expect("the import is taken");
    let output_texture = module_host
        .acquire_texture_from_node_output_pool(&ModuleHostNodeOutputTextureRequest {
            pool_key: "video",
            rotation_depth: 3,
            width: 64,
            height: 16,
            texture_format: "rgba8_unorm",
            usage: &["storage_binding", "texture_binding"],
        })
        .expect("the acquire is taken");
    assert_eq!(imported.surface_id(), "imported-3");
    assert_eq!(output_texture.surface_id(), "pool-slot#4");

    module_host
        .convert_surface_into(
            &imported,
            &output_texture,
            &ModuleHostColorInfo {
                matrix: Some("bt709"),
                ..ModuleHostColorInfo::default()
            },
        )
        .expect("the conversion is taken");
    let refusal = module_host
        .convert_surface_into(
            &imported,
            &output_texture,
            &ModuleHostColorInfo {
                range: Some("tv"),
                ..ModuleHostColorInfo::default()
            },
        )
        .unwrap_err();
    assert_eq!(
        refusal.to_string(),
        "surface_convert_into: \"tv\" is not a range name"
    );
    drop((output_texture, imported));

    assert_eq!(
        *node_host.surface_calls.lock().unwrap(),
        vec![
            "import fd=9 64x16 nv12_full_range planes=2 offsets=[0, 2304] strides=[128, 128] \
             size=3456"
                .to_string(),
            "acquire video depth=3 64x16 rgba8_unorm storage_binding,texture_binding".to_string(),
            "convert 3 -> 4 matrix=\"bt709\" range=\"\"".to_string(),
            "release 4".to_string(),
            "release 3".to_string(),
        ]
    );
    assert_eq!(node_host.references.load(Ordering::SeqCst), 1);
}

#[test]
fn an_opaque_windows_handle_import_carries_its_memory_type_and_planes_to_the_host() {
    let node_host = stood_up_node_host();
    let table = v1_20_table_over(node_host);
    let module_host = unsafe { ModuleHost::from_module_host_table_pointer(&table) }.unwrap();
    let handle = ModuleHostForeignOpaqueWin32Handle {
        memory_handle: std::ptr::without_provenance(0x2a4),
        memory_type_index: 7,
        width: 64,
        height: 16,
        pixel_format: "nv12_video_range",
        allocation_byte_size: 3_456,
        plane_offsets_bytes: &[0, 2_304],
        plane_strides_bytes: &[128, 128],
    };

    drop(
        module_host
            .import_opaque_win32_handle(&handle)
            .expect("the import is taken"),
    );
    let refused_with = |handle: ModuleHostForeignOpaqueWin32Handle<'_>| {
        module_host
            .import_opaque_win32_handle(&handle)
            .unwrap_err()
            .to_string()
    };
    let null_handle = refused_with(ModuleHostForeignOpaqueWin32Handle {
        memory_handle: std::ptr::null(),
        ..handle
    });
    assert!(null_handle.contains("a null handle"), "{null_handle}");
    let no_planes = refused_with(ModuleHostForeignOpaqueWin32Handle {
        plane_offsets_bytes: &[],
        plane_strides_bytes: &[],
        ..handle
    });
    assert!(no_planes.contains("1 to 4 planes"), "{no_planes}");

    assert_eq!(
        *node_host.surface_calls.lock().unwrap(),
        vec![
            "import handle=0x2a4 memory_type=7 64x16 nv12_video_range planes=2 \
             offsets=[0, 2304, 0, 0] strides=[128, 128, 0, 0] size=3456"
                .to_string(),
            "release 10".to_string(),
        ]
    );
}

#[test]
fn a_d3d11_texture_import_carries_its_handle_and_size_and_is_released_once_when_it_drops() {
    let node_host = stood_up_node_host();
    let table = v1_20_table_over(node_host);
    let module_host = unsafe { ModuleHost::from_module_host_table_pointer(&table) }.unwrap();
    let texture = ModuleHostForeignD3D11Texture {
        texture_handle: std::ptr::without_provenance(0x2a4),
        pixel_format: "bgra32",
        width: 1280,
        height: 720,
    };

    drop(
        module_host
            .import_d3d11_texture(&texture)
            .expect("the import is taken"),
    );
    let null_handle = module_host
        .import_d3d11_texture(&ModuleHostForeignD3D11Texture {
            texture_handle: std::ptr::null(),
            ..texture
        })
        .unwrap_err()
        .to_string();
    assert!(null_handle.contains("a null handle"), "{null_handle}");

    assert_eq!(
        *node_host.surface_calls.lock().unwrap(),
        vec![
            "import d3d11=0x2a4 1280x720 bgra32".to_string(),
            "release 11".to_string(),
        ]
    );
}

#[test]
fn an_import_of_more_planes_than_the_table_carries_is_refused_before_the_host() {
    let node_host = stood_up_node_host();
    let table = v1_20_table_over(node_host);
    let module_host = unsafe { ModuleHost::from_module_host_table_pointer(&table) }.unwrap();

    let refusal = module_host
        .import_dma_buf(&ModuleHostForeignDmaBuf {
            fd: 9,
            width: 64,
            height: 16,
            pixel_format: "nv12_full_range",
            allocation_byte_size: 3_456,
            plane_offsets_bytes: &[0, 1, 2, 3, 4],
            plane_strides_bytes: &[128; 5],
            drm_format_modifier: 0,
        })
        .unwrap_err();
    assert!(refusal.to_string().contains("1 to 4 planes"), "{refusal}");
    assert!(node_host.surface_calls.lock().unwrap().is_empty());
}

#[test]
fn a_host_memory_write_carries_its_geometry_and_refuses_a_buffer_short_of_it() {
    let node_host = stood_up_node_host();
    let table = v1_20_table_over(node_host);
    let module_host = unsafe { ModuleHost::from_module_host_table_pointer(&table) }.unwrap();
    let output_texture = module_host
        .acquire_texture_from_node_output_pool(&ModuleHostNodeOutputTextureRequest {
            pool_key: "video",
            rotation_depth: 3,
            width: 4,
            height: 2,
            texture_format: "rgba8_unorm",
            usage: &["texture_binding"],
        })
        .expect("the acquire is taken");
    let painted = [7u8; 40];

    module_host
        .write_surface_from_host_memory(
            &output_texture,
            &ModuleHostHostMemoryPixels {
                pixels: &painted,
                pixel_format: "bgra32",
                width: 4,
                height: 2,
                row_stride_bytes: 24,
            },
        )
        .expect("the write is taken");
    let refusal = module_host
        .write_surface_from_host_memory(
            &output_texture,
            &ModuleHostHostMemoryPixels {
                pixels: &painted[..39],
                pixel_format: "bgra32",
                width: 4,
                height: 2,
                row_stride_bytes: 24,
            },
        )
        .unwrap_err();
    assert!(refusal.to_string().contains("40 bytes"), "{refusal}");
    drop(output_texture);

    assert_eq!(
        *node_host.surface_calls.lock().unwrap(),
        vec![
            "acquire video depth=3 4x2 rgba8_unorm texture_binding".to_string(),
            "write 4 4x2 bgra32 stride=24 bytes=40 first=7".to_string(),
            "release 4".to_string(),
        ]
    );
}

#[test]
fn a_host_memory_read_fills_the_modules_memory_and_refuses_memory_short_of_it() {
    let node_host = stood_up_node_host();
    let table = v1_20_table_over(node_host);
    let module_host = unsafe { ModuleHost::from_module_host_table_pointer(&table) }.unwrap();
    let upstream_frame = module_host
        .lend_surface_a_message_names("camera#3")
        .expect("the lend is taken");
    let mut read_back = [0u8; 40];

    module_host
        .read_surface_into_host_memory(
            &upstream_frame,
            &mut ModuleHostHostMemoryPixelsToFill {
                pixels: &mut read_back,
                pixel_format: "rgba32",
                width: 4,
                height: 2,
                row_stride_bytes: 24,
            },
        )
        .expect("the read is taken");
    assert_eq!(read_back, [6u8; 40]);
    let refusal = module_host
        .read_surface_into_host_memory(
            &upstream_frame,
            &mut ModuleHostHostMemoryPixelsToFill {
                pixels: &mut read_back[..39],
                pixel_format: "rgba32",
                width: 4,
                height: 2,
                row_stride_bytes: 24,
            },
        )
        .unwrap_err();
    assert!(refusal.to_string().contains("40 bytes"), "{refusal}");
    drop(upstream_frame);

    assert_eq!(
        *node_host.surface_calls.lock().unwrap(),
        vec![
            "lend camera#3".to_string(),
            "read 6 4x2 rgba32 stride=24 bytes=40".to_string(),
            "release 6".to_string(),
        ]
    );
}

#[test]
fn a_surface_lent_by_another_table_is_read_through_the_table_that_lent_it() {
    let (reading_node_host, lending_node_host) = (stood_up_node_host(), stood_up_node_host());
    let (reading_table, lending_table) = (
        v1_20_table_over(reading_node_host),
        v1_20_table_over(lending_node_host),
    );
    let reading_host =
        unsafe { ModuleHost::from_module_host_table_pointer(&reading_table) }.unwrap();
    let lending_host =
        unsafe { ModuleHost::from_module_host_table_pointer(&lending_table) }.unwrap();
    let upstream_frame = lending_host
        .lend_surface_a_message_names("camera#3")
        .expect("the lend is taken");
    let mut read_back = [0u8; 16];

    reading_host
        .read_surface_into_host_memory(
            &upstream_frame,
            &mut ModuleHostHostMemoryPixelsToFill {
                pixels: &mut read_back,
                pixel_format: "rgba32",
                width: 2,
                height: 2,
                row_stride_bytes: 8,
            },
        )
        .expect("the read is taken");

    assert_eq!(read_back, [6u8; 16]);
    assert_eq!(
        *lending_node_host.surface_calls.lock().unwrap(),
        vec![
            "lend camera#3".to_string(),
            "read 6 2x2 rgba32 stride=8 bytes=16".to_string(),
        ]
    );
    assert!(reading_node_host.surface_calls.lock().unwrap().is_empty());
}

#[test]
fn a_refused_verb_carries_the_hosts_message_and_the_verb_it_refused() {
    let node_host = stood_up_node_host();
    let table = v1_20_table_over(node_host);
    let module_host = unsafe { ModuleHost::from_module_host_table_pointer(&table) }.unwrap();

    let refusal = module_host.open_output_port("never lent").unwrap_err();
    assert_eq!(
        refusal.to_string(),
        "output_port_open: port \"never lent\" was not lent"
    );

    let stream_facts_refusal = module_host
        .open_output_port("lent")
        .unwrap()
        .set_stream_facts("image", "{}")
        .unwrap_err();
    assert_eq!(
        stream_facts_refusal.to_string(),
        "output_port_set_stream_facts: the facts are another family's"
    );
}

#[test]
fn a_message_reads_its_descriptor_and_lends_its_pooled_frame_and_a_described_write_carries_one() {
    let node_host = stood_up_node_host();
    let table = v1_20_table_over(node_host);
    let module_host = unsafe { ModuleHost::from_module_host_table_pointer(&table) }.unwrap();
    let input_port = module_host.open_input_port("lent").unwrap();
    let message = input_port.read().unwrap().expect("one message waits");

    let payload_descriptor = message.payload_descriptor().unwrap();
    assert_eq!(payload_descriptor.kind, 4);
    assert_eq!(&payload_descriptor.body[..4], b"h264");
    let lent = message.lend_pooled_gpu_frame().unwrap();
    assert_eq!(lent.surface_id(), "upstream-pool-slot#8");
    assert!(
        node_host
            .surface_calls
            .lock()
            .unwrap()
            .contains(&"lend pooled frame".to_string())
    );

    let output_port = module_host.open_output_port("lent").unwrap();
    output_port
        .write_described(b"unit", Some(9), true, &payload_descriptor)
        .unwrap();
    assert_eq!(
        *node_host.described_writes.lock().unwrap(),
        vec![(
            WriteTheHostRecorded {
                port: 7,
                payload: b"unit".to_vec(),
                timestamp_ns: 9,
                starts_group: true,
            },
            payload_descriptor,
        )]
    );
}

#[test]
fn a_given_up_groups_declaration_reaches_the_host_and_a_refusal_carries_its_message() {
    let node_host = stood_up_node_host();
    let table = v1_20_table_over(node_host);
    let module_host = unsafe { ModuleHost::from_module_host_table_pointer(&table) }.unwrap();
    let output_port = module_host.open_output_port("lent").unwrap();

    output_port
        .declare_groups_given_up_before_the_next_write(3)
        .unwrap();
    let refusal = output_port
        .declare_groups_given_up_before_the_next_write(0)
        .unwrap_err();

    assert_eq!(
        *node_host.given_up_group_declarations.lock().unwrap(),
        vec![(7, 3)]
    );
    assert_eq!(
        refusal.to_string(),
        "output_port_declare_groups_given_up_before_the_next_write: no group was given up"
    );
}

#[test]
fn a_pool_textures_slot_is_read_and_any_other_surfaces_is_refused() {
    let node_host = stood_up_node_host();
    let table = v1_20_table_over(node_host);
    let module_host = unsafe { ModuleHost::from_module_host_table_pointer(&table) }.unwrap();
    let output_texture = module_host
        .acquire_texture_from_node_output_pool(&ModuleHostNodeOutputTextureRequest {
            pool_key: "decoded",
            rotation_depth: 3,
            width: 64,
            height: 16,
            texture_format: "rgba8_unorm",
            usage: &["texture_binding"],
        })
        .unwrap();
    let slot = output_texture.gpu_pool_slot_frame().unwrap();
    assert_eq!(slot.kind, 1);
    assert_eq!(&slot.body[16..20], &4u32.to_le_bytes());

    let lent = module_host
        .lend_surface_a_message_names("upstream")
        .unwrap();
    let refusal = lent.gpu_pool_slot_frame().unwrap_err();
    assert!(
        refusal
            .to_string()
            .contains("only a node output pool texture"),
        "{refusal}"
    );
}

#[test]
fn a_read_message_is_handed_back_to_the_host_when_it_drops() {
    let node_host = stood_up_node_host();
    let table = v1_20_table_over(node_host);
    let module_host = unsafe { ModuleHost::from_module_host_table_pointer(&table) }.unwrap();
    let input_port = module_host.open_input_port("lent").unwrap();

    let message = input_port.read().unwrap().expect("one message waits");
    assert_eq!(message.payload(), &[1, 2, 3]);
    assert_eq!(message.timestamp_ns(), 42);
    assert!(message.starts_group());
    assert_eq!(message.lost_since_last_read(), 3);
    assert_eq!(node_host.released_reads.load(Ordering::SeqCst), 0);
    drop(message);
    assert_eq!(node_host.released_reads.load(Ordering::SeqCst), 1);

    assert!(input_port.read().unwrap().is_none());
}

#[test]
fn the_clock_stop_flag_wait_log_and_capabilities_reach_the_host() {
    let node_host = stood_up_node_host();
    let table = v1_20_table_over(node_host);
    let module_host = unsafe { ModuleHost::from_module_host_table_pointer(&table) }.unwrap();

    assert_eq!(module_host.monotonic_now_ns(), 1_000);
    assert_eq!(module_host.project_time_ns_of_a_machine_instant(1_000), 500);
    assert!(!module_host.stop_requested());
    node_host.stop_requested.store(1, Ordering::SeqCst);
    assert!(module_host.stop_requested());
    assert!(
        !module_host
            .wait_for_any_input_port(std::time::Duration::from_millis(1))
            .unwrap()
    );
    assert_eq!(
        module_host.host_capabilities_json(),
        "{\"platform\":\"stood-up\"}"
    );

    module_host.log(ModuleHostLogLevel::Warn, "my_module", "a record");
    assert_eq!(
        *node_host.log_records.lock().unwrap(),
        vec![(2, "my_module".to_string(), "a record".to_string())]
    );
}

#[cfg(feature = "tracing")]
#[test]
fn the_modules_own_tracing_records_reach_the_hosts_log_with_their_fields() {
    let node_host = stood_up_node_host();
    let table = v1_20_table_over(node_host);
    let module_host = unsafe { ModuleHost::from_module_host_table_pointer(&table) }.unwrap();

    tatolab_module_sdk::module_host_tracing::forward_this_modules_tracing_records_to(&module_host);
    tracing::info!(target: "tatolab_webrtc", attempt = 2, "reconnecting");
    tatolab_module_sdk::module_host_tracing::stop_forwarding_this_modules_tracing_records();
    tracing::info!(target: "tatolab_webrtc", "not forwarded");

    assert_eq!(
        *node_host.log_records.lock().unwrap(),
        vec![(
            3,
            "tatolab_webrtc".to_string(),
            "reconnecting attempt=2".to_string()
        )]
    );
}

/// A runtime lending 1.0 has no audio or surface verbs, so a module built
/// against 1.13 never reads past the end of its table.

#[test]
fn an_iosurface_import_carries_its_surface_and_is_released_once_when_it_drops() {
    let node_host = stood_up_node_host();
    let table = v1_20_table_over(node_host);
    let module_host = unsafe { ModuleHost::from_module_host_table_pointer(&table) }.unwrap();
    let stand_in_iosurface = std::ptr::without_provenance::<c_void>(0x1000);

    let imported = module_host
        .import_iosurface(&ModuleHostForeignIOSurface {
            iosurface: stand_in_iosurface,
            pixel_format: "nv12_video_range",
            width: 1280,
            height: 720,
        })
        .expect("the import is taken");
    assert_eq!(imported.surface_id(), "imported-5");
    drop(imported);

    assert_eq!(
        *node_host.surface_calls.lock().unwrap(),
        vec![
            "import iosurface=0x1000 1280x720 nv12_video_range".to_string(),
            "release 5".to_string(),
        ]
    );
}

#[test]
fn an_iosurface_import_of_a_null_surface_is_refused_before_the_host() {
    let node_host = stood_up_node_host();
    let table = v1_20_table_over(node_host);
    let module_host = unsafe { ModuleHost::from_module_host_table_pointer(&table) }.unwrap();

    let refusal = module_host
        .import_iosurface(&ModuleHostForeignIOSurface {
            iosurface: std::ptr::null(),
            pixel_format: "nv12_video_range",
            width: 1280,
            height: 720,
        })
        .unwrap_err();
    assert!(
        refusal.to_string().contains("null IOSurfaceRef"),
        "{refusal}"
    );
    assert!(node_host.surface_calls.lock().unwrap().is_empty());
}

#[test]
fn a_surface_a_message_names_is_lent_by_its_id_and_released_once_when_it_drops() {
    let node_host = stood_up_node_host();
    let table = v1_20_table_over(node_host);
    let module_host = unsafe { ModuleHost::from_module_host_table_pointer(&table) }.unwrap();

    let lent = module_host
        .lend_surface_a_message_names("upstream-pool-slot#6")
        .expect("the lend is taken");
    assert_eq!(lent.surface_id(), "upstream-pool-slot#6");
    drop(lent);
    let refusal = module_host.lend_surface_a_message_names("").unwrap_err();
    assert!(
        refusal.to_string().contains("no surface id was named"),
        "{refusal}"
    );

    assert_eq!(
        *node_host.surface_calls.lock().unwrap(),
        vec![
            "lend upstream-pool-slot#6".to_string(),
            "release 6".to_string(),
        ]
    );
}

#[test]
fn a_lease_names_its_endpoint_and_tenant_reports_its_state_and_is_released_once_when_it_drops() {
    let node_host = stood_up_node_host();
    let table = v1_20_table_over(node_host);
    let module_host = unsafe { ModuleHost::from_module_host_table_pointer(&table) }.unwrap();

    let lease = module_host
        .lease_shared_native_service("browser-host")
        .expect("the host grants the lease");
    assert_eq!(
        lease.endpoint_socket_path(),
        std::path::Path::new(STOOD_UP_SERVICE_ENDPOINT)
    );
    assert_eq!(lease.tenant_project_id(), STOOD_UP_SERVICE_TENANT);
    assert_eq!(
        lease.state().unwrap(),
        ModuleHostSharedNativeServiceState::StartingAgain
    );
    assert_eq!(
        lease.state().unwrap(),
        ModuleHostSharedNativeServiceState::Running
    );
    assert_eq!(
        lease.state().unwrap(),
        ModuleHostSharedNativeServiceState::Failed(
            "the browser host crashed 5 times in a row".to_string()
        )
    );
    drop(lease);

    assert_eq!(
        *node_host.lease_calls.lock().unwrap(),
        [
            "acquire browser-host",
            "state 7",
            "state 7",
            "state 7",
            "release 7"
        ]
    );
}

#[test]
fn a_lease_the_host_refuses_carries_its_message_and_releases_nothing() {
    let node_host = stood_up_node_host();
    let table = v1_20_table_over(node_host);
    let module_host = unsafe { ModuleHost::from_module_host_table_pointer(&table) }.unwrap();

    let refusal = module_host
        .lease_shared_native_service("rive-host")
        .unwrap_err();

    assert!(
        refusal
            .to_string()
            .contains("this runtime offers no rive-host"),
        "{refusal}"
    );
    assert_eq!(
        *node_host.lease_calls.lock().unwrap(),
        ["acquire rive-host"]
    );
}

#[test]
fn a_node_fails_itself_with_the_reason_it_gives() {
    let node_host = stood_up_node_host();
    let table = v1_20_table_over(node_host);
    let module_host = unsafe { ModuleHost::from_module_host_table_pointer(&table) }.unwrap();

    module_host
        .fail_the_node_unrecoverably("the page's renderer ended 6 times in 60s")
        .expect("the host records the failure");

    assert_eq!(
        *node_host.node_failure_reasons.lock().unwrap(),
        ["the page's renderer ended 6 times in 60s"]
    );
}

#[test]
fn a_call_too_slow_for_a_frame_is_asked_about_by_what_it_does_and_its_name() {
    let node_host = stood_up_node_host();
    let table = v1_20_table_over(node_host);
    let module_host = unsafe { ModuleHost::from_module_host_table_pointer(&table) }.unwrap();

    module_host
        .refuse_while_a_frame_runs(ModuleHostCallTooSlowForAFrame::CreatesAKernel, "compile")
        .unwrap();
    module_host
        .refuse_while_a_frame_runs(ModuleHostCallTooSlowForAFrame::StartsASession, "connect")
        .unwrap();
    let refusal = module_host
        .refuse_while_a_frame_runs(
            ModuleHostCallTooSlowForAFrame::OpensADevice,
            "V4l2ZeroCopyCameraCapture",
        )
        .unwrap_err();

    assert_eq!(
        *node_host.calls_asked_about_in_a_frame.lock().unwrap(),
        vec![
            (
                MODULE_HOST_TABLE_CALL_CREATES_A_KERNEL,
                "compile".to_string()
            ),
            (
                MODULE_HOST_TABLE_CALL_STARTS_A_SESSION,
                "connect".to_string()
            ),
            (
                MODULE_HOST_TABLE_CALL_OPENS_A_DEVICE,
                "V4l2ZeroCopyCameraCapture".to_string()
            ),
        ]
    );
    assert_eq!(
        refusal,
        ModuleHostError::CallRefusedInAFrame {
            does: ModuleHostCallTooSlowForAFrame::OpensADevice,
            refusal: "device_opened_in_a_frame: `V4l2ZeroCopyCameraCapture`".to_string()
        }
    );
}

#[test]
fn a_refusal_not_led_by_the_calls_code_stays_the_verbs_own() {
    let node_host = stood_up_node_host();
    let table = v1_20_table_over(node_host);
    let module_host = unsafe { ModuleHost::from_module_host_table_pointer(&table) }.unwrap();

    let refusal = module_host
        .refuse_while_a_frame_runs(ModuleHostCallTooSlowForAFrame::StartsASession, "gone")
        .unwrap_err();

    assert_eq!(
        refusal,
        ModuleHostError::VerbRefused {
            verb: "call_refused_while_a_frame_runs",
            refusal: "the node host is gone".to_string()
        }
    );
}

/// The end of a computed value is taken in a build alone, ends the value once, and is given back
/// when dropped.
///
/// Mental-revert: an SDK that called the wrong slot, or never gave the end back, records another
/// verb or no release; one that read an end that ended nothing as an end would answer `true`
/// twice.
#[test]
fn the_end_of_a_computed_value_is_taken_in_a_build_and_ends_the_value_once() {
    let node_host = stood_up_node_host();
    let table = v1_20_table_over(node_host);
    let module_host = unsafe { ModuleHost::from_module_host_table_pointer(&table) }.unwrap();

    let refusal = module_host.the_end_of_the_value_being_built().unwrap_err();
    assert!(
        refusal.to_string().contains("no build runs on this thread"),
        "{refusal}"
    );

    let end = as_a_build(|| module_host.the_end_of_the_value_being_built()).unwrap();
    let unplugged = ModuleHostDeviceStoppedServing {
        why: ModuleHostWhyTheDeviceRefused::Missing,
        words: "the camera was unplugged".to_string(),
    };
    assert!(end.ended_by_its_device(&unplugged).unwrap());
    assert!(!end.ended_by_its_device(&unplugged).unwrap());
    drop(end);

    assert_eq!(
        *node_host.computed_value_ends.lock().unwrap(),
        vec![
            "taken".to_string(),
            format!(
                "ended 9 status={MODULE_HOST_TABLE_STATUS_DEVICE_MISSING} the camera was unplugged"
            ),
            format!(
                "ended 9 status={MODULE_HOST_TABLE_STATUS_DEVICE_MISSING} the camera was unplugged"
            ),
            "released 9".to_string(),
        ]
    );
}

/// A device a module opened itself ends the value when another program holds it, while the busy
/// the host answers for a stream a later open took over ends nothing.
///
/// Mental-revert: an SDK that read every busy as a later open's leaves the node healthy with no
/// frame, and never opens the camera again.
#[test]
fn a_device_another_program_holds_ends_the_value_and_a_stream_taken_over_does_not() {
    let node_host = stood_up_node_host();
    let table = v1_20_table_over(node_host);
    let module_host = unsafe { ModuleHost::from_module_host_table_pointer(&table) }.unwrap();
    let held_elsewhere = ModuleHostDeviceStoppedServing {
        why: ModuleHostWhyTheDeviceRefused::Busy,
        words: "another program is using it".to_string(),
    };

    let end = as_a_build(|| {
        ModuleHostEndOfADevicesValue::taken_as_it_opens(&module_host, "camera", "CameraSource")
    });
    end.ended(
        "CameraSource",
        &ModuleHostDeviceStreamEnded::ItsDeviceStoppedServing(held_elsewhere.clone()),
    );
    assert_eq!(
        *node_host.computed_value_ends.lock().unwrap(),
        vec!["taken".to_string()]
    );

    end.ended_by_its_device("CameraSource", &held_elsewhere);
    assert_eq!(
        node_host.computed_value_ends.lock().unwrap().last(),
        Some(&format!(
            "ended 9 status={MODULE_HOST_TABLE_STATUS_DEVICE_BUSY} another program is using it"
        ))
    );
}

/// The end of a value whose stream the host ended, its device still serving it, ends the value
/// through the same verb with the ended status, in the host's words.
///
/// Mental-revert: an SDK that sent a device status for it would show the node a device that is
/// still there as missing.
#[test]
fn the_end_of_a_value_whose_stream_the_host_ended_sends_the_ended_status() {
    let node_host = stood_up_node_host();
    let table = v1_20_table_over(node_host);
    let module_host = unsafe { ModuleHost::from_module_host_table_pointer(&table) }.unwrap();

    let end = as_a_build(|| module_host.the_end_of_the_value_being_built()).unwrap();
    assert!(
        end.ended_by_the_host("the capture's converter failed")
            .unwrap()
    );
    drop(end);

    assert_eq!(
        *node_host.computed_value_ends.lock().unwrap(),
        vec![
            "taken".to_string(),
            format!(
                "ended 9 status={MODULE_HOST_TABLE_STATUS_ENDED} the capture's converter failed"
            ),
            "released 9".to_string(),
        ]
    );
}

/// A device frame's write reaches the host with the frame's sequence and capture stamp, runs once
/// on the calling thread and hands back what it returned; the host is told `OK` only for a write
/// that wrote its frame, so a failed or panicked write publishes no tick, and a panic unwinds out
/// of the call.
///
/// Fail-without-fix: answer the host `OK` whatever the write came to, and the host publishes the
/// tick of a frame that was never written, so a follower runs on it and reads the frame before.
#[test]
fn a_device_frame_write_tells_the_host_whether_it_wrote_the_frame_and_hands_back_what_it_wrote() {
    let node_host = stood_up_node_host();
    let table = v1_20_table_over(node_host);
    let module_host = unsafe { ModuleHost::from_module_host_table_pointer(&table) }.unwrap();
    let calling_thread = std::thread::current().id();

    let mut writes = 0;
    let written = module_host.write_on_a_device_frame(4211, 91_000, || {
        writes += 1;
        assert_eq!(std::thread::current().id(), calling_thread);
        Ok::<_, String>("frame 4211")
    });
    assert_eq!(written, Ok("frame 4211"));
    assert_eq!(writes, 1);

    let failed = module_host.write_on_a_device_frame(4212, 91_100, || {
        Err::<(), _>("the frame's converter failed".to_string())
    });
    assert_eq!(failed, Err("the frame's converter failed".to_string()));

    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        module_host.write_on_a_device_frame(4213, 91_200, || -> Result<(), String> {
            panic!("the frame's write broke")
        })
    }));
    assert!(panicked.is_err());

    assert_eq!(
        *node_host.device_frames_written.lock().unwrap(),
        vec![
            (4211, 91_000, MODULE_HOST_TABLE_STATUS_OK),
            (4212, 91_100, MODULE_HOST_TABLE_STATUS_REFUSED),
            (4213, 91_200, MODULE_HOST_TABLE_STATUS_REFUSED),
        ]
    );
}

/// A host that answers without calling the device frame's write: the SDK writes the frame itself,
/// off the beat, and logs the status the host answered at debug.
#[test]
fn a_device_frame_the_host_never_writes_is_written_off_the_beat_and_logged() {
    unsafe extern "C" fn answer_without_writing(
        _: *mut c_void,
        _: u64,
        _: i64,
        _: ModuleHostTableDeviceFrameWrite,
        _: *mut c_void,
    ) -> ModuleHostTableStatus {
        MODULE_HOST_TABLE_STATUS_REFUSED
    }
    let node_host = stood_up_node_host();
    let table = ModuleHostTable {
        device_frame_write_on_the_projects_beat: answer_without_writing,
        ..v1_20_table_over(node_host)
    };
    let module_host = unsafe { ModuleHost::from_module_host_table_pointer(&table) }.unwrap();

    let written = module_host.write_on_a_device_frame(4214, 91_300, || Ok::<_, String>(4214));

    assert_eq!(written, Ok(4214));
    let log_records = node_host.log_records.lock().unwrap();
    assert_eq!(log_records.len(), 1);
    assert_eq!(log_records[0].0, 4, "logged at debug: {log_records:?}");
    assert!(
        log_records[0]
            .2
            .contains(&format!("status {MODULE_HOST_TABLE_STATUS_REFUSED}")),
        "names the status the host answered: {log_records:?}"
    );
}
