// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The video output settings an AVFoundation capture session delivers by.

use std::sync::OnceLock;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_core_foundation::CFString;
use objc2_core_video::{
    CVPixelFormatDescriptionArrayCreateWithAllPixelFormatTypes, kCVPixelBufferHeightKey,
    kCVPixelBufferIOSurfacePropertiesKey, kCVPixelBufferPixelFormatTypeKey, kCVPixelBufferWidthKey,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString};

use crate::avfoundation_camera_capture::NegotiatedAvFoundationCaptureFormat;

/// Build CoreVideo's pixel-format dictionary once, before any session asks
/// for a format: CoreVideo builds it lazily and unguarded, and two threads
/// building it at once crash.
pub(crate) fn ensure_core_video_pixel_format_dictionary_is_built() {
    static BUILT: OnceLock<()> = OnceLock::new();
    BUILT.get_or_init(|| {
        let _every_pixel_format_description =
            CVPixelFormatDescriptionArrayCreateWithAllPixelFormatTypes(None);
    });
}

/// The output settings that make every delivered buffer IOSurface-backed, in
/// the negotiated pixel format, at the negotiated extent.
pub(crate) fn video_settings_delivering(
    format: &NegotiatedAvFoundationCaptureFormat,
) -> Retained<NSDictionary<NSString, AnyObject>> {
    // SAFETY: the keys are CoreVideo-exported constants, and a `CFString` is
    // toll-free bridged to `NSString`.
    let key = |cf_key: &CFString| -> &NSString { unsafe { &*(cf_key as *const CFString).cast() } };
    // SAFETY: as above.
    let (pixel_format_key, width_key, height_key, iosurface_properties_key) = unsafe {
        (
            key(kCVPixelBufferPixelFormatTypeKey),
            key(kCVPixelBufferWidthKey),
            key(kCVPixelBufferHeightKey),
            key(kCVPixelBufferIOSurfacePropertiesKey),
        )
    };
    let pixel_format = NSNumber::new_u32(format.core_video_pixel_format);
    let width = NSNumber::new_u32(format.width);
    let height = NSNumber::new_u32(format.height);
    let no_iosurface_properties = NSDictionary::<NSString, AnyObject>::new();
    NSDictionary::from_slices(
        &[
            pixel_format_key,
            width_key,
            height_key,
            iosurface_properties_key,
        ],
        &[
            pixel_format.as_ref(),
            width.as_ref(),
            height.as_ref(),
            no_iosurface_properties.as_ref(),
        ],
    )
}
