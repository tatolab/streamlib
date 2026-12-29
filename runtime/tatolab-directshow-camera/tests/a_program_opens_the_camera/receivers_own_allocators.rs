// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Allocators a receiver brings itself: one that takes no pictures, and one over memory with longer
//! rows, as a display's is.

use std::mem::ManuallyDrop;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use streamlib_windows_virtual_camera_contract::camera_format::{
    CameraFormatAtARate, VIDEO_INFO_HEADER_BYTES,
};
use windows::Win32::Foundation::{E_FAIL, E_NOTIMPL, E_POINTER};
use windows::Win32::Media::DirectShow::{
    ALLOCATOR_PROPERTIES, IMediaSample, IMemAllocator, IMemAllocator_Impl,
};
use windows::Win32::Media::MediaFoundation::{
    AM_MEDIA_TYPE, CLSID_MemoryAllocator, FORMAT_VideoInfo, MEDIATYPE_Video,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::core::{GUID, OutRef, Ref, Result, implement};

#[implement(IMemAllocator)]
pub(crate) struct AllocatorThatRefuses;

impl IMemAllocator_Impl for AllocatorThatRefuses_Impl {
    fn SetProperties(&self, _: *const ALLOCATOR_PROPERTIES) -> Result<ALLOCATOR_PROPERTIES> {
        Err(E_FAIL.into())
    }
    fn GetProperties(&self) -> Result<ALLOCATOR_PROPERTIES> {
        Err(E_NOTIMPL.into())
    }
    fn Commit(&self) -> Result<()> {
        Err(E_FAIL.into())
    }
    fn Decommit(&self) -> Result<()> {
        Err(E_FAIL.into())
    }
    fn GetBuffer(
        &self,
        _: OutRef<'_, IMediaSample>,
        _: *const i64,
        _: *const i64,
        _: u32,
    ) -> Result<()> {
        Err(E_FAIL.into())
    }
    fn ReleaseBuffer(&self, _: Ref<'_, IMediaSample>) -> Result<()> {
        Err(E_FAIL.into())
    }
}

/// DirectShow's allocator with room for longer rows, which its first buffer asks for.
#[implement(IMemAllocator)]
pub(crate) struct AllocatorWithLongerRows {
    allocator: IMemAllocator,
    format: CameraFormatAtARate,
    pixels_a_row: u32,
    has_asked_for_longer_rows: AtomicBool,
    asks_for_no_known_layout: Arc<AtomicBool>,
}

impl AllocatorWithLongerRows {
    /// The allocator, and what set makes its buffers ask for another height than the camera's.
    pub(crate) fn of(
        format: CameraFormatAtARate,
        pixels_a_row: u32,
    ) -> (IMemAllocator, Arc<AtomicBool>) {
        let asks_for_no_known_layout = Arc::new(AtomicBool::new(false));
        let allocator = Self {
            allocator: unsafe {
                CoCreateInstance(&CLSID_MemoryAllocator, None, CLSCTX_INPROC_SERVER)
            }
            .unwrap(),
            format,
            pixels_a_row,
            has_asked_for_longer_rows: AtomicBool::new(false),
            asks_for_no_known_layout: Arc::clone(&asks_for_no_known_layout),
        };
        (allocator.into(), asks_for_no_known_layout)
    }

    fn ask_through(&self, sample: &IMediaSample, pixels_a_row: u32, height: u32) -> Result<()> {
        let mut asked_for = self.format;
        asked_for.format.width = pixels_a_row;
        asked_for.format.height = height;
        let mut header = asked_for.video_info_header();
        let media_type = AM_MEDIA_TYPE {
            majortype: MEDIATYPE_Video,
            subtype: GUID {
                data1: self.format.format.pixel_layout.four_character_code(),
                ..MEDIATYPE_Video
            },
            bFixedSizeSamples: true.into(),
            bTemporalCompression: false.into(),
            lSampleSize: asked_for.format.picture_bytes() as u32,
            formattype: FORMAT_VideoInfo,
            pUnk: ManuallyDrop::new(None),
            cbFormat: VIDEO_INFO_HEADER_BYTES as u32,
            pbFormat: header.as_mut_ptr(),
        };
        unsafe { sample.SetMediaType(&media_type) }
    }
}

impl IMemAllocator_Impl for AllocatorWithLongerRows_Impl {
    fn SetProperties(
        &self,
        asked_for: *const ALLOCATOR_PROPERTIES,
    ) -> Result<ALLOCATOR_PROPERTIES> {
        let mut properties = unsafe { *asked_for };
        properties.cbBuffer = self.format.format.bytes_with_rows_of(self.pixels_a_row) as i32;
        unsafe { self.allocator.SetProperties(&properties) }
    }
    fn GetProperties(&self) -> Result<ALLOCATOR_PROPERTIES> {
        unsafe { self.allocator.GetProperties() }
    }
    fn Commit(&self) -> Result<()> {
        unsafe { self.allocator.Commit() }
    }
    fn Decommit(&self) -> Result<()> {
        unsafe { self.allocator.Decommit() }
    }
    fn GetBuffer(
        &self,
        given: OutRef<'_, IMediaSample>,
        from: *const i64,
        until: *const i64,
        flags: u32,
    ) -> Result<()> {
        let mut sample = None;
        unsafe {
            self.allocator.GetBuffer(
                &mut sample,
                from.as_ref().map(|from| from as *const i64),
                until.as_ref().map(|until| until as *const i64),
                flags,
            )?;
        }
        let sample = sample.ok_or(E_POINTER)?;
        let height = self.format.format.height;
        if self.asks_for_no_known_layout.swap(false, Ordering::SeqCst) {
            self.ask_through(&sample, self.pixels_a_row, height / 2)?;
        } else if !self.has_asked_for_longer_rows.swap(true, Ordering::SeqCst) {
            self.ask_through(&sample, self.pixels_a_row, height)?;
        }
        given.write(Some(sample))
    }
    fn ReleaseBuffer(&self, sample: Ref<'_, IMediaSample>) -> Result<()> {
        unsafe { self.allocator.ReleaseBuffer(sample.as_ref()) }
    }
}
