// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A camera format as the `AM_MEDIA_TYPE` DirectShow passes between filters.

use std::mem::ManuallyDrop;

use streamlib_windows_virtual_camera_contract::camera_format::{
    CameraFormat, CameraFormatAtARate, VIDEO_INFO_HEADER_BYTES,
};
use windows::Win32::Foundation::E_OUTOFMEMORY;
use windows::Win32::Media::MediaFoundation::{AM_MEDIA_TYPE, FORMAT_VideoInfo, MEDIATYPE_Video};
use windows::Win32::System::Com::{CoTaskMemAlloc, CoTaskMemFree};
use windows::core::{GUID, Result};

/// The media subtype of a FourCC: `MEDIATYPE_Video` with its first field replaced.
fn media_subtype_of(four_character_code: u32) -> GUID {
    GUID {
        data1: four_character_code,
        ..MEDIATYPE_Video
    }
}

/// `format` as a media type whose format block is `video_info_header`.
fn media_type_of(format: CameraFormatAtARate, video_info_header: *mut u8) -> AM_MEDIA_TYPE {
    AM_MEDIA_TYPE {
        majortype: MEDIATYPE_Video,
        subtype: media_subtype_of(format.format.pixel_layout.four_character_code()),
        bFixedSizeSamples: true.into(),
        bTemporalCompression: false.into(),
        lSampleSize: format.format.picture_bytes() as u32,
        formattype: FORMAT_VideoInfo,
        pUnk: ManuallyDrop::new(None),
        cbFormat: VIDEO_INFO_HEADER_BYTES as u32,
        pbFormat: video_info_header,
    }
}

/// Call `with_media_type` with `format` as a media type that lives for the call.
pub(crate) fn lending_the_media_type_of<Answer>(
    format: CameraFormatAtARate,
    with_media_type: impl FnOnce(*const AM_MEDIA_TYPE) -> Answer,
) -> Answer {
    let mut video_info_header = format.video_info_header();
    let media_type = media_type_of(format, video_info_header.as_mut_ptr());
    with_media_type(&media_type)
}

/// `format` as a media type whose format block the receiver frees with `CoTaskMemFree`.
pub(crate) fn media_type_to_give_away(format: CameraFormatAtARate) -> Result<AM_MEDIA_TYPE> {
    let video_info_header = format.video_info_header();
    // SAFETY: the allocation holds the header's bytes, checked before they are written.
    unsafe {
        let block = CoTaskMemAlloc(video_info_header.len()).cast::<u8>();
        if block.is_null() {
            return Err(E_OUTOFMEMORY.into());
        }
        block.copy_from_nonoverlapping(video_info_header.as_ptr(), video_info_header.len());
        Ok(media_type_of(format, block))
    }
}

/// `format` as a media type the receiver frees whole, as `DeleteMediaType` does.
pub(crate) fn allocated_media_type_to_give_away(
    format: CameraFormatAtARate,
) -> Result<*mut AM_MEDIA_TYPE> {
    let media_type = media_type_to_give_away(format)?;
    // SAFETY: the allocation holds one media type, checked before it is written.
    unsafe {
        let allocated = CoTaskMemAlloc(size_of::<AM_MEDIA_TYPE>()).cast::<AM_MEDIA_TYPE>();
        if allocated.is_null() {
            CoTaskMemFree(Some(media_type.pbFormat.cast_const().cast()));
            return Err(E_OUTOFMEMORY.into());
        }
        allocated.write(media_type);
        Ok(allocated)
    }
}

/// The one of the `offered` formats `media_type` names in full, or `None`.
///
/// # Safety
///
/// `media_type` is null or points at a media type whose format block is `cbFormat` bytes.
pub(crate) unsafe fn format_named_in_full(
    media_type: *const AM_MEDIA_TYPE,
    offered: &[CameraFormat],
) -> Option<CameraFormatAtARate> {
    // SAFETY: the caller's contract.
    let media_type = unsafe { media_type.as_ref() }?;
    if media_type.majortype != MEDIATYPE_Video
        || media_type.formattype != FORMAT_VideoInfo
        || media_type.pbFormat.is_null()
        || (media_type.cbFormat as usize) < VIDEO_INFO_HEADER_BYTES
    {
        return None;
    }
    // SAFETY: the format block holds at least the header, by the check above.
    let header =
        unsafe { std::slice::from_raw_parts(media_type.pbFormat, VIDEO_INFO_HEADER_BYTES) };
    let format = CameraFormatAtARate::of_video_info_header(header, offered)?;
    let subtype = media_subtype_of(format.format.pixel_layout.four_character_code());
    (media_type.subtype == subtype).then_some(format)
}

/// Whether `format` is among what `media_type` leaves open, where a zero identifier is any.
///
/// # Safety
///
/// `media_type` is null, which leaves everything open, or points at a media type.
pub(crate) unsafe fn leaves_open(
    media_type: *const AM_MEDIA_TYPE,
    format: CameraFormatAtARate,
) -> bool {
    // SAFETY: the caller's contract.
    let Some(media_type) = (unsafe { media_type.as_ref() }) else {
        return true;
    };
    let is_open = |asked: GUID, offered: GUID| asked == GUID::zeroed() || asked == offered;
    is_open(media_type.majortype, MEDIATYPE_Video)
        && is_open(
            media_type.subtype,
            media_subtype_of(format.format.pixel_layout.four_character_code()),
        )
        && media_type.formattype == GUID::zeroed()
}
