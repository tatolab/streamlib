// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Offscreen composition primitive: draws a source texture onto a destination
//! texture with aspect-managed scaling and black bars, in one call per frame.

use std::sync::Arc;

use parking_lot::Mutex;

use crate::core::rhi::{
    AttachmentFormats, ColorBlendState, ColorWriteMask, DepthStencilState, DrawCall,
    GraphicsBindingSpec, GraphicsDynamicState, GraphicsKernelDescriptor, GraphicsPipelineState,
    GraphicsPushConstants, GraphicsShaderStageFlags, GraphicsStage, MultisampleState,
    PrimitiveTopology, RasterizationState, Texture, TextureFormat, VertexInputState, VulkanLayout,
};
use crate::core::{Error, Result};

use crate::vulkan::rhi::command_recording_and_sync::vulkan_command_recorder::RhiCommandRecorder;
use crate::vulkan::rhi::command_recording_and_sync::vulkan_pipeline_flags::{
    VulkanAccess, VulkanStage,
};
use crate::vulkan::rhi::device::vulkan_device::HostVulkanDevice;
use crate::vulkan::rhi::kernels::vulkan_graphics_kernel::{
    OffscreenAttachmentStart, OffscreenColorTarget, OffscreenDraw, VulkanGraphicsKernel,
};

/// How a source rectangle maps onto a destination of a different aspect ratio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OffscreenCompositorScalingMode {
    /// Preserve aspect; the whole source is visible, black bars fill the rest.
    Fit,
    /// Preserve aspect; the destination is covered, source overflow is cropped.
    Fill,
    /// Ignore aspect; the source is stretched to the destination exactly.
    Stretch,
}

impl OffscreenCompositorScalingMode {
    /// Per-axis UV scale for the offscreen-blit fragment shader's
    /// `(uv - 0.5) / scale + 0.5` sampling (out-of-range samples render black).
    pub fn uv_scale_for_source_in_destination(
        self,
        source_extent: (u32, u32),
        destination_extent: (u32, u32),
    ) -> (f32, f32) {
        let source_aspect = source_extent.0 as f32 / source_extent.1 as f32;
        let destination_aspect = destination_extent.0 as f32 / destination_extent.1 as f32;
        match self {
            OffscreenCompositorScalingMode::Stretch => (1.0, 1.0),
            OffscreenCompositorScalingMode::Fit => {
                if source_aspect > destination_aspect {
                    (1.0, destination_aspect / source_aspect)
                } else {
                    (source_aspect / destination_aspect, 1.0)
                }
            }
            OffscreenCompositorScalingMode::Fill => {
                if source_aspect > destination_aspect {
                    (source_aspect / destination_aspect, 1.0)
                } else {
                    (1.0, destination_aspect / source_aspect)
                }
            }
        }
    }
}

/// Owns the offscreen-blit graphics kernel for one attachment format and
/// records "draw this texture onto that destination" as a single call.
pub struct VulkanOffscreenCompositor {
    kernel: VulkanGraphicsKernel,
    recorder: Mutex<RhiCommandRecorder>,
    attachment_format: TextureFormat,
}

const OFFSCREEN_BLIT_VERT_SPV: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/offscreen_blit_vertex.slang.spv"));
const OFFSCREEN_BLIT_FRAG_SPV: &[u8] = include_bytes!(concat!(
    env!("OUT_DIR"),
    "/offscreen_blit_fragment.slang.spv"
));

/// Push-constant block of `offscreen_blit_fragment.slang`: `vec2 scale` + `vec2 offset`.
#[repr(C)]
#[derive(Clone, Copy)]
struct OffscreenBlitPushConstants {
    scale: [f32; 2],
    offset: [f32; 2],
}

/// The vertex-buffer-free fullscreen triangle `offscreen_blit_vertex.slang` expects.
const FULLSCREEN_TRIANGLE_DRAW_CALL: DrawCall = DrawCall {
    vertex_count: 3,
    instance_count: 1,
    first_vertex: 0,
    first_instance: 0,
    viewport: None,
    scissor: None,
};

fn build_offscreen_blit_kernel(
    vulkan_device: &Arc<HostVulkanDevice>,
    attachment_format: TextureFormat,
) -> Result<VulkanGraphicsKernel> {
    let stages = [
        GraphicsStage::vertex(OFFSCREEN_BLIT_VERT_SPV),
        GraphicsStage::fragment(OFFSCREEN_BLIT_FRAG_SPV),
    ];
    let bindings = [GraphicsBindingSpec::sampled_texture(
        0,
        GraphicsShaderStageFlags::FRAGMENT,
    )];
    let descriptor = GraphicsKernelDescriptor {
        label: "offscreen-compositor-blit",
        stages: &stages,
        bindings: &bindings,
        push_constants: GraphicsPushConstants {
            size: std::mem::size_of::<OffscreenBlitPushConstants>() as u32,
            stages: GraphicsShaderStageFlags::FRAGMENT,
        },
        pipeline_state: GraphicsPipelineState {
            topology: PrimitiveTopology::TriangleList,
            vertex_input: VertexInputState::None,
            rasterization: RasterizationState::default(),
            multisample: MultisampleState::default(),
            depth_stencil: DepthStencilState::Disabled,
            color_blend: ColorBlendState::Disabled {
                color_write_mask: ColorWriteMask::RGBA,
            },
            attachment_formats: AttachmentFormats::color_only(attachment_format),
            dynamic_state: GraphicsDynamicState::ViewportScissor,
        },
        descriptor_sets_in_flight: 1,
    };
    VulkanGraphicsKernel::new(vulkan_device, &descriptor)
}

impl VulkanOffscreenCompositor {
    /// Build the compositor's kernel against `attachment_format`, the format of
    /// every destination it draws onto.
    pub fn new(
        vulkan_device: &Arc<HostVulkanDevice>,
        attachment_format: TextureFormat,
    ) -> Result<Self> {
        Ok(Self {
            kernel: build_offscreen_blit_kernel(vulkan_device, attachment_format)?,
            recorder: Mutex::new(RhiCommandRecorder::new(
                vulkan_device,
                "offscreen-compositor",
            )?),
            attachment_format,
        })
    }

    /// Compose `source` into `destination`. Submits and waits; `destination` is
    /// left in `COLOR_ATTACHMENT_OPTIMAL`, `source` in `SHADER_READ_ONLY_OPTIMAL`.
    pub fn compose_to_offscreen_texture(
        &self,
        destination: &Texture,
        source: &Texture,
        source_current_layout: VulkanLayout,
        scaling: OffscreenCompositorScalingMode,
    ) -> Result<()> {
        if destination.format() != self.attachment_format {
            return Err(Error::GpuError(format!(
                "VulkanOffscreenCompositor: kernel was built for {:?} but the destination is \
                 {:?} — compose onto it with a compositor built for its format",
                self.attachment_format,
                destination.format()
            )));
        }
        // Sampling and rendering the same image is a feedback loop, undefined
        // without ATTACHMENT_FEEDBACK_LOOP setup this kernel doesn't do.
        // Compare the underlying VkImages: distinct `Texture` wrappers can
        // still alias one image.
        {
            use crate::host_rhi::HostTextureExt;
            let source_image = source.vulkan_inner().image();
            let destination_image = destination.vulkan_inner().image();
            if source_image.is_some() && source_image == destination_image {
                return Err(Error::Configuration(
                    "VulkanOffscreenCompositor: source and destination are the same VkImage — \
                     composing a texture onto itself is a feedback loop; render into a \
                     separate destination"
                        .into(),
                ));
            }
        }
        let destination_extent = (destination.width(), destination.height());
        let (scale_x, scale_y) = scaling.uv_scale_for_source_in_destination(
            (source.width(), source.height()),
            destination_extent,
        );
        let mut blit = self.kernel.begin_draw();
        blit.set_sampled_texture(0, source)?;
        blit.set_push_constants_value(&OffscreenBlitPushConstants {
            scale: [scale_x, scale_y],
            offset: [0.0, 0.0],
        })?;

        let record_the_blit = |recorder: &mut RhiCommandRecorder| {
            if source_current_layout != VulkanLayout::SHADER_READ_ONLY_OPTIMAL {
                recorder.record_image_barrier(
                    source,
                    source_current_layout,
                    VulkanLayout::SHADER_READ_ONLY_OPTIMAL,
                    VulkanStage::ALL_COMMANDS,
                    VulkanStage::FRAGMENT_SHADER,
                    VulkanAccess::MEMORY_WRITE,
                    VulkanAccess::SHADER_SAMPLED_READ,
                )?;
            }
            recorder.record_an_offscreen_draw(
                &blit,
                &[OffscreenColorTarget {
                    texture: destination,
                    mip_level: 0,
                    array_layer: 0,
                    start: OffscreenAttachmentStart::ClearTo([0.0, 0.0, 0.0, 1.0]),
                }],
                None,
                destination_extent,
                OffscreenDraw::Draw(FULLSCREEN_TRIANGLE_DRAW_CALL),
            )
        };
        let mut recorder = self.recorder.lock();
        recorder.begin()?;
        record_the_blit(&mut recorder).inspect_err(|_| recorder.abort_recording())?;
        recorder.submit_and_wait()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- scale math: pure, no GPU --------------------------------------------

    /// Wide 16:9 source into a narrower 4:3 destination.
    const SRC_16_9: (u32, u32) = (1920, 1080);
    const DST_4_3: (u32, u32) = (1024, 768);

    #[test]
    fn stretch_ignores_aspect() {
        assert_eq!(
            OffscreenCompositorScalingMode::Stretch
                .uv_scale_for_source_in_destination(SRC_16_9, DST_4_3),
            (1.0, 1.0)
        );
    }

    #[test]
    fn fit_letterboxes_wide_source_in_narrow_destination() {
        let (sx, sy) = OffscreenCompositorScalingMode::Fit
            .uv_scale_for_source_in_destination(SRC_16_9, DST_4_3);
        assert_eq!(sx, 1.0, "full width is used");
        let expected = (4.0 / 3.0) / (16.0 / 9.0);
        assert!((sy - expected).abs() < 1e-6, "got {sy}, want {expected}");
        assert!(sy < 1.0, "vertical shrink → black bars top and bottom");
    }

    #[test]
    fn fit_pillarboxes_narrow_source_in_wide_destination() {
        let (sx, sy) = OffscreenCompositorScalingMode::Fit
            .uv_scale_for_source_in_destination(DST_4_3, SRC_16_9);
        assert_eq!(sy, 1.0, "full height is used");
        assert!(sx < 1.0, "horizontal shrink → black bars left and right");
    }

    #[test]
    fn fill_crops_wide_source_in_narrow_destination() {
        let (sx, sy) = OffscreenCompositorScalingMode::Fill
            .uv_scale_for_source_in_destination(SRC_16_9, DST_4_3);
        assert_eq!(sy, 1.0);
        assert!(sx > 1.0, "horizontal magnify → left/right edges cropped");
    }

    #[test]
    fn fill_crops_narrow_source_in_wide_destination() {
        let (sx, sy) = OffscreenCompositorScalingMode::Fill
            .uv_scale_for_source_in_destination(DST_4_3, SRC_16_9);
        assert_eq!(sx, 1.0);
        assert!(sy > 1.0, "vertical magnify → top/bottom edges cropped");
    }

    #[test]
    fn matched_aspect_is_identity_in_every_mode() {
        for mode in [
            OffscreenCompositorScalingMode::Fit,
            OffscreenCompositorScalingMode::Fill,
            OffscreenCompositorScalingMode::Stretch,
        ] {
            assert_eq!(
                mode.uv_scale_for_source_in_destination((1920, 1080), (1280, 720)),
                (1.0, 1.0),
                "{mode:?}"
            );
        }
    }

    /// `OffscreenBlitPushConstants` is the wire contract with
    /// `offscreen_blit_fragment.slang`'s 16-byte push-constant block.
    #[test]
    fn offscreen_blit_push_constants_match_the_shader_block() {
        assert_eq!(std::mem::size_of::<OffscreenBlitPushConstants>(), 16);
    }

    // ---- GPU tests -----------------------------------------------------------

    use crate::core::rhi::{TextureDescriptor, TextureSourceLayout, TextureUsages};
    use crate::host_rhi::HostTextureExt;
    use crate::vulkan::rhi::{HostVulkanBuffer, HostVulkanTexture, VulkanTextureReadback};

    fn try_vulkan_device() -> Option<Arc<HostVulkanDevice>> {
        match HostVulkanDevice::new() {
            Ok(d) => Some(d),
            Err(_) => {
                println!("Skipping - no Vulkan device available");
                None
            }
        }
    }

    #[test]
    fn constructs_for_bgra8_attachment() {
        let Some(device) = try_vulkan_device() else {
            return;
        };
        let compositor = VulkanOffscreenCompositor::new(&device, TextureFormat::Bgra8Unorm)
            .expect("compositor must construct");
        assert_eq!(compositor.attachment_format, TextureFormat::Bgra8Unorm);
    }

    #[test]
    fn composing_a_texture_onto_itself_is_rejected() {
        let Some(device) = try_vulkan_device() else {
            return;
        };
        let compositor =
            VulkanOffscreenCompositor::new(&device, TextureFormat::Bgra8Unorm).expect("compositor");
        let texture = make_solid_texture(&device, 64, 64, TextureFormat::Bgra8Unorm, [0; 4]);
        let err = compositor
            .compose_to_offscreen_texture(
                &texture,
                &texture,
                VulkanLayout::SHADER_READ_ONLY_OPTIMAL,
                OffscreenCompositorScalingMode::Stretch,
            )
            .expect_err("same VkImage as source and destination must be rejected");
        assert!(
            format!("{err}").contains("feedback loop"),
            "error names the hazard: {err}"
        );
    }

    #[test]
    fn offscreen_destination_format_mismatch_is_rejected() {
        let Some(device) = try_vulkan_device() else {
            return;
        };
        let compositor =
            VulkanOffscreenCompositor::new(&device, TextureFormat::Bgra8Unorm).expect("compositor");
        let destination = make_solid_texture(&device, 64, 64, TextureFormat::Rgba8Unorm, [0; 4]);
        let source = make_solid_texture(&device, 64, 64, TextureFormat::Bgra8Unorm, [255; 4]);
        let err = compositor
            .compose_to_offscreen_texture(
                &destination,
                &source,
                VulkanLayout::SHADER_READ_ONLY_OPTIMAL,
                OffscreenCompositorScalingMode::Stretch,
            )
            .expect_err("format mismatch must be rejected");
        assert!(
            format!("{err}").contains("built for its format"),
            "error names the fix: {err}"
        );
    }

    /// Fail-without-fix: leave the refused composition's recording open, and
    /// every later one is refused for it.
    #[test]
    fn a_composition_refused_while_it_is_recorded_leaves_the_next_free_to_run() {
        let Some(device) = try_vulkan_device() else {
            return;
        };
        let compositor =
            VulkanOffscreenCompositor::new(&device, TextureFormat::Bgra8Unorm).expect("compositor");
        let source = make_solid_texture(&device, 64, 64, TextureFormat::Bgra8Unorm, [255; 4]);
        let with_a_mip_chain = <Texture as HostTextureExt>::from_vulkan(
            HostVulkanTexture::new_device_local(
                &device,
                &TextureDescriptor {
                    mip_level_count: 2,
                    ..TextureDescriptor::new(64, 64, TextureFormat::Bgra8Unorm)
                        .with_usage(TextureUsages::RENDER_ATTACHMENT)
                },
            )
            .expect("a texture of two levels"),
        );
        let compose_onto = |destination: &Texture| {
            compositor.compose_to_offscreen_texture(
                destination,
                &source,
                VulkanLayout::SHADER_READ_ONLY_OPTIMAL,
                OffscreenCompositorScalingMode::Stretch,
            )
        };
        let refusal = compose_onto(&with_a_mip_chain)
            .expect_err("a whole clear of a mip chain is refused")
            .to_string();
        assert!(refusal.contains("mip levels"), "{refusal}");
        compose_onto(&make_solid_texture(
            &device,
            64,
            64,
            TextureFormat::Bgra8Unorm,
            [0; 4],
        ))
        .expect("the next composition runs");
    }

    /// Allocate a sampled+attachment-capable texture and fill it with one
    /// solid color via a staged copy, leaving it in
    /// `SHADER_READ_ONLY_OPTIMAL`.
    fn make_solid_texture(
        device: &Arc<HostVulkanDevice>,
        width: u32,
        height: u32,
        format: TextureFormat,
        color: [u8; 4],
    ) -> Texture {
        let descriptor = TextureDescriptor {
            width,
            height,
            format,
            usage: TextureUsages::COPY_SRC
                | TextureUsages::COPY_DST
                | TextureUsages::TEXTURE_BINDING
                | TextureUsages::RENDER_ATTACHMENT,
            label: Some("offscreen-compositor-test-texture"),
            mip_level_count: 1,
            shape: crate::core::rhi::TextureShape::Flat,
        };
        let host_texture = HostVulkanTexture::new(device, &descriptor).expect("texture");
        let texture = <Texture as HostTextureExt>::from_vulkan(host_texture);

        let byte_count = (width as u64) * (height as u64) * 4;
        let staging = HostVulkanBuffer::new(device, byte_count).expect("staging");
        unsafe {
            let mut mapped = staging.mapped_ptr();
            for _ in 0..(width * height) {
                std::ptr::copy_nonoverlapping(color.as_ptr(), mapped, 4);
                mapped = mapped.add(4);
            }
        }

        let mut recorder =
            RhiCommandRecorder::new(device, "offscreen-compositor-test-upload").expect("recorder");
        recorder.begin().expect("begin");
        recorder
            .record_image_barrier(
                &texture,
                VulkanLayout::UNDEFINED,
                VulkanLayout::TRANSFER_DST_OPTIMAL,
                VulkanStage::ALL_COMMANDS,
                VulkanStage::COPY,
                VulkanAccess::NONE,
                VulkanAccess::TRANSFER_WRITE,
            )
            .expect("to transfer-dst");
        recorder
            .record_copy_buffer_to_image(
                &staging,
                &texture,
                VulkanLayout::TRANSFER_DST_OPTIMAL,
                crate::vulkan::rhi::command_recording_and_sync::vulkan_command_recorder::ImageCopyRegion::tightly_packed(
                    width, height,
                ),
            )
            .expect("copy");
        recorder
            .record_image_barrier(
                &texture,
                VulkanLayout::TRANSFER_DST_OPTIMAL,
                VulkanLayout::SHADER_READ_ONLY_OPTIMAL,
                VulkanStage::COPY,
                VulkanStage::FRAGMENT_SHADER,
                VulkanAccess::TRANSFER_WRITE,
                VulkanAccess::SHADER_SAMPLED_READ,
            )
            .expect("to shader-read");
        recorder.submit_and_wait().expect("upload submit");
        texture
    }

    /// Compose a solid-colored source into a solid-colored 64×64 destination
    /// and read the destination back as BGRA bytes.
    fn compose_solid_source_and_read_back(
        device: &Arc<HostVulkanDevice>,
        source_extent: (u32, u32),
        source_color: [u8; 4],
        destination_prefill_color: [u8; 4],
        scaling: OffscreenCompositorScalingMode,
    ) -> Vec<u8> {
        let source = make_solid_texture(
            device,
            source_extent.0,
            source_extent.1,
            TextureFormat::Bgra8Unorm,
            source_color,
        );
        let destination = make_solid_texture(
            device,
            64,
            64,
            TextureFormat::Bgra8Unorm,
            destination_prefill_color,
        );
        let compositor =
            VulkanOffscreenCompositor::new(device, TextureFormat::Bgra8Unorm).expect("compositor");
        compositor
            .compose_to_offscreen_texture(
                &destination,
                &source,
                VulkanLayout::SHADER_READ_ONLY_OPTIMAL,
                scaling,
            )
            .expect("compose");

        let readback = VulkanTextureReadback::new(
            device,
            &crate::core::rhi::TextureReadbackDescriptor {
                label: "offscreen-compositor-test-readback",
                format: destination.format(),
                width: destination.width(),
                height: destination.height(),
            },
        )
        .expect("readback");
        let ticket = readback
            .submit(&destination, TextureSourceLayout::ColorAttachment)
            .expect("readback submit");
        readback
            .wait_and_read(ticket, u64::MAX)
            .expect("readback wait")
            .to_vec()
    }

    fn pixel_at(bytes: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
        let offset = ((y * width + x) * 4) as usize;
        [
            bytes[offset],
            bytes[offset + 1],
            bytes[offset + 2],
            bytes[offset + 3],
        ]
    }

    const BGRA_WHITE: [u8; 4] = [255, 255, 255, 255];
    const BGRA_BLACK: [u8; 4] = [0, 0, 0, 255];
    const BGRA_RED: [u8; 4] = [0, 0, 255, 255];
    const BGRA_GREEN: [u8; 4] = [0, 255, 0, 255];

    #[cfg_attr(
        not(feature = "hardware-tests"),
        ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
    )]
    #[test]
    fn fit_composition_letterboxes_with_black_bars() {
        let Some(device) = try_vulkan_device() else {
            return;
        };
        // White 2:1 source into a square destination pre-filled RED: Fit
        // shrinks vertically — white band across the middle, and the bars
        // must be the compositor's own black CLEAR, not the pre-fill.
        let bytes = compose_solid_source_and_read_back(
            &device,
            (128, 64),
            BGRA_WHITE,
            BGRA_RED,
            OffscreenCompositorScalingMode::Fit,
        );
        // Bars: y ∈ [0, 16) and [48, 64). Content: y ∈ (16, 48).
        assert_eq!(pixel_at(&bytes, 64, 32, 4), BGRA_BLACK, "top bar is black");
        assert_eq!(
            pixel_at(&bytes, 64, 32, 60),
            BGRA_BLACK,
            "bottom bar is black"
        );
        assert_eq!(
            pixel_at(&bytes, 64, 32, 32),
            BGRA_WHITE,
            "center is source content"
        );
    }

    #[cfg_attr(
        not(feature = "hardware-tests"),
        ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
    )]
    #[test]
    fn fill_composition_covers_the_destination() {
        let Some(device) = try_vulkan_device() else {
            return;
        };
        let bytes = compose_solid_source_and_read_back(
            &device,
            (128, 64),
            BGRA_RED,
            BGRA_BLACK,
            OffscreenCompositorScalingMode::Fill,
        );
        for (x, y) in [(0, 0), (63, 0), (0, 63), (63, 63), (32, 32)] {
            assert_eq!(
                pixel_at(&bytes, 64, x, y),
                BGRA_RED,
                "({x},{y}) is covered by source content — no bars in Fill"
            );
        }
    }

    #[cfg_attr(
        not(feature = "hardware-tests"),
        ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
    )]
    #[test]
    fn stretch_composition_fills_regardless_of_aspect() {
        let Some(device) = try_vulkan_device() else {
            return;
        };
        let bytes = compose_solid_source_and_read_back(
            &device,
            (128, 32),
            BGRA_GREEN,
            BGRA_BLACK,
            OffscreenCompositorScalingMode::Stretch,
        );
        for (x, y) in [(0, 0), (63, 63), (32, 32)] {
            assert_eq!(
                pixel_at(&bytes, 64, x, y),
                BGRA_GREEN,
                "({x},{y}) is stretched source content"
            );
        }
    }
}
