// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What an MP4 file says of its video track, read from an encoder's keyframe.

use h264_reader::nal::sps::{ChromaFormat, SeqParameterSet};
use h264_reader::nal::{Nal, RefNal};
use mp4_atom::{Avc1, Avcc, AvccExt, Codec, Colr, FixedPoint, Hvc1, HvcCArray, Hvcc, Visual};
use scuffle_h265::SpsNALUnit;
use streamlib_video_bitstream::VideoCodecElementaryStream;
use streamlib_video_bitstream::annex_b_access_unit::{
    NAL_UNIT_LENGTH_PREFIX_BYTES, ParameterSetsFromAnnexBAccessUnit,
};
use streamlib_video_bitstream::h264_sequence_parameter_set::H264ProfileAndLevelFromSequenceParameterSet;
use streamlib_video_bitstream::h265_sequence_parameter_set::{
    ProfileTierLevel, h265_profile_tier_level_from_sequence_parameter_set_nal_unit,
};

#[cfg(test)]
mod tests;

const H265_VIDEO_PARAMETER_SET: u8 = 32;
const H265_SEQUENCE_PARAMETER_SET: u8 = 33;
const H265_PICTURE_PARAMETER_SET: u8 = 34;

/// The H.264 profiles whose `avcC` states the chroma format and the bit depths: High, High 10,
/// High 4:2:2 and High 4:4:4.
const H264_PROFILES_THAT_STATE_THEIR_FORMAT: [u8; 4] = [100, 110, 122, 244];

/// Encoded video an MP4 file cannot hold.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EncodedVideoRefusal {
    #[error("a keyframe carries no parameter sets ahead of it")]
    KeyframeWithoutParameterSets,
    #[error("a sequence parameter set does not read: {0}")]
    SequenceParameterSetDoesNotRead(String),
    #[error("a picture of {width}x{height} is larger than an MP4 file states")]
    PictureTooLarge { width: u64, height: u64 },
}

/// What a file says of its video track ahead of the pictures. Two keyframes that describe the same
/// track go in one file.
#[derive(Debug, Clone, PartialEq)]
pub struct VideoTrackDescription {
    pub width: u16,
    pub height: u16,
    parameter_sets: ParameterSetsFromAnnexBAccessUnit,
    color: Option<Colr>,
    profile_and_format: ProfileAndFormat,
}

#[derive(Debug, Clone, PartialEq)]
enum ProfileAndFormat {
    H264 {
        profile_and_level: H264ProfileAndLevelFromSequenceParameterSet,
        format: Option<AvccExt>,
    },
    H265 {
        profile_tier_level: ProfileTierLevel,
        chroma_format_idc: u8,
        bit_depth_luma_minus8: u8,
        bit_depth_chroma_minus8: u8,
        temporal_layers: u8,
        temporal_id_nested: bool,
    },
}

impl VideoTrackDescription {
    /// The track of an encoder whose keyframe carried `parameter_sets`.
    pub fn of_a_keyframe(
        codec: VideoCodecElementaryStream,
        parameter_sets: ParameterSetsFromAnnexBAccessUnit,
    ) -> Result<Self, EncodedVideoRefusal> {
        if !parameter_sets.is_complete_for(codec) {
            return Err(EncodedVideoRefusal::KeyframeWithoutParameterSets);
        }
        let sequence_parameter_set = parameter_sets.sequence_parameter_set_nal_units[0].clone();
        match codec {
            VideoCodecElementaryStream::H264 => {
                Self::of_h264(&sequence_parameter_set, parameter_sets)
            }
            VideoCodecElementaryStream::H265 => {
                Self::of_h265(&sequence_parameter_set, parameter_sets)
            }
        }
    }

    fn of_h264(
        sequence_parameter_set: &[u8],
        parameter_sets: ParameterSetsFromAnnexBAccessUnit,
    ) -> Result<Self, EncodedVideoRefusal> {
        let profile_and_level =
            H264ProfileAndLevelFromSequenceParameterSet::parse_from_sequence_parameter_set_nal_unit(
                sequence_parameter_set,
            )
            .ok_or_else(|| does_not_read("it ends before its level"))?;
        let nal_unit = RefNal::new(sequence_parameter_set, &[], true);
        let read = SeqParameterSet::from_bits(nal_unit.rbsp_bits())
            .map_err(|failure| does_not_read(format!("{failure:?}")))?;
        let (width, height) = read
            .pixel_dimensions()
            .map_err(|failure| does_not_read(format!("{failure:?}")))?;
        let (width, height) = picture_size_an_mp4_states(width.into(), height.into())?;
        let format = H264_PROFILES_THAT_STATE_THEIR_FORMAT
            .contains(&profile_and_level.profile_idc)
            .then(|| AvccExt {
                chroma_format: match read.chroma_info.chroma_format {
                    ChromaFormat::Monochrome => 0,
                    ChromaFormat::YUV420 => 1,
                    ChromaFormat::YUV422 => 2,
                    ChromaFormat::YUV444 => 3,
                    ChromaFormat::Invalid(chroma_format_idc) => chroma_format_idc as u8,
                },
                bit_depth_luma: read.chroma_info.bit_depth_luma_minus8 + 8,
                bit_depth_chroma: read.chroma_info.bit_depth_chroma_minus8 + 8,
                sequence_parameter_sets_ext: Vec::new(),
            });
        let signal = read
            .vui_parameters
            .and_then(|vui_parameters| vui_parameters.video_signal_type);
        let color = signal.and_then(|signal| {
            let description = signal.colour_description?;
            Some(Colr::Nclx {
                colour_primaries: description.colour_primaries.into(),
                transfer_characteristics: description.transfer_characteristics.into(),
                matrix_coefficients: description.matrix_coefficients.into(),
                full_range_flag: signal.video_full_range_flag,
            })
        });
        Ok(Self {
            width,
            height,
            parameter_sets,
            color,
            profile_and_format: ProfileAndFormat::H264 {
                profile_and_level,
                format,
            },
        })
    }

    fn of_h265(
        sequence_parameter_set: &[u8],
        parameter_sets: ParameterSetsFromAnnexBAccessUnit,
    ) -> Result<Self, EncodedVideoRefusal> {
        let profile_tier_level =
            h265_profile_tier_level_from_sequence_parameter_set_nal_unit(sequence_parameter_set)
                .ok_or_else(|| does_not_read("it ends before its level"))?;
        let read = SpsNALUnit::parse(sequence_parameter_set)
            .map_err(|failure| does_not_read(failure.to_string()))?
            .rbsp;
        let (width, height) =
            picture_size_an_mp4_states(read.cropped_width(), read.cropped_height())?;
        let color = read.vui_parameters.as_ref().and_then(|vui_parameters| {
            const UNSPECIFIED: u8 = 2;
            let signal = &vui_parameters.video_signal_type;
            (signal.colour_primaries != UNSPECIFIED).then(|| Colr::Nclx {
                colour_primaries: signal.colour_primaries.into(),
                transfer_characteristics: signal.transfer_characteristics.into(),
                matrix_coefficients: signal.matrix_coeffs.into(),
                full_range_flag: signal.video_full_range_flag,
            })
        });
        Ok(Self {
            width,
            height,
            parameter_sets,
            color,
            profile_and_format: ProfileAndFormat::H265 {
                profile_tier_level,
                chroma_format_idc: read.chroma_format_idc,
                bit_depth_luma_minus8: read.bit_depth_y() - 8,
                bit_depth_chroma_minus8: read.bit_depth_c() - 8,
                temporal_layers: ((sequence_parameter_set[2] >> 1) & 0b111) + 1,
                temporal_id_nested: read.sps_temporal_id_nesting_flag,
            },
        })
    }

    /// The sample entry that opens the track: `avc1` or `hvc1`, its parameter sets inside.
    pub fn sample_entry(&self) -> Codec {
        let visual = Visual {
            data_reference_index: 1,
            width: self.width,
            height: self.height,
            horizresolution: FixedPoint::from(72),
            vertresolution: FixedPoint::from(72),
            ..Visual::default()
        };
        let colr = self.color.iter().cloned().collect();
        let ParameterSetsFromAnnexBAccessUnit {
            video_parameter_set_nal_units: video,
            sequence_parameter_set_nal_units: sequence,
            picture_parameter_set_nal_units: picture,
        } = &self.parameter_sets;
        match &self.profile_and_format {
            ProfileAndFormat::H264 {
                profile_and_level,
                format,
            } => Codec::Avc1(Avc1 {
                visual,
                avcc: Avcc {
                    configuration_version: 1,
                    avc_profile_indication: profile_and_level.profile_idc,
                    profile_compatibility: profile_and_level.constraint_set_flags,
                    avc_level_indication: profile_and_level.level_idc,
                    length_size: NAL_UNIT_LENGTH_PREFIX_BYTES,
                    sequence_parameter_sets: sequence.clone(),
                    picture_parameter_sets: picture.clone(),
                    ext: format.clone(),
                },
                btrt: None,
                colr,
                pasp: None,
                taic: None,
                fiel: None,
                spatial: None,
            }),
            ProfileAndFormat::H265 {
                profile_tier_level: profile,
                chroma_format_idc,
                bit_depth_luma_minus8,
                bit_depth_chroma_minus8,
                temporal_layers,
                temporal_id_nested,
            } => Codec::Hvc1(Hvc1 {
                visual,
                hvcc: Hvcc {
                    configuration_version: 1,
                    general_profile_space: profile.general_profile_space,
                    general_tier_flag: profile.general_tier_flag,
                    general_profile_idc: profile.general_profile_idc as u8,
                    general_profile_compatibility_flags: profile
                        .general_profile_compatibility_flags,
                    general_constraint_indicator_flags: profile.general_constraint_indicator_flags,
                    general_level_idc: profile.general_level_idc_in_the_bitstream,
                    min_spatial_segmentation_idc: 0,
                    parallelism_type: 0,
                    chroma_format_idc: *chroma_format_idc,
                    bit_depth_luma_minus8: *bit_depth_luma_minus8,
                    bit_depth_chroma_minus8: *bit_depth_chroma_minus8,
                    avg_frame_rate: 0,
                    constant_frame_rate: 0,
                    num_temporal_layers: *temporal_layers,
                    temporal_id_nested: *temporal_id_nested,
                    length_size_minus_one: NAL_UNIT_LENGTH_PREFIX_BYTES - 1,
                    arrays: [
                        (H265_VIDEO_PARAMETER_SET, video),
                        (H265_SEQUENCE_PARAMETER_SET, sequence),
                        (H265_PICTURE_PARAMETER_SET, picture),
                    ]
                    .map(|(nal_unit_type, sets)| HvcCArray {
                        completeness: true,
                        nal_unit_type,
                        nalus: sets.clone(),
                    })
                    .to_vec(),
                },
                lhvc: None,
                btrt: None,
                colr,
                pasp: None,
                taic: None,
                fiel: None,
                ccst: None,
                spatial: None,
            }),
        }
    }
}

fn picture_size_an_mp4_states(width: u64, height: u64) -> Result<(u16, u16), EncodedVideoRefusal> {
    match (u16::try_from(width), u16::try_from(height)) {
        (Ok(width), Ok(height)) => Ok((width, height)),
        _ => Err(EncodedVideoRefusal::PictureTooLarge { width, height }),
    }
}

fn does_not_read(why: impl Into<String>) -> EncodedVideoRefusal {
    EncodedVideoRefusal::SequenceParameterSetDoesNotRead(why.into())
}
