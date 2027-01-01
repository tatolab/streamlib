// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Throwaway measurement harness: one line of MEASURE_VARIANTS per encode.
#![cfg(target_os = "linux")]
#![allow(clippy::disallowed_macros, unsafe_code)]

#[path = "../../streamlib-engine/tests/support/rig_only_capability_skip.rs"]
mod rig_only_capability_skip;

use std::io::{Read, Write};
use std::sync::{Arc, OnceLock};
use streamlib::sdk::context::GpuContext;
use streamlib::sdk::engine::HostGpuDeviceExt as _;
use streamlib_consumer_rhi::{
    ConsumerVulkanBuffer, OwnedVulkanVideoCodecDevice, VulkanVideoCodecDirection,
};
use streamlib_vulkan_video::{
    Codec, EncoderUse, Preset, RgbaPixelBufferProducedInAnotherProcess,
    RgbaPixelBufferVideoEncoder, SimpleEncoder, SimpleEncoderConfig, VulkanVideoCodecDevice,
};

fn gpu_context() -> &'static GpuContext {
    static GPU_CONTEXT: OnceLock<GpuContext> = OnceLock::new();
    GPU_CONTEXT.get_or_init(|| GpuContext::init_for_platform().expect("a Vulkan device"))
}

fn owned_device_on_the_runtimes_gpu(
    direction: VulkanVideoCodecDirection,
) -> Option<Arc<OwnedVulkanVideoCodecDevice>> {
    let runtime_device_uuid = gpu_context()
        .device()
        .vulkan_device()
        .physical_device_uuid();
    let owned_device = OwnedVulkanVideoCodecDevice::new_on_the_device_the_runtime_named(
        runtime_device_uuid,
        direction,
    );
    if rig_only_capability_skip::skip_unless_this_machine_has(
        rig_only_capability_skip::RigOnlyCapability::VulkanVideo,
        owned_device.is_ok(),
    ) {
        return None;
    }
    owned_device.ok().map(Arc::new)
}

#[test]
#[cfg_attr(not(feature = "hardware-tests"), ignore)]
fn measure() {
    let Ok(variants) = std::env::var("MEASURE_VARIANTS") else {
        return;
    };
    let out = std::env::var("MEASURE_OUT").unwrap();
    let owned = owned_device_on_the_runtimes_gpu(VulkanVideoCodecDirection::Encode).unwrap();
    let gpu = gpu_context();
    for line in std::fs::read_to_string(variants).unwrap().lines() {
        let Some((name, rest)) = line.split_once(' ') else {
            continue;
        };
        let keys: std::collections::HashMap<&str, &str> = rest
            .split_whitespace()
            .filter_map(|kv| kv.split_once('='))
            .collect();
        for key in ["mode", "max", "vbv", "strong", "gop", "tuning"] {
            let var = format!("T17_{key}");
            match keys.get(key) {
                Some(value) => unsafe { std::env::set_var(var, value) },
                None => unsafe { std::env::remove_var(var) },
            }
        }
        let number = |key: &str| keys.get(key).map(|v| v.parse::<u32>().unwrap());
        let (width, height) = (number("w").unwrap_or(1920), number("h").unwrap_or(1080));
        let fps = number("fps").unwrap_or(60);
        let frames = number("frames").unwrap_or(300);
        let byte_count = (width * height * 4) as usize;
        let exported = gpu
            .create_opaque_handle_export_buffer(byte_count as u64, false)
            .unwrap();
        let (handle, size, _) = gpu.export_storage_buffer_opaque_handle(&exported).unwrap();
        let pixel_buffer = Arc::new(
            ConsumerVulkanBuffer::from_opaque_handle(owned.consumer_vulkan_device(), handle, size)
                .unwrap(),
        );
        let device: Arc<dyn VulkanVideoCodecDevice> = owned.clone();
        let encoder = SimpleEncoder::new(
            device,
            SimpleEncoderConfig {
                width,
                height,
                fps,
                codec: if keys.get("codec") == Some(&"h264") {
                    Codec::H264
                } else {
                    Codec::H265
                },
                preset: Preset::BenchmarkCqp18,
                qp: number("qp").map(|qp| qp as i32),
                bitrate_bps: number("bps"),
                encoder_use: EncoderUse::LiveStream,
                idr_interval_secs: 2,
                prepend_header_to_idr: Some(true),
                effort_level: number("effort"),
                color_vui: None,
            },
        );
        let encoder = match encoder {
            Ok(encoder) => encoder,
            Err(failure) => {
                eprintln!("{name}: session refused: {failure}");
                continue;
            }
        };
        let mut encoder = RgbaPixelBufferVideoEncoder::new(encoder);
        let mut input = std::fs::File::open(keys["in"]).unwrap();
        let mut stream = std::fs::File::create(format!("{out}/{name}.bin")).unwrap();
        let mut sizes = std::fs::File::create(format!("{out}/{name}.csv")).unwrap();
        let mut rgba = vec![0u8; byte_count];
        for frame in 0..frames {
            if let Err(end) = input.read_exact(&mut rgba) {
                assert!(frame > 0, "{end}");
                input = std::fs::File::open(keys["in"]).unwrap();
                input.read_exact(&mut rgba).unwrap();
            }
            exported.write_from(&rgba).unwrap();
            let packets = encoder
                .encode_rgba_pixel_buffer(
                    RgbaPixelBufferProducedInAnotherProcess {
                        pixel_buffer: Arc::clone(&pixel_buffer),
                        bytes_per_row: u64::from(width) * 4,
                        width,
                        height,
                        check_out: None,
                    },
                    1_000_000_000 + i64::from(frame) * 1_000_000_000 / i64::from(fps),
                )
                .unwrap_or_else(|failure| panic!("{name} frame {frame}: {failure}"));
            for packet in packets {
                stream.write_all(&packet.data).unwrap();
                let micros = packet
                    .time_on_the_encoder
                    .map_or(0, |time| time.as_micros());
                writeln!(
                    sizes,
                    "{},{},{micros}",
                    packet.data.len(),
                    u8::from(packet.is_keyframe)
                )
                .unwrap();
            }
        }
        eprintln!("{name}: done");
    }
}
