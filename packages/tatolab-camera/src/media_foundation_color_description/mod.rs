// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A Media Foundation media type's color attributes, named the way `tatolab.sdk.ColorInfo` names
//! them.

use crate::captured_frame_color_description::{
    CapturedFrameColorDescription, matrix_name_of_h273_code_point,
    primaries_name_of_h273_code_point, transfer_name_of_h273_code_point,
};

/// The H.273 `ColorPrimaries` code point of an `MFVideoPrimaries` value.
fn primaries_code_point(video_primaries: u32) -> Option<i32> {
    Some(match video_primaries {
        2 => 1,   // BT709
        3 => 4,   // BT470_2_SysM
        4 => 5,   // BT470_2_SysBG
        5 => 6,   // SMPTE170M
        6 => 7,   // SMPTE240M
        7 => 22,  // EBU3213
        8 => 6,   // SMPTE_C
        9 => 9,   // BT2020
        10 => 10, // XYZ
        11 => 11, // DCI_P3
        _ => return None,
    })
}

/// The H.273 `TransferCharacteristics` code point of an `MFVideoTransferFunction` value.
fn transfer_code_point(transfer_function: u32) -> Option<i32> {
    Some(match transfer_function {
        1 => 8,        // 10, linear
        4 => 4,        // 22
        5 | 11 => 1,   // 709 and 709_sym
        6 => 7,        // 240M
        7 => 13,       // sRGB
        8 => 5,        // 28
        9 => 9,        // Log_100
        10 => 10,      // Log_316
        12 | 13 => 14, // 2020_const and 2020
        15 => 16,      // 2084
        16 => 18,      // HLG
        _ => return None,
    })
}

/// The H.273 `MatrixCoefficients` code point of an `MFVideoTransferMatrix` value.
fn matrix_code_point(yuv_matrix: u32) -> Option<i32> {
    Some(match yuv_matrix {
        1 => 1,     // BT709
        2 => 6,     // BT601
        3 => 7,     // SMPTE240M
        4 | 5 => 9, // BT2020_10 and BT2020_12
        _ => return None,
    })
}

const MF_NOMINAL_RANGE_0_255: u32 = 1;
const MF_NOMINAL_RANGE_16_235: u32 = 2;

/// The color attributes a camera's media type carries, each `None` where it carries none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MediaTypeColorAttributes {
    /// `MF_MT_VIDEO_PRIMARIES`.
    pub video_primaries: Option<u32>,
    /// `MF_MT_TRANSFER_FUNCTION`.
    pub transfer_function: Option<u32>,
    /// `MF_MT_YUV_MATRIX`.
    pub yuv_matrix: Option<u32>,
    /// `MF_MT_VIDEO_NOMINAL_RANGE`.
    pub nominal_range: Option<u32>,
}

impl MediaTypeColorAttributes {
    /// The description every frame captured in this media type carries.
    pub fn color_description(&self) -> CapturedFrameColorDescription {
        CapturedFrameColorDescription {
            primaries: self
                .video_primaries
                .and_then(primaries_code_point)
                .and_then(primaries_name_of_h273_code_point),
            transfer: self
                .transfer_function
                .and_then(transfer_code_point)
                .and_then(transfer_name_of_h273_code_point),
            matrix: self
                .yuv_matrix
                .and_then(matrix_code_point)
                .and_then(matrix_name_of_h273_code_point),
            range: match self.nominal_range {
                Some(MF_NOMINAL_RANGE_0_255) => Some("full"),
                Some(MF_NOMINAL_RANGE_16_235) => Some("limited"),
                _ => None,
            },
        }
    }
}

#[cfg(test)]
mod tests;
