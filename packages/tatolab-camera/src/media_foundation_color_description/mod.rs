// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A Media Foundation media type's color attributes, named the way `tatolab.sdk.ColorInfo` names
//! them.

use crate::captured_frame_color_description::{
    CapturedFrameColorDescription, matrix_name_of_h273_code_point,
    primaries_name_of_h273_code_point, transfer_name_of_h273_code_point,
};

/// H.273 `ColorPrimaries` code points by `MFVideoPrimaries` value, 0 where H.273 has none.
const PRIMARIES_CODE_POINT_BY_MF_VALUE: [i32; 12] = [0, 0, 1, 4, 5, 6, 7, 22, 6, 9, 10, 11];

/// H.273 `TransferCharacteristics` code points by `MFVideoTransferFunction` value, 0 where H.273
/// has none.
const TRANSFER_CODE_POINT_BY_MF_VALUE: [i32; 17] =
    [0, 8, 0, 0, 4, 1, 7, 13, 5, 9, 10, 1, 14, 14, 0, 16, 18];

/// H.273 `MatrixCoefficients` code points by `MFVideoTransferMatrix` value.
const MATRIX_CODE_POINT_BY_MF_VALUE: [i32; 6] = [0, 1, 6, 7, 9, 9];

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
            primaries: primaries_name_of_h273_code_point(code_point_of(
                &PRIMARIES_CODE_POINT_BY_MF_VALUE,
                self.video_primaries,
            )),
            transfer: transfer_name_of_h273_code_point(code_point_of(
                &TRANSFER_CODE_POINT_BY_MF_VALUE,
                self.transfer_function,
            )),
            matrix: matrix_name_of_h273_code_point(code_point_of(
                &MATRIX_CODE_POINT_BY_MF_VALUE,
                self.yuv_matrix,
            )),
            range: match self.nominal_range {
                Some(MF_NOMINAL_RANGE_0_255) => Some("full"),
                Some(MF_NOMINAL_RANGE_16_235) => Some("limited"),
                _ => None,
            },
        }
    }
}

fn code_point_of(code_point_by_mf_value: &[i32], mf_value: Option<u32>) -> i32 {
    mf_value
        .and_then(|mf_value| usize::try_from(mf_value).ok())
        .and_then(|mf_value| code_point_by_mf_value.get(mf_value))
        .copied()
        .unwrap_or(0)
}

#[cfg(test)]
mod tests;
