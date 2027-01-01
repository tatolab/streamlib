// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The H.265 coding tools a session turns on, each only where the driver says it writes it.

use vulkanalia::vk;

/// The optional H.265 coding tools of one session's parameter sets and slice headers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct H265CodingTools {
    /// `sps_temporal_mvp_enabled_flag`, and each P picture's `slice_temporal_mvp_enabled_flag`.
    pub(crate) temporal_motion_vector_prediction: bool,
    /// `sign_data_hiding_enabled_flag`.
    pub(crate) sign_data_hiding: bool,
    /// `entropy_coding_sync_enabled_flag`: each row of coding tree blocks can be decoded beside
    /// the one above it.
    pub(crate) wavefront_parallel_processing: bool,
}

impl H265CodingTools {
    /// Every tool `std_syntax_flags`, a driver's `VkVideoEncodeH265CapabilitiesKHR` answer,
    /// says it can write.
    pub(crate) fn the_driver_writes(std_syntax_flags: vk::VideoEncodeH265StdFlagsKHR) -> Self {
        use vk::VideoEncodeH265StdFlagsKHR as Std;
        Self {
            temporal_motion_vector_prediction: std_syntax_flags
                .contains(Std::SPS_TEMPORAL_MVP_ENABLED_FLAG_SET),
            sign_data_hiding: std_syntax_flags.contains(Std::SIGN_DATA_HIDING_ENABLED_FLAG_SET),
            wavefront_parallel_processing: std_syntax_flags
                .contains(Std::ENTROPY_CODING_SYNC_ENABLED_FLAG_SET),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vk::VideoEncodeH265StdFlagsKHR as Std;

    #[test]
    fn a_tool_is_on_only_where_the_driver_writes_its_flag() {
        for (written, tools) in [
            (Std::empty(), H265CodingTools::default()),
            (
                Std::SPS_TEMPORAL_MVP_ENABLED_FLAG_SET,
                H265CodingTools {
                    temporal_motion_vector_prediction: true,
                    ..Default::default()
                },
            ),
            (
                Std::SIGN_DATA_HIDING_ENABLED_FLAG_SET,
                H265CodingTools {
                    sign_data_hiding: true,
                    ..Default::default()
                },
            ),
            (
                Std::ENTROPY_CODING_SYNC_ENABLED_FLAG_SET,
                H265CodingTools {
                    wavefront_parallel_processing: true,
                    ..Default::default()
                },
            ),
        ] {
            assert_eq!(H265CodingTools::the_driver_writes(written), tools);
        }
    }

    /// What NVIDIA's 595.112.13 answers on an RTX 3090.
    #[test]
    fn nvidias_driver_writes_none_of_them() {
        let nvidia = Std::SAMPLE_ADAPTIVE_OFFSET_ENABLED_FLAG_SET
            | Std::LOG2_PARALLEL_MERGE_LEVEL_MINUS2
            | Std::TRANSFORM_SKIP_ENABLED_FLAG_SET
            | Std::TRANSFORM_SKIP_ENABLED_FLAG_UNSET
            | Std::PPS_SLICE_CHROMA_QP_OFFSETS_PRESENT_FLAG_SET
            | Std::TRANSQUANT_BYPASS_ENABLED_FLAG_SET
            | Std::DEBLOCKING_FILTER_OVERRIDE_ENABLED_FLAG_SET
            | Std::DEPENDENT_SLICE_SEGMENT_FLAG_SET;
        assert_eq!(
            H265CodingTools::the_driver_writes(nvidia),
            H265CodingTools::default()
        );
    }
}
