// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::io::{Cursor, Read, Write};

use streamlib_consumer_rhi::{H273ColorVui, PixelFormat};
use streamlib_vulkan_video::{DecodedPictureSampleFormat, OwnedDecodedPictureMemoryHandle};

use crate::VideoCodecNodeIdentity;
use crate::encoded_video_publication::EncodedFramesCollected;
use crate::encoded_video_publication::EncodedVideoAccessUnit;
use crate::video_codec_host_protocol::{
    DecodedPictureBufferInTheHost, DecodedPictureSamplesInTheHost,
    VIDEO_CODEC_HOST_PROTOCOL_VERSION, VideoAccessUnitDecoded, VideoAccessUnitToDecode,
    VideoCodecHostConnection, VideoCodecHostReply, VideoCodecHostRequest, VideoDecodeGroupStart,
    VideoDecodeSessionRequest, VideoEncodeSessionRequest, VideoPictureDecodedInTheHost,
};
use crate::video_codec_host_socket::{VideoCodecHostSocket, lend_a_memory_handle};
use crate::video_decoder_settings::VideoDecoderSettings;
use crate::video_encode_on_a_device::{
    VideoEncodeAnswer, VideoFrameEncodeOutcome, VideoFrameEncoded, VideoFrameToEncode,
};
use crate::video_encoder_settings::VideoEncoderSettings;

fn a_frame() -> VideoFrameToEncode {
    VideoFrameToEncode {
        surface_id: "pool:3".to_string(),
        width: 1920,
        height: 1080,
        timestamp_ns: -7,
        color_vui: H273ColorVui {
            primaries: Some(1),
            transfer: Some(13),
            matrix: None,
            full_range: Some(true),
        },
        produce_done_value: 9,
    }
}

/// Send each of `messages` on one connection, then read them back on
/// another over the bytes written.
fn read_back<Message>(messages: &[Message]) -> Vec<Option<Message>>
where
    Message: serde::Serialize + serde::de::DeserializeOwned,
{
    let mut sending = VideoCodecHostConnection::over(Cursor::new(Vec::new()));
    for message in messages {
        sending.send(message).unwrap();
    }
    let written = std::mem::take(sending.socket_mut().get_mut());
    let mut receiving = VideoCodecHostConnection::over(Cursor::new(written));
    (0..=messages.len())
        .map(|_| receiving.receive::<Message>().unwrap())
        .collect()
}

#[test]
fn a_session_and_a_frame_cross_as_they_were_sent() {
    let requests = vec![
        VideoCodecHostRequest::OpenEncodeSession(VideoEncodeSessionRequest {
            protocol_version: VIDEO_CODEC_HOST_PROTOCOL_VERSION,
            elementary_stream: VideoCodecNodeIdentity::H265_ENCODER
                .elementary_stream
                .into(),
            settings: VideoEncoderSettings {
                fps: Some(30),
                bitrate_bps: Some(6_000_000),
                ..Default::default()
            },
            vulkan_device_uuid: [9; 16],
            surface_share_socket_path: "/run/surface-share.sock".to_string(),
        }),
        VideoCodecHostRequest::EncodeFrame {
            frame: a_frame(),
            as_a_sync_point: true,
        },
    ];
    let received = read_back(&requests);
    assert_eq!(
        &received[..2],
        &[Some(requests[0].clone()), Some(requests[1].clone())]
    );
    assert_eq!(
        received[2], None,
        "a socket closed between messages reads as the end"
    );
    let VideoCodecHostRequest::OpenEncodeSession(session) = &requests[0] else {
        unreachable!()
    };
    assert_eq!(
        session.elementary_stream.encoder_node(),
        VideoCodecNodeIdentity::H265_ENCODER
    );
}

/// An answer carrying `the_frame_sent` and nothing read back.
fn answering(the_frame_sent: Option<Result<VideoFrameEncodeOutcome, String>>) -> VideoEncodeAnswer {
    VideoEncodeAnswer {
        the_frame_sent,
        frames_encoded: Vec::new(),
        frames_not_encoded: Vec::new(),
        frames_in_flight: 0,
    }
}

#[test]
fn an_encode_comes_back_as_the_host_coded_it() {
    let frame_encoded = |timestamp_ns, minted_a_session| VideoFrameEncoded {
        timestamp_ns,
        access_units: vec![EncodedVideoAccessUnit {
            annex_b_access_unit_bytes: vec![0, 0, 0, 1, 0x67, 0x42],
            is_sync_point: minted_a_session,
        }],
        coded_extent: (1920, 1088),
        minted_a_session,
        nanoseconds_on_the_encoder: minted_a_session.then_some(1_900_000),
    };
    let answers = [
        VideoEncodeAnswer {
            the_frame_sent: Some(Ok(VideoFrameEncodeOutcome::Submitted)),
            frames_encoded: vec![frame_encoded(-7, true), frame_encoded(26, false)],
            frames_not_encoded: vec!["frame 2 did not finish encoding".to_string()],
            frames_in_flight: 2,
        },
        answering(Some(Ok(VideoFrameEncodeOutcome::NotCheckedOut))),
        answering(Some(Ok(VideoFrameEncodeOutcome::DiscardedWithoutASession))),
        answering(Some(Ok(VideoFrameEncodeOutcome::RefusedForItsFormat {
            refusal: "H264Encoder: surface \"s\" is a rgba16_float texture".to_string(),
        }))),
        answering(Some(Err(
            "H264Encoder: encode failed: device lost".to_string()
        ))),
        answering(None),
    ];
    let replies: Vec<VideoCodecHostReply> = answers
        .iter()
        .cloned()
        .map(VideoCodecHostReply::Encode)
        .collect();
    for (reply, answer) in read_back(&replies).into_iter().zip(answers) {
        assert_eq!(reply.unwrap().into_the_encode(), Ok(answer));
    }
}

#[test]
fn an_answer_names_every_refusal_it_carries() {
    let answer = VideoEncodeAnswer {
        the_frame_sent: Some(Err("the frame sent".to_string())),
        frames_not_encoded: vec!["an earlier frame".to_string()],
        ..answering(None)
    };
    assert_eq!(
        answer.refusals().collect::<Vec<_>>(),
        ["the frame sent", "an earlier frame"]
    );
}

#[test]
fn a_collection_crosses_as_it_was_sent() {
    let requests = [
        EncodedFramesCollected::EveryFrameInFlight,
        EncodedFramesCollected::ThoseFinished,
    ]
    .map(|collected| VideoCodecHostRequest::CollectEncodedFrames { collected });
    let received = read_back(&requests);
    assert_eq!(
        &received[..2],
        &[Some(requests[0].clone()), Some(requests[1].clone())]
    );
}

#[test]
fn a_session_opening_is_not_taken_for_an_encode() {
    let refusal = VideoCodecHostReply::SessionOpened {
        device_name: "NVIDIA GeForce RTX 3090".to_string(),
    }
    .into_the_encode()
    .unwrap_err();
    assert_eq!(
        refusal,
        "the video codec host answered a frame as a session's opening"
    );
}

/// A socket whose reads come from `incoming` and whose writes are kept.
struct ScriptedSocket {
    incoming: Cursor<Vec<u8>>,
}

impl Read for ScriptedSocket {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        self.incoming.read(buffer)
    }
}

impl Write for ScriptedSocket {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_message_longer_than_the_protocol_carries_is_refused_unread() {
    let mut connection = VideoCodecHostConnection::over(ScriptedSocket {
        incoming: Cursor::new(u32::MAX.to_le_bytes().to_vec()),
    });
    let refusal = connection.receive::<VideoCodecHostReply>().unwrap_err();
    assert!(
        refusal
            .to_string()
            .contains("longer than the 67108864 bytes the video codec host protocol carries"),
        "{refusal}"
    );
}

fn a_decoded_picture(slot_index: usize, sent_with_it: bool) -> VideoPictureDecodedInTheHost {
    VideoPictureDecodedInTheHost {
        picture_buffer: DecodedPictureBufferInTheHost {
            generation: 2,
            slot_index,
            allocation_byte_size: 3_133_440,
            #[cfg(target_os = "windows")]
            memory_type_index: 3,
        },
        picture_buffer_is_sent_with_it: sent_with_it,
        width: 1920,
        height: 1080,
        plane_offsets_bytes: [0, 2_088_960],
        plane_strides_bytes: [1920, 1920],
        samples: DecodedPictureSamplesInTheHost::EightBitNv12,
        color_vui: H273ColorVui {
            primaries: Some(1),
            transfer: Some(1),
            matrix: Some(1),
            full_range: Some(false),
        },
        nanoseconds_on_the_decoder: sent_with_it.then_some(700_000),
    }
}

/// A 10-bit picture: a 1920x1080 window inside a 1920x1088 P010 picture.
fn a_ten_bit_decoded_picture() -> VideoPictureDecodedInTheHost {
    VideoPictureDecodedInTheHost {
        picture_buffer: DecodedPictureBufferInTheHost {
            generation: 3,
            slot_index: 0,
            allocation_byte_size: 1920 * 1088 * 3,
            #[cfg(target_os = "windows")]
            memory_type_index: 3,
        },
        plane_offsets_bytes: [0, 1920 * 2 * 1088],
        plane_strides_bytes: [1920 * 2, 1920 * 2],
        samples: DecodedPictureSamplesInTheHost::TenBitP010,
        ..a_decoded_picture(0, true)
    }
}

#[test]
fn a_ten_bit_picture_crosses_with_its_samples_named() {
    let decoded = VideoAccessUnitDecoded {
        pictures: vec![a_ten_bit_decoded_picture(), a_decoded_picture(1, true)],
    };
    let replies = vec![VideoCodecHostReply::Decode(decoded.clone())];
    let read: Vec<_> = read_back(&replies).into_iter().flatten().collect();
    assert_eq!(read, replies);
    let VideoCodecHostReply::Decode(read_decoded) = &read[0] else {
        panic!("a decode reply reads back as one");
    };
    assert_eq!(
        read_decoded.pictures[0].samples,
        DecodedPictureSamplesInTheHost::TenBitP010
    );
    assert_eq!(
        read_decoded.pictures[1].samples,
        DecodedPictureSamplesInTheHost::EightBitNv12
    );
}

#[test]
fn ten_bit_samples_are_adopted_as_p010_and_converted_into_rgba16_float() {
    let limited = H273ColorVui {
        full_range: Some(false),
        ..H273ColorVui::default()
    };
    let full = H273ColorVui {
        full_range: Some(true),
        ..H273ColorVui::default()
    };
    let unstated = H273ColorVui::default();
    let ten_bit = DecodedPictureSamplesInTheHost::TenBitP010;
    assert_eq!(
        ten_bit.pixel_format_at_the_range_of(&limited),
        PixelFormat::P010VideoRange
    );
    assert_eq!(
        ten_bit.pixel_format_at_the_range_of(&unstated),
        PixelFormat::P010VideoRange
    );
    assert_eq!(
        ten_bit.pixel_format_at_the_range_of(&full),
        PixelFormat::P010FullRange
    );
    assert_eq!(
        ten_bit.decoded_picture_output_pool().texture_format,
        "rgba16_float"
    );
    let eight_bit = DecodedPictureSamplesInTheHost::EightBitNv12;
    assert_eq!(
        eight_bit.pixel_format_at_the_range_of(&limited),
        PixelFormat::Nv12VideoRange
    );
    assert_eq!(
        eight_bit.pixel_format_at_the_range_of(&full),
        PixelFormat::Nv12FullRange
    );
    assert_eq!(
        eight_bit.decoded_picture_output_pool().texture_format,
        "rgba8_unorm"
    );
    assert_ne!(
        eight_bit.decoded_picture_output_pool().pool_key,
        ten_bit.decoded_picture_output_pool().pool_key,
        "a pool holds textures of one format"
    );
}

#[test]
fn the_decoders_sample_formats_cross_as_the_samples_they_name() {
    assert_eq!(
        DecodedPictureSamplesInTheHost::from(DecodedPictureSampleFormat::EightBitNv12),
        DecodedPictureSamplesInTheHost::EightBitNv12
    );
    assert_eq!(
        DecodedPictureSamplesInTheHost::from(DecodedPictureSampleFormat::TenBitP010),
        DecodedPictureSamplesInTheHost::TenBitP010
    );
}

#[test]
fn a_decode_session_and_its_access_units_cross_as_they_were_sent() {
    let requests = vec![
        VideoCodecHostRequest::OpenDecodeSession(VideoDecodeSessionRequest {
            protocol_version: VIDEO_CODEC_HOST_PROTOCOL_VERSION,
            elementary_stream: VideoCodecNodeIdentity::H264_DECODER
                .elementary_stream
                .into(),
            settings: VideoDecoderSettings {
                max_width: Some(1920),
                max_height: Some(1088),
                ..VideoDecoderSettings::default()
            },
            vulkan_device_uuid: [9; 16],
        }),
        VideoCodecHostRequest::DecodeAccessUnit(VideoAccessUnitToDecode {
            annex_b_access_unit: vec![0, 0, 0, 1, 0x67, 0x42],
            group_start: Some(VideoDecodeGroupStart::EnteringTheProject),
        }),
        VideoCodecHostRequest::DecodeAccessUnit(VideoAccessUnitToDecode {
            annex_b_access_unit: vec![0, 0, 0, 1, 0x41],
            group_start: None,
        }),
    ];
    let read: Vec<_> = read_back(&requests).into_iter().flatten().collect();
    assert_eq!(read, requests);
}

#[test]
fn a_decode_reply_carries_each_new_picture_buffers_handle_in_picture_order() {
    use std::io::Seek as _;

    let (node_end, host_end) = VideoCodecHostSocket::pair().unwrap();
    let a_handle_to = |contents: &[u8]| {
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(contents).unwrap();
        OwnedDecodedPictureMemoryHandle::from(file)
    };
    let first_buffer = a_handle_to(b"slot 0");
    let third_buffer = a_handle_to(b"slot 2");
    let decoded = VideoAccessUnitDecoded {
        pictures: vec![
            a_decoded_picture(0, true),
            a_decoded_picture(1, false),
            a_decoded_picture(2, true),
        ],
    };
    let mut host = VideoCodecHostConnection::over(host_end);
    host.send_with_handles(
        &VideoCodecHostReply::Decode(decoded.clone()),
        &[
            lend_a_memory_handle(&first_buffer),
            lend_a_memory_handle(&third_buffer),
        ],
    )
    .unwrap();
    drop(host);

    let mut node = VideoCodecHostConnection::over(node_end);
    let (reply, handles) = node
        .receive_with_handles::<VideoCodecHostReply>(decoded.picture_buffers_sent())
        .unwrap()
        .unwrap();
    assert_eq!(reply.into_the_decode().unwrap(), decoded);
    let contents: Vec<String> = handles
        .into_iter()
        .map(|handle| {
            let mut file = std::fs::File::from(handle);
            file.rewind().unwrap();
            let mut contents = String::new();
            file.read_to_string(&mut contents).unwrap();
            contents
        })
        .collect();
    assert_eq!(contents, ["slot 0", "slot 2"]);
    assert!(
        node.receive_with_handles::<VideoCodecHostReply>(0)
            .unwrap()
            .is_none()
    );
}

#[test]
fn a_decode_refused_for_now_or_for_good_comes_back_as_its_refusal() {
    for reply in [
        VideoCodecHostReply::Refused {
            refusal: "H264Decoder: decode failed".to_string(),
        },
        VideoCodecHostReply::RefusedForNow {
            refusal: "H264Decoder: decode failed".to_string(),
        },
    ] {
        assert_eq!(
            reply.into_the_decode().unwrap_err(),
            "H264Decoder: decode failed"
        );
    }
}

#[test]
fn an_encode_is_not_taken_for_a_decode() {
    let refusal =
        VideoCodecHostReply::Encode(answering(Some(Ok(VideoFrameEncodeOutcome::NotCheckedOut))))
            .into_the_decode()
            .unwrap_err();
    assert_eq!(
        refusal,
        "the video codec host answered an access unit with an encode"
    );
}
