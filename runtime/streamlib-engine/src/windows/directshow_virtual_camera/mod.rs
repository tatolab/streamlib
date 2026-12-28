// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The virtual camera's Windows door: Tato Studio Camera, the DirectShow filter
//! `tatolab enable-virtual-camera` registers for the person, fed YUY2 frames.
//!
//! The filter is a DLL Windows loads into the program that opened the camera, so frames reach it
//! through shared memory this side makes while a node sends and the DLL only reads. Windows lists
//! the one camera, whether or not a project sends, and one node feeds it at a time.

use std::ffi::c_void;
use std::io;
use std::ops::Deref;
use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::path::Path;
use std::sync::atomic::AtomicU32;

use streamlib_runtime_client_contract::windows_named_objects_of_this_user::{
    create_an_event_only_this_user_opens, create_shared_memory_only_this_user_opens,
};
use streamlib_windows_virtual_camera_contract::TATO_STUDIO_CAMERA_NAME;
use streamlib_windows_virtual_camera_contract::registration::camera_dll_path_key;
use streamlib_windows_virtual_camera_contract::shared_picture_memory::{
    PictureRefused, SHARED_PICTURE_MEMORY_BYTES, SHARED_PICTURE_MEMORY_NAME,
    SHARED_PICTURE_MEMORY_WORDS, SharedPictureSender, THE_ONE_SENDER_NAME,
    refuse_a_picture_the_memory_cannot_carry, sender_presence_name,
};
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_SUCCESS};
use windows_sys::Win32::System::Memory::{
    FILE_MAP_WRITE, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, UnmapViewOfFile,
};
use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};

use crate::core::error::{DeviceRefusal, WhyTheDeviceRefused};

/// Why the door would not open, or a frame could not be handed over.
#[derive(Debug, thiserror::Error)]
pub enum DirectShowCameraRefusal {
    #[error(
        "Windows has one camera to show on, {TATO_STUDIO_CAMERA_NAME}, and none can be named \
         \"{camera_name}\". Clear the node's name to show on {TATO_STUDIO_CAMERA_NAME}"
    )]
    NoCameraOfAnotherName { camera_name: String },
    #[error(
        "{TATO_STUDIO_CAMERA_NAME} is not installed. Run `tatolab enable-virtual-camera` once, \
         then open the project again"
    )]
    CameraNotInstalled,
    #[error(
        "{TATO_STUDIO_CAMERA_NAME} is already showing another stream. Close that stream's \
         project, then open the project again"
    )]
    CameraFedByAnotherStream,
    #[error("{TATO_STUDIO_CAMERA_NAME}: {call} failed: {error}")]
    CallFailed {
        call: &'static str,
        error: io::Error,
    },
    /// The frame handed over is not the offered extent's YUY2 picture, or no camera carries it.
    #[error("{TATO_STUDIO_CAMERA_NAME}: {0}")]
    FrameRefused(String),
}

impl From<DirectShowCameraRefusal> for crate::core::Error {
    fn from(refusal: DirectShowCameraRefusal) -> Self {
        let words = refusal.to_string();
        match refusal {
            DirectShowCameraRefusal::CameraNotInstalled => {
                DeviceRefusal::new(WhyTheDeviceRefused::Missing, words).into()
            }
            DirectShowCameraRefusal::CameraFedByAnotherStream => {
                DeviceRefusal::new(WhyTheDeviceRefused::Busy, words).into()
            }
            DirectShowCameraRefusal::NoCameraOfAnotherName { .. }
            | DirectShowCameraRefusal::CallFailed { .. }
            | DirectShowCameraRefusal::FrameRefused(_) => Self::Runtime(words),
        }
    }
}

impl From<PictureRefused> for DirectShowCameraRefusal {
    fn from(refused: PictureRefused) -> Self {
        Self::FrameRefused(refused.to_string())
    }
}

type Result<T> = std::result::Result<T, DirectShowCameraRefusal>;

fn call_failed(call: &'static str) -> impl FnOnce(io::Error) -> DirectShowCameraRefusal {
    move |error| DirectShowCameraRefusal::CallFailed { call, error }
}

/// The shared memory, mapped to be written.
#[derive(Debug)]
struct WritableSharedPictureMemory {
    address: *mut c_void,
    /// Open for as long as the memory is to be found by its name, which a view alone does not keep.
    _memory: OwnedHandle,
}

// SAFETY: the mapping belongs to the process, not to the thread that made it.
unsafe impl Send for WritableSharedPictureMemory {}

impl WritableSharedPictureMemory {
    fn open() -> Result<Self> {
        let memory = create_shared_memory_only_this_user_opens(
            SHARED_PICTURE_MEMORY_NAME,
            SHARED_PICTURE_MEMORY_BYTES as u32,
        )
        .map_err(call_failed("CreateFileMappingW"))?;
        // SAFETY: the handle is open for the call. A memory smaller than asked for is refused.
        let view = unsafe {
            MapViewOfFile(
                memory.handle.as_raw_handle(),
                FILE_MAP_WRITE,
                0,
                0,
                SHARED_PICTURE_MEMORY_BYTES,
            )
        };
        if view.Value.is_null() {
            return Err(call_failed("MapViewOfFile")(io::Error::last_os_error()));
        }
        Ok(Self {
            address: view.Value,
            _memory: memory.handle,
        })
    }
}

impl Deref for WritableSharedPictureMemory {
    type Target = [AtomicU32];

    fn deref(&self) -> &[AtomicU32] {
        // SAFETY: the view is that many bytes, page-aligned, and lives as long as `self`. Other
        // processes read it meanwhile, which the atomics allow for.
        unsafe { std::slice::from_raw_parts(self.address.cast(), SHARED_PICTURE_MEMORY_WORDS) }
    }
}

impl Drop for WritableSharedPictureMemory {
    fn drop(&mut self) {
        let view = MEMORY_MAPPED_VIEW_ADDRESS {
            Value: self.address,
        };
        // SAFETY: unmaps the view `open` made, once.
        if unsafe { UnmapViewOfFile(view) } == 0 {
            tracing::warn!(
                error = %io::Error::last_os_error(),
                "unmapping {TATO_STUDIO_CAMERA_NAME}'s shared memory failed"
            );
        }
    }
}

/// The path the camera's DLL is registered under for this person, or `None` where it is not.
fn registered_camera_dll_path() -> Result<Option<String>> {
    const PATH_CAPACITY_UTF16_UNITS: usize = 32_768;
    let key: Vec<u16> = camera_dll_path_key()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut path = vec![0_u16; PATH_CAPACITY_UTF16_UNITS];
    let mut path_bytes = (path.len() * 2) as u32;
    // SAFETY: the key is nul-terminated, a null value name asks for the default one, and the
    // buffer holds the bytes it is said to.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            std::ptr::null(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            path.as_mut_ptr().cast(),
            &mut path_bytes,
        )
    };
    match status {
        ERROR_SUCCESS => {
            path.truncate(path_bytes as usize / 2);
            Ok(Some(
                String::from_utf16_lossy(&path)
                    .trim_end_matches('\0')
                    .to_owned(),
            ))
        }
        ERROR_FILE_NOT_FOUND | ERROR_MORE_DATA => Ok(None),
        failure => Err(call_failed("RegGetValueW")(io::Error::from_raw_os_error(
            failure as i32,
        ))),
    }
}

/// One node's feed into Tato Studio Camera; programs showing the camera go back to its still card
/// when it drops.
#[derive(Debug)]
pub struct DirectShowCameraSender {
    offered_extent: Option<(u32, u32)>,
    shared_pictures: SharedPictureSender<WritableSharedPictureMemory>,
    /// Open for as long as this sender runs: how a reader learns that its process was killed.
    _presence: OwnedHandle,
    _the_one_sender: OwnedHandle,
}

impl DirectShowCameraSender {
    /// Start feeding the camera, which carries no other name than [`TATO_STUDIO_CAMERA_NAME`].
    pub fn open(camera_name: &str) -> Result<Self> {
        if camera_name != TATO_STUDIO_CAMERA_NAME {
            return Err(DirectShowCameraRefusal::NoCameraOfAnotherName {
                camera_name: camera_name.to_owned(),
            });
        }
        if !registered_camera_dll_path()?.is_some_and(|dll| Path::new(&dll).is_file()) {
            return Err(DirectShowCameraRefusal::CameraNotInstalled);
        }
        Self::start_sending()
    }

    fn start_sending() -> Result<Self> {
        let the_one_sender = create_an_event_only_this_user_opens(THE_ONE_SENDER_NAME)
            .map_err(call_failed("CreateEventW"))?;
        if the_one_sender.was_there_already {
            return Err(DirectShowCameraRefusal::CameraFedByAnotherStream);
        }
        let sender_id = uuid::Uuid::new_v4().as_u64_pair().0;
        let presence = create_an_event_only_this_user_opens(&sender_presence_name(sender_id))
            .map_err(call_failed("CreateEventW"))?;
        let shared_pictures =
            SharedPictureSender::start(WritableSharedPictureMemory::open()?, sender_id)
                .expect("the view is as many words as the layout");
        Ok(Self {
            offered_extent: None,
            shared_pictures,
            _presence: presence.handle,
            _the_one_sender: the_one_sender.handle,
        })
    }

    /// Take frames of one extent; the DLL fits each into whatever format its program chose, at
    /// that format's rate.
    pub fn offer_extent(&mut self, width: u32, height: u32) -> Result<()> {
        refuse_a_picture_the_memory_cannot_carry(width, height)?;
        self.offered_extent = Some((width, height));
        Ok(())
    }

    /// Make one YUY2 picture of the offered extent, `height` rows `stride_bytes` apart, the one
    /// the camera shows.
    pub fn write_yuyv_frame(&self, yuyv_rows: &[u8], stride_bytes: usize) -> Result<()> {
        let (width, height) = self.offered_extent.ok_or_else(|| {
            DirectShowCameraRefusal::FrameRefused("a frame came before any extent".to_owned())
        })?;
        self.shared_pictures
            .send(width, height, yuyv_rows, stride_bytes)?;
        Ok(())
    }
}

impl Drop for DirectShowCameraSender {
    fn drop(&mut self) {
        self.shared_pictures.stop();
    }
}

#[cfg(test)]
mod tests;
