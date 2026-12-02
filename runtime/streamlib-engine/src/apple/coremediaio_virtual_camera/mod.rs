// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The virtual camera's macOS door: the sink stream of Tato Studio Camera, the
//! CoreMediaIO Camera Extension the runtime helper carries, fed YUY2 frames.
//!
//! The extension is one device with a source stream every application sees
//! and a sink stream this side enqueues sample buffers on; it shows the newest
//! sink frame scaled to the format the application chose. The device exists
//! only once the person has allowed the extension in System Settings.

use std::ffi::c_void;
use std::ptr::NonNull;
use std::time::{Duration, Instant};

use crate::core::error::{DeviceRefusal, WhyTheDeviceRefused};
use objc2_core_foundation::{CFDictionary, CFRetained, CFString, CFType};
use objc2_core_media::{
    CMClock, CMSampleBuffer, CMSampleTimingInfo, CMSimpleQueue, CMTime, CMVideoFormatDescription,
    CMVideoFormatDescriptionCreateForImageBuffer, kCMTimeInvalid,
};
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferCreate, CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow,
    CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
    kCVPixelBufferIOSurfacePropertiesKey, kCVPixelFormatType_422YpCbCr8_yuvs, kCVReturnSuccess,
};

/// The device UID Tato Studio Camera registers, `tatoStudioCameraDeviceUUID`
/// in `runtime/tatolab-camera-extension/main.swift`.
pub(crate) const TATO_STUDIO_CAMERA_DEVICE_UID: &str = "5A1C3E0B-7D2F-4B8E-9C61-3F0A2B7E4D19";

/// The camera's name in every picker.
pub const TATO_STUDIO_CAMERA_NAME: &str = "Tato Studio Camera";

/// Where the person allows the extension, as macOS names the pane.
pub(crate) const WHERE_THE_CAMERA_IS_ALLOWED: &str =
    "System Settings › General › Login Items & Extensions › Camera Extensions";

const YUYV_BYTES_PER_PIXEL: usize = 2;

/// How long a liveness answer stands before the device is looked for again.
const LIVENESS_CHECK_INTERVAL: Duration = Duration::from_secs(1);

type CmioObjectId = u32;
type OsStatus = i32;

const fn four_character_code(code: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*code)
}

const K_CMIO_OBJECT_SYSTEM_OBJECT: CmioObjectId = 1;
const K_CMIO_HARDWARE_PROPERTY_DEVICES: u32 = four_character_code(b"dev#");
/// The run loop CoreMediaIO delivers its notifications on; set to null, it
/// delivers them on a thread of its own.
const K_CMIO_HARDWARE_PROPERTY_RUN_LOOP: u32 = four_character_code(b"rnlp");
const K_CMIO_OBJECT_PROPERTY_SCOPE_GLOBAL: u32 = four_character_code(b"glob");
const K_CMIO_OBJECT_PROPERTY_ELEMENT_MAIN: u32 = 0;
const K_CMIO_DEVICE_PROPERTY_DEVICE_UID: u32 = four_character_code(b"uid ");
const K_CMIO_DEVICE_PROPERTY_STREAMS: u32 = four_character_code(b"stm#");
const K_CMIO_STREAM_PROPERTY_DIRECTION: u32 = four_character_code(b"sdir");
/// The direction of a stream applications send frames out to: the extension's
/// sink. CoreMediaIO counts direction from the application's side, so the
/// camera's source stream, which applications take frames in from, is 1.
const CMIO_STREAM_DIRECTION_OUTPUT: u32 = 0;

#[repr(C)]
struct CmioObjectPropertyAddress {
    selector: u32,
    scope: u32,
    element: u32,
}

impl CmioObjectPropertyAddress {
    const fn global(selector: u32) -> Self {
        Self {
            selector,
            scope: K_CMIO_OBJECT_PROPERTY_SCOPE_GLOBAL,
            element: K_CMIO_OBJECT_PROPERTY_ELEMENT_MAIN,
        }
    }
}

type CmioDeviceStreamQueueAlteredProc =
    Option<unsafe extern "C" fn(stream: CmioObjectId, token: *mut c_void, refcon: *mut c_void)>;

#[link(name = "CoreMediaIO", kind = "framework")]
unsafe extern "C" {
    fn CMIOObjectGetPropertyDataSize(
        object: CmioObjectId,
        address: *const CmioObjectPropertyAddress,
        qualifier_data_size: u32,
        qualifier_data: *const c_void,
        data_size: *mut u32,
    ) -> OsStatus;

    fn CMIOObjectSetPropertyData(
        object: CmioObjectId,
        address: *const CmioObjectPropertyAddress,
        qualifier_data_size: u32,
        qualifier_data: *const c_void,
        data_size: u32,
        data: *const c_void,
    ) -> OsStatus;

    fn CMIOObjectGetPropertyData(
        object: CmioObjectId,
        address: *const CmioObjectPropertyAddress,
        qualifier_data_size: u32,
        qualifier_data: *const c_void,
        data_size: u32,
        data_used: *mut u32,
        data: *mut c_void,
    ) -> OsStatus;

    fn CMIOStreamCopyBufferQueue(
        stream: CmioObjectId,
        queue_altered_proc: CmioDeviceStreamQueueAlteredProc,
        queue_altered_refcon: *mut c_void,
        queue: *mut *mut CMSimpleQueue,
    ) -> OsStatus;

    fn CMIODeviceStartStream(device: CmioObjectId, stream: CmioObjectId) -> OsStatus;

    fn CMIODeviceStopStream(device: CmioObjectId, stream: CmioObjectId) -> OsStatus;
}

/// Why the door would not open, or a frame could not be handed over.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CoreMediaIoCameraRefusal {
    /// The camera's device is absent; `what_to_do` is what its state asks of
    /// the person, as [`what_the_person_does_while_the_camera_is_not_running`]
    /// words it.
    ///
    /// [`what_the_person_does_while_the_camera_is_not_running`]:
    ///     crate::apple::camera_extension_activation::what_the_person_does_while_the_camera_is_not_running
    #[error("{TATO_STUDIO_CAMERA_NAME} is not running. {what_to_do}")]
    CameraNotRunning { what_to_do: String },
    /// The camera's device is there but offers no stream to feed, which only
    /// a damaged install leaves it in.
    #[error(
        "{TATO_STUDIO_CAMERA_NAME} is running but offers no stream to show. Reinstall Tato \
         Studio and open it again"
    )]
    CameraWithoutItsSinkStream,
    /// The extension refused to start the sink: another stream feeds the
    /// camera, and only one does at a time.
    #[error(
        "{TATO_STUDIO_CAMERA_NAME} is already showing another stream. Stop that stream, then \
         play again"
    )]
    CameraFedByAnotherStream,
    /// A CoreMediaIO, CoreVideo or CoreMedia call failed.
    #[error("{TATO_STUDIO_CAMERA_NAME}: {call} failed with {status}")]
    CallFailed { call: &'static str, status: i32 },
    /// The frame handed over is not the offered extent's YUY2 picture.
    #[error("{TATO_STUDIO_CAMERA_NAME}: {0}")]
    FrameRefused(String),
}

impl From<CoreMediaIoCameraRefusal> for crate::core::Error {
    /// The camera absent or fed by another stream is the device's refusal, missing or busy;
    /// a damaged install, a failed call and a refused frame stay the camera's own.
    fn from(refusal: CoreMediaIoCameraRefusal) -> Self {
        let words = refusal.to_string();
        match refusal {
            CoreMediaIoCameraRefusal::CameraNotRunning { .. } => {
                DeviceRefusal::new(WhyTheDeviceRefused::Missing, words).into()
            }
            CoreMediaIoCameraRefusal::CameraFedByAnotherStream => {
                DeviceRefusal::new(WhyTheDeviceRefused::Busy, words).into()
            }
            CoreMediaIoCameraRefusal::CameraWithoutItsSinkStream
            | CoreMediaIoCameraRefusal::CallFailed { .. }
            | CoreMediaIoCameraRefusal::FrameRefused(_) => Self::Runtime(words),
        }
    }
}

type Result<T> = std::result::Result<T, CoreMediaIoCameraRefusal>;

fn checked(call: &'static str, status: OsStatus) -> Result<()> {
    if status == 0 {
        Ok(())
    } else {
        Err(CoreMediaIoCameraRefusal::CallFailed { call, status })
    }
}

/// What became of one frame handed to the camera.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoreMediaIoCameraFramePresentation {
    /// The frame is on the extension's sink queue.
    Published,
    /// The extension has not taken the last frame yet, so this one was dropped.
    EveryBufferIsHeldByTheExtension,
}

/// Let CoreMediaIO update this process's device list on a thread of its own.
///
/// A process learns of a device that appears after its first look only from
/// CoreMediaIO's notifications, which go to the main thread's run loop unless
/// told otherwise; the runtime and its helpers never run that loop, so without
/// this a camera turned on after they started stays absent until they restart.
fn deliver_device_changes_on_their_own_thread() {
    static DELIVERED_ON_THEIR_OWN_THREAD: std::sync::Once = std::sync::Once::new();
    DELIVERED_ON_THEIR_OWN_THREAD.call_once(|| {
        let address = CmioObjectPropertyAddress::global(K_CMIO_HARDWARE_PROPERTY_RUN_LOOP);
        let no_run_loop: *const c_void = std::ptr::null();
        // SAFETY: the data is one CFRunLoopRef, null, live for the call.
        let status = unsafe {
            CMIOObjectSetPropertyData(
                K_CMIO_OBJECT_SYSTEM_OBJECT,
                &address,
                0,
                std::ptr::null(),
                size_of::<*const c_void>() as u32,
                (&raw const no_run_loop).cast(),
            )
        };
        if status != 0 {
            tracing::warn!(
                status,
                "CoreMediaIO keeps its device changes for a run loop this process never runs, so \
                 a camera turned on later is seen only after a restart"
            );
        }
    });
}

/// The ids of every object `property` of `object` lists.
fn object_ids_of(object: CmioObjectId, property: u32) -> Result<Vec<CmioObjectId>> {
    deliver_device_changes_on_their_own_thread();
    let address = CmioObjectPropertyAddress::global(property);
    let mut data_size = 0u32;
    // SAFETY: the address and the size slot are live locals.
    checked("CMIOObjectGetPropertyDataSize", unsafe {
        CMIOObjectGetPropertyDataSize(object, &address, 0, std::ptr::null(), &mut data_size)
    })?;
    let mut object_ids = vec![0 as CmioObjectId; data_size as usize / size_of::<CmioObjectId>()];
    let mut data_used = 0u32;
    // SAFETY: `object_ids` holds `data_size` bytes.
    checked("CMIOObjectGetPropertyData", unsafe {
        CMIOObjectGetPropertyData(
            object,
            &address,
            0,
            std::ptr::null(),
            data_size,
            &mut data_used,
            object_ids.as_mut_ptr().cast(),
        )
    })?;
    object_ids.truncate(data_used as usize / size_of::<CmioObjectId>());
    Ok(object_ids)
}

fn device_uid_of(device: CmioObjectId) -> Option<String> {
    let address = CmioObjectPropertyAddress::global(K_CMIO_DEVICE_PROPERTY_DEVICE_UID);
    let mut uid: *const CFString = std::ptr::null();
    let mut data_used = 0u32;
    // SAFETY: the slot holds one CFStringRef, which the call returns retained.
    let status = unsafe {
        CMIOObjectGetPropertyData(
            device,
            &address,
            0,
            std::ptr::null(),
            size_of::<*const CFString>() as u32,
            &mut data_used,
            (&raw mut uid).cast(),
        )
    };
    if status != 0 {
        return None;
    }
    // SAFETY: a non-null result is a +1 CFString this side now owns.
    let uid = unsafe { CFRetained::from_raw(NonNull::new(uid.cast_mut())?) };
    Some(uid.to_string())
}

fn stream_direction_of(stream: CmioObjectId) -> Option<u32> {
    let address = CmioObjectPropertyAddress::global(K_CMIO_STREAM_PROPERTY_DIRECTION);
    let mut direction = 0u32;
    let mut data_used = 0u32;
    // SAFETY: the slot holds one UInt32.
    let status = unsafe {
        CMIOObjectGetPropertyData(
            stream,
            &address,
            0,
            std::ptr::null(),
            size_of::<u32>() as u32,
            &mut data_used,
            (&raw mut direction).cast(),
        )
    };
    (status == 0).then_some(direction)
}

/// Whether Tato Studio Camera's device is there, which it is only while the
/// extension runs.
pub(crate) fn tato_studio_camera_device_is_there() -> Result<bool> {
    Ok(object_ids_of(
        K_CMIO_OBJECT_SYSTEM_OBJECT,
        K_CMIO_HARDWARE_PROPERTY_DEVICES,
    )?
    .into_iter()
    .any(|device| device_uid_of(device).as_deref() == Some(TATO_STUDIO_CAMERA_DEVICE_UID)))
}

/// Tato Studio Camera's device and its sink stream, or `None` while the
/// extension is not running; refused with
/// [`CoreMediaIoCameraRefusal::CameraWithoutItsSinkStream`] when the device is
/// there but offers no stream to feed.
fn tato_studio_camera_sink_stream() -> Result<Option<(CmioObjectId, CmioObjectId)>> {
    let Some(device) = object_ids_of(
        K_CMIO_OBJECT_SYSTEM_OBJECT,
        K_CMIO_HARDWARE_PROPERTY_DEVICES,
    )?
    .into_iter()
    .find(|&device| device_uid_of(device).as_deref() == Some(TATO_STUDIO_CAMERA_DEVICE_UID)) else {
        return Ok(None);
    };
    let sink_stream = object_ids_of(device, K_CMIO_DEVICE_PROPERTY_STREAMS)?
        .into_iter()
        .find(|&stream| stream_direction_of(stream) == Some(CMIO_STREAM_DIRECTION_OUTPUT))
        .ok_or(CoreMediaIoCameraRefusal::CameraWithoutItsSinkStream)?;
    Ok(Some((device, sink_stream)))
}

/// CoreMediaIO hands a sink queue only to a client that names a callback for
/// its changes; the sink learns a full queue from the queue itself, so this
/// one does nothing.
unsafe extern "C" fn sink_queue_altered(
    _stream: CmioObjectId,
    _token: *mut c_void,
    _refcon: *mut c_void,
) {
}

/// One node's feed into Tato Studio Camera's sink stream, stopped when it drops.
#[derive(Debug)]
pub struct CoreMediaIoCameraSink {
    device: CmioObjectId,
    sink_stream: CmioObjectId,
    sink_queue: CFRetained<CMSimpleQueue>,
    offered_extent: Option<(u32, u32)>,
    frame_duration: CMTime,
    /// When the device was last looked for, and why it was gone if it was.
    last_liveness_check: Option<(Instant, Option<String>)>,
}

// SAFETY: the queue is a CoreFoundation object CoreMedia lets any thread
// enqueue on; the ids are plain integers.
unsafe impl Send for CoreMediaIoCameraSink {}

impl CoreMediaIoCameraSink {
    /// Start feeding the camera's sink stream; refused with
    /// [`CoreMediaIoCameraRefusal::CameraNotRunning`] while the extension is
    /// not running.
    pub fn open() -> Result<Self> {
        let (device, sink_stream) = tato_studio_camera_sink_stream()?.ok_or_else(|| {
            CoreMediaIoCameraRefusal::CameraNotRunning {
                what_to_do: crate::apple::camera_extension_activation::what_the_person_does_while_the_camera_is_not_running(),
            }
        })?;
        let mut sink_queue: *mut CMSimpleQueue = std::ptr::null_mut();
        // SAFETY: the out slot is a live local; the callback lives for the process.
        checked("CMIOStreamCopyBufferQueue", unsafe {
            CMIOStreamCopyBufferQueue(
                sink_stream,
                Some(sink_queue_altered),
                std::ptr::null_mut(),
                &mut sink_queue,
            )
        })?;
        // SAFETY: a successful copy returns a +1 queue this side now owns.
        let sink_queue = unsafe {
            CFRetained::from_raw(NonNull::new(sink_queue).ok_or(
                CoreMediaIoCameraRefusal::CallFailed {
                    call: "CMIOStreamCopyBufferQueue",
                    status: 0,
                },
            )?)
        };
        // SAFETY: both ids name the device and stream found above. The
        // extension refuses a start only while another client owns its sink.
        let start_status = unsafe { CMIODeviceStartStream(device, sink_stream) };
        if start_status != 0 {
            tracing::warn!(
                start_status,
                "CMIODeviceStartStream refused the sink stream"
            );
            return Err(CoreMediaIoCameraRefusal::CameraFedByAnotherStream);
        }
        Ok(Self {
            device,
            sink_stream,
            sink_queue,
            offered_extent: None,
            // SAFETY: plain arithmetic constructor.
            frame_duration: unsafe { CMTime::new(1, 30) },
            last_liveness_check: None,
        })
    }

    /// Take frames of one even-width extent at `frames_per_second` or 30; the
    /// extension scales each to whatever format the watching application chose.
    pub fn offer_extent(
        &mut self,
        width: u32,
        height: u32,
        frames_per_second: Option<u32>,
    ) -> Result<()> {
        if width == 0 || height == 0 || !width.is_multiple_of(2) {
            return Err(CoreMediaIoCameraRefusal::FrameRefused(format!(
                "a {width}x{height} extent cannot be a YUY2 picture: the width must be even and \
                 both dimensions non-zero"
            )));
        }
        self.offered_extent = Some((width, height));
        let frames_per_second = frames_per_second.filter(|&rate| rate > 0).unwrap_or(30);
        // SAFETY: plain arithmetic constructor.
        self.frame_duration = unsafe { CMTime::new(1, frames_per_second as i32) };
        Ok(())
    }

    /// Copy one YUY2 picture of the offered extent, `height` rows
    /// `stride_bytes` apart, into a new IOSurface-backed pixel buffer and
    /// enqueue it on the sink stream, stamped `timestamp_ns` of the host clock.
    pub fn write_yuyv_frame(
        &self,
        yuyv_rows: &[u8],
        stride_bytes: usize,
        _timestamp_ns: i64,
    ) -> Result<CoreMediaIoCameraFramePresentation> {
        let (width, height) = self.offered_extent.ok_or_else(|| {
            CoreMediaIoCameraRefusal::FrameRefused("a frame came before any extent".to_string())
        })?;
        let row_byte_count = width as usize * YUYV_BYTES_PER_PIXEL;
        let needed = stride_bytes * (height as usize - 1) + row_byte_count;
        if stride_bytes < row_byte_count || yuyv_rows.len() < needed {
            return Err(CoreMediaIoCameraRefusal::FrameRefused(format!(
                "a {width}x{height} YUY2 picture needs {needed} bytes at a stride of at least \
                 {row_byte_count}; {} bytes at a stride of {stride_bytes} came",
                yuyv_rows.len()
            )));
        }
        // SAFETY: plain CoreMedia queue reads.
        if unsafe { self.sink_queue.count() >= self.sink_queue.capacity() } {
            return Ok(CoreMediaIoCameraFramePresentation::EveryBufferIsHeldByTheExtension);
        }
        let pixel_buffer = iosurface_backed_yuyv_pixel_buffer(width, height)?;
        copy_rows_into(
            &pixel_buffer,
            yuyv_rows,
            stride_bytes,
            row_byte_count,
            height,
        )?;
        let sample_buffer = sample_buffer_of(&pixel_buffer, self.frame_duration)?;
        // The queue takes the sample buffer's +1; the extension releases it
        // once it consumes the frame.
        let element = NonNull::new(
            CFRetained::into_raw(sample_buffer)
                .as_ptr()
                .cast::<c_void>(),
        )
        .expect("a retained sample buffer is never null");
        // SAFETY: `element` is a retained CMSampleBuffer, the element type
        // CoreMediaIO's sink queues carry.
        let status = unsafe { self.sink_queue.enqueue(element) };
        if status != 0 {
            // SAFETY: the queue refused it, so its +1 is still this side's.
            drop(unsafe { CFRetained::from_raw(element.cast::<CMSampleBuffer>()) });
            return Ok(CoreMediaIoCameraFramePresentation::EveryBufferIsHeldByTheExtension);
        }
        Ok(CoreMediaIoCameraFramePresentation::Published)
    }

    /// Why the camera went away, or `None` while its device still exists;
    /// looked up at most once per [`LIVENESS_CHECK_INTERVAL`], since a lookup
    /// walks every camera on the machine.
    pub fn failure(&mut self) -> Option<String> {
        if let Some((checked_at, failure)) = &self.last_liveness_check
            && checked_at.elapsed() < LIVENESS_CHECK_INTERVAL
        {
            return failure.clone();
        }
        let failure = match tato_studio_camera_sink_stream() {
            Ok(Some((device, sink_stream)))
                if device == self.device && sink_stream == self.sink_stream =>
            {
                None
            }
            Ok(_) => Some(format!(
                "{TATO_STUDIO_CAMERA_NAME} went away: the extension was turned off or replaced"
            )),
            Err(refusal) => Some(refusal.to_string()),
        };
        self.last_liveness_check = Some((Instant::now(), failure.clone()));
        failure
    }
}

impl Drop for CoreMediaIoCameraSink {
    fn drop(&mut self) {
        // SAFETY: stops the stream this value started, once.
        let status = unsafe { CMIODeviceStopStream(self.device, self.sink_stream) };
        if status != 0 {
            tracing::warn!(
                status,
                "{TATO_STUDIO_CAMERA_NAME}: stopping the sink stream failed"
            );
        }
    }
}

fn iosurface_backed_yuyv_pixel_buffer(
    width: u32,
    height: u32,
) -> Result<CFRetained<CVPixelBuffer>> {
    let no_surface_properties = CFDictionary::<CFString, CFType>::empty();
    let no_surface_properties: &CFType = &no_surface_properties;
    let attributes = CFDictionary::<CFString, CFType>::from_slices(
        // SAFETY: a CoreVideo-exported constant.
        &[unsafe { kCVPixelBufferIOSurfacePropertiesKey }],
        &[no_surface_properties],
    );
    let mut pixel_buffer: *mut CVPixelBuffer = std::ptr::null_mut();
    // SAFETY: the attributes are a CFString-keyed dictionary; the out slot is live.
    let status = unsafe {
        CVPixelBufferCreate(
            None,
            width as usize,
            height as usize,
            kCVPixelFormatType_422YpCbCr8_yuvs,
            Some(attributes.as_opaque()),
            NonNull::from(&mut pixel_buffer),
        )
    };
    if status != kCVReturnSuccess {
        return Err(CoreMediaIoCameraRefusal::CallFailed {
            call: "CVPixelBufferCreate",
            status,
        });
    }
    // SAFETY: a successful create returns a +1 pixel buffer.
    Ok(unsafe {
        CFRetained::from_raw(NonNull::new(pixel_buffer).ok_or(
            CoreMediaIoCameraRefusal::CallFailed {
                call: "CVPixelBufferCreate",
                status: 0,
            },
        )?)
    })
}

fn copy_rows_into(
    pixel_buffer: &CVPixelBuffer,
    yuyv_rows: &[u8],
    stride_bytes: usize,
    row_byte_count: usize,
    height: u32,
) -> Result<()> {
    // SAFETY: locks a pixel buffer this side created.
    let status = unsafe { CVPixelBufferLockBaseAddress(pixel_buffer, CVPixelBufferLockFlags(0)) };
    if status != kCVReturnSuccess {
        return Err(CoreMediaIoCameraRefusal::CallFailed {
            call: "CVPixelBufferLockBaseAddress",
            status,
        });
    }
    let destination = CVPixelBufferGetBaseAddress(pixel_buffer).cast::<u8>();
    let destination_stride = CVPixelBufferGetBytesPerRow(pixel_buffer);
    if !destination.is_null() {
        for row in 0..height as usize {
            let source = &yuyv_rows[row * stride_bytes..row * stride_bytes + row_byte_count];
            // SAFETY: the locked buffer holds `height` rows of at least
            // `row_byte_count` bytes, `destination_stride` apart.
            unsafe {
                std::ptr::copy_nonoverlapping(
                    source.as_ptr(),
                    destination.add(row * destination_stride),
                    row_byte_count,
                );
            }
        }
    }
    // SAFETY: unlocks the lock taken above.
    unsafe { CVPixelBufferUnlockBaseAddress(pixel_buffer, CVPixelBufferLockFlags(0)) };
    if destination.is_null() {
        return Err(CoreMediaIoCameraRefusal::CallFailed {
            call: "CVPixelBufferGetBaseAddress",
            status: 0,
        });
    }
    Ok(())
}

fn sample_buffer_of(
    pixel_buffer: &CVPixelBuffer,
    frame_duration: CMTime,
) -> Result<CFRetained<CMSampleBuffer>> {
    let mut format_description: *const CMVideoFormatDescription = std::ptr::null();
    // SAFETY: the out slot is a live local.
    checked("CMVideoFormatDescriptionCreateForImageBuffer", unsafe {
        CMVideoFormatDescriptionCreateForImageBuffer(
            None,
            pixel_buffer,
            NonNull::from(&mut format_description),
        )
    })?;
    // SAFETY: a successful create returns a +1 format description.
    let format_description = unsafe {
        CFRetained::from_raw(NonNull::new(format_description.cast_mut()).ok_or(
            CoreMediaIoCameraRefusal::CallFailed {
                call: "CMVideoFormatDescriptionCreateForImageBuffer",
                status: 0,
            },
        )?)
    };
    let mut timing = CMSampleTimingInfo {
        duration: frame_duration,
        // SAFETY: reads the host clock, the clock CoreMediaIO stamps against.
        presentationTimeStamp: unsafe { CMClock::host_time_clock().time() },
        // SAFETY: a CoreMedia-exported constant.
        decodeTimeStamp: unsafe { kCMTimeInvalid },
    };
    let mut sample_buffer: *mut CMSampleBuffer = std::ptr::null_mut();
    // SAFETY: every pointer is to a live local or a retained CoreMedia object.
    checked("CMSampleBufferCreateReadyWithImageBuffer", unsafe {
        CMSampleBuffer::create_ready_with_image_buffer(
            None,
            pixel_buffer,
            &format_description,
            NonNull::from(&mut timing),
            NonNull::from(&mut sample_buffer),
        )
    })?;
    // SAFETY: a successful create returns a +1 sample buffer.
    Ok(unsafe {
        CFRetained::from_raw(NonNull::new(sample_buffer).ok_or(
            CoreMediaIoCameraRefusal::CallFailed {
                call: "CMSampleBufferCreateReadyWithImageBuffer",
                status: 0,
            },
        )?)
    })
}

#[cfg(test)]
mod tests;
