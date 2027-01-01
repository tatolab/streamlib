// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Golden wire vectors for the escalate IPC protocol.
//!
//! The helper side builds these documents as plain Python dicts, so serde's
//! encoding of these types is the entire wire contract — these bytes are that
//! contract, and a diff here is a break for every helper already deployed.
//! Each vector is a fully-populated message: every optional present, every
//! nested structure recursed. Two further tests cover what a populated
//! document cannot — which absent optionals drop out of the encoding, and
//! which carry an explicit null.

use super::escalate_request::{
    EscalateComputeBindingKind, EscalateGraphicsBindingKind, EscalateRayTracingBindingKind,
    EscalateRequestDrawPassDrawKind, EscalateRequestDrawPassIndexType, EscalateRequestImportedKind,
    EscalateRequestKernelSamplerAddress, EscalateRequestKernelSamplerFilter,
    EscalateRequestKernelSamplerMipmap, EscalateRequestLogLevel, EscalateRequestLogSource,
    EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendAlphaOp,
    EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendColorOp,
    EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendDstAlphaFactor,
    EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendDstColorFactor,
    EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendSrcAlphaFactor,
    EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendSrcColorFactor,
    EscalateRequestRegisterGraphicsKernelPipelineStateDepthCompareOp,
    EscalateRequestRegisterGraphicsKernelPipelineStateDynamicState,
    EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationCullMode,
    EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationFrontFace,
    EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationPolygonMode,
    EscalateRequestRegisterGraphicsKernelPipelineStateTopology,
    EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputAttributeFormat,
    EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputBindingInputRate,
    EscalateRequestRegisterRayTracingKernelGroupKind,
    EscalateRequestRegisterRayTracingKernelStageStage, EscalateRequestRunCpuReadbackCopyDirection,
    EscalateStorageBufferRewrite,
};
use super::escalate_response::{EscalateResponseFrameProgramSlotKind, EscalateResponseOk};
use super::{EscalateRequest, EscalateResponse};

/// Decode each golden, require it to land in the variant it names, and require
/// the bytes back unchanged.
///
/// The variant is asserted, not merely labeled: variants whose payloads carry
/// identical fields — the four staging ops taking `{request_id, surface_id}`
/// alone — round-trip symmetrically, so re-encoding cannot tell them apart if
/// their wire tags are ever swapped. That swap is a dispatch break, not a wire
/// break.
macro_rules! assert_golden_vectors_round_trip {
    ($enum_type:ident: $($variant:ident => $golden:literal),+ $(,)?) => {
        $({
            let decoded: $enum_type = serde_json::from_str($golden).unwrap_or_else(|e| {
                panic!(concat!(stringify!($variant), ": golden failed to decode: {}"), e)
            });
            assert!(
                matches!(decoded, $enum_type::$variant(_)),
                concat!(stringify!($variant), ": golden decoded into a different variant")
            );
            let reencoded = serde_json::to_string(&decoded).unwrap_or_else(|e| {
                panic!(concat!(stringify!($variant), ": re-encode failed: {}"), e)
            });
            assert_eq!(
                reencoded, $golden,
                concat!(stringify!($variant), ": wire encoding drifted from the golden vector")
            );
        })+
    };
}

/// Assert each named variant serializes to its wire spelling.
macro_rules! assert_wire_spellings {
    ($($enum_type:ident { $($variant:ident => $wire:literal),+ $(,)? })+) => {
        $($(
            assert_eq!(
                serde_json::to_string(&$enum_type::$variant).unwrap(),
                concat!("\"", $wire, "\"")
            );
        )+)+
    };
}

/// Assert every listed variant's `wire_name()` is exactly what serde writes for
/// it, and refuse to compile when a variant is left off the list.
macro_rules! assert_wire_name_is_the_serde_spelling {
    ($($enum_type:ident { $($variant:ident),+ $(,)? })+) => {
        $({
            // Total only over the listed arms: a variant added to the enum and
            // not to this list is a compile error, not a silently unpinned
            // spelling.
            let _every_variant_is_listed = |kind: $enum_type| match kind {
                $($enum_type::$variant => ()),+
            };
            $(
                assert_eq!(
                    serde_json::to_string(&$enum_type::$variant).unwrap(),
                    format!("\"{}\"", $enum_type::$variant.wire_name()),
                    concat!(
                        stringify!($enum_type), "::", stringify!($variant),
                        ": wire_name() drifted from the serde spelling"
                    )
                );
            )+
        })+
    };
}

/// Every `EscalateRequest` variant survives a decode/encode round trip unchanged.
#[test]
fn escalate_request_vectors_round_trip() {
    assert_golden_vectors_round_trip!(EscalateRequest:
        AcquireImage => r#"{"op":"acquire_image","format":"acquire_image.format-1","height":2,"request_id":"acquire_image.request_id-3","width":4}"#,
        AcquirePixelBuffer => r#"{"op":"acquire_pixel_buffer","format":"acquire_pixel_buffer.format-5","height":6,"request_id":"acquire_pixel_buffer.request_id-7","width":8}"#,
        AcquireSharedNativeServiceLease => r#"{"op":"acquire_shared_native_service_lease","request_id":"acquire_shared_native_service_lease.request_id-277","service_name":"browser-host"}"#,
        AcquireStorageBuffer => r#"{"op":"acquire_storage_buffer","dtype":"float32","request_id":"acquire_storage_buffer.request_id-265","shape":[1,3,640,640]}"#,
        AcquireStorageBuffer => r#"{"op":"acquire_storage_buffer","dtype":"float16","node_output_pool":{"pool_key":"acquire_storage_buffer.node_output_pool.pool_key-266","rotation_depth":3},"request_id":"acquire_storage_buffer.request_id-267","shape":[3,7,11]}"#,
        AcquireTexture => r#"{"op":"acquire_texture","format":"acquire_texture.format-9","height":10,"request_id":"acquire_texture.request_id-11","usage":["acquire_texture.usage[0]-12","acquire_texture.usage[1]-13"],"width":14}"#,
        AcquireTexture => r#"{"op":"acquire_texture","format":"rgba8_unorm","height":10,"node_output_pool":{"pool_key":"acquire_texture.node_output_pool.pool_key-15","rotation_depth":2},"request_id":"acquire_texture.request_id-11","usage":["texture_binding"],"width":14}"#,
        AcquireTexture => r#"{"op":"acquire_texture","format":"rgba8_unorm","height":256,"mip_level_count":9,"request_id":"acquire_texture.request_id-309","usage":["texture_binding","render_attachment"],"width":256}"#,
        AcquireTexture => r#"{"op":"acquire_texture","format":"rgba16_float","height":64,"mip_level_count":7,"request_id":"acquire_texture.request_id-310","texture_shape":"cube","usage":["texture_binding","render_attachment"],"width":64}"#,
        AcquireTexture => r#"{"op":"acquire_texture","format":"rgba16_float","height":48,"copied_into_by_a_frame_program":true,"request_id":"acquire_texture.request_id-388","usage":["texture_binding","copy_dst"],"width":64}"#,
        AcquireTexture => r#"{"op":"acquire_texture","format":"r32_float","height":48,"stays_in_the_node":true,"request_id":"acquire_texture.request_id-389","usage":["texture_binding","render_attachment"],"width":64}"#,
        CopyDeviceExportStagingBackToSurface => r#"{"op":"copy_device_export_staging_back_to_surface","request_id":"copy_device_export_staging_back_to_surface.request_id-15","surface_id":"copy_device_export_staging_back_to_surface.surface_id-16"}"#,
        OrderARawHandleExport => r#"{"op":"order_a_raw_handle_export","request_id":"order_a_raw_handle_export.request_id-311","surface_id":"order_a_raw_handle_export.surface_id-312"}"#,
        OrderARawHandleExport => r#"{"op":"order_a_raw_handle_export","request_id":"order_a_raw_handle_export.request_id-405","surface_id":"order_a_raw_handle_export.surface_id-406","of_a_pixel_buffer":true}"#,
        BuildSceneOfTriangleMeshes => r#"{"op":"build_scene_of_triangle_meshes","label":"build_scene_of_triangle_meshes.label-401","meshes_hex":"0000000003000000","placed_hex":"","position_offset":0,"request_id":"build_scene_of_triangle_meshes.request_id-402","stride":48,"surface_id":"build_scene_of_triangle_meshes.surface_id-403"}"#,
        BuildSceneOfTriangleMeshes => r#"{"op":"build_scene_of_triangle_meshes","built_again_hex":"00000000","label":"build_scene_of_triangle_meshes.label-415","meshes_hex":"0000000003000000","placed_hex":"","position_offset":0,"request_id":"build_scene_of_triangle_meshes.request_id-416","stride":48,"surface_id":"build_scene_of_triangle_meshes.surface_id-417"}"#,
        BuildSceneOfTriangleMeshes => r#"{"op":"build_scene_of_triangle_meshes","boxes_hex":"000000000000000000000000000080bf0000803f0000803f","label":"build_scene_of_triangle_meshes.label-415","meshes_hex":"0000000003000000","placed_hex":"","position_offset":0,"request_id":"build_scene_of_triangle_meshes.request_id-416","stride":48,"surface_id":"build_scene_of_triangle_meshes.surface_id-417"}"#,
        PlaceTheMeshesOfAScene => r#"{"op":"place_the_meshes_of_a_scene","acceleration_structure_id":"place_the_meshes_of_a_scene.acceleration_structure_id-404","placed_hex":"","request_id":"place_the_meshes_of_a_scene.request_id-405"}"#,
        PlaceTheMeshesOfAScene => r#"{"op":"place_the_meshes_of_a_scene","acceleration_structure_id":"place_the_meshes_of_a_scene.acceleration_structure_id-415","placed_hex":"","replaced_runs_hex":"0300000002000000","request_id":"place_the_meshes_of_a_scene.request_id-416"}"#,
        CreateGeometryBuffer => r#"{"op":"create_geometry_buffer","byte_size":"8","request_id":"create_geometry_buffer.request_id-298","usage":["vertex","index"]}"#,
        CreateGeometryBuffer => r#"{"op":"create_geometry_buffer","byte_size":"12","request_id":"create_geometry_buffer.request_id-418","usage":["storage","acceleration_structure_input"]}"#,
        DeclareFrameProgram => r#"{"op":"declare_frame_program","resources":[{"surface_id":"declare_frame_program.resources[0].surface_id-419"},{"surface_id":"declare_frame_program.resources[1].surface_id-420"}],"passes":[{"kind":"build_meshes_again","name":"declare_frame_program.passes[0].name-421","scene":0,"corners":1,"stride":12,"position_offset":0,"meshes_hex":"0000000003000000","enable_bit":4}],"request_id":"declare_frame_program.request_id-422"}"#,
        DeclareFrameProgram => r#"{"op":"declare_frame_program","program":"declare_frame_program.program-365","resources":[{"surface_id":"declare_frame_program.resources[0].surface_id-313"},{"surface_id":"declare_frame_program.resources[1].surface_id-314"},{"surface_id":"declare_frame_program.resources[2].surface_id-315"},{"surface_id":"declare_frame_program.resources[3].surface_id-316"}],"passes":[{"kind":"draw","name":"declare_frame_program.passes[0].name-317","kernel_id":"declare_frame_program.passes[0].kernel_id-318","bindings":[{"kind":"sampled_texture","name":"declare_frame_program.passes[0].bindings[0].name-319","resource":0,"element":2}],"color_targets":[{"resource":1,"mip_level":3,"array_layer":4,"load":"clear","clear_value":[0.25,0.5,0.75,1.0],"store":"store"},{"resource":2,"mip_level":0,"array_layer":0,"load":"load","store":"discard"}],"depth_target":{"resource":3,"mip_level":0,"array_layer":0,"load":"dont_care","store":"store"},"shading_rates":{"resource":1},"vertex_buffers":[{"binding":5,"offset":"declare_frame_program.passes[0].vertex_buffers[0].offset-320","resource":0}],"index_buffer":{"index_type":"uint16","offset":"declare_frame_program.passes[0].index_buffer.offset-321","resource":0},"index_ranges":{"resource":1},"draw":{"first_index":322,"first_instance":323,"first_range":329,"first_vertex":324,"index_count":325,"instance_count":326,"kind":"draw_indexed","range_count":330,"vertex_count":327,"vertex_offset":328},"render_area":{"fixed":{"width":330,"height":329}},"push_constants_hex":"declare_frame_program.passes[0].push_constants_hex-331","uniform_buffers":[{"name":"declare_frame_program.passes[0].uniform_buffers[0].name-332","bytes_hex":"0a0b0c0d"}],"scissor":{"height":333,"width":334,"x":335,"y":336},"viewport":{"height":337.5,"max_depth":338.5,"min_depth":339.5,"width":340.5,"x":341.5,"y":342.5},"enable_bit":3,"slots":{"push_constants":0,"uniform_buffers":[{"name":"declare_frame_program.passes[0].slots.uniform_buffers[0].name-366","per_frame_value_number":1,"patched_at_offsets":{"offsets":[16,288],"bytes":12}}],"draw_counts":2,"viewport_scissor":3}},{"kind":"dispatch","kernel_id":"declare_frame_program.passes[1].kernel_id-343","bindings":[{"kind":"storage_image","name":"declare_frame_program.passes[1].bindings[0].name-344","resource":1}],"group_count_x":345,"group_count_y":346,"group_count_z":347,"push_constants_hex":"declare_frame_program.passes[1].push_constants_hex-348","enable_bit":127,"slots":{"push_constants":0,"group_count":4}}],"selectors":[{"name":"declare_frame_program.selectors[0].name-367","pass":0,"chooses":{"binding":{"name":"declare_frame_program.selectors[0].chooses.binding.name-368","element":2}},"candidates":[0,3]},{"name":"declare_frame_program.selectors[1].name-369","pass":0,"chooses":{"color_target":1},"candidates":[2,1]},{"name":"declare_frame_program.selectors[2].name-370","pass":0,"chooses":"depth_target","candidates":[3]}],"request_id":"declare_frame_program.request_id-349"}"#,
        DeclareFrameProgram => r#"{"op":"declare_frame_program","resources":[{"surface_id":"declare_frame_program.resources[0].surface_id-350"},{"surface_id":"declare_frame_program.resources[1].surface_id-351"}],"passes":[{"kind":"copy","source":0,"destination":1,"enable_bit":0},{"kind":"fill_mip_chain","name":"declare_frame_program.passes[1].name-352","resource":1,"enable_bit":1}],"frame_number":353,"request_id":"declare_frame_program.request_id-354"}"#,
        DeclareFrameProgram => r#"{"op":"declare_frame_program","resources":[{"export":{"output_pool_key":"declare_frame_program.resources[0].export.output_pool_key-355","rotation_depth":3,"shape":{"extent_rule":{"of_the_extent":{"shift":1}},"format":"rgba8_unorm","usage":["render_attachment","texture_binding"]}}},{"transient":{"name":"declare_frame_program.resources[1].transient.name-358","shape":{"extent_rule":{"fixed":{"width":359,"height":360}},"format":"rgba16_float","usage":["render_attachment"]}}},{"history":{"name":"declare_frame_program.resources[2].history.name-361","shape":{"extent_rule":{"fixed":{"width":362,"height":363}},"format":"rgba16_float","usage":["texture_binding"]},"view":{"previous":{"when_never_written":{"clear":[0.25,0.5,0.75,1.0]}}}}},{"history":{"name":"declare_frame_program.resources[3].history.name-361","shape":{"extent_rule":{"fixed":{"width":362,"height":363}},"format":"rgba16_float","usage":["texture_binding"]},"view":"current"}},{"history":{"name":"declare_frame_program.resources[4].history.name-371","shape":{"extent_rule":{"of_the_extent":{"shift":0}},"format":"rgba16_float","usage":["texture_binding"]},"view":{"previous":{"when_never_written":{"selector_candidate":{"selector":"declare_frame_program.selectors[0].name-374","resource":1}}}}}}],"passes":[{"kind":"copy","source":2,"destination":1},{"kind":"draw","kernel_id":"declare_frame_program.passes[1].kernel_id-378","bindings":[],"color_targets":[{"resource":1,"mip_level":0,"array_layer":0,"load":"load","store":"store"}],"draw":{"first_index":0,"first_instance":0,"first_range":0,"first_vertex":0,"index_count":0,"instance_count":1,"kind":"draw","range_count":0,"vertex_count":3,"vertex_offset":0},"render_area":{"of_the_extent":{"shift":2}},"push_constants_hex":""}],"selectors":[{"name":"declare_frame_program.selectors[0].name-374","pass":0,"chooses":{"binding":{"name":"declare_frame_program.selectors[0].chooses.binding.name-375","element":0}},"candidates":[4,1]}],"extent":{"width":376,"height":377},"request_id":"declare_frame_program.request_id-364"}"#,
        DeclareFrameProgram => r#"{"op":"declare_frame_program","program":"declare_frame_program.program-379","resources":[{"imported":{"kind":"texture","format":"rgba8_unorm","usage":["texture_binding"]}},{"imported":{"kind":"pixel_buffer","format":"bgra32"}},{"surface_id":"declare_frame_program.resources[2].surface_id-380"},{"imported":{"kind":"storage_buffer","format":"float32","shape":[478,3]}}],"passes":[{"kind":"draw","kernel_id":"declare_frame_program.passes[0].kernel_id-381","bindings":[{"kind":"sampled_texture","name":"declare_frame_program.passes[0].bindings[0].name-382","resource":0,"element":0}],"color_targets":[{"resource":2,"mip_level":0,"array_layer":0,"load":"clear","store":"store"}],"draw":{"first_index":0,"first_instance":0,"first_range":0,"first_vertex":0,"index_count":0,"instance_count":1,"kind":"draw","range_count":0,"vertex_count":3,"vertex_offset":0},"render_area":{"fixed":{"width":383,"height":384}},"push_constants_hex":"","scissor":{"height":385,"width":386,"x":0,"y":0},"viewport":{"height":385.0,"max_depth":1.0,"min_depth":0.0,"width":386.0,"x":0.0,"y":0.0},"slots":{"viewport_scissor":0}}],"request_id":"declare_frame_program.request_id-387"}"#,
        DecideTheBeatTickOfADeviceFrame => r#"{"op":"decide_the_beat_tick_of_a_device_frame","sequence":4211,"capture_machine_ns":91234567890,"request_id":"decide_the_beat_tick_of_a_device_frame.request_id-407"}"#,
        ReportTheDeviceFrameWritten => r#"{"op":"report_the_device_frame_written","tick_index":5480,"request_id":"report_the_device_frame_written.request_id-408"}"#,
        FailTheNode => r#"{"op":"fail_the_node","reason":"the page's renderer ended 6 times in 60s","request_id":"fail_the_node.request_id-282"}"#,
        SetFunctionNodeRaisingBecause => r#"{"op":"set_function_node_raising_because","function_node":"Pbeat","raising_because":"raised RuntimeError: broke on purpose (nodes/beat.py, line 3)","request_id":"set_function_node_raising_because.request_id-293"}"#,
        SetFunctionNodeRaisingBecause => r#"{"op":"set_function_node_raising_because","function_node":"Pbeat","raising_because":null,"request_id":"set_function_node_raising_because.request_id-294"}"#,
        SetProcessRaisingBecause => r#"{"op":"set_process_raising_because","raising_because":"process() raised RuntimeError: broke on purpose","request_id":"set_process_raising_because.request_id-283"}"#,
        SetProcessRaisingBecause => r#"{"op":"set_process_raising_because","raising_because":null,"request_id":"set_process_raising_because.request_id-284"}"#,
        SetNotReadyBecause => r#"{"op":"set_not_ready_because","not_ready_because":"`riv_path` is not set","request_id":"set_not_ready_because.request_id-291"}"#,
        SetNotReadyBecause => r#"{"op":"set_not_ready_because","not_ready_because":null,"request_id":"set_not_ready_because.request_id-292"}"#,
        SetNodeContents => r#"{"op":"set_node_contents","contents":[{"path":"/World","kind":"Xform"},{"path":"/World/Chair","kind":"Xform","properties":{"translate":[4.0,5.0,6.0]}}],"request_id":"set_node_contents.request_id-299"}"#,
        SetNodeBackgroundWork => r#"{"op":"set_node_background_work","background_work":[{"name":"set_node_background_work.background_work[0].name-411","state":"under_way","share_done":0.5},{"name":"set_node_background_work.background_work[1].name-412","state":"failed","failed_because":"set_node_background_work.background_work[1].failed_because-413"}],"request_id":"set_node_background_work.request_id-414"}"#,
        SetNodeContents => r#"{"op":"set_node_contents","contents":null,"request_id":"set_node_contents.request_id-300"}"#,
        SetComputedValueBuilds => r#"{"op":"set_computed_value_builds","builds":[{"declared":"`open_the_scene` declared at nodes/rive_source.py:131","has_a_value":false,"building_again":false,"latest_build_failed":{"kind":"raised","why":"RiveFileNotNamed: `riv_path` is not set"}},{"declared":"`kernels` declared at nodes/blend.py:40","has_a_value":true,"building_again":true,"latest_build_failed":{"kind":"read_a_computed_value_not_yet_built"}},{"declared":"`layout` declared at nodes/blend.py:52","has_a_value":true,"building_again":false,"latest_build_failed":{"kind":"panicked","why":"set_computed_value_builds.why-295"}},{"declared":"`gain` declared at nodes/blend.py:60","has_a_value":true,"building_again":false,"latest_build_failed":{"kind":"comparison_panicked","why":"set_computed_value_builds.why-296"}},{"declared":"`rings` declared at nodes/blend.py:70","has_a_value":true,"building_again":false,"latest_build_failed":null}],"request_id":"set_computed_value_builds.request_id-297"}"#,
        SetComputedValueBuilds => r#"{"op":"set_computed_value_builds","builds":[{"declared":"`open_the_camera` declared at camera_source.py:121","has_a_value":false,"building_again":false,"latest_build_failed":{"kind":"device_missing","why":"no camera found"}},{"declared":"`open_the_camera` declared at camera_source.py:121","has_a_value":false,"building_again":false,"latest_build_failed":{"kind":"device_busy","why":"/dev/video0 is busy"}},{"declared":"`open_the_microphone` declared at microphone.py:92","has_a_value":false,"building_again":false,"latest_build_failed":{"kind":"device_not_permitted","why":"Microphone access is denied"}},{"declared":"`open_the_microphone` declared at microphone.py:92","has_a_value":false,"building_again":false,"latest_build_failed":{"kind":"device_list_not_read","why":"CoreAudio could not list this Mac's audio devices"}},{"declared":"`open_the_microphone` declared at microphone.py:92","has_a_value":true,"building_again":false,"latest_build_failed":{"kind":"device_stream_ended_by_the_runtime","why":"the capture's block hand-off panicked"}}],"request_id":"set_computed_value_builds.request_id-298"}"#,
        Log => r#"{"op":"log","attrs":{"attr":"log.attrs.attr-17"},"channel":"log.channel-18","intercepted":false,"level":"debug","message":"log.message-21","pipeline_id":"log.pipeline_id-22","node_run_id":"log.node_run_id-23","rhi_op":"log.rhi_op-244","source":"python","source_seq":"log.source_seq-25","source_ts":"log.source_ts-26","target":"log.target-245"}"#,
        OpenCpuReadbackStaging => r#"{"op":"open_cpu_readback_staging","request_id":"open_cpu_readback_staging.request_id-201","surface_id":"open_cpu_readback_staging.surface_id-202"}"#,
        OpenDeviceExportStaging => r#"{"op":"open_device_export_staging","request_id":"open_device_export_staging.request_id-27","surface_id":"open_device_export_staging.surface_id-28"}"#,
        ReadInboundLinkStreamFacts => r#"{"op":"read_inbound_link_stream_facts","request_id":"read_inbound_link_stream_facts.request_id-268","port":"read_inbound_link_stream_facts.port-269","inbound_link":"read_inbound_link_stream_facts.inbound_link-270"}"#,
        ReadInboundLinkStreamFacts => r#"{"op":"read_inbound_link_stream_facts","request_id":"read_inbound_link_stream_facts.request_id-271","port":"read_inbound_link_stream_facts.port-272"}"#,
        ReadNodeStoreKey => r#"{"op":"read_node_store_key","key":"read_node_store_key.key-285","request_id":"read_node_store_key.request_id-286"}"#,
        RemoveNodeStoreKey => r#"{"op":"remove_node_store_key","key":"remove_node_store_key.key-287","request_id":"remove_node_store_key.request_id-288"}"#,
        WriteNodeStoreKey => r#"{"op":"write_node_store_key","key":"write_node_store_key.key-289","request_id":"write_node_store_key.request_id-290","value":{"level":0.5,"labels":["a"]}}"#,
        ReadSharedNativeServiceLeaseState => r#"{"op":"read_shared_native_service_lease_state","lease_id":"read_shared_native_service_lease_state.lease_id-278","request_id":"read_shared_native_service_lease_state.request_id-279"}"#,
        RefillDeviceExportStaging => r#"{"op":"refill_device_export_staging","request_id":"refill_device_export_staging.request_id-29","surface_id":"refill_device_export_staging.surface_id-30"}"#,
        OrderAStorageBufferRewrite => r#"{"op":"order_a_storage_buffer_rewrite","request_id":"order_a_storage_buffer_rewrite.request_id-306","rewrite":"begins","surface_id":"order_a_storage_buffer_rewrite.surface_id-307"}"#,
        OrderAStorageBufferRewrite => r#"{"op":"order_a_storage_buffer_rewrite","request_id":"order_a_storage_buffer_rewrite.request_id-308","rewrite":"ends","surface_id":"order_a_storage_buffer_rewrite.surface_id-309"}"#,
        NameTheMeshesOfAVertexBuffer => r#"{"op":"name_the_meshes_of_a_vertex_buffer","first_vertices":[0,24],"names":["Road","Sign"],"request_id":"name_the_meshes_of_a_vertex_buffer.request_id-1","surface_id":"name_the_meshes_of_a_vertex_buffer.surface_id-2"}"#,
        RefillGeometryBuffer => r#"{"op":"refill_geometry_buffer","byte_count":"4","byte_offset":"16","request_id":"refill_geometry_buffer.request_id-301","staging_surface_id":"refill_geometry_buffer.staging_surface_id-302","surface_id":"refill_geometry_buffer.surface_id-303"}"#,
        RegisterAccelerationStructureBlas => r#"{"op":"register_acceleration_structure_blas","indices_hex":"register_acceleration_structure_blas.indices_hex-31","label":"register_acceleration_structure_blas.label-32","request_id":"register_acceleration_structure_blas.request_id-33","vertices_hex":"register_acceleration_structure_blas.vertices_hex-34"}"#,
        RegisterAccelerationStructureTlas => r#"{"op":"register_acceleration_structure_tlas","instances":[{"blas_id":"register_acceleration_structure_tlas.instances[0].blas_id-35","custom_index":36,"flags":37,"mask":38,"sbt_record_offset":39,"transform":[40.5,41.5]},{"blas_id":"register_acceleration_structure_tlas.instances[1].blas_id-42","custom_index":43,"flags":44,"mask":45,"sbt_record_offset":46,"transform":[47.5,48.5]}],"label":"register_acceleration_structure_tlas.label-49","request_id":"register_acceleration_structure_tlas.request_id-50"}"#,
        RegisterComputeKernel => r#"{"op":"register_compute_kernel","bindings":[{"kind":"storage_buffer","name":"register_compute_kernel.bindings[0].name-51"},{"kind":"storage_image","name":"register_compute_kernel.bindings[1].name-52"}],"push_constant_size":53,"request_id":"register_compute_kernel.request_id-54","samplers":[{"address":"repeat","anisotropy":16,"filter":"linear","mipmap":"linear","name":"register_compute_kernel.samplers[0].name-304"},{"address":"clamp_to_edge","anisotropy":1,"filter":"nearest","mipmap":"base_level_only","name":"register_compute_kernel.samplers[1].name-305"}],"source":"register_compute_kernel.source-210","stage":"register_compute_kernel.stage-211","entry_point":"register_compute_kernel.entry_point-212","spv_hex":"register_compute_kernel.spv_hex-55"}"#,
        RegisterGraphicsKernel => r#"{"op":"register_graphics_kernel","bindings":[{"kind":"uniform_buffer","name":"register_graphics_kernel.bindings[0].name-54","stages":56},{"kind":"storage_image","name":"register_graphics_kernel.bindings[1].name-57","stages":59}],"descriptor_sets_in_flight":60,"fragment_entry_point":"register_graphics_kernel.fragment_entry_point-61","fragment_source":"register_graphics_kernel.fragment_source-213","fragment_spv_hex":"register_graphics_kernel.fragment_spv_hex-62","label":"register_graphics_kernel.label-63","pipeline_state":{"attachment_color_formats":["register_graphics_kernel.pipeline_state.attachment_color_formats[0]-64","register_graphics_kernel.pipeline_state.attachment_color_formats[1]-65"],"color_blend_alpha_op":"max","color_blend_color_op":"min","color_blend_dst_alpha_factor":"one_minus_dst_color","color_blend_dst_color_factor":"one_minus_src_alpha","color_blend_enabled":true,"color_blend_src_alpha_factor":"src_alpha","color_blend_src_color_factor":"src_alpha_saturate","color_write_mask":73,"depth_compare_op":"greater","depth_stencil_enabled":false,"depth_write":true,"dynamic_state":"viewport_scissor","multisample_samples":78,"rasterization_cull_mode":"none","rasterization_front_face":"clockwise","rasterization_line_width":81.5,"rasterization_polygon_mode":"line","topology":"triangle_strip","vertex_input_attributes":[{"binding":84,"format":"r32_sint","location":86,"offset":87},{"binding":88,"format":"rg32_uint","location":90,"offset":91}],"vertex_input_bindings":[{"binding":92,"input_rate":"vertex","stride":94},{"binding":95,"input_rate":"instance","stride":97}],"attachment_depth_format":"register_graphics_kernel.pipeline_state.attachment_depth_format-215"},"push_constant_size":99,"push_constant_stages":100,"request_id":"register_graphics_kernel.request_id-101","samplers":[{"address":"mirrored_repeat","anisotropy":4,"filter":"linear","mipmap":"nearest","name":"register_graphics_kernel.samplers[0].name-306"}],"vertex_entry_point":"register_graphics_kernel.vertex_entry_point-102","vertex_source":"register_graphics_kernel.vertex_source-214","vertex_spv_hex":"register_graphics_kernel.vertex_spv_hex-103"}"#,
        RegisterRayTracingKernel => r#"{"op":"register_ray_tracing_kernel","bindings":[{"kind":"acceleration_structure","name":"register_ray_tracing_kernel.bindings[0].name-104","stages":106},{"kind":"storage_image","name":"register_ray_tracing_kernel.bindings[1].name-107","stages":109}],"groups":[{"any_hit_stage":110,"closest_hit_stage":111,"general_stage":112,"intersection_stage":113,"kind":"general"},{"any_hit_stage":115,"closest_hit_stage":116,"general_stage":117,"intersection_stage":118,"kind":"triangles_hit"}],"label":"register_ray_tracing_kernel.label-120","max_recursion_depth":121,"push_constant_size":122,"push_constant_stages":123,"request_id":"register_ray_tracing_kernel.request_id-124","stages":[{"entry_point":"register_ray_tracing_kernel.stages[0].entry_point-125","source":"register_ray_tracing_kernel.stages[0].source-215","spv_hex":"register_ray_tracing_kernel.stages[0].spv_hex-126","stage":"callable"},{"entry_point":"register_ray_tracing_kernel.stages[1].entry_point-128","source":"register_ray_tracing_kernel.stages[1].source-216","spv_hex":"register_ray_tracing_kernel.stages[1].spv_hex-129","stage":"miss"}]}"#,
        ReleaseSharedNativeServiceLease => r#"{"op":"release_shared_native_service_lease","lease_id":"release_shared_native_service_lease.lease_id-280","request_id":"release_shared_native_service_lease.request_id-281"}"#,
        ReleaseHandle => r#"{"op":"release_handle","handle_id":"release_handle.handle_id-131","request_id":"release_handle.request_id-132"}"#,
        RunCpuReadbackCopy => r#"{"op":"run_cpu_readback_copy","direction":"buffer_to_image","request_id":"run_cpu_readback_copy.request_id-141","surface_id":"run_cpu_readback_copy.surface_id-142"}"#,
        RunRayTracingKernel => r#"{"op":"run_ray_tracing_kernel","bindings":[{"kind":"sampled_texture","name":"run_ray_tracing_kernel.bindings[0].name-185","target_id":"run_ray_tracing_kernel.bindings[0].target_id-187"},{"kind":"uniform_buffer","name":"run_ray_tracing_kernel.bindings[1].name-188","target_id":"run_ray_tracing_kernel.bindings[1].target_id-190"}],"depth":191,"height":192,"kernel_id":"run_ray_tracing_kernel.kernel_id-193","push_constants_hex":"run_ray_tracing_kernel.push_constants_hex-194","request_id":"run_ray_tracing_kernel.request_id-195","width":196}"#,
        SetOutputPortStreamFacts => r#"{"op":"set_output_port_stream_facts","request_id":"set_output_port_stream_facts.request_id-273","port":"set_output_port_stream_facts.port-274","stream_facts":{"family":"packets","rfc6381_codec":"avc1.64001f","coded_width":275,"coded_height":276}}"#,
        WaitDeviceIdle => r#"{"op":"wait_device_idle","request_id":"wait_device_idle.request_id-200"}"#,
        WaitForRoomForAnotherFrame => r#"{"op":"wait_for_room_for_another_frame","request_id":"wait_for_room_for_another_frame.request_id-201"}"#,
        WaitForTheGpuReadsOfAPixelBuffer => r#"{"op":"wait_for_the_gpu_reads_of_a_pixel_buffer","request_id":"wait_for_the_gpu_reads_of_a_pixel_buffer.request_id-399","surface_id":"wait_for_the_gpu_reads_of_a_pixel_buffer.surface_id-400"}"#,
    );
}

/// Every `EscalateResponse` variant survives a decode/encode round trip unchanged.
#[test]
fn escalate_response_vectors_round_trip() {
    assert_golden_vectors_round_trip!(EscalateResponse:
        Ok => r#"{"result":"ok","handle_id":"","request_id":"ok.request_id-388","frame_program":{"program_id":389,"epoch":390,"layout_version":1,"arena_bytes":391,"slots":[{"pass":0,"kind":"push_constants","offset":0,"size":16},{"pass":0,"kind":"uniform_buffer","uniform_buffer":"ok.frame_program.slots[1].uniform_buffer-392","offset":16,"size":64},{"pass":0,"kind":"draw_counts","offset":80,"size":28},{"pass":0,"kind":"viewport_scissor","offset":112,"size":40},{"pass":1,"kind":"group_count","offset":160,"size":12}],"selectors":[{"name":"ok.frame_program.selectors[0].name-393","offset":172,"candidates":2}],"histories":["ok.frame_program.histories[0]-394"],"imports":[0,3],"delta_service_name":"ok.frame_program.delta_service_name-395","answer_service_name":"ok.frame_program.answer_service_name-396"}}"#,
        Err => r#"{"result":"err","message":"err.message-2","request_id":"err.request_id-3"}"#,
        Ok => r#"{"result":"ok","handle_id":"ok.handle_id-4","request_id":"ok.request_id-5","bindings":[{"kind":"sampled_texture","name":"ok.bindings[0].name-6"},{"kind":"storage_image","name":"ok.bindings[1].name-7"}],"bytes_per_row":"ok.bytes_per_row-8","stream_facts":{"family":"image","frame_rate":{"numerator":30000,"denominator":1001}},"dtype":"float32","endpoint_socket_path":"/run/user/1000/streamlib/services/browser-host.sock","exporting_device_uuid":"ok.exporting_device_uuid-9","format":"ok.format-10","height":11,"shared_native_service_failure":"ok.shared_native_service_failure-17","shared_native_service_state":"failed","shape":[1,3,640,640],"staging_byte_size":"ok.staging_byte_size-12","timeline_value":"ok.timeline_value-13","tenant_project_id":"lower-third","usage":["ok.usage[0]-14","ok.usage[1]-15"],"width":16,"writable":false,"node_store_value":{"phase":0.25}}"#,
        Ok => r#"{"result":"ok","handle_id":"","request_id":"ok.request_id-18","texture_layouts_after_the_run":[{"surface_id":"ok.texture_layouts_after_the_run[0].surface_id-19","image_layout":2,"timeline_value":"20"}],"batch_number":21,"exported_frames":[{"resource":0,"handle_id":"ok.exported_frames[0].handle_id-22","gpu_pool_slot_frame":{"pool":"ok.exported_frames[0].gpu_pool_slot_frame.pool-23","slot":24,"generation":"25"},"timeline_value":"20"}],"pixel_buffers_read_after_the_reply":["ok.pixel_buffers_read_after_the_reply[0]-397","ok.pixel_buffers_read_after_the_reply[1]-398"]}"#,
        Ok => r#"{"result":"ok","handle_id":"","request_id":"ok.request_id-409","beat_tick_of_a_device_frame":{"index":5480,"pace_ns":91333333333,"dt_ns":33333334,"ticks_skipped":1}}"#,
        Ok => r#"{"result":"ok","handle_id":"","request_id":"ok.request_id-410","device_frame_reported":false}"#,
        Ok => r#"{"result":"ok","handle_id":"","request_id":"ok.request_id-401","tensor_completions_after_the_run":[{"surface_id":"ok.tensor_completions_after_the_run[0].surface_id-402","timeline_value":"403"}],"batch_number":404}"#,
    );
}

/// Every enum variant keeps its wire spelling.
#[test]
fn escalate_enum_variants_keep_their_wire_spelling() {
    assert_wire_spellings! {
        EscalateRequestLogLevel {
            Debug => "debug",
            Error => "error",
            Info => "info",
            Trace => "trace",
            Warn => "warn",
        }
        EscalateRequestLogSource {
            Python => "python",
            Rust => "rust",
        }
        EscalateStorageBufferRewrite {
            Begins => "begins",
            Ends => "ends",
        }
        EscalateRequestImportedKind {
            Texture => "texture",
            PixelBuffer => "pixel_buffer",
            StorageBuffer => "storage_buffer",
        }
        EscalateResponseFrameProgramSlotKind {
            PushConstants => "push_constants",
            UniformBuffer => "uniform_buffer",
            DrawCounts => "draw_counts",
            ViewportScissor => "viewport_scissor",
            GroupCount => "group_count",
        }
        EscalateComputeBindingKind {
            AccelerationStructure => "acceleration_structure",
            SampledImage => "sampled_image",
            SampledTexture => "sampled_texture",
            StorageBuffer => "storage_buffer",
            StorageImage => "storage_image",
            UniformBuffer => "uniform_buffer",
        }
        EscalateGraphicsBindingKind {
            SampledTexture => "sampled_texture",
            StorageBuffer => "storage_buffer",
            StorageImage => "storage_image",
            UniformBuffer => "uniform_buffer",
        }
        EscalateRayTracingBindingKind {
            AccelerationStructure => "acceleration_structure",
            SampledTexture => "sampled_texture",
            StorageBuffer => "storage_buffer",
            StorageImage => "storage_image",
            UniformBuffer => "uniform_buffer",
        }
        EscalateRequestKernelSamplerAddress {
            ClampToEdge => "clamp_to_edge",
            MirroredRepeat => "mirrored_repeat",
            Repeat => "repeat",
        }
        EscalateRequestKernelSamplerFilter {
            Linear => "linear",
            Nearest => "nearest",
        }
        EscalateRequestKernelSamplerMipmap {
            BaseLevelOnly => "base_level_only",
            Linear => "linear",
            Nearest => "nearest",
        }
        EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendAlphaOp {
            Add => "add",
            Max => "max",
            Min => "min",
            ReverseSubtract => "reverse_subtract",
            Subtract => "subtract",
        }
        EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendColorOp {
            Add => "add",
            Max => "max",
            Min => "min",
            ReverseSubtract => "reverse_subtract",
            Subtract => "subtract",
        }
        EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendDstAlphaFactor {
            ConstantAlpha => "constant_alpha",
            ConstantColor => "constant_color",
            DstAlpha => "dst_alpha",
            DstColor => "dst_color",
            One => "one",
            OneMinusConstantAlpha => "one_minus_constant_alpha",
            OneMinusConstantColor => "one_minus_constant_color",
            OneMinusDstAlpha => "one_minus_dst_alpha",
            OneMinusDstColor => "one_minus_dst_color",
            OneMinusSrcAlpha => "one_minus_src_alpha",
            OneMinusSrcColor => "one_minus_src_color",
            SrcAlpha => "src_alpha",
            SrcAlphaSaturate => "src_alpha_saturate",
            SrcColor => "src_color",
            Zero => "zero",
        }
        EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendDstColorFactor {
            ConstantAlpha => "constant_alpha",
            ConstantColor => "constant_color",
            DstAlpha => "dst_alpha",
            DstColor => "dst_color",
            One => "one",
            OneMinusConstantAlpha => "one_minus_constant_alpha",
            OneMinusConstantColor => "one_minus_constant_color",
            OneMinusDstAlpha => "one_minus_dst_alpha",
            OneMinusDstColor => "one_minus_dst_color",
            OneMinusSrcAlpha => "one_minus_src_alpha",
            OneMinusSrcColor => "one_minus_src_color",
            SrcAlpha => "src_alpha",
            SrcAlphaSaturate => "src_alpha_saturate",
            SrcColor => "src_color",
            Zero => "zero",
        }
        EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendSrcAlphaFactor {
            ConstantAlpha => "constant_alpha",
            ConstantColor => "constant_color",
            DstAlpha => "dst_alpha",
            DstColor => "dst_color",
            One => "one",
            OneMinusConstantAlpha => "one_minus_constant_alpha",
            OneMinusConstantColor => "one_minus_constant_color",
            OneMinusDstAlpha => "one_minus_dst_alpha",
            OneMinusDstColor => "one_minus_dst_color",
            OneMinusSrcAlpha => "one_minus_src_alpha",
            OneMinusSrcColor => "one_minus_src_color",
            SrcAlpha => "src_alpha",
            SrcAlphaSaturate => "src_alpha_saturate",
            SrcColor => "src_color",
            Zero => "zero",
        }
        EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendSrcColorFactor {
            ConstantAlpha => "constant_alpha",
            ConstantColor => "constant_color",
            DstAlpha => "dst_alpha",
            DstColor => "dst_color",
            One => "one",
            OneMinusConstantAlpha => "one_minus_constant_alpha",
            OneMinusConstantColor => "one_minus_constant_color",
            OneMinusDstAlpha => "one_minus_dst_alpha",
            OneMinusDstColor => "one_minus_dst_color",
            OneMinusSrcAlpha => "one_minus_src_alpha",
            OneMinusSrcColor => "one_minus_src_color",
            SrcAlpha => "src_alpha",
            SrcAlphaSaturate => "src_alpha_saturate",
            SrcColor => "src_color",
            Zero => "zero",
        }
        EscalateRequestRegisterGraphicsKernelPipelineStateDepthCompareOp {
            Always => "always",
            Equal => "equal",
            Greater => "greater",
            GreaterOrEqual => "greater_or_equal",
            Less => "less",
            LessOrEqual => "less_or_equal",
            Never => "never",
            NotEqual => "not_equal",
        }
        EscalateRequestRegisterGraphicsKernelPipelineStateDynamicState {
            None => "none",
            ViewportScissor => "viewport_scissor",
        }
        EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationCullMode {
            Back => "back",
            Front => "front",
            FrontAndBack => "front_and_back",
            None => "none",
        }
        EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationFrontFace {
            Clockwise => "clockwise",
            CounterClockwise => "counter_clockwise",
        }
        EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationPolygonMode {
            Fill => "fill",
            Line => "line",
            Point => "point",
        }
        EscalateRequestRegisterGraphicsKernelPipelineStateTopology {
            LineList => "line_list",
            LineStrip => "line_strip",
            PointList => "point_list",
            TriangleFan => "triangle_fan",
            TriangleList => "triangle_list",
            TriangleStrip => "triangle_strip",
        }
        EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputAttributeFormat {
            R32Float => "r32_float",
            R32Sint => "r32_sint",
            R32Uint => "r32_uint",
            Rg32Float => "rg32_float",
            Rg32Sint => "rg32_sint",
            Rg32Uint => "rg32_uint",
            Rgb32Float => "rgb32_float",
            Rgb32Sint => "rgb32_sint",
            Rgb32Uint => "rgb32_uint",
            Rgba32Float => "rgba32_float",
            Rgba32Sint => "rgba32_sint",
            Rgba32Uint => "rgba32_uint",
            Rgba8Snorm => "rgba8_snorm",
            Rgba8Unorm => "rgba8_unorm",
        }
        EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputBindingInputRate {
            Instance => "instance",
            Vertex => "vertex",
        }
        EscalateRequestRegisterRayTracingKernelGroupKind {
            General => "general",
            ProceduralHit => "procedural_hit",
            TrianglesHit => "triangles_hit",
        }
        EscalateRequestRegisterRayTracingKernelStageStage {
            AnyHit => "any_hit",
            Callable => "callable",
            ClosestHit => "closest_hit",
            Intersection => "intersection",
            Miss => "miss",
            RayGen => "ray_gen",
        }
        EscalateRequestRunCpuReadbackCopyDirection {
            BufferToImage => "buffer_to_image",
            ImageToBuffer => "image_to_buffer",
            WholeBufferToImage => "whole_buffer_to_image",
        }
        EscalateRequestDrawPassDrawKind {
            Draw => "draw",
            DrawIndexed => "draw_indexed",
        }
        EscalateRequestDrawPassIndexType {
            Uint16 => "uint16",
            Uint32 => "uint32",
        }
    }
}

/// A binding kind's `wire_name()` is the same string its `#[serde(rename)]`
/// writes.
///
/// The two are hand-written copies of one spelling: a register response hands
/// the name back through `wire_name()`, and the next run echoes it as a `kind`
/// serde has to decode. A drift between them makes every such echo undecodable,
/// and nothing but this test connects the pair.
#[test]
fn every_binding_kinds_wire_name_is_its_serde_spelling() {
    assert_wire_name_is_the_serde_spelling! {
        EscalateComputeBindingKind {
            AccelerationStructure,
            SampledImage,
            SampledTexture,
            StorageBuffer,
            StorageImage,
            UniformBuffer,
        }
        EscalateGraphicsBindingKind {
            SampledTexture,
            StorageBuffer,
            StorageImage,
            UniformBuffer,
        }
        EscalateRayTracingBindingKind {
            AccelerationStructure,
            SampledTexture,
            StorageBuffer,
            StorageImage,
            UniformBuffer,
        }
    }
}

/// A one-shot naming none of what a retained frame program takes, no program,
/// selector, extent, enable bit, per-frame slot or history fallback, is
/// encoded without them, a previous view as an empty object: the document a
/// `pass_list()` sends.
#[test]
fn a_one_shot_names_none_of_a_retained_programs_fields() {
    let golden = r#"{"op":"declare_frame_program","resources":[{"surface_id":"source"},{"transient":{"name":"between","shape":{"extent_rule":{"fixed":{"width":64,"height":32}},"format":"rgba16_float","usage":["texture_binding"]}}},{"history":{"name":"trail","shape":{"extent_rule":{"fixed":{"width":64,"height":32}},"format":"rgba16_float","usage":["texture_binding"]},"view":{"previous":{}}}}],"passes":[{"kind":"dispatch","kernel_id":"kernel","bindings":[{"kind":"storage_image","name":"destination","resource":1}],"group_count_x":1,"group_count_y":1,"group_count_z":1,"push_constants_hex":""},{"kind":"copy","source":1,"destination":0}],"request_id":"one-shot"}"#;
    let decoded: EscalateRequest = serde_json::from_str(golden).unwrap();
    let EscalateRequest::DeclareFrameProgram(one_shot) = &decoded else {
        panic!("a one-shot decodes as a declaration");
    };
    assert_eq!(one_shot.program, None);
    assert!(one_shot.selectors.is_empty() && one_shot.extent.is_none());
    assert_eq!(serde_json::to_string(&decoded).unwrap(), golden);
}

/// An absent optional is omitted from the encoding, never written as null.
#[test]
fn absent_optionals_are_omitted_on_a_response() {
    let response = EscalateResponse::Ok(EscalateResponseOk {
        handle_id: "handle-1".to_string(),
        request_id: "request-1".to_string(),
        ..Default::default()
    });
    assert_eq!(
        serde_json::to_string(&response).unwrap(),
        r#"{"result":"ok","handle_id":"handle-1","request_id":"request-1"}"#
    );
}

/// A retained program's reply where the engine opened the helper no channel
/// names neither service, so a helper reading the reply it has always read
/// finds no new key.
#[test]
fn a_retained_programs_reply_naming_no_channel_omits_both_service_names() {
    let golden = r#"{"result":"ok","handle_id":"","request_id":"r","frame_program":{"program_id":1,"epoch":1,"layout_version":1,"arena_bytes":0,"slots":[],"selectors":[],"histories":[],"imports":[]}}"#;
    let decoded: EscalateResponse = serde_json::from_str(golden).unwrap();
    let EscalateResponse::Ok(EscalateResponseOk {
        frame_program: Some(retained),
        ..
    }) = &decoded
    else {
        panic!("a retained program's reply decodes with its program");
    };
    assert_eq!(retained.channel, None);
    assert_eq!(serde_json::to_string(&decoded).unwrap(), golden);
}

/// A retained program's reply naming one of its channel's services without
/// the other is refused as it decodes.
#[test]
fn a_retained_programs_reply_naming_half_a_channel_is_refused() {
    let golden = r#"{"result":"ok","handle_id":"","request_id":"r","frame_program":{"program_id":1,"epoch":1,"layout_version":1,"arena_bytes":0,"slots":[],"selectors":[],"histories":[],"imports":[],"delta_service_name":"d"}}"#;
    let refusal =
        serde_json::from_str::<EscalateResponse>(golden).expect_err("half a channel is refused");
    assert!(
        refusal.to_string().contains("without the other"),
        "{refusal}"
    );
}

/// The log record's three nullable-required fields are the exception: they
/// carry an explicit null rather than dropping out of the document, because a
/// runtime-level record has no pipeline and an uncaptured one has no channel.
/// Its two engine-record fields follow the ordinary rule — a `tatolab.sdk.log`
/// call names neither, and its document is the one helpers have always sent.
#[test]
fn a_log_records_nullable_required_fields_encode_as_null() {
    let golden = r#"{"op":"log","attrs":{},"channel":null,"intercepted":false,"level":"info","message":"hello","pipeline_id":null,"node_run_id":null,"source":"python","source_seq":"1","source_ts":"2"}"#;
    let decoded: EscalateRequest = serde_json::from_str(golden).unwrap();
    assert_eq!(serde_json::to_string(&decoded).unwrap(), golden);
}
