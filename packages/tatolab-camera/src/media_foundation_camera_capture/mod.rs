// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Media Foundation capture: Windows decodes each frame into ordinary memory, and a thread this
//! wheel owns uploads it into the node's output texture.

mod attached_cameras;
mod sample_answers;
mod started_media_foundation;
#[cfg(test)]
mod tests;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::thread::JoinHandle;
use std::time::Duration;

use tatolab_module_sdk::{
    ModuleHost, ModuleHostDeviceStoppedServing, ModuleHostEndOfADevicesValue,
    ModuleHostHostMemoryPixels, ModuleHostNodeOutputTextureRequest, ModuleHostOutputPort,
    ModuleHostWhyTheDeviceRefused,
};
use windows::Win32::Media::MediaFoundation::{
    IMF2DBuffer, IMFMediaBuffer, IMFMediaSource, IMFMediaType, IMFSample, IMFSourceReader,
    IMFSourceReaderEx, MF_E_NO_MORE_TYPES, MF_LOW_LATENCY, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE,
    MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE,
    MF_MT_TRANSFER_FUNCTION, MF_MT_VIDEO_NOMINAL_RANGE, MF_MT_VIDEO_PRIMARIES, MF_MT_YUV_MATRIX,
    MF_SOURCE_READER_ALL_STREAMS, MF_SOURCE_READER_ASYNC_CALLBACK,
    MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, MF_SOURCE_READER_FIRST_VIDEO_STREAM,
    MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED, MF_SOURCE_READERF_ENDOFSTREAM,
    MF_SOURCE_READERF_ERROR, MFMediaType_Video, MFNominalRange_0_255,
    MFSampleExtension_DeviceTimestamp, MFVideoFormat_I420, MFVideoFormat_IYUV, MFVideoFormat_MJPG,
    MFVideoFormat_NV12, MFVideoFormat_RGB24, MFVideoFormat_RGB32, MFVideoFormat_UYVY,
    MFVideoFormat_YUY2, MFVideoFormat_YV12, MFVideoInterlace_Progressive,
};
use windows::core::{GUID, Interface};

pub use self::attached_cameras::{
    AttachedCamera, list_attached_cameras, the_attached_camera_named_or_the_first,
};
use self::sample_answers::{SampleAnswer, sample_answers};
use self::started_media_foundation::{
    StartedMediaFoundation, refused_by_windows, why_the_camera_refused,
};
use crate::camera_capture_settings::CameraCaptureSettings;
use crate::camera_frame_publication::{
    CAMERA_LOG_TARGET, CAMERA_SOURCE, CONVERTED_FRAME_POOL_KEY, CONVERTED_FRAME_TEXTURE_FORMAT,
    CONVERTED_FRAME_TEXTURE_USAGE, CameraCaptureRefusal, FramesReportedToTheLog,
};
use crate::camera_image_frame::image_frame_payload_descriptor_of_a_converted_frame;
use crate::capture_timestamp::{
    device_stamp_ns_of_a_media_foundation_sample, resolve_a_monotonic_device_stamp,
};
use crate::captured_frame_color_description::CapturedFrameColorDescription;
use crate::media_foundation_color_description::MediaTypeColorAttributes;
use crate::native_camera_format_choice::{
    NativeCameraFormat, NativeCameraPixelLayout, best_native_format_within,
};
use crate::opaque_rgba_from_captured_bgrx::{
    start_of_the_row_from_the_top, write_a_bgrx_row_as_opaque_rgba,
};
use crate::place_in_the_cameras_sequence::PlaceInTheCamerasSequence;

/// How long one wait for a frame lasts before the capture thread looks at its stop flags again.
const FRAME_WAIT_TIMEOUT: Duration = Duration::from_millis(200);

const FIRST_VIDEO_STREAM: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

/// What the camera was opened in, fixed for the life of the capture.
#[derive(Debug, Clone)]
pub struct NegotiatedMediaFoundationCaptureFormat {
    pub device_id: String,
    pub device_name: String,
    /// What the camera sends, before Windows decodes it.
    pub native_format: NativeCameraFormat,
    pub color: CapturedFrameColorDescription,
}

/// The decoded frames' extent and row layout, which Windows may change as the camera runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DecodedFrameLayout {
    width: u32,
    height: u32,
    /// The distance between rows in a buffer that names none of its own; negative with the bottom
    /// row first.
    default_stride_bytes: i32,
}

/// A camera's media source, shut down as it drops, which gives the camera back.
struct OpenMediaSource(IMFMediaSource);

impl Drop for OpenMediaSource {
    fn drop(&mut self) {
        // SAFETY: a live source. A refusal means it is shut down already.
        let _ = unsafe { self.0.Shutdown() };
    }
}

/// What the capture thread owns: the camera, its reader and the node's output.
struct MediaFoundationCaptureLoop {
    // The reader drops before the source it reads.
    source_reader: IMFSourceReader,
    _media_source: OpenMediaSource,
    arriving_answers: Receiver<SampleAnswer>,
    format: NegotiatedMediaFoundationCaptureFormat,
    decoded_frame_layout: DecodedFrameLayout,
    opaque_rgba_pixels: Vec<u8>,
    module_host: ModuleHost,
    video_output_port: ModuleHostOutputPort,
    settings: CameraCaptureSettings,
    stop_requested: Arc<AtomicBool>,
    end_of_its_value: ModuleHostEndOfADevicesValue,
}

// SAFETY: Media Foundation's sources and readers are free-threaded, and the loop moves whole to the
// one thread that uses them.
unsafe impl Send for MediaFoundationCaptureLoop {}

/// The camera capturing on its own thread, each frame published as an Image frame on the lent
/// output port.
pub struct MediaFoundationCameraCapture {
    format: NegotiatedMediaFoundationCaptureFormat,
    stop_requested: Arc<AtomicBool>,
    /// The opened camera, until [`Self::start`].
    capture_loop_waiting_to_start: Option<MediaFoundationCaptureLoop>,
    capture_thread: Option<JoinHandle<()>>,
}

impl MediaFoundationCameraCapture {
    /// Open `camera` in the best format it offers within the settings, publishing nothing until
    /// [`Self::start`].
    pub fn open(
        module_host: ModuleHost,
        video_output_port_name: &str,
        camera: &AttachedCamera,
        settings: CameraCaptureSettings,
    ) -> Result<Self, CameraCaptureRefusal> {
        let media_foundation = StartedMediaFoundation::reach()?;
        let media_source = OpenMediaSource(camera.open_its_media_source()?);
        let refused = |attempted: &'static str| {
            move |refusal: windows::core::Error| {
                refused_by_windows(attempted, &camera.device_name, &refusal)
            }
        };
        let (source_reader, arriving_answers) =
            read_the_first_video_stream_of(media_foundation, &media_source.0)
                .map_err(refused("read from the camera"))?;
        let offered = native_formats_offered(&source_reader)
            .map_err(refused("list the formats of the camera"))?;
        let native_format =
            best_native_format_within(&offered, settings.max_width, settings.max_height)
                .ok_or_else(|| {
                    CameraCaptureRefusal::new(format!(
                        "the camera '{}' offers no picture within {}x{} that Windows can decode",
                        camera.device_name, settings.max_width, settings.max_height
                    ))
                })?;
        let color = deliver_opaque_pixels_from(media_foundation, &source_reader, &native_format)
            .map_err(refused("set the format of the camera"))?
            .color_description();
        let decoded_frame_layout = decoded_frame_layout_of(&source_reader)
            .map_err(refused("read the format of the camera"))?;
        let video_output_port = module_host
            .open_output_port(video_output_port_name)
            .map_err(|refusal| CameraCaptureRefusal::new(refusal.to_string()))?;
        let end_of_its_value = ModuleHostEndOfADevicesValue::taken_as_it_opens(
            &module_host,
            CAMERA_LOG_TARGET,
            CAMERA_SOURCE,
        );
        let format = NegotiatedMediaFoundationCaptureFormat {
            device_id: camera.device_id.clone(),
            device_name: camera.device_name.clone(),
            native_format,
            color,
        };
        let stop_requested = Arc::new(AtomicBool::new(false));
        Ok(Self {
            format: format.clone(),
            stop_requested: Arc::clone(&stop_requested),
            capture_loop_waiting_to_start: Some(MediaFoundationCaptureLoop {
                source_reader,
                _media_source: media_source,
                arriving_answers,
                format,
                decoded_frame_layout,
                opaque_rgba_pixels: Vec::new(),
                module_host,
                video_output_port,
                settings,
                stop_requested,
                end_of_its_value,
            }),
            capture_thread: None,
        })
    }

    /// Ask for the first frame, which starts the camera, and publish every frame from the capture
    /// thread. A capture already started or stopped stays as it is.
    pub fn start(&mut self) -> Result<(), CameraCaptureRefusal> {
        let Some(capture_loop) = self.capture_loop_waiting_to_start.take() else {
            return Ok(());
        };
        capture_loop.ask_for_a_frame().map_err(|refusal| {
            refused_by_windows("start the camera", &self.format.device_name, &refusal)
        })?;
        let capture_thread = std::thread::Builder::new()
            .name("media-foundation-camera".to_string())
            .spawn(move || capture_loop.run_until_stopped())
            .map_err(|spawn_failure| {
                CameraCaptureRefusal::new(format!(
                    "could not start the capture thread: {spawn_failure}"
                ))
            })?;
        self.capture_thread = Some(capture_thread);
        Ok(())
    }

    /// What the camera was opened in.
    pub fn format(&self) -> &NegotiatedMediaFoundationCaptureFormat {
        &self.format
    }

    /// Stop the camera and join the capture thread. Idempotent.
    pub fn stop(&mut self) {
        self.capture_loop_waiting_to_start = None;
        self.stop_requested.store(true, Ordering::Release);
        if let Some(capture_thread) = self.capture_thread.take() {
            let _ = capture_thread.join();
        }
    }
}

impl Drop for MediaFoundationCameraCapture {
    fn drop(&mut self) {
        self.stop();
    }
}

impl MediaFoundationCaptureLoop {
    fn run_until_stopped(mut self) {
        let mut frames_reported = FramesReportedToTheLog::default();
        let mut place_in_the_cameras_sequence = PlaceInTheCamerasSequence::default();
        while !self.stop_requested.load(Ordering::Acquire) && !self.module_host.stop_requested() {
            let answer = match self.arriving_answers.recv_timeout(FRAME_WAIT_TIMEOUT) {
                Ok(answer) => answer,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => {
                    self.end_the_value_the_camera_ended(None, "its reader is gone");
                    break;
                }
            };
            // The next frame is decoded while this one is published.
            let served = answer
                .status
                .ok()
                .and_then(|()| self.follow_what_the_reader_tells_of(answer.stream_flags))
                .and_then(|()| self.ask_for_a_frame());
            if let Err(refusal) = served {
                self.end_the_value_the_camera_ended(
                    why_the_camera_refused(refusal.code()),
                    &refused_by_windows("read from the camera", &self.format.device_name, &refusal)
                        .words,
                );
                break;
            }
            if has_flag(answer.stream_flags, MF_SOURCE_READERF_ENDOFSTREAM.0) {
                self.end_the_value_the_camera_ended(None, "it sends no more frames");
                break;
            }
            let Some(sample) = answer.sample else {
                continue;
            };
            let device_stamp_ns = device_stamp_ns_of(&sample, answer.arrival_ns);
            let timestamp = resolve_a_monotonic_device_stamp(device_stamp_ns, answer.arrival_ns);
            let place = place_in_the_cameras_sequence
                .of_a_delivered_frame(device_stamp_ns, answer.arrival_ns);
            let module_host = self.module_host.clone();
            let published =
                module_host.write_on_a_device_frame(place, timestamp.timestamp_ns(), || {
                    self.publish_one_frame(&sample, timestamp.timestamp_ns())
                });
            match published {
                Ok(()) => frames_reported.count_a_published_frame(&self.module_host, timestamp),
                Err(refusal) => frames_reported.count_a_refused_frame(&self.module_host, &refusal),
            }
        }
    }

    /// Ask the reader for the camera's next frame, answered on [`Self::arriving_answers`].
    fn ask_for_a_frame(&self) -> windows::core::Result<()> {
        // SAFETY: a reader made with a callback takes no slot to answer in.
        unsafe {
            self.source_reader
                .ReadSample(FIRST_VIDEO_STREAM, 0, None, None, None, None)
        }
    }

    fn follow_what_the_reader_tells_of(&mut self, stream_flags: u32) -> windows::core::Result<()> {
        if has_flag(stream_flags, MF_SOURCE_READERF_ERROR.0) {
            return Err(windows::Win32::Foundation::E_FAIL.into());
        }
        if has_flag(stream_flags, MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0) {
            self.decoded_frame_layout = decoded_frame_layout_of(&self.source_reader)?;
        }
        Ok(())
    }

    /// The camera ended its stream for `why`, a camera gone when nothing names why: end the value,
    /// and the runtime opens the camera again.
    fn end_the_value_the_camera_ended(
        &self,
        why: Option<ModuleHostWhyTheDeviceRefused>,
        words: &str,
    ) {
        self.end_of_its_value.ended_by_its_device(
            CAMERA_SOURCE,
            &ModuleHostDeviceStoppedServing {
                why: why.unwrap_or(ModuleHostWhyTheDeviceRefused::Missing),
                words: format!("the stream of '{}' ended: {words}", self.format.device_name),
            },
        );
    }

    fn publish_one_frame(
        &mut self,
        sample: &IMFSample,
        capture_instant_ns: i64,
    ) -> Result<(), String> {
        let DecodedFrameLayout { width, height, .. } = self.decoded_frame_layout;
        copy_as_opaque_rgba(
            sample,
            self.decoded_frame_layout,
            &mut self.opaque_rgba_pixels,
        )?;
        let output_texture = self
            .module_host
            .acquire_texture_from_node_output_pool(&ModuleHostNodeOutputTextureRequest {
                pool_key: CONVERTED_FRAME_POOL_KEY,
                rotation_depth: self.settings.output_pool_rotation_depth,
                width,
                height,
                texture_format: CONVERTED_FRAME_TEXTURE_FORMAT,
                usage: &CONVERTED_FRAME_TEXTURE_USAGE,
            })
            .map_err(|refusal| refusal.to_string())?;
        self.module_host
            .write_surface_from_host_memory(
                &output_texture,
                &ModuleHostHostMemoryPixels {
                    pixels: &self.opaque_rgba_pixels,
                    pixel_format: "rgba32",
                    width,
                    height,
                    row_stride_bytes: u64::from(width) * 4,
                },
            )
            .map_err(|refusal| refusal.to_string())?;
        let image_frame = image_frame_payload_descriptor_of_a_converted_frame(
            &output_texture,
            width,
            height,
            &self.format.color,
            self.settings.input_color_space,
        )?;
        let timestamp_ns = self
            .module_host
            .project_time_ns_of_a_machine_instant(capture_instant_ns);
        self.video_output_port
            .write_described(&[], Some(timestamp_ns), true, &image_frame)
            .map_err(|refusal| refusal.to_string())
    }
}

fn has_flag(stream_flags: u32, flag: i32) -> bool {
    stream_flags & flag as u32 != 0
}

/// A reader over the first video stream of `media_source`, and where its answers arrive.
fn read_the_first_video_stream_of(
    media_foundation: &StartedMediaFoundation,
    media_source: &IMFMediaSource,
) -> windows::core::Result<(IMFSourceReader, Receiver<SampleAnswer>)> {
    let (callback, arriving_answers) = sample_answers();
    let attributes = media_foundation.create_attributes(3)?;
    // SAFETY: live interfaces and constants throughout.
    unsafe {
        attributes.SetUnknown(&MF_SOURCE_READER_ASYNC_CALLBACK, &callback)?;
        attributes.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
        attributes.SetUINT32(&MF_LOW_LATENCY, 1)?;
        let source_reader = media_foundation.create_source_reader(media_source, &attributes)?;
        source_reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
        source_reader.SetStreamSelection(FIRST_VIDEO_STREAM, true)?;
        Ok((source_reader, arriving_answers))
    }
}

/// Every format the camera offers in a pixel layout Windows decodes without a codec of its own.
fn native_formats_offered(
    source_reader: &IMFSourceReader,
) -> windows::core::Result<Vec<NativeCameraFormat>> {
    let mut offered = Vec::new();
    for native_media_type_index in 0.. {
        // SAFETY: a live reader.
        let media_type = match unsafe {
            source_reader.GetNativeMediaType(FIRST_VIDEO_STREAM, native_media_type_index)
        } {
            Ok(media_type) => media_type,
            Err(end_of_the_list) if end_of_the_list.code() == MF_E_NO_MORE_TYPES => break,
            Err(refusal) => return Err(refusal),
        };
        // SAFETY: a live media type and constants.
        let (subtype, frame_size, frame_rate) = unsafe {
            (
                media_type.GetGUID(&MF_MT_SUBTYPE),
                media_type.GetUINT64(&MF_MT_FRAME_SIZE),
                media_type.GetUINT64(&MF_MT_FRAME_RATE),
            )
        };
        let (Some(pixel_layout), Ok(frame_size)) =
            (subtype.ok().and_then(pixel_layout_of), frame_size)
        else {
            continue;
        };
        let (width, height) = halves_of(frame_size);
        offered.push(NativeCameraFormat {
            native_media_type_index,
            pixel_layout,
            width,
            height,
            frame_rate: frame_rate.map(halves_of).unwrap_or_default(),
        });
    }
    Ok(offered)
}

fn pixel_layout_of(subtype: GUID) -> Option<NativeCameraPixelLayout> {
    [
        (MFVideoFormat_NV12, NativeCameraPixelLayout::Nv12),
        (MFVideoFormat_YUY2, NativeCameraPixelLayout::Yuy2),
        (MFVideoFormat_UYVY, NativeCameraPixelLayout::Uyvy),
        (MFVideoFormat_I420, NativeCameraPixelLayout::I420),
        (MFVideoFormat_IYUV, NativeCameraPixelLayout::I420),
        (MFVideoFormat_YV12, NativeCameraPixelLayout::Yv12),
        (MFVideoFormat_RGB24, NativeCameraPixelLayout::Rgb24),
        (MFVideoFormat_RGB32, NativeCameraPixelLayout::Rgb32),
        (MFVideoFormat_MJPG, NativeCameraPixelLayout::Mjpeg),
    ]
    .into_iter()
    .find_map(|(named, pixel_layout)| (named == subtype).then_some(pixel_layout))
}

/// The two 32-bit values Media Foundation packs into one attribute, the high one first.
fn halves_of(packed: u64) -> (u32, u32) {
    ((packed >> 32) as u32, packed as u32)
}

fn packed_of((high, low): (u32, u32)) -> u64 {
    u64::from(high) << 32 | u64::from(low)
}

/// Capture in `native_format` and have Windows decode each frame to full-range RGB32, the top row
/// first; the color the camera says it captures in.
fn deliver_opaque_pixels_from(
    media_foundation: &StartedMediaFoundation,
    source_reader: &IMFSourceReader,
    native_format: &NativeCameraFormat,
) -> windows::core::Result<MediaTypeColorAttributes> {
    // SAFETY: live interfaces and constants throughout.
    unsafe {
        let native_media_type = source_reader
            .GetNativeMediaType(FIRST_VIDEO_STREAM, native_format.native_media_type_index)?;
        source_reader
            .cast::<IMFSourceReaderEx>()?
            .SetNativeMediaType(FIRST_VIDEO_STREAM, &native_media_type)?;
        let decoded = media_foundation.create_media_type()?;
        decoded.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        decoded.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
        decoded.SetUINT64(
            &MF_MT_FRAME_SIZE,
            packed_of((native_format.width, native_format.height)),
        )?;
        decoded.SetUINT32(&MF_MT_DEFAULT_STRIDE, native_format.width * 4)?;
        decoded.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        decoded.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_0_255.0 as u32)?;
        if native_format.frames_per_second().is_some() {
            // A rate of its own would have Windows repeat or drop frames.
            decoded.SetUINT64(&MF_MT_FRAME_RATE, packed_of(native_format.frame_rate))?;
        }
        source_reader.SetCurrentMediaType(FIRST_VIDEO_STREAM, None, &decoded)?;
        Ok(MediaTypeColorAttributes {
            video_primaries: native_media_type.GetUINT32(&MF_MT_VIDEO_PRIMARIES).ok(),
            transfer_function: native_media_type.GetUINT32(&MF_MT_TRANSFER_FUNCTION).ok(),
            yuv_matrix: native_media_type.GetUINT32(&MF_MT_YUV_MATRIX).ok(),
            nominal_range: native_media_type.GetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE).ok(),
        })
    }
}

fn decoded_frame_layout_of(
    source_reader: &IMFSourceReader,
) -> windows::core::Result<DecodedFrameLayout> {
    // SAFETY: a live reader, media type and constants.
    unsafe {
        let decoded: IMFMediaType = source_reader.GetCurrentMediaType(FIRST_VIDEO_STREAM)?;
        let (width, height) = halves_of(decoded.GetUINT64(&MF_MT_FRAME_SIZE)?);
        Ok(DecodedFrameLayout {
            width,
            height,
            default_stride_bytes: decoded
                .GetUINT32(&MF_MT_DEFAULT_STRIDE)
                .map(|stride_bytes| stride_bytes as i32)
                // RGB in a buffer that names no stride has its bottom row first.
                .unwrap_or(-((width * 4) as i32)),
        })
    }
}

/// When the camera captured `sample`, on the monotonic clock.
fn device_stamp_ns_of(sample: &IMFSample, arrival_ns: i64) -> Option<i64> {
    // SAFETY: a live sample and a constant.
    let (device_timestamp, sample_time) = unsafe {
        (
            sample.GetUINT64(&MFSampleExtension_DeviceTimestamp).ok(),
            sample.GetSampleTime().ok(),
        )
    };
    device_stamp_ns_of_a_media_foundation_sample(device_timestamp, sample_time, arrival_ns)
}

/// Fill `opaque_rgba_pixels` with the frame `sample` holds, the top row first and no space between
/// rows.
fn copy_as_opaque_rgba(
    sample: &IMFSample,
    layout: DecodedFrameLayout,
    opaque_rgba_pixels: &mut Vec<u8>,
) -> Result<(), String> {
    let refused = |refusal: windows::core::Error| format!("a frame could not be read: {refusal}");
    // SAFETY: a live sample.
    let buffer = unsafe {
        if sample.GetBufferCount().map_err(refused)? == 1 {
            sample.GetBufferByIndex(0)
        } else {
            sample.ConvertToContiguousBuffer()
        }
    }
    .map_err(refused)?;
    let row_bytes = layout.width as usize * 4;
    opaque_rgba_pixels.resize(row_bytes * layout.height as usize, 0);
    let rows = opaque_rgba_pixels.chunks_exact_mut(row_bytes.max(1));
    match buffer.cast::<IMF2DBuffer>() {
        Ok(rows_with_their_own_stride) => {
            copy_rows_of_a_2d_buffer(&rows_with_their_own_stride, row_bytes, rows).map_err(refused)
        }
        Err(_) => copy_rows_of_a_flat_buffer(&buffer, layout, row_bytes, rows),
    }
}

fn copy_rows_of_a_2d_buffer<'rows>(
    buffer: &IMF2DBuffer,
    row_bytes: usize,
    rows: impl Iterator<Item = &'rows mut [u8]>,
) -> windows::core::Result<()> {
    let mut top_row = std::ptr::null_mut();
    let mut stride_bytes = 0;
    // SAFETY: the slots outlive the call, and an unlock follows every lock.
    unsafe { buffer.Lock2D(&mut top_row, &mut stride_bytes) }?;
    for (row, rgba_row) in rows.enumerate() {
        // SAFETY: a locked frame has a row of `row_bytes` at every stride from its top one.
        let bgrx_row = unsafe {
            std::slice::from_raw_parts(
                top_row.offset(row as isize * stride_bytes as isize),
                row_bytes,
            )
        };
        write_a_bgrx_row_as_opaque_rgba(bgrx_row, rgba_row);
    }
    // SAFETY: locked above, and no row is read again.
    unsafe { buffer.Unlock2D() }
}

fn copy_rows_of_a_flat_buffer<'rows>(
    buffer: &IMFMediaBuffer,
    layout: DecodedFrameLayout,
    row_bytes: usize,
    rows: impl Iterator<Item = &'rows mut [u8]>,
) -> Result<(), String> {
    let refused = |refusal: windows::core::Error| format!("a frame could not be read: {refusal}");
    let mut first_byte = std::ptr::null_mut();
    let mut byte_count = 0;
    // SAFETY: the slots outlive the call, and an unlock follows every lock.
    unsafe { buffer.Lock(&mut first_byte, None, Some(&mut byte_count)) }.map_err(refused)?;
    // SAFETY: Windows locked `byte_count` bytes, read before the unlock alone.
    let bytes = unsafe { std::slice::from_raw_parts(first_byte, byte_count as usize) };
    let copied = (0..layout.height)
        .zip(rows)
        .try_for_each(|(row, rgba_row)| {
            let bgrx_row =
                start_of_the_row_from_the_top(row, layout.height, layout.default_stride_bytes)
                    .and_then(|start| bytes.get(start..start.checked_add(row_bytes)?))
                    .ok_or_else(|| {
                        format!(
                            "a frame of {byte_count} bytes is too short for {}x{} pixels",
                            layout.width, layout.height
                        )
                    })?;
            write_a_bgrx_row_as_opaque_rgba(bgrx_row, rgba_row);
            Ok(())
        });
    // SAFETY: locked above, and no byte is read again.
    unsafe { buffer.Unlock() }.map_err(refused)?;
    copied
}
