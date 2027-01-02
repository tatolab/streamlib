// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One encoder node's session on a Vulkan Video encode device: each frame
//! checked out over surface-share, imported onto the device and handed to the
//! GPU there, its access units read back once its encode finishes. The device
//! is the machine's video codec host's, shared by every session it runs on
//! that GPU, or one the node's helper opened for itself.

use std::collections::HashMap;
#[cfg(target_os = "linux")]
use std::os::fd::{FromRawFd as _, IntoRawFd as _, OwnedFd};
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use serde::{Deserialize, Serialize};

use streamlib_consumer_rhi::{
    ConsumerVulkanBuffer, ConsumerVulkanTexture, ConsumerVulkanTimelineSemaphore, H273ColorVui,
    OwnedVulkanVideoCodecDevice, PixelFormat, TextureFormat, VulkanLayout,
};
use streamlib_surface_client::{
    CheckedOutPixelBuffer, CheckedOutPixelBufferMemory, CheckedOutSurface, CheckedOutTexture,
    CheckedOutTextureMemory, SurfaceShareConnection, check_out_surface_on_surface_share,
    connect_to_surface_share, pool_slot_key_of_surface_id,
};
use streamlib_vulkan_video::{
    EncodeSubmission, EncoderUse, FrameNotHandedToTheEncoder, Preset,
    RgbaPixelBufferProducedInAnotherProcess, RgbaPixelBufferVideoEncoder,
    RgbaTextureProducedInAnotherProcess, SimpleEncoder, SimpleEncoderConfig,
    TEXTURE_FORMATS_THE_ENCODER_READS, VideoError, VulkanVideoCodecDevice,
    hand_a_teardown_the_gpu_outlasted_to_the_reaper,
};

use crate::VideoCodecNodeIdentity;
use crate::encode_session_the_gpu_outlasted::EncodeSessionTheGpuOutlasted;
use crate::encoded_video_publication::EncodedFramesCollected;
use crate::frame_size_the_encoder_was_refused::FrameSizeTheEncoderWasRefused;
use crate::image_frame_on_the_video_port::{
    ImageFrameReadByTheEncoder, ImageFrameStatedByItsMessage,
};
use crate::texture_imported_onto_the_encode_device::{
    TextureImportedOntoTheEncodeDevice, TexturesImportedOntoTheEncodeDevice,
};
use crate::video_codec_host_protocol::H273ColorVuiAsItCrosses;
use crate::video_codec_retry_gate::{
    VIDEO_CODEC_RETRY_INTERVAL, VideoCodecRefusal, VideoCodecRetryGate,
};
use crate::video_encoder_settings::{VideoEncodeSessionShape, VideoEncoderSettings};
pub use crate::video_frames_on_the_gpu::VideoFrameEncoded;
use crate::video_frames_on_the_gpu::{
    SurfaceHeldUntilTheGpuLetsGo, VideoFrameOnTheGpu, VideoFramesOnTheGpu,
};

/// Imports kept, one per producer pool slot; a producer's pool is far smaller.
const MOST_SURFACE_IMPORTS_KEPT: usize = 32;

/// One frame to encode: the published surface its pixels are checked out
/// from, and what its descriptor states.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoFrameToEncode {
    pub surface_id: String,
    pub width: u32,
    pub height: u32,
    /// Monotonic nanoseconds, the stamp the media frame carries.
    pub timestamp_ns: i64,
    #[serde(with = "H273ColorVuiAsItCrosses")]
    pub color_vui: H273ColorVui,
    /// The value the frame's write signals on its surface's `produce_done`
    /// timeline once the GPU has done it, which the encoder waits for on its
    /// own device before it reads; 0 for a frame whose write was done before
    /// it was sent.
    #[serde(default)]
    pub produce_done_value: u64,
}

impl VideoFrameToEncode {
    /// The frame an encoder node read off its `video` port.
    pub fn of_the_frame_read(frame: &ImageFrameReadByTheEncoder) -> Self {
        Self::of_the_frame_stated(frame.surface_id(), &frame.stated)
    }

    /// The frame over `surface_id` whose message states `stated`.
    pub fn of_the_frame_stated(surface_id: &str, stated: &ImageFrameStatedByItsMessage) -> Self {
        Self {
            surface_id: surface_id.to_owned(),
            width: stated.width,
            height: stated.height,
            timestamp_ns: stated.timestamp_ns,
            color_vui: stated.color_vui,
            produce_done_value: stated.produce_done_value,
        }
    }

    fn surface_id(&self) -> &str {
        &self.surface_id
    }
}

/// What came of the frame a request sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum VideoFrameEncodeOutcome {
    /// It is on the GPU; its access units come back with this or a later
    /// answer, once its encode has finished.
    Submitted,
    /// Its producer recycled the surface before the check-out, so it was
    /// skipped.
    NotCheckedOut,
    /// No session is minted and no mint may be tried yet, so the frame is
    /// discarded.
    DiscardedWithoutASession,
    /// The frame is a texture of a format the encoder does not read, so every
    /// frame its producer sends would be refused the same way.
    RefusedForItsFormat { refusal: String },
}

/// What the encode session answers a frame or a collection with: what came
/// of the frame sent, if one was, and every frame read back since the last
/// answer, in the order the frames were sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoEncodeAnswer {
    /// `None` answering a collection, and the refusal of a frame that was
    /// not handed to the GPU.
    pub the_frame_sent: Option<Result<VideoFrameEncodeOutcome, String>>,
    pub frames_encoded: Vec<VideoFrameEncoded>,
    /// Why each frame read back without access units was not encoded.
    pub frames_not_encoded: Vec<String>,
    /// How many frames the GPU still holds, those reported not encoded
    /// included: while any is, the node collects when it idles, which lets
    /// go of each the GPU is done with.
    pub frames_in_flight: u32,
}

impl VideoEncodeAnswer {
    /// Every refusal the answer carries.
    pub fn refusals(&self) -> impl Iterator<Item = &str> {
        self.the_frame_sent
            .iter()
            .filter_map(|sent| sent.as_ref().err())
            .chain(&self.frames_not_encoded)
            .map(String::as_str)
    }
}

/// Refused, naming the format and the one the encoder reads, unless a pixel buffer whose format
/// is `format_wire_name` is `rgba32`.
pub fn the_pixel_buffer_format_the_encoder_reads(format_wire_name: &str) -> Result<(), String> {
    match PixelFormat::parse_wire_name(format_wire_name) {
        Ok(PixelFormat::Rgba32) => Ok(()),
        _ => Err(format!(
            "is a {format_wire_name} pixel buffer; the encoder reads only {}",
            PixelFormat::Rgba32.wire_name()
        )),
    }
}

/// The format a texture whose format is `format_wire_name` is read in, refused
/// in words naming it and each format the encoder reads when it is none of them.
pub fn the_texture_format_the_encoder_reads(
    format_wire_name: &str,
) -> Result<TextureFormat, String> {
    TextureFormat::from_wire_name(format_wire_name)
        .filter(|format| TEXTURE_FORMATS_THE_ENCODER_READS.contains(format))
        .ok_or_else(|| {
            let formats_read: Vec<&str> = TEXTURE_FORMATS_THE_ENCODER_READS
                .iter()
                .map(|format| format.wire_name())
                .collect();
            format!(
                "is a {format_wire_name} texture; the encoder reads only {}",
                formats_read.join(", ")
            )
        })
}

/// The encoder session and the extent it was minted for.
struct VideoEncodeSessionMintedFromAFrame {
    encoder: RgbaPixelBufferVideoEncoder,
    minted_width: u32,
    minted_height: u32,
}

/// One node's session on an encode device: the device, its surface-share
/// connection, the surfaces imported onto the device and the session
/// minted from the frames.
pub struct VideoEncodeOnADevice {
    node: VideoCodecNodeIdentity,
    settings: VideoEncoderSettings,
    device: Arc<OwnedVulkanVideoCodecDevice>,
    /// Shared with every source the encoder keeps: surface-share lets go of a
    /// connection's check-outs as it closes.
    surface_share_connection: Arc<SurfaceShareConnection>,
    imported_pixel_buffers: HashMap<String, Arc<ConsumerVulkanBuffer>>,
    imported_textures: TexturesImportedOntoTheEncodeDevice,
    minted_session: Option<VideoEncodeSessionMintedFromAFrame>,
    session_mint_gate: VideoCodecRetryGate,
    frame_size_refused_for_good: FrameSizeTheEncoderWasRefused,
    next_frame_must_be_a_sync_point: bool,
    /// Set when a session is minted and cleared once a frame's outcome
    /// reports it, so a mint whose first frame failed is still reported.
    session_minted_and_not_yet_reported: bool,
    frames_not_checked_out: u64,
    frames_on_the_gpu: VideoFramesOnTheGpu,
}

impl VideoEncodeOnADevice {
    /// Encode on `device`, checking frames out of the surface-share service
    /// at `surface_share_socket_path`.
    pub fn open(
        node: VideoCodecNodeIdentity,
        settings: VideoEncoderSettings,
        device: Arc<OwnedVulkanVideoCodecDevice>,
        surface_share_socket_path: &Path,
    ) -> Result<Self, String> {
        let node_type_name = node.node_type_name;
        let surface_share_connection = connect_to_surface_share(surface_share_socket_path)
            .map_err(|connect_failure| {
            format!(
                "{node_type_name}: the surface-share socket refused a connection: {connect_failure}"
            )
        })?;
        Ok(Self {
            node,
            settings,
            device,
            surface_share_connection: Arc::new(surface_share_connection),
            imported_pixel_buffers: HashMap::new(),
            imported_textures: TexturesImportedOntoTheEncodeDevice::default(),
            minted_session: None,
            session_mint_gate: VideoCodecRetryGate::default(),
            frame_size_refused_for_good: FrameSizeTheEncoderWasRefused::default(),
            next_frame_must_be_a_sync_point: false,
            session_minted_and_not_yet_reported: false,
            frames_not_checked_out: 0,
            frames_on_the_gpu: VideoFramesOnTheGpu::default(),
        })
    }

    /// The name of the device this session encodes on.
    pub fn device_name(&self) -> String {
        self.device.consumer_vulkan_device().name().to_string()
    }

    /// Hand `frame` to the GPU, as a sync point when `as_a_sync_point`, and
    /// answer with what came of it and every earlier frame whose encode has
    /// finished. Nothing here waits for the frame's write or its encode on
    /// the CPU; a texture's surface stays checked out until its encode is
    /// read back.
    pub fn encode(
        &mut self,
        frame: &VideoFrameToEncode,
        as_a_sync_point: bool,
    ) -> VideoEncodeAnswer {
        let the_frame_sent = self.hand_the_frame_to_the_gpu(frame, as_a_sync_point);
        self.read_back_what_finished(EncodedFramesCollected::ThoseFinished);
        self.answer(Some(the_frame_sent))
    }

    /// Answer with the frames `collected` names: those whose encodes have
    /// finished, or every frame on the GPU, each waited for at most the
    /// encoder's bound.
    pub fn collect(&mut self, collected: EncodedFramesCollected) -> VideoEncodeAnswer {
        self.read_back_what_finished(collected);
        self.answer(None)
    }

    fn answer(
        &mut self,
        the_frame_sent: Option<Result<VideoFrameEncodeOutcome, String>>,
    ) -> VideoEncodeAnswer {
        let (frames_encoded, frames_not_encoded) = self.frames_on_the_gpu.take_what_was_read_back();
        VideoEncodeAnswer {
            the_frame_sent,
            frames_encoded,
            frames_not_encoded,
            frames_in_flight: self.frames_on_the_gpu.frames_the_gpu_holds() as u32,
        }
    }

    /// Read back the frames `collected` names, and let go of every frame the
    /// GPU is done with.
    fn read_back_what_finished(&mut self, collected: EncodedFramesCollected) {
        let Some(session) = self.minted_session.as_mut() else {
            return;
        };
        let encoder = session.encoder.encoder_mut();
        let finished = match collected {
            EncodedFramesCollected::EveryFrameInFlight => encoder.wait_for_every_encode_in_flight(),
            EncodedFramesCollected::ThoseFinished => encoder.take_the_finished_encodes(),
        };
        let first_frame_the_gpu_still_holds = encoder.first_frame_the_gpu_still_holds();
        self.frames_on_the_gpu.finished(
            self.node.node_type_name,
            &self.surface_share_connection,
            finished,
            first_frame_the_gpu_still_holds,
        );
        // Read before the encoder lets go: a copy landing in between keeps its
        // surface checked out until the next call, never checked in while the
        // encoder still holds the pixel buffer.
        let a_copy_is_still_on_the_gpu = session
            .encoder
            .the_last_pixel_buffer_copy_is_still_on_the_gpu();
        session
            .encoder
            .let_go_of_the_pixel_buffer_once_its_copy_landed();
        self.frames_on_the_gpu
            .let_go_of_the_pixel_buffers_once_their_copies_landed(
                self.node.node_type_name,
                &self.surface_share_connection,
                a_copy_is_still_on_the_gpu,
            );
    }

    /// Read back every frame on the GPU and refuse, naming `what_waits`,
    /// while the GPU still holds one, as it holds one reported stalled:
    /// what it reads is let go of only once the GPU is done with it.
    fn the_gpu_lets_every_frame_go(&mut self, what_waits: &str) -> Result<(), String> {
        self.read_back_what_finished(EncodedFramesCollected::EveryFrameInFlight);
        let still_held = self.frames_on_the_gpu.still_held_after_they_were_reported();
        if still_held == 0 {
            return Ok(());
        }
        Err(format!(
            "{}: the GPU still holds {still_held} frame(s) reported not encoded, so {what_waits} \
             waits until it lets them go; this frame is not encoded",
            self.node.node_type_name
        ))
    }

    fn hand_the_frame_to_the_gpu(
        &mut self,
        frame: &VideoFrameToEncode,
        as_a_sync_point: bool,
    ) -> Result<VideoFrameEncodeOutcome, String> {
        let node_type_name = self.node.node_type_name;
        self.frame_size_refused_for_good
            .refuse_a_frame_of_the_size_refused(frame.width, frame.height)?;
        if self.minted_session.is_none()
            && !self.session_mint_gate.a_try_may_be_made_at(Instant::now())
        {
            return Ok(VideoFrameEncodeOutcome::DiscardedWithoutASession);
        }
        self.next_frame_must_be_a_sync_point |= as_a_sync_point;
        let checked_out = match check_out_surface_on_surface_share(
            &self.surface_share_connection,
            frame.surface_id(),
        ) {
            Ok(checked_out) => checked_out,
            Err(refusal) => {
                self.frames_not_checked_out += 1;
                if self.frames_not_checked_out.is_power_of_two() {
                    tracing::warn!(
                        frames_not_checked_out = self.frames_not_checked_out,
                        "{node_type_name}: a frame could not be checked out and was skipped: {refusal}"
                    );
                }
                return Ok(VideoFrameEncodeOutcome::NotCheckedOut);
            }
        };
        let handed = match checked_out {
            CheckedOutSurface::PixelBuffer(pixel_buffer) => {
                match the_pixel_buffer_format_the_encoder_reads(&pixel_buffer.format_wire_name) {
                    Ok(()) => Ok(self.hand_the_checked_out_pixel_buffer(frame, pixel_buffer)),
                    Err(refusal) => Err(format!(
                        "{node_type_name}: surface {:?} {refusal}",
                        frame.surface_id()
                    )),
                }
            }
            CheckedOutSurface::Texture(texture) => {
                match the_texture_format_the_encoder_reads(&texture.format_wire_name) {
                    Ok(format) => Ok(self.hand_the_checked_out_texture(frame, texture, format)),
                    Err(refusal) => Err(format!(
                        "{node_type_name}: surface {:?} {refusal}",
                        frame.surface_id()
                    )),
                }
            }
        };
        self.frames_on_the_gpu
            .let_go_of_the_check_out_unless_the_gpu_reads_it(
                node_type_name,
                &self.surface_share_connection,
                frame.surface_id(),
                matches!(handed, Ok(Ok(GpuReadsTheSurface::UntilReadBack))),
            );
        match handed {
            Ok(handed) => handed.map(|_| VideoFrameEncodeOutcome::Submitted),
            Err(refusal) => Ok(VideoFrameEncodeOutcome::RefusedForItsFormat { refusal }),
        }
    }

    /// The frame `submission` names is on the GPU: keep it, holding
    /// `surface_held` until the GPU lets it go.
    fn keep_the_frame_handed(
        &mut self,
        frame: &VideoFrameToEncode,
        submission: EncodeSubmission,
        surface_held: Option<SurfaceHeldUntilTheGpuLetsGo>,
    ) {
        let frame_on_the_gpu = self.frame_on_the_gpu(frame, submission, surface_held);
        self.frames_on_the_gpu.handed(frame_on_the_gpu);
        self.next_frame_must_be_a_sync_point = false;
    }

    fn frame_on_the_gpu(
        &mut self,
        frame: &VideoFrameToEncode,
        submission: EncodeSubmission,
        surface_held: Option<SurfaceHeldUntilTheGpuLetsGo>,
    ) -> VideoFrameOnTheGpu {
        let coded_extent = self
            .minted_session
            .as_ref()
            .map(|minted| minted.encoder.encoder().aligned_extent())
            .unwrap_or((frame.width, frame.height));
        VideoFrameOnTheGpu {
            submission,
            surface_held,
            timestamp_ns: frame.timestamp_ns,
            coded_extent,
            minted_a_session: std::mem::take(&mut self.session_minted_and_not_yet_reported),
        }
    }

    /// Copy a checked-out pixel buffer onto the GPU and hand its encode
    /// over: the copy has landed when this returns, so the check-out is let
    /// go of now, unless the copy stalled: the surface then stays checked
    /// out until the copy lands.
    fn hand_the_checked_out_pixel_buffer(
        &mut self,
        frame: &VideoFrameToEncode,
        checked_out: CheckedOutPixelBuffer,
    ) -> Result<GpuReadsTheSurface, String> {
        let node_type_name = self.node.node_type_name;
        let (width, height, bytes_per_row) = (
            checked_out.width,
            checked_out.height,
            checked_out.bytes_per_row,
        );
        self.import_unless_already_imported(frame.surface_id(), checked_out)?;
        self.mint_unless_a_session_matches(frame, width, height)?;
        let session = self
            .minted_session
            .as_mut()
            .ok_or_else(|| format!("{node_type_name}: no encoder session"))?;
        if self.next_frame_must_be_a_sync_point {
            session.encoder.encoder_mut().force_idr();
        }
        let pixel_buffer = self
            .imported_pixel_buffers
            .get(pool_slot_key_of_surface_id(frame.surface_id()))
            .ok_or_else(|| {
                format!(
                    "{node_type_name}: surface {:?} was not imported",
                    frame.surface_id()
                )
            })?;
        let submitted = session.encoder.submit_rgba_pixel_buffer(
            RgbaPixelBufferProducedInAnotherProcess {
                pixel_buffer: Arc::clone(pixel_buffer),
                bytes_per_row,
                width,
                height,
                check_out: Some(self.surface_share_connection.clone()),
            },
            frame.timestamp_ns,
        );
        let submission = match submitted {
            Ok(submission) => submission,
            Err(encode_failure) => {
                let a_copy_is_still_on_the_gpu = session
                    .encoder
                    .the_last_pixel_buffer_copy_is_still_on_the_gpu();
                return Err(self.frames_on_the_gpu.a_pixel_buffer_not_handed(
                    node_type_name,
                    frame.surface_id(),
                    &encode_failure,
                    a_copy_is_still_on_the_gpu,
                ));
            }
        };
        self.keep_the_frame_handed(frame, submission, None);
        Ok(GpuReadsTheSurface::NoLonger)
    }

    /// Hand the encode of a texture in the layout its last user published
    /// to the GPU: the conversion waits there for the write the frame names,
    /// acquires the texture from the producer's queue family and releases it
    /// back once it has read it. The surface stays checked out, and the
    /// layout it is left in unpublished, until the GPU lets the frame go —
    /// a frame refused after its conversion reached the GPU included.
    fn hand_the_checked_out_texture(
        &mut self,
        frame: &VideoFrameToEncode,
        checked_out: CheckedOutTexture,
        format: TextureFormat,
    ) -> Result<GpuReadsTheSurface, String> {
        let node_type_name = self.node.node_type_name;
        let surface_id = frame.surface_id();
        let (width, height) = (checked_out.width, checked_out.height);
        let published_layout = VulkanLayout(checked_out.current_image_layout);
        self.import_texture_unless_already_imported(surface_id, checked_out, format)?;
        self.mint_unless_a_session_matches(frame, width, height)?;
        let session = self
            .minted_session
            .as_mut()
            .ok_or_else(|| format!("{node_type_name}: no encoder session"))?;
        if self.next_frame_must_be_a_sync_point {
            session.encoder.encoder_mut().force_idr();
        }
        let imported = self.imported_textures.imported_for(node_type_name, frame)?;
        let submitted = session
            .encoder
            .encoder_mut()
            .submit_rgba_texture_produced_in_another_process(
                RgbaTextureProducedInAnotherProcess {
                    texture: Arc::clone(&imported.texture),
                    published_layout,
                    produce_done: imported.produce_done.clone(),
                    produce_done_value: frame.produce_done_value,
                    check_out: Some(self.surface_share_connection.clone()),
                },
                Some(frame.timestamp_ns),
            );
        let surface_held = |layout_left_in: VulkanLayout| SurfaceHeldUntilTheGpuLetsGo {
            surface_id: surface_id.to_owned(),
            layout_to_publish: (layout_left_in != published_layout).then_some(layout_left_in),
        };
        match submitted {
            Ok((submission, layout_left_in)) => {
                self.keep_the_frame_handed(frame, submission, Some(surface_held(layout_left_in)));
                Ok(GpuReadsTheSurface::UntilReadBack)
            }
            Err(FrameNotHandedToTheEncoder {
                why,
                still_read_by_the_gpu: Some(still_read),
            }) => {
                let refused = self.frame_on_the_gpu(
                    frame,
                    still_read.submission,
                    Some(surface_held(still_read.source_left_in)),
                );
                self.frames_on_the_gpu.refused_while_the_gpu_reads_it(
                    node_type_name,
                    refused,
                    &format!("encode failed after its conversion reached the GPU: {why}"),
                );
                Ok(GpuReadsTheSurface::UntilReadBack)
            }
            Err(FrameNotHandedToTheEncoder {
                why,
                still_read_by_the_gpu: None,
            }) => Err(format!("{node_type_name}: encode failed: {why}")),
        }
    }

    fn import_texture_unless_already_imported(
        &mut self,
        surface_id: &str,
        checked_out: CheckedOutTexture,
        format: TextureFormat,
    ) -> Result<(), String> {
        let node_type_name = self.node.node_type_name;
        if self.imported_textures.holds(surface_id) {
            return Ok(());
        }
        if self.imported_textures.count() >= MOST_SURFACE_IMPORTS_KEPT {
            self.imported_textures.let_go_of_every_one();
        }
        let consumer_vulkan_device = self.device.consumer_vulkan_device();
        let produce_done_timeline_handle = checked_out.produce_done_timeline_handle;
        let imported = match checked_out.memory {
            #[cfg(target_os = "linux")]
            CheckedOutTextureMemory::DmaBuf {
                memory_fd,
                drm_format_modifier,
                plane_offsets,
                plane_strides,
            } => {
                let raw_memory_fd = memory_fd.into_raw_fd();
                ConsumerVulkanTexture::import_render_target_dma_buf(
                    consumer_vulkan_device,
                    &[raw_memory_fd],
                    &plane_offsets,
                    &plane_strides,
                    drm_format_modifier,
                    checked_out.width,
                    checked_out.height,
                    format,
                    checked_out.allocation_byte_size,
                )
                .inspect_err(|_| {
                    // SAFETY: Vulkan refused the fd, so it is still ours alone.
                    drop(unsafe { OwnedFd::from_raw_fd(raw_memory_fd) });
                })
            }
            CheckedOutTextureMemory::OpaqueHandle {
                memory_handle,
                vk_memory_type_index,
                ..
            } => ConsumerVulkanTexture::from_opaque_handle(
                consumer_vulkan_device,
                memory_handle,
                checked_out.width,
                checked_out.height,
                format,
                checked_out.vk_image_usage_flags,
                checked_out.allocation_byte_size,
                vk_memory_type_index,
            ),
            #[cfg(target_os = "windows")]
            CheckedOutTextureMemory::D3d11Texture { .. } => {
                return Err(format!(
                    "{node_type_name}: texture {surface_id:?} is a Direct3D 11 texture made for a \
                     window, which the encoder does not read"
                ));
            }
        };
        let imported = imported.map_err(|import_failure| {
            format!(
                "{node_type_name}: texture {surface_id:?} did not import onto the encode device: \
                 {import_failure}"
            )
        })?;
        let produce_done = produce_done_timeline_handle
            .map(|produce_done_fd| {
                ConsumerVulkanTimelineSemaphore::from_imported_opaque_handle(
                    consumer_vulkan_device,
                    produce_done_fd,
                )
                .map_err(|import_failure| {
                    format!(
                        "{node_type_name}: texture {surface_id:?}'s produce_done timeline did not \
                         import onto the encode device: {import_failure}"
                    )
                })
            })
            .transpose()?;
        self.imported_textures.keep(
            surface_id,
            TextureImportedOntoTheEncodeDevice {
                texture: Arc::new(imported),
                produce_done: produce_done.map(Arc::new),
            },
        );
        Ok(())
    }

    fn import_unless_already_imported(
        &mut self,
        surface_id: &str,
        checked_out: CheckedOutPixelBuffer,
    ) -> Result<(), String> {
        let node_type_name = self.node.node_type_name;
        if self
            .imported_pixel_buffers
            .contains_key(pool_slot_key_of_surface_id(surface_id))
        {
            return Ok(());
        }
        if self.imported_pixel_buffers.len() >= MOST_SURFACE_IMPORTS_KEPT {
            self.imported_pixel_buffers.clear();
        }
        let consumer_vulkan_device = self.device.consumer_vulkan_device();
        let plane0_size = checked_out.plane_sizes.first().copied().unwrap_or(0);
        let imported = match checked_out.memory {
            #[cfg(target_os = "linux")]
            CheckedOutPixelBufferMemory::DmaBuf { plane_fds } => {
                let [plane_fd] = <[OwnedFd; 1]>::try_from(plane_fds).map_err(|delivered| {
                    format!(
                        "{node_type_name}: surface {surface_id:?} crossed with {} DMA-BUF planes; an \
                         rgba32 pixel buffer has one",
                        delivered.len()
                    )
                })?;
                let plane_raw_fd = plane_fd.into_raw_fd();
                ConsumerVulkanBuffer::from_dma_buf_fds(
                    consumer_vulkan_device,
                    &[plane_raw_fd],
                    &[plane0_size],
                )
                .map_err(|import_failure| {
                    // SAFETY: Vulkan refused the fd, so it is still ours alone.
                    drop(unsafe { OwnedFd::from_raw_fd(plane_raw_fd) });
                    format!(
                        "{node_type_name}: surface {surface_id:?}'s DMA-BUF did not import onto the \
                             encode device: {import_failure}"
                    )
                })?
            }
            CheckedOutPixelBufferMemory::OpaqueHandle {
                memory_handle,
                vk_memory_type_index,
                ..
            } => ConsumerVulkanBuffer::from_opaque_handle_at_stated_memory_type_index(
                consumer_vulkan_device,
                memory_handle,
                plane0_size,
                vk_memory_type_index,
            )
            .map_err(|import_failure| {
                format!(
                    "{node_type_name}: surface {surface_id:?}'s opaque fd did not import onto the encode \
                     device at memory type {vk_memory_type_index}: {import_failure}"
                )
            })?,
        };
        self.imported_pixel_buffers.insert(
            pool_slot_key_of_surface_id(surface_id).to_owned(),
            Arc::new(imported),
        );
        Ok(())
    }

    fn mint_unless_a_session_matches(
        &mut self,
        frame: &VideoFrameToEncode,
        width: u32,
        height: u32,
    ) -> Result<(), String> {
        let node_type_name = self.node.node_type_name;
        let minted_for_another_extent = |minted: &VideoEncodeSessionMintedFromAFrame| {
            (minted.minted_width, minted.minted_height) != (width, height)
        };
        if self
            .minted_session
            .as_ref()
            .is_some_and(minted_for_another_extent)
        {
            self.the_gpu_lets_every_frame_go("re-minting the encoder session")?;
        }
        if let Some(stale_session) = self
            .minted_session
            .take_if(|minted| minted_for_another_extent(minted))
        {
            tracing::info!(
                minted_width = stale_session.minted_width,
                minted_height = stale_session.minted_height,
                frame_width = width,
                frame_height = height,
                "{node_type_name}: upstream extent changed — re-minting the encoder session"
            );
        }
        if self.minted_session.is_none() {
            let shape = self
                .settings
                .session_shape_for_frame(self.node, width, height);
            match self.mint_session(frame, shape) {
                Ok(minted) => {
                    let mints_refused = self.session_mint_gate.succeeded();
                    if mints_refused > 0 {
                        tracing::info!(
                            mints_refused,
                            "{node_type_name}: a video session freed on the GPU, so the encoder \
                             session was minted"
                        );
                    }
                    self.session_minted_and_not_yet_reported = true;
                    self.minted_session = Some(minted);
                }
                Err(VideoCodecRefusal::ForNow(refusal)) => {
                    let mints_refused = self.session_mint_gate.refused_for_now_at(Instant::now());
                    return Err(format!(
                        "{refusal}; frames are discarded and the mint is tried again every \
                         {VIDEO_CODEC_RETRY_INTERVAL:?} until another video session \
                         on this machine ends ({mints_refused} refused so far)"
                    ));
                }
                Err(VideoCodecRefusal::ForGood(mint_failure)) => {
                    return Err(self.frame_size_refused_for_good.record_the_size_refused(
                        frame.width,
                        frame.height,
                        &mint_failure,
                    ));
                }
            }
        }
        Ok(())
    }

    fn mint_session(
        &self,
        frame: &VideoFrameToEncode,
        shape: VideoEncodeSessionShape,
    ) -> Result<VideoEncodeSessionMintedFromAFrame, VideoCodecRefusal> {
        let node_type_name = self.node.node_type_name;
        let color_vui =
            Some(frame.color_vui).filter(|color_vui| color_vui.is_video_signal_type_block_needed());
        let config = SimpleEncoderConfig {
            width: shape.width,
            height: shape.height,
            fps: shape.frames_per_second,
            codec: self.node.vulkan_video_codec(),
            preset: Preset::BenchmarkCqp18,
            qp: None,
            bitrate_bps: shape.bitrate_bps,
            encoder_use: EncoderUse::LiveStream,
            idr_interval_secs: shape.keyframe_interval_seconds,
            prepend_header_to_idr: Some(true),
            effort_level: self.settings.effort_level,
            color_vui,
        };
        let mint_started = Instant::now();
        let codec_device: Arc<dyn VulkanVideoCodecDevice> = self.device.clone();
        let encoder = SimpleEncoder::new(codec_device, config)
            .map_err(|mint_failure| why_no_session_was_minted(node_type_name, mint_failure))?;
        let (coded_width, coded_height) = encoder.aligned_extent();
        tracing::info!(
            width = shape.width,
            height = shape.height,
            fps = shape.frames_per_second,
            coded_width,
            coded_height,
            session_minted_ms = mint_started.elapsed().as_secs_f64() * 1_000.0,
            "{node_type_name}: session minted from the first frame"
        );
        Ok(VideoEncodeSessionMintedFromAFrame {
            encoder: RgbaPixelBufferVideoEncoder::new(encoder),
            minted_width: shape.width,
            minted_height: shape.height,
        })
    }
}

impl Drop for VideoEncodeOnADevice {
    /// The frames on the GPU are read back, and the GPU waited for at most
    /// the encoder's teardown bound, before the surface-share connection
    /// closes, which lets go of every check-out they hold. A session the GPU
    /// outlasts goes whole to the process's reaper, which lets go of its
    /// check-outs, imports and encoder once the GPU is done with them.
    fn drop(&mut self) {
        let node_type_name = self.node.node_type_name;
        if self.the_gpu_let_go_of_everything_at_teardown() {
            return;
        }
        let Some(minted) = self.minted_session.take() else {
            // A session is let go of only once the GPU holds none of its
            // frames, so nothing says when it is done with these.
            tracing::error!(
                "{node_type_name}: frames are held with no encoder session to say when the GPU \
                 is done with them; the surface-share connection is left open"
            );
            std::mem::forget(Arc::clone(&self.surface_share_connection));
            return;
        };
        tracing::error!(
            "{node_type_name}: the GPU still holds frames as the session tears down; their \
             check-outs are let go of once it is done with them"
        );
        hand_a_teardown_the_gpu_outlasted_to_the_reaper(
            format!("{node_type_name}'s session"),
            Box::new(EncodeSessionTheGpuOutlasted {
                node_type_name,
                encoder: minted.encoder,
                frames_on_the_gpu: std::mem::take(&mut self.frames_on_the_gpu),
                _imported_pixel_buffers: std::mem::take(&mut self.imported_pixel_buffers),
                _imported_textures: std::mem::take(&mut self.imported_textures),
                surface_share_connection: Arc::clone(&self.surface_share_connection),
                _device: Arc::clone(&self.device),
            }),
        );
    }
}

impl VideoEncodeOnADevice {
    /// Whether the GPU let go of every frame and copy, waiting at most the
    /// encoder's teardown bound, each check-out it held let go of.
    fn the_gpu_let_go_of_everything_at_teardown(&mut self) -> bool {
        let node_type_name = self.node.node_type_name;
        if self.the_gpu_lets_every_frame_go("tearing down").is_ok() {
            return true;
        }
        let the_gpu_let_go = self.minted_session.as_mut().is_some_and(|session| {
            let copy_landed = !session
                .encoder
                .the_last_pixel_buffer_copy_is_still_on_the_gpu();
            let encoder = session.encoder.encoder_mut();
            let done = encoder.the_gpu_is_done_with_every_submission();
            let _ = encoder.take_the_finished_encodes();
            done && copy_landed
        });
        if the_gpu_let_go {
            self.frames_on_the_gpu
                .let_go_of_every_surface_the_gpu_is_done_with(
                    node_type_name,
                    &self.surface_share_connection,
                );
        }
        the_gpu_let_go
    }
}

/// Whether the GPU reads a frame's surface in place, so its check-out is
/// held until the GPU lets the frame go.
enum GpuReadsTheSurface {
    UntilReadBack,
    NoLonger,
}

/// What `mint_failure` means for an encoder of `node_type_name`: the GPU's
/// video session limit is waited out, and any other failure is for good.
pub(crate) fn why_no_session_was_minted(
    node_type_name: &str,
    mint_failure: VideoError,
) -> VideoCodecRefusal {
    let refusal =
        format!("{node_type_name}: the encoder session could not be minted: {mint_failure}");
    match mint_failure {
        VideoError::VideoSessionLimitReached { .. } => VideoCodecRefusal::ForNow(refusal),
        _ => VideoCodecRefusal::ForGood(refusal),
    }
}
