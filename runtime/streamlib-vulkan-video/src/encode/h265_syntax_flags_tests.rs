// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use vulkanalia::vk;

use super::h265_syntax_flags::*;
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
