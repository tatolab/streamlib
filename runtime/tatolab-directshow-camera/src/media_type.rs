// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A camera format as the `AM_MEDIA_TYPE` DirectShow passes between filters.

use std::mem::ManuallyDrop;
use std::ptr::NonNull;

use streamlib_windows_virtual_camera_contract::camera_format::{
    CameraFormat, CameraFormatAtARate, VIDEO_INFO_HEADER_BYTES,
};
use windows::Win32::Media::DirectShow::IMediaSample;
use windows::Win32::Media::MediaFoundation::{AM_MEDIA_TYPE, FORMAT_VideoInfo, MEDIATYPE_Video};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::core::{GUID, Result};

use crate::com_boundary::copied_for_the_caller_to_free;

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

/// A `VIDEOINFOHEADER`'s bytes where another filter may read them as one.
#[repr(C, align(8))]
struct AlignedVideoInfoHeader([u8; VIDEO_INFO_HEADER_BYTES]);

/// Call `with_media_type` with `format` as a media type that lives for the call.
pub(crate) fn lending_the_media_type_of<Answer>(
    format: CameraFormatAtARate,
    with_media_type: impl FnOnce(*const AM_MEDIA_TYPE) -> Answer,
) -> Answer {
    let mut video_info_header = AlignedVideoInfoHeader(format.video_info_header());
    let media_type = media_type_of(format, video_info_header.0.as_mut_ptr());
    with_media_type(&media_type)
}

/// `format` as a media type whose format block the receiver frees with `CoTaskMemFree`.
pub(crate) fn media_type_to_give_away(format: CameraFormatAtARate) -> Result<AM_MEDIA_TYPE> {
    copied_for_the_caller_to_free(&format.video_info_header())
        .map(|header| media_type_of(format, header))
}

/// `format` as a media type the receiver frees whole, as `DeleteMediaType` does.
pub(crate) fn allocated_media_type_to_give_away(
    format: CameraFormatAtARate,
) -> Result<*mut AM_MEDIA_TYPE> {
    let media_type = media_type_to_give_away(format)?;
    let format_block = media_type.pbFormat;
    copied_for_the_caller_to_free(&[media_type]).inspect_err(|_| {
        // SAFETY: allocated above, and given to no one.
        unsafe { CoTaskMemFree(Some(format_block.cast_const().cast())) }
    })
}

/// A media type someone else allocated for this DLL to free.
pub(crate) struct MediaTypeGivenToTheCamera(NonNull<AM_MEDIA_TYPE>);

impl MediaTypeGivenToTheCamera {
    /// The one the receiver attached to `sample`, a buffer of its allocator's, or `None` where it
    /// attached none: how a display asks for later pictures in another layout.
    pub(crate) fn attached_to(sample: &IMediaSample) -> Result<Option<Self>> {
        // SAFETY: the call answers null or a media type its caller frees.
        unsafe { sample.GetMediaType() }.map(|media_type| NonNull::new(media_type).map(Self))
    }

    pub(crate) fn pixels_a_row_for(&self, format: CameraFormat) -> Option<u32> {
        // SAFETY: a media type allocated whole, freed only when `self` drops.
        unsafe { pixels_a_row_named_for(format, self.0.as_ptr()) }
    }
}

impl Drop for MediaTypeGivenToTheCamera {
    fn drop(&mut self) {
        // SAFETY: frees each part once, as `DeleteMediaType` does.
        unsafe {
            let media_type = self.0.as_ptr();
            CoTaskMemFree(Some((*media_type).pbFormat.cast_const().cast()));
            ManuallyDrop::drop(&mut (*media_type).pUnk);
            CoTaskMemFree(Some(media_type.cast_const().cast()));
        }
    }
}

/// The `VIDEOINFOHEADER` in `media_type`, or `None` where it holds another description, or none.
fn video_info_header_in(media_type: &AM_MEDIA_TYPE) -> Option<&[u8]> {
    if media_type.majortype != MEDIATYPE_Video
        || media_type.formattype != FORMAT_VideoInfo
        || media_type.pbFormat.is_null()
        || (media_type.cbFormat as usize) < VIDEO_INFO_HEADER_BYTES
    {
        return None;
    }
    // SAFETY: the format block holds at least the header, by the check above.
    Some(unsafe { std::slice::from_raw_parts(media_type.pbFormat, VIDEO_INFO_HEADER_BYTES) })
}

/// The pixels each row takes the room of where `media_type` names `format` with room to spare after
/// its rows, or `None` where it names another.
///
/// # Safety
///
/// `media_type` is null or points at a media type whose format block is `cbFormat` bytes.
pub(crate) unsafe fn pixels_a_row_named_for(
    format: CameraFormat,
    media_type: *const AM_MEDIA_TYPE,
) -> Option<u32> {
    // SAFETY: the caller's contract.
    let media_type = unsafe { media_type.as_ref() }?;
    let subtype = media_subtype_of(format.pixel_layout.four_character_code());
    if media_type.subtype != subtype {
        return None;
    }
    format.pixels_a_row_named_by(video_info_header_in(media_type)?)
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
    let header = video_info_header_in(media_type)?;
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
