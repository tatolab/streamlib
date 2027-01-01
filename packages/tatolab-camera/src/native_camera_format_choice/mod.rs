// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Which of the formats a camera offers natively a Media Foundation capture opens it in.

/// How a camera packs the pixels it sends, best first: the less there is to decode, the better.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum NativeCameraPixelLayout {
    Nv12,
    Yuy2,
    Uyvy,
    I420,
    Yv12,
    Rgb24,
    Rgb32,
    /// Each frame a JPEG, which Windows decodes on the CPU.
    Mjpeg,
}

impl NativeCameraPixelLayout {
    /// The layout's fourcc, as text.
    pub fn fourcc_name(self) -> &'static str {
        match self {
            Self::Nv12 => "NV12",
            Self::Yuy2 => "YUY2",
            Self::Uyvy => "UYVY",
            Self::I420 => "I420",
            Self::Yv12 => "YV12",
            Self::Rgb24 => "RGB24",
            Self::Rgb32 => "RGB32",
            Self::Mjpeg => "MJPG",
        }
    }
}

/// One format a camera offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NativeCameraFormat {
    /// The format's place among those its camera lists.
    pub native_media_type_index: u32,
    pub pixel_layout: NativeCameraPixelLayout,
    pub width: u32,
    pub height: u32,
    /// Frames a second, as a numerator over a denominator.
    pub frame_rate: (u32, u32),
}

impl NativeCameraFormat {
    /// Whole frames a second, rounded; `None` where the camera names no rate.
    pub fn frames_per_second(&self) -> Option<u32> {
        let (numerator, denominator) = self.frame_rate;
        (numerator > 0 && denominator > 0)
            .then(|| (u64::from(numerator) + u64::from(denominator) / 2) / u64::from(denominator))
            .and_then(|frames_per_second| u32::try_from(frames_per_second).ok())
    }
}

/// The largest format within `max_width` by `max_height`; at one size the fastest, and at one rate
/// the one with the least to decode. `None` when every format is larger.
pub fn best_native_format_within(
    offered: &[NativeCameraFormat],
    max_width: u32,
    max_height: u32,
) -> Option<NativeCameraFormat> {
    offered
        .iter()
        .filter(|format| {
            (1..=max_width).contains(&format.width) && (1..=max_height).contains(&format.height)
        })
        .min_by_key(|format| {
            (
                std::cmp::Reverse(u64::from(format.width) * u64::from(format.height)),
                std::cmp::Reverse(format.frames_per_second()),
                format.pixel_layout,
            )
        })
        .copied()
}

#[cfg(test)]
mod tests;
