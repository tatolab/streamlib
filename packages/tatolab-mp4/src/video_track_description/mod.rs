// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What an MP4 file says of its video track, read from an encoder's keyframe, and the form its
//! pictures take in the file.

use h264_reader::nal::sps::SeqParameterSet;
use h264_reader::nal::{Nal, RefNal};
use mp4_atom::{Avc1, Avcc, Codec, Colr, FixedPoint, Hvc1, HvcCArray, Hvcc, Visual};
use scuffle_h265::SpsNALUnit;

#[cfg(test)]
mod tests;

const H264_SEQUENCE_PARAMETER_SET: u8 = 7;
const H264_PICTURE_PARAMETER_SET: u8 = 8;
const H264_ACCESS_UNIT_DELIMITER: u8 = 9;

const H265_VIDEO_PARAMETER_SET: u8 = 32;
const H265_SEQUENCE_PARAMETER_SET: u8 = 33;
const H265_PICTURE_PARAMETER_SET: u8 = 34;
const H265_ACCESS_UNIT_DELIMITER: u8 = 35;

/// An H.265 sequence parameter set's two-byte header, and the byte ahead of its profile and level.
const BYTES_AHEAD_OF_THE_H265_PROFILE: usize = 3;
const BYTES_OF_THE_H265_PROFILE_AND_LEVEL: usize = 12;

/// The codecs a video track is written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoCodec {
    H264,
    H265,
}

/// Encoded video an MP4 file cannot hold.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EncodedVideoRefusal {
    #[error("a picture holds no start code, so it is not in the Annex B form the encoders write")]
    NotAnnexB,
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
    pub codec: VideoCodec,
    pub width: u16,
    pub height: u16,
    parameter_sets: ParameterSets,
    color: Option<Colr>,
    h265_profile_and_format: Option<H265ProfileAndFormat>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct ParameterSets {
    video: Vec<Vec<u8>>,
    sequence: Vec<Vec<u8>>,
    picture: Vec<Vec<u8>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct H265ProfileAndFormat {
    profile_and_level: [u8; BYTES_OF_THE_H265_PROFILE_AND_LEVEL],
    chroma_format_idc: u8,
    bit_depth_luma_minus8: u8,
    bit_depth_chroma_minus8: u8,
    temporal_layers: u8,
    temporal_id_nested: bool,
}

impl VideoTrackDescription {
    /// Reads the parameter sets inside `keyframe`, an Annex B access unit.
    pub fn read_from_keyframe(
        codec: VideoCodec,
        keyframe: &[u8],
    ) -> Result<Self, EncodedVideoRefusal> {
        let mut parameter_sets = ParameterSets::default();
        for nal_unit in nal_units_of_annex_b(keyframe)? {
            let sets = match (codec, nal_unit_type(codec, nal_unit)) {
                (VideoCodec::H264, H264_SEQUENCE_PARAMETER_SET)
                | (VideoCodec::H265, H265_SEQUENCE_PARAMETER_SET) => &mut parameter_sets.sequence,
                (VideoCodec::H264, H264_PICTURE_PARAMETER_SET)
                | (VideoCodec::H265, H265_PICTURE_PARAMETER_SET) => &mut parameter_sets.picture,
                (VideoCodec::H265, H265_VIDEO_PARAMETER_SET) => &mut parameter_sets.video,
                _ => continue,
            };
            if !sets.iter().any(|set| set == nal_unit) {
                sets.push(nal_unit.to_vec());
            }
        }
        let Some(sequence_parameter_set) = parameter_sets.sequence.first().cloned() else {
            return Err(EncodedVideoRefusal::KeyframeWithoutParameterSets);
        };
        if parameter_sets.picture.is_empty()
            || (codec == VideoCodec::H265 && parameter_sets.video.is_empty())
        {
            return Err(EncodedVideoRefusal::KeyframeWithoutParameterSets);
        }
        match codec {
            VideoCodec::H264 => Self::of_h264(&sequence_parameter_set, parameter_sets),
            VideoCodec::H265 => Self::of_h265(&sequence_parameter_set, parameter_sets),
        }
    }

    fn of_h264(
        sequence_parameter_set: &[u8],
        parameter_sets: ParameterSets,
    ) -> Result<Self, EncodedVideoRefusal> {
        if sequence_parameter_set.len() < 4 {
            return Err(does_not_read("it ends before its level"));
        }
        let nal_unit = RefNal::new(sequence_parameter_set, &[], true);
        let read = SeqParameterSet::from_bits(nal_unit.rbsp_bits())
            .map_err(|failure| does_not_read(format!("{failure:?}")))?;
        let (width, height) = read
            .pixel_dimensions()
            .map_err(|failure| does_not_read(format!("{failure:?}")))?;
        let (width, height) = picture_size_an_mp4_states(width.into(), height.into())?;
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
            codec: VideoCodec::H264,
            width,
            height,
            parameter_sets,
            color,
            h265_profile_and_format: None,
        })
    }

    fn of_h265(
        sequence_parameter_set: &[u8],
        parameter_sets: ParameterSets,
    ) -> Result<Self, EncodedVideoRefusal> {
        let profile_and_level = without_emulation_prevention(sequence_parameter_set)
            .skip(BYTES_AHEAD_OF_THE_H265_PROFILE)
            .take(BYTES_OF_THE_H265_PROFILE_AND_LEVEL)
            .collect::<Vec<u8>>()
            .try_into()
            .map_err(|_| does_not_read("it ends before its level"))?;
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
            codec: VideoCodec::H265,
            width,
            height,
            parameter_sets,
            color,
            h265_profile_and_format: Some(H265ProfileAndFormat {
                profile_and_level,
                chroma_format_idc: read.chroma_format_idc,
                bit_depth_luma_minus8: read.bit_depth_y() - 8,
                bit_depth_chroma_minus8: read.bit_depth_c() - 8,
                temporal_layers: ((sequence_parameter_set[2] >> 1) & 0b111) + 1,
                temporal_id_nested: read.sps_temporal_id_nesting_flag,
            }),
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
        let Some(h265) = &self.h265_profile_and_format else {
            let sequence_parameter_set = &self.parameter_sets.sequence[0];
            return Codec::Avc1(Avc1 {
                visual,
                avcc: Avcc {
                    configuration_version: 1,
                    avc_profile_indication: sequence_parameter_set[1],
                    profile_compatibility: sequence_parameter_set[2],
                    avc_level_indication: sequence_parameter_set[3],
                    length_size: 4,
                    sequence_parameter_sets: self.parameter_sets.sequence.clone(),
                    picture_parameter_sets: self.parameter_sets.picture.clone(),
                    ext: None,
                },
                btrt: None,
                colr,
                pasp: None,
                taic: None,
                fiel: None,
                spatial: None,
            });
        };
        let profile = &h265.profile_and_level;
        let all_of = |nal_unit_type: u8, sets: &[Vec<u8>]| HvcCArray {
            completeness: true,
            nal_unit_type,
            nalus: sets.to_vec(),
        };
        Codec::Hvc1(Hvc1 {
            visual,
            hvcc: Hvcc {
                configuration_version: 1,
                general_profile_space: profile[0] >> 6,
                general_tier_flag: profile[0] & 0b10_0000 != 0,
                general_profile_idc: profile[0] & 0b1_1111,
                general_profile_compatibility_flags: [
                    profile[1], profile[2], profile[3], profile[4],
                ],
                general_constraint_indicator_flags: [
                    profile[5],
                    profile[6],
                    profile[7],
                    profile[8],
                    profile[9],
                    profile[10],
                ],
                general_level_idc: profile[11],
                min_spatial_segmentation_idc: 0,
                parallelism_type: 0,
                chroma_format_idc: h265.chroma_format_idc,
                bit_depth_luma_minus8: h265.bit_depth_luma_minus8,
                bit_depth_chroma_minus8: h265.bit_depth_chroma_minus8,
                avg_frame_rate: 0,
                constant_frame_rate: 0,
                num_temporal_layers: h265.temporal_layers,
                temporal_id_nested: h265.temporal_id_nested,
                length_size_minus_one: 3,
                arrays: vec![
                    all_of(H265_VIDEO_PARAMETER_SET, &self.parameter_sets.video),
                    all_of(H265_SEQUENCE_PARAMETER_SET, &self.parameter_sets.sequence),
                    all_of(H265_PICTURE_PARAMETER_SET, &self.parameter_sets.picture),
                ],
            },
            lhvc: None,
            btrt: None,
            colr,
            pasp: None,
            taic: None,
            fiel: None,
            ccst: None,
            spatial: None,
        })
    }
}

/// `access_unit`, in Annex B form, as an MP4 sample: each NAL unit after its length, the parameter
/// sets and delimiters left out.
pub fn picture_sample(
    codec: VideoCodec,
    access_unit: &[u8],
) -> Result<Vec<u8>, EncodedVideoRefusal> {
    let mut sample = Vec::with_capacity(access_unit.len() + 16);
    for nal_unit in nal_units_of_annex_b(access_unit)? {
        let left_out = match codec {
            VideoCodec::H264 => matches!(
                nal_unit_type(codec, nal_unit),
                H264_SEQUENCE_PARAMETER_SET
                    | H264_PICTURE_PARAMETER_SET
                    | H264_ACCESS_UNIT_DELIMITER
            ),
            VideoCodec::H265 => matches!(
                nal_unit_type(codec, nal_unit),
                H265_VIDEO_PARAMETER_SET
                    | H265_SEQUENCE_PARAMETER_SET
                    | H265_PICTURE_PARAMETER_SET
                    | H265_ACCESS_UNIT_DELIMITER
            ),
        };
        if !left_out {
            sample.extend_from_slice(&(nal_unit.len() as u32).to_be_bytes());
            sample.extend_from_slice(nal_unit);
        }
    }
    Ok(sample)
}

fn nal_unit_type(codec: VideoCodec, nal_unit: &[u8]) -> u8 {
    match codec {
        VideoCodec::H264 => nal_unit[0] & 0x1F,
        VideoCodec::H265 => (nal_unit[0] >> 1) & 0x3F,
    }
}

/// The NAL units of an Annex B byte stream, none of them empty.
fn nal_units_of_annex_b(access_unit: &[u8]) -> Result<Vec<&[u8]>, EncodedVideoRefusal> {
    let mut nal_units = Vec::new();
    let mut opened_at = None;
    let mut at = 0;
    while at + 3 <= access_unit.len() {
        if access_unit[at + 2] > 1 {
            at += 3;
        } else if access_unit[at..at + 3] == [0, 0, 1] {
            if let Some(opened_at) = opened_at {
                nal_units.push(without_trailing_zeros(&access_unit[opened_at..at]));
            }
            opened_at = Some(at + 3);
            at += 3;
        } else {
            at += 1;
        }
    }
    let opened_at = opened_at.ok_or(EncodedVideoRefusal::NotAnnexB)?;
    nal_units.push(without_trailing_zeros(&access_unit[opened_at..]));
    nal_units.retain(|nal_unit| !nal_unit.is_empty());
    Ok(nal_units)
}

/// A NAL unit never ends in a zero byte: those after it belong to the next start code.
fn without_trailing_zeros(nal_unit: &[u8]) -> &[u8] {
    let end = nal_unit
        .iter()
        .rposition(|byte| *byte != 0)
        .map_or(0, |last| last + 1);
    &nal_unit[..end]
}

/// The bytes of a NAL unit with each `00 00 03` read as the `00 00` it stands for.
fn without_emulation_prevention(nal_unit: &[u8]) -> impl Iterator<Item = u8> + '_ {
    let mut zeros_before = 0;
    nal_unit.iter().copied().filter(move |byte| {
        let is_prevention = zeros_before >= 2 && *byte == 3;
        zeros_before = if *byte == 0 { zeros_before + 1 } else { 0 };
        !is_prevention
    })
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
