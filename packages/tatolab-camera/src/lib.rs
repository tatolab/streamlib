// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The native half of `tatolab-camera`, imported as `tatolab.camera._camera_native`.
//!
//! The engine never calls anything here: the wheel's class node hands this module
//! its module host table, and a thread here captures, converts and publishes
//! every frame through it with no Python attached.

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
compile_error!(
    "tatolab-camera captures through V4L2 on Linux, AVFoundation on macOS and Media Foundation on \
     Windows"
);

#[cfg(target_os = "macos")]
mod avfoundation_camera_access_refusal;
#[cfg(target_os = "macos")]
pub mod avfoundation_camera_capture;
#[cfg(target_os = "macos")]
mod avfoundation_video_output_settings;
pub mod camera_capture_settings;
pub mod camera_delivered_extent;
pub mod camera_frame_publication;
pub mod camera_image_frame;
pub mod camera_taken_over_by_its_next_capture;
pub mod capture_timestamp;
pub mod captured_frame_color_description;
#[cfg(target_os = "macos")]
pub mod core_video_color_description;
#[cfg(target_os = "windows")]
pub mod media_foundation_camera_capture;
pub mod media_foundation_color_description;
pub mod native_camera_format_choice;
pub mod opaque_rgba_from_captured_bgrx;
pub mod place_in_the_cameras_sequence;
#[cfg(target_os = "linux")]
pub mod v4l2_camera_capture;
pub mod v4l2_color_description;
#[cfg(target_os = "linux")]
mod v4l2_driver_buffer_queue;

use pyo3::create_exception;
use pyo3::exceptions::PyOSError;
use pyo3::prelude::*;
use tatolab_module_sdk::color_space_names::color_space_named_for_python;
use tatolab_module_sdk::{ModuleHost, ModuleHostCallTooSlowForAFrame};

use crate::camera_capture_settings::CameraCaptureSettings;

#[cfg(target_os = "macos")]
use crate::avfoundation_camera_capture::{
    AvFoundationZeroCopyCameraCapture, NegotiatedAvFoundationCaptureFormat,
};
#[cfg(target_os = "windows")]
use crate::camera_frame_publication::CameraCaptureRefusal;
use crate::camera_taken_over_by_its_next_capture::{
    CamerasHeldByOneCaptureEach, CaptureHoldingACamera,
};
#[cfg(target_os = "windows")]
use crate::media_foundation_camera_capture::{
    MediaFoundationCameraCapture, NegotiatedMediaFoundationCaptureFormat,
    the_attached_camera_named_or_the_first,
};
#[cfg(target_os = "linux")]
use crate::v4l2_camera_capture::{
    NegotiatedCaptureFormat, V4l2ZeroCopyCameraCapture, the_capture_device_at_or_the_first_found,
};

create_exception!(
    _camera_native,
    CameraCaptureClosed,
    PyOSError,
    "A capture was started after it was closed, or after a later capture took its camera over."
);

fn refused_as_closed(capture_class: &str) -> PyErr {
    CameraCaptureClosed::new_err(format!(
        "this {capture_class} was closed, or a later capture of its camera took the camera over: \
         open a new one to capture again"
    ))
}

/// The cameras this process's V4L2 captures hold, one capture each.
#[cfg(target_os = "linux")]
static CAMERAS_HELD_BY_V4L2_CAPTURES: CamerasHeldByOneCaptureEach<V4l2ZeroCopyCameraCapture> =
    CamerasHeldByOneCaptureEach::new();

/// The cameras Media Foundation captures hold, by symbolic link in lower case.
#[cfg(target_os = "windows")]
static CAMERAS_HELD_BY_MEDIA_FOUNDATION_CAPTURES: CamerasHeldByOneCaptureEach<
    MediaFoundationCameraCapture,
> = CamerasHeldByOneCaptureEach::new();

/// The cameras this process's AVFoundation captures hold, one capture each.
#[cfg(target_os = "macos")]
static CAMERAS_HELD_BY_AVFOUNDATION_CAPTURES: CamerasHeldByOneCaptureEach<
    AvFoundationZeroCopyCameraCapture,
> = CamerasHeldByOneCaptureEach::new();

/// A camera publishing Image frames on a lent output port from a thread this
/// wheel owns. Opening a camera another capture in this process holds closes
/// that capture first.
#[cfg(target_os = "linux")]
#[pyclass(name = "V4l2ZeroCopyCameraCapture")]
struct PythonV4l2ZeroCopyCameraCapture {
    format: NegotiatedCaptureFormat,
    capture: CaptureHoldingACamera<V4l2ZeroCopyCameraCapture>,
}

#[cfg(target_os = "linux")]
#[pymethods]
impl PythonV4l2ZeroCopyCameraCapture {
    #[new]
    #[pyo3(signature = (
        module_host_table,
        video_output_port,
        device_path,
        max_width,
        max_height,
        output_pool_rotation_depth,
        input_color_space=None,
    ))]
    #[expect(
        clippy::too_many_arguments,
        reason = "the Python constructor takes each setting as its own argument"
    )]
    fn new(
        python: Python<'_>,
        module_host_table: &Bound<'_, PyAny>,
        video_output_port: String,
        device_path: Option<String>,
        max_width: u32,
        max_height: u32,
        output_pool_rotation_depth: u32,
        input_color_space: Option<&str>,
    ) -> PyResult<Self> {
        let input_color_space = color_space_named_for_python(input_color_space)?;
        let module_host = ModuleHost::from_python_module_host_table_capsule(module_host_table)?;
        module_host.refuse_while_a_frame_runs(
            ModuleHostCallTooSlowForAFrame::OpensADevice,
            "V4l2ZeroCopyCameraCapture",
        )?;
        let capture = python
            .detach(|| {
                let device_path = the_capture_device_at_or_the_first_found(device_path.as_deref())?;
                CAMERAS_HELD_BY_V4L2_CAPTURES.open_taking_over(&device_path, || {
                    V4l2ZeroCopyCameraCapture::open(
                        module_host,
                        &video_output_port,
                        &device_path,
                        CameraCaptureSettings {
                            max_width,
                            max_height,
                            output_pool_rotation_depth,
                            input_color_space,
                        },
                    )
                })
            })
            .map_err(PyErr::from)?;
        let format = capture
            .while_it_holds_its_camera(|opened| opened.format().clone())
            .ok_or_else(|| refused_as_closed("V4l2ZeroCopyCameraCapture"))?;
        Ok(Self { format, capture })
    }

    #[getter]
    fn device_path(&self) -> String {
        self.format.device_path.clone()
    }

    #[getter]
    fn card_name(&self) -> String {
        self.format.card_name.clone()
    }

    #[getter]
    fn fourcc(&self) -> &'static str {
        self.format.pixel_layout.fourcc_name()
    }

    #[getter]
    fn width(&self) -> u32 {
        self.format.width
    }

    #[getter]
    fn height(&self) -> u32 {
        self.format.height
    }

    #[getter]
    fn bytes_per_line(&self) -> u32 {
        self.format.bytes_per_line
    }

    #[getter]
    fn nominal_frames_per_second(&self) -> Option<u32> {
        self.format.nominal_frames_per_second
    }

    #[getter]
    fn colour_primaries(&self) -> Option<&'static str> {
        self.format.color.primaries
    }

    #[getter]
    fn color_transfer(&self) -> Option<&'static str> {
        self.format.color.transfer
    }

    #[getter]
    fn color_matrix(&self) -> Option<&'static str> {
        self.format.color.matrix
    }

    #[getter]
    fn color_range(&self) -> Option<&'static str> {
        self.format.color.range
    }

    /// Stream on and publish every frame from the capture thread.
    fn start(&self, python: Python<'_>) -> PyResult<()> {
        python
            .detach(|| {
                self.capture
                    .while_it_holds_its_camera(|opened| opened.start())
            })
            .ok_or_else(|| refused_as_closed("V4l2ZeroCopyCameraCapture"))?
            .map_err(PyErr::from)
    }

    /// Stop streaming and release the device. Idempotent.
    fn close(&self, python: Python<'_>) {
        python.detach(|| self.capture.close());
    }
}

/// A camera publishing Image frames on a lent output port from AVFoundation's
/// own queues. Opening a camera another capture in this process holds closes
/// that capture first.
#[cfg(target_os = "macos")]
#[pyclass(name = "AvFoundationZeroCopyCameraCapture")]
struct PythonAvFoundationZeroCopyCameraCapture {
    format: NegotiatedAvFoundationCaptureFormat,
    capture: CaptureHoldingACamera<AvFoundationZeroCopyCameraCapture>,
}

#[cfg(target_os = "macos")]
#[pymethods]
impl PythonAvFoundationZeroCopyCameraCapture {
    #[new]
    #[pyo3(signature = (
        module_host_table,
        video_output_port,
        device_id,
        max_width,
        max_height,
        output_pool_rotation_depth,
        input_color_space=None,
    ))]
    #[expect(
        clippy::too_many_arguments,
        reason = "the Python constructor takes each setting as its own argument"
    )]
    fn new(
        python: Python<'_>,
        module_host_table: &Bound<'_, PyAny>,
        video_output_port: String,
        device_id: Option<String>,
        max_width: u32,
        max_height: u32,
        output_pool_rotation_depth: u32,
        input_color_space: Option<&str>,
    ) -> PyResult<Self> {
        let input_color_space = color_space_named_for_python(input_color_space)?;
        let module_host = ModuleHost::from_python_module_host_table_capsule(module_host_table)?;
        module_host.refuse_while_a_frame_runs(
            ModuleHostCallTooSlowForAFrame::OpensADevice,
            "AvFoundationZeroCopyCameraCapture",
        )?;
        let capture = python
            .detach(|| {
                // The camera an unset id opens, by its unique id, so either name of it is one key.
                let camera = device_id.clone().or_else(|| {
                    avfoundation_camera_capture::list_avfoundation_capture_devices()
                        .into_iter()
                        .next()
                        .map(|(unique_id, _)| unique_id)
                });
                CAMERAS_HELD_BY_AVFOUNDATION_CAPTURES.open_taking_over(
                    camera.as_deref().unwrap_or_default(),
                    || {
                        AvFoundationZeroCopyCameraCapture::open(
                            module_host,
                            &video_output_port,
                            device_id.as_deref(),
                            CameraCaptureSettings {
                                max_width,
                                max_height,
                                output_pool_rotation_depth,
                                input_color_space,
                            },
                        )
                    },
                )
            })
            .map_err(PyErr::from)?;
        let format = capture
            .while_it_holds_its_camera(|opened| opened.format().clone())
            .ok_or_else(|| refused_as_closed("AvFoundationZeroCopyCameraCapture"))?;
        Ok(Self { format, capture })
    }

    #[getter]
    fn device_id(&self) -> String {
        self.format.device_id.clone()
    }

    #[getter]
    fn device_name(&self) -> String {
        self.format.device_name.clone()
    }

    #[getter]
    fn fourcc(&self) -> &'static str {
        self.format.fourcc_name()
    }

    #[getter]
    fn width(&self) -> u32 {
        self.format.width
    }

    #[getter]
    fn height(&self) -> u32 {
        self.format.height
    }

    #[getter]
    fn nominal_frames_per_second(&self) -> Option<u32> {
        self.format.nominal_frames_per_second
    }

    /// Start the session, or start it once the user grants camera access.
    fn start(&self, python: Python<'_>) -> PyResult<()> {
        python
            .detach(|| {
                self.capture
                    .while_it_holds_its_camera(|opened| opened.start())
            })
            .ok_or_else(|| refused_as_closed("AvFoundationZeroCopyCameraCapture"))?
            .map_err(PyErr::from)
    }

    /// Stop the session and give its surfaces back. Idempotent.
    fn close(&self, python: Python<'_>) {
        python.detach(|| self.capture.close());
    }
}

/// A camera publishing Image frames on a lent output port from a thread this wheel owns.
#[cfg(target_os = "windows")]
#[pyclass(name = "MediaFoundationCameraCapture")]
struct PythonMediaFoundationCameraCapture {
    format: NegotiatedMediaFoundationCaptureFormat,
    capture: CaptureHoldingACamera<MediaFoundationCameraCapture>,
}

#[cfg(target_os = "windows")]
#[pymethods]
impl PythonMediaFoundationCameraCapture {
    #[new]
    #[pyo3(signature = (
        module_host_table,
        video_output_port,
        device_id,
        max_width,
        max_height,
        output_pool_rotation_depth,
        input_color_space=None,
    ))]
    #[expect(
        clippy::too_many_arguments,
        reason = "the Python constructor takes each setting as its own argument"
    )]
    fn new(
        python: Python<'_>,
        module_host_table: &Bound<'_, PyAny>,
        video_output_port: String,
        device_id: Option<String>,
        max_width: u32,
        max_height: u32,
        output_pool_rotation_depth: u32,
        input_color_space: Option<&str>,
    ) -> PyResult<Self> {
        let input_color_space = color_space_named_for_python(input_color_space)?;
        let module_host = ModuleHost::from_python_module_host_table_capsule(module_host_table)?;
        module_host.refuse_while_a_frame_runs(
            ModuleHostCallTooSlowForAFrame::OpensADevice,
            "MediaFoundationCameraCapture",
        )?;
        let capture = python
            .detach(|| {
                let camera = the_attached_camera_named_or_the_first(device_id.as_deref())?;
                CAMERAS_HELD_BY_MEDIA_FOUNDATION_CAPTURES.open_taking_over(
                    &camera.device_id.to_ascii_lowercase(),
                    || {
                        MediaFoundationCameraCapture::open(
                            module_host,
                            &video_output_port,
                            &camera,
                            CameraCaptureSettings {
                                max_width,
                                max_height,
                                output_pool_rotation_depth,
                                input_color_space,
                            },
                        )
                    },
                )
            })
            .map_err(PyErr::from)?;
        let format = capture
            .while_it_holds_its_camera(|opened| opened.format().clone())
            .ok_or_else(|| refused_as_closed("MediaFoundationCameraCapture"))?;
        Ok(Self { format, capture })
    }

    #[getter]
    fn device_id(&self) -> String {
        self.format.device_id.clone()
    }

    #[getter]
    fn device_name(&self) -> String {
        self.format.device_name.clone()
    }

    #[getter]
    fn fourcc(&self) -> &'static str {
        self.format.native_format.pixel_layout.fourcc_name()
    }

    #[getter]
    fn width(&self) -> u32 {
        self.format.native_format.width
    }

    #[getter]
    fn height(&self) -> u32 {
        self.format.native_format.height
    }

    #[getter]
    fn nominal_frames_per_second(&self) -> Option<u32> {
        self.format.native_format.frames_per_second()
    }

    /// Start the camera and publish every frame from the capture thread.
    fn start(&self, python: Python<'_>) -> PyResult<()> {
        python
            .detach(|| {
                self.capture
                    .while_it_holds_its_camera(|opened| opened.start())
            })
            .ok_or_else(|| refused_as_closed("MediaFoundationCameraCapture"))?
            .map_err(PyErr::from)
    }

    /// Stop the camera and release it. Idempotent.
    fn close(&self, python: Python<'_>) {
        python.detach(|| self.capture.close());
    }
}

/// Every `/dev/video*` node that reports video capture, as `(path, card name)`.
#[cfg(target_os = "linux")]
#[pyfunction]
fn list_v4l2_capture_devices(python: Python<'_>) -> Vec<(String, String)> {
    python.detach(v4l2_camera_capture::list_v4l2_capture_devices)
}

/// Every camera AVFoundation lists, as `(unique id, name)`: built-in cameras
/// first, then external ones.
#[cfg(target_os = "macos")]
#[pyfunction]
fn list_avfoundation_capture_devices(python: Python<'_>) -> Vec<(String, String)> {
    python.detach(avfoundation_camera_capture::list_avfoundation_capture_devices)
}

/// Every camera Windows lists, as `(symbolic link, name)`.
#[cfg(target_os = "windows")]
#[pyfunction]
fn list_media_foundation_capture_devices(python: Python<'_>) -> PyResult<Vec<(String, String)>> {
    python
        .detach(|| {
            let cameras = media_foundation_camera_capture::list_attached_cameras()?;
            Ok(cameras
                .into_iter()
                .map(|camera| (camera.device_id, camera.device_name))
                .collect())
        })
        .map_err(|refusal: CameraCaptureRefusal| PyErr::from(refusal))
}

/// Nanoseconds on the clock capture timestamps are on.
#[pyfunction]
fn monotonic_now_ns() -> i64 {
    capture_timestamp::monotonic_now_ns()
}

/// Raises `ValueError` for a color-space name the module SDK's table lacks, so a node can refuse
/// it before closing the capture it has open; a blank name or `None` names none.
#[pyfunction]
#[pyo3(signature = (name=None))]
fn refuse_a_color_space_the_table_lacks(name: Option<&str>) -> PyResult<()> {
    color_space_named_for_python(name).map(|_| ())
}

#[pymodule]
fn _camera_native(module: &Bound<'_, PyModule>) -> PyResult<()> {
    #[cfg(target_os = "linux")]
    {
        module.add_class::<PythonV4l2ZeroCopyCameraCapture>()?;
        module.add_function(wrap_pyfunction!(list_v4l2_capture_devices, module)?)?;
    }
    #[cfg(target_os = "macos")]
    {
        module.add_class::<PythonAvFoundationZeroCopyCameraCapture>()?;
        module.add_function(wrap_pyfunction!(list_avfoundation_capture_devices, module)?)?;
    }
    #[cfg(target_os = "windows")]
    {
        module.add_class::<PythonMediaFoundationCameraCapture>()?;
        module.add_function(wrap_pyfunction!(
            list_media_foundation_capture_devices,
            module
        )?)?;
    }
    module.add_function(wrap_pyfunction!(monotonic_now_ns, module)?)?;
    module.add_function(wrap_pyfunction!(
        refuse_a_color_space_the_table_lacks,
        module
    )?)?;
    module.add(
        "CameraCaptureClosed",
        module.py().get_type::<CameraCaptureClosed>(),
    )?;
    Ok(())
}
