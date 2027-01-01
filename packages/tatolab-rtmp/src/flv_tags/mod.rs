// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The bodies RTMP's video and audio messages carry: FLV tags of H.264 and AAC.

use bytes::{BufMut, Bytes, BytesMut};
use h264_reader::nal::sps::SeqParameterSet;
use h264_reader::nal::{Nal, RefNal};

pub const FLV_VIDEO_CODEC_ID_AVC: f64 = 7.0;
pub const FLV_AUDIO_CODEC_ID_AAC: f64 = 10.0;

const FLV_KEYFRAME_OF_AVC: u8 = 0x17;
const FLV_INTER_FRAME_OF_AVC: u8 = 0x27;
/// AAC, whose rate, sample size and channel bits FLV fixes; the configuration carries the real ones.
const FLV_AAC: u8 = 0xAF;
const FLV_PACKET_IS_CONFIGURATION: u8 = 0;
const FLV_PACKET_IS_MEDIA: u8 = 1;

const NAL_UNIT_TYPE_SEQUENCE_PARAMETER_SET: u8 = 7;
const NAL_UNIT_TYPE_PICTURE_PARAMETER_SET: u8 = 8;
const NAL_UNIT_TYPE_ACCESS_UNIT_DELIMITER: u8 = 9;

/// An access unit or a configuration FLV cannot carry.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FlvTagRefusal {
    #[error(
        "an H.264 access unit holds no start code, so it is not in the Annex B form H264Encoder writes"
    )]
    NotAnnexB,
    #[error("an H.264 keyframe carries no parameter sets ahead of it")]
    KeyframeWithoutParameterSets,
    #[error("an H.264 sequence parameter set does not read: {0}")]
    SequenceParameterSetDoesNotRead(String),
}

/// The parameter sets a keyframe carries inline, which a server takes ahead of the pictures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct H264ParameterSets {
    sequence_parameter_set: Vec<u8>,
    picture_parameter_sets: Vec<Vec<u8>>,
}

impl H264ParameterSets {
    /// The parameter sets inside `keyframe`, an Annex B access unit.
    pub fn read_from_keyframe(keyframe: &[u8]) -> Result<Self, FlvTagRefusal> {
        let nal_units = nal_units_of_annex_b(keyframe)?;
        let of_type = |wanted: u8| {
            nal_units
                .iter()
                .filter(move |nal_unit| nal_unit_type(nal_unit) == wanted)
                .map(|nal_unit| nal_unit.to_vec())
        };
        let sequence_parameter_set = of_type(NAL_UNIT_TYPE_SEQUENCE_PARAMETER_SET)
            .find(|nal_unit| nal_unit.len() >= 4)
            .ok_or(FlvTagRefusal::KeyframeWithoutParameterSets)?;
        let mut picture_parameter_sets: Vec<Vec<u8>> =
            of_type(NAL_UNIT_TYPE_PICTURE_PARAMETER_SET).collect();
        picture_parameter_sets.dedup();
        if picture_parameter_sets.is_empty() {
            return Err(FlvTagRefusal::KeyframeWithoutParameterSets);
        }
        Ok(Self {
            sequence_parameter_set,
            picture_parameter_sets,
        })
    }

    /// The picture's width and height as shown, its cropping applied.
    pub fn picture_size(&self) -> Result<(u32, u32), FlvTagRefusal> {
        let does_not_read = |why: String| FlvTagRefusal::SequenceParameterSetDoesNotRead(why);
        let nal_unit = RefNal::new(&self.sequence_parameter_set, &[], true);
        SeqParameterSet::from_bits(nal_unit.rbsp_bits())
            .map_err(|failure| does_not_read(format!("{failure:?}")))?
            .pixel_dimensions()
            .map_err(|failure| does_not_read(format!("{failure:?}")))
    }

    /// The tag that carries them, an `AVCDecoderConfigurationRecord`.
    pub fn to_configuration_tag(&self) -> Bytes {
        let sps = &self.sequence_parameter_set;
        let mut tag = BytesMut::new();
        tag.put_slice(&[
            FLV_KEYFRAME_OF_AVC,
            FLV_PACKET_IS_CONFIGURATION,
            0,
            0,
            0,
            1,
            sps[1],
            sps[2],
            sps[3],
            // Four-byte NAL unit lengths, then one sequence parameter set.
            0xFF,
            0xE1,
        ]);
        tag.put_u16(sps.len() as u16);
        tag.put_slice(sps);
        tag.put_u8(self.picture_parameter_sets.len() as u8);
        for pps in &self.picture_parameter_sets {
            tag.put_u16(pps.len() as u16);
            tag.put_slice(pps);
        }
        tag.freeze()
    }
}

/// The tag of one Annex B access unit, its parameter sets and delimiters left out.
pub fn video_tag(access_unit: &[u8], keyframe: bool) -> Result<Bytes, FlvTagRefusal> {
    let mut tag = BytesMut::with_capacity(access_unit.len() + 16);
    tag.put_slice(&[
        if keyframe {
            FLV_KEYFRAME_OF_AVC
        } else {
            FLV_INTER_FRAME_OF_AVC
        },
        FLV_PACKET_IS_MEDIA,
        // The composition offset: the encoder reorders no picture.
        0,
        0,
        0,
    ]);
    for nal_unit in nal_units_of_annex_b(access_unit)? {
        if matches!(
            nal_unit_type(nal_unit),
            NAL_UNIT_TYPE_SEQUENCE_PARAMETER_SET
                | NAL_UNIT_TYPE_PICTURE_PARAMETER_SET
                | NAL_UNIT_TYPE_ACCESS_UNIT_DELIMITER
        ) {
            continue;
        }
        tag.put_u32(nal_unit.len() as u32);
        tag.put_slice(nal_unit);
    }
    Ok(tag.freeze())
}

/// The tag that carries an `AudioSpecificConfig`.
pub fn audio_configuration_tag(audio_specific_config: &[u8]) -> Bytes {
    audio_tag_of(FLV_PACKET_IS_CONFIGURATION, audio_specific_config)
}

/// The tag of one AAC access unit with no ADTS header.
pub fn audio_tag(access_unit: &[u8]) -> Bytes {
    audio_tag_of(FLV_PACKET_IS_MEDIA, access_unit)
}

fn audio_tag_of(packet_type: u8, payload: &[u8]) -> Bytes {
    let mut tag = BytesMut::with_capacity(payload.len() + 2);
    tag.put_slice(&[FLV_AAC, packet_type]);
    tag.put_slice(payload);
    tag.freeze()
}

fn nal_unit_type(nal_unit: &[u8]) -> u8 {
    nal_unit[0] & 0x1F
}

/// The NAL units between `access_unit`'s start codes, each without the zeros that trail it.
fn nal_units_of_annex_b(access_unit: &[u8]) -> Result<Vec<&[u8]>, FlvTagRefusal> {
    let start_codes: Vec<usize> = access_unit
        .windows(3)
        .enumerate()
        .filter(|(_, bytes)| *bytes == [0, 0, 1])
        .map(|(offset, _)| offset)
        .collect();
    if start_codes.is_empty() {
        return Err(FlvTagRefusal::NotAnnexB);
    }
    let ends = start_codes[1..]
        .iter()
        .copied()
        .chain(std::iter::once(access_unit.len()));
    Ok(start_codes
        .iter()
        .zip(ends)
        .map(|(start, end)| {
            let nal_unit = &access_unit[start + 3..end];
            let length = nal_unit
                .iter()
                .rposition(|byte| *byte != 0)
                .map_or(0, |last| last + 1);
            &nal_unit[..length]
        })
        .filter(|nal_unit| !nal_unit.is_empty())
        .collect())
}

#[cfg(test)]
pub mod tests;
