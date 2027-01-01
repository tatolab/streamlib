// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a video codec node and the machine's video codec host say over one
//! [`VideoCodecHostSocket`] per node: the node opens one encode or decode
//! session, then sends each frame or access unit it reads and waits for what
//! coding it came to. An encode is answered once the frame is on the GPU, with
//! every earlier frame whose encode has finished since. Each message is a
//! little-endian `u32` length and that many bytes of MessagePack; a decode's
//! reply also carries the handle of each of the host's picture buffers the
//! session has not been sent yet.

use std::io::{self, Read, Write};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use streamlib_consumer_rhi::PixelFormat;
use streamlib_consumer_rhi::h273_color_vui::H273ColorVui;
use streamlib_video_bitstream::VideoCodecElementaryStream;
use streamlib_vulkan_video::{DecodedPictureSampleFormat, OwnedDecodedPictureMemoryHandle};

use crate::VideoCodecNodeIdentity;
use crate::encoded_video_publication::EncodedFramesCollected;
use crate::video_codec_host_socket::{
    BorrowedMemoryHandle, VideoCodecHostSocket, read_a_length_prefix_and_the_handles_with_it,
    write_a_message_with_handles,
};
use crate::video_decoder_settings::VideoDecoderSettings;
use crate::video_encode_on_a_device::{VideoEncodeAnswer, VideoFrameToEncode};
use crate::video_encoder_settings::VideoEncoderSettings;

/// The protocol both ends speak; a session asking for another is refused.
pub const VIDEO_CODEC_HOST_PROTOCOL_VERSION: u32 = 7;

/// The longest message either end reads; a frame's access units are far
/// smaller.
const MOST_VIDEO_CODEC_HOST_MESSAGE_BYTES: usize = 64 * 1024 * 1024;

/// The most picture buffers one decode's reply sends: a flush hands back at
/// most the 16 pictures an H.264 or H.265 decoded picture buffer holds and
/// the one it was decoding, each in a buffer of its own.
pub const MOST_PICTURE_BUFFERS_A_DECODE_SENDS: usize = 32;

/// What a node sends the video codec host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum VideoCodecHostRequest {
    /// The first message on an encoder node's connection.
    OpenEncodeSession(VideoEncodeSessionRequest),
    /// One frame to encode, answered before the next is sent: once the
    /// frame is on the GPU, with every earlier frame whose encode finished.
    EncodeFrame {
        frame: VideoFrameToEncode,
        as_a_sync_point: bool,
    },
    /// Hand back the frames `collected` names.
    CollectEncodedFrames { collected: EncodedFramesCollected },
    /// The first message on a decoder node's connection.
    OpenDecodeSession(VideoDecodeSessionRequest),
    /// One access unit to decode, answered before the next is sent. Sending
    /// it gives back every picture the previous reply named.
    DecodeAccessUnit(VideoAccessUnitToDecode),
}

/// The encode session a node opens: the codec, its settings, the GPU it
/// encodes on and the surface-share service its frames are checked out from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoEncodeSessionRequest {
    pub protocol_version: u32,
    pub elementary_stream: VideoCodecHostElementaryStream,
    pub settings: VideoEncoderSettings,
    pub vulkan_device_uuid: [u8; 16],
    pub surface_share_socket_path: String,
}

/// The decode session a node opens: the codec, its settings and the GPU it
/// decodes on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoDecodeSessionRequest {
    pub protocol_version: u32,
    pub elementary_stream: VideoCodecHostElementaryStream,
    pub settings: VideoDecoderSettings,
    pub vulkan_device_uuid: [u8; 16],
}

/// [`VideoCodecElementaryStream`] as it crosses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VideoCodecHostElementaryStream {
    H264,
    H265,
}

impl From<VideoCodecElementaryStream> for VideoCodecHostElementaryStream {
    fn from(elementary_stream: VideoCodecElementaryStream) -> Self {
        match elementary_stream {
            VideoCodecElementaryStream::H264 => Self::H264,
            VideoCodecElementaryStream::H265 => Self::H265,
        }
    }
}

impl VideoCodecHostElementaryStream {
    /// The encoder node that codes this elementary stream.
    pub fn encoder_node(self) -> VideoCodecNodeIdentity {
        match self {
            Self::H264 => VideoCodecNodeIdentity::H264_ENCODER,
            Self::H265 => VideoCodecNodeIdentity::H265_ENCODER,
        }
    }

    /// The decoder node that decodes this elementary stream.
    pub fn decoder_node(self) -> VideoCodecNodeIdentity {
        match self {
            Self::H264 => VideoCodecNodeIdentity::H264_DECODER,
            Self::H265 => VideoCodecNodeIdentity::H265_DECODER,
        }
    }
}

/// One Annex-B access unit to decode, and whether it starts a group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoAccessUnitToDecode {
    #[serde(with = "serde_bytes")]
    pub annex_b_access_unit: Vec<u8>,
    pub group_start: Option<VideoDecodeGroupStart>,
}

/// How a node reached the group start an access unit opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VideoDecodeGroupStart {
    /// The stream ran on into it unbroken.
    ContinuingTheProject,
    /// The node enters the stream here, after a loss or a refused decode.
    EnteringTheProject,
}

/// What the video codec host answers each request with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum VideoCodecHostReply {
    /// The session is open on the named device.
    SessionOpened { device_name: String },
    /// What came of the frame sent, and the frames whose encodes finished.
    Encode(VideoEncodeAnswer),
    /// The pictures decoding the access unit completed.
    Decode(VideoAccessUnitDecoded),
    /// The request was refused, and a later one would meet the same refusal.
    Refused { refusal: String },
    /// The request was refused for want of something another client of the
    /// GPU may free, so a later one may succeed.
    RefusedForNow { refusal: String },
}

impl VideoCodecHostReply {
    /// What the encode or collection this replies to came to.
    pub fn into_the_encode(self) -> Result<VideoEncodeAnswer, String> {
        match self {
            Self::Encode(answer) => Ok(answer),
            Self::Refused { refusal } | Self::RefusedForNow { refusal } => Err(refusal),
            Self::SessionOpened { .. } => {
                Err("the video codec host answered a frame as a session's opening".to_string())
            }
            Self::Decode(_) => {
                Err("the video codec host answered a frame with a decode".to_string())
            }
        }
    }

    /// What the decode this replies to came to.
    pub fn into_the_decode(self) -> Result<VideoAccessUnitDecoded, String> {
        match self {
            Self::Decode(decoded) => Ok(decoded),
            Self::Refused { refusal } | Self::RefusedForNow { refusal } => Err(refusal),
            Self::SessionOpened { .. } => Err(
                "the video codec host answered an access unit as a session's opening".to_string(),
            ),
            Self::Encode(_) => {
                Err("the video codec host answered an access unit with an encode".to_string())
            }
        }
    }
}

/// The pictures one access unit's decode completed, in output order.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoAccessUnitDecoded {
    pub pictures: Vec<VideoPictureDecodedInTheHost>,
}

impl VideoAccessUnitDecoded {
    /// How many of the pictures arrive with their picture buffer's handle.
    pub fn picture_buffers_sent(&self) -> usize {
        self.pictures
            .iter()
            .filter(|picture| picture.picture_buffer_is_sent_with_it)
            .count()
    }
}

/// One decoded picture: the two 4:2:0 planes it occupies in one of the
/// host's picture buffers, its display window and its color. The host writes
/// no picture into that buffer again until the node's next request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoPictureDecodedInTheHost {
    pub picture_buffer: DecodedPictureBufferInTheHost,
    /// Whether the handle of this picture's buffer arrives with this reply, in
    /// the order of the pictures it is sent with. A buffer is sent once per
    /// session, the first time a picture lands in it.
    pub picture_buffer_is_sent_with_it: bool,
    pub width: u32,
    pub height: u32,
    pub plane_offsets_bytes: [u64; 2],
    pub plane_strides_bytes: [u64; 2],
    /// What the planes' samples are: NV12 bytes or P010 words.
    pub samples: DecodedPictureSamplesInTheHost,
    #[serde(with = "H273ColorVuiAsItCrosses")]
    pub color_vui: H273ColorVui,
    /// Nanoseconds the GPU's own decoder took over it, where its queue writes times.
    pub nanoseconds_on_the_decoder: Option<u64>,
}

/// The samples a decoded picture's two 4:2:0 planes hold, as the stream's
/// SPS states their bit depth.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DecodedPictureSamplesInTheHost {
    /// 8 bits a sample, a byte each: NV12.
    EightBitNv12,
    /// 10 bits a sample, each in the high bits of a little-endian 16-bit
    /// word: P010.
    TenBitP010,
}

impl From<DecodedPictureSampleFormat> for DecodedPictureSamplesInTheHost {
    fn from(sample_format: DecodedPictureSampleFormat) -> Self {
        match sample_format {
            DecodedPictureSampleFormat::EightBitNv12 => Self::EightBitNv12,
            DecodedPictureSampleFormat::TenBitP010 => Self::TenBitP010,
        }
    }
}

/// The node output pool a decoded picture is converted into: its key and
/// the texture format its textures are allocated in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecodedPictureOutputPool {
    pub pool_key: &'static str,
    pub texture_format: &'static str,
}

impl DecodedPictureSamplesInTheHost {
    /// The pixel format the runtime adopts a buffer of these samples as, at
    /// the range `color_vui` states — limited when it states none. The range
    /// only names the format; the samples are converted by the color the
    /// picture carries.
    pub fn pixel_format_at_the_range_of(self, color_vui: &H273ColorVui) -> PixelFormat {
        let full_range = color_vui.full_range == Some(true);
        match (self, full_range) {
            (Self::EightBitNv12, false) => PixelFormat::Nv12VideoRange,
            (Self::EightBitNv12, true) => PixelFormat::Nv12FullRange,
            (Self::TenBitP010, false) => PixelFormat::P010VideoRange,
            (Self::TenBitP010, true) => PixelFormat::P010FullRange,
        }
    }

    /// The pool a picture of these samples is converted into, whose texture
    /// format the `video` port carries it in: `rgba8_unorm` for 8-bit
    /// samples, `rgba16_float` for 10-bit ones, which keeps their precision.
    pub fn decoded_picture_output_pool(self) -> DecodedPictureOutputPool {
        match self {
            Self::EightBitNv12 => DecodedPictureOutputPool {
                pool_key: "decoded_pictures",
                texture_format: "rgba8_unorm",
            },
            Self::TenBitP010 => DecodedPictureOutputPool {
                pool_key: "decoded_pictures_rgba16_float",
                texture_format: "rgba16_float",
            },
        }
    }
}

/// Which of the host's picture buffers a picture is in: stable while the
/// decoded extent holds, with a new generation of buffers for each new one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DecodedPictureBufferInTheHost {
    pub generation: u64,
    pub slot_index: usize,
    pub allocation_byte_size: u64,
    /// The memory type the host allocated the buffer from, which an import
    /// of its opaque handle states.
    #[cfg(target_os = "windows")]
    pub memory_type_index: u32,
}

/// [`H273ColorVui`]'s fields, as a frame or a picture carries them.
#[derive(Serialize, Deserialize)]
#[serde(remote = "H273ColorVui")]
pub(crate) struct H273ColorVuiAsItCrosses {
    primaries: Option<u8>,
    transfer: Option<u8>,
    matrix: Option<u8>,
    full_range: Option<bool>,
}

/// The next message's length prefix, or `None` when the other end closed
/// between messages.
pub(crate) fn read_a_length_prefix(socket: &mut impl Read) -> io::Result<Option<[u8; 4]>> {
    let mut length_prefix = [0u8; 4];
    let bytes_read = loop {
        match socket.read(&mut length_prefix) {
            Err(interrupted) if interrupted.kind() == io::ErrorKind::Interrupted => {}
            read => break read?,
        }
    };
    if bytes_read == 0 {
        return Ok(None);
    }
    socket.read_exact(&mut length_prefix[bytes_read..])?;
    Ok(Some(length_prefix))
}

/// One end of a video codec host connection, framing each message it sends
/// and receives through one buffer it keeps.
pub struct VideoCodecHostConnection<Socket> {
    socket: Socket,
    message_bytes: Vec<u8>,
}

impl<Socket: Read + Write> VideoCodecHostConnection<Socket> {
    pub fn over(socket: Socket) -> Self {
        Self {
            socket,
            message_bytes: Vec::new(),
        }
    }

    pub fn socket_mut(&mut self) -> &mut Socket {
        &mut self.socket
    }

    /// Write `message` as one framed message.
    pub fn send(&mut self, message: &impl Serialize) -> io::Result<()> {
        self.frame(message)?;
        self.socket.write_all(&self.message_bytes)
    }

    /// Read one framed message, or `None` when the other end closed between
    /// messages.
    pub fn receive<Message: DeserializeOwned>(&mut self) -> io::Result<Option<Message>> {
        read_a_length_prefix(&mut self.socket)?
            .map(|length_prefix| self.read_the_message_after(length_prefix))
            .transpose()
    }

    /// Frame `message` into the connection's buffer.
    fn frame(&mut self, message: &impl Serialize) -> io::Result<()> {
        self.message_bytes.clear();
        self.message_bytes.extend_from_slice(&[0; 4]);
        rmp_serde::encode::write(&mut self.message_bytes, message)
            .map_err(|failure| io::Error::new(io::ErrorKind::InvalidData, failure))?;
        let message_length = self.message_bytes.len() - 4;
        let length_prefix = u32::try_from(message_length)
            .ok()
            .filter(|_| message_length <= MOST_VIDEO_CODEC_HOST_MESSAGE_BYTES)
            .ok_or_else(|| a_message_longer_than_the_protocol_carries(message_length))?;
        self.message_bytes[..4].copy_from_slice(&length_prefix.to_le_bytes());
        Ok(())
    }

    /// Read and decode the message `length_prefix` announced.
    fn read_the_message_after<Message: DeserializeOwned>(
        &mut self,
        length_prefix: [u8; 4],
    ) -> io::Result<Message> {
        let message_length = u32::from_le_bytes(length_prefix) as usize;
        if message_length > MOST_VIDEO_CODEC_HOST_MESSAGE_BYTES {
            return Err(a_message_longer_than_the_protocol_carries(message_length));
        }
        self.message_bytes.clear();
        self.message_bytes.resize(message_length, 0);
        self.socket.read_exact(&mut self.message_bytes)?;
        rmp_serde::from_slice(&self.message_bytes)
            .map_err(|failure| io::Error::new(io::ErrorKind::InvalidData, failure))
    }
}

impl VideoCodecHostConnection<VideoCodecHostSocket> {
    /// Write `message` as one framed message with `handles` attached to it, at
    /// most [`MOST_PICTURE_BUFFERS_A_DECODE_SENDS`] of them.
    pub fn send_with_handles(
        &mut self,
        message: &impl Serialize,
        handles: &[BorrowedMemoryHandle<'_>],
    ) -> io::Result<()> {
        if handles.len() > MOST_PICTURE_BUFFERS_A_DECODE_SENDS {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "a message carries {} handles where at most \
                     {MOST_PICTURE_BUFFERS_A_DECODE_SENDS} fit",
                    handles.len()
                ),
            ));
        }
        self.frame(message)?;
        write_a_message_with_handles(&mut self.socket, &self.message_bytes, handles)
    }

    /// Read one framed message and the handles attached to it, up to
    /// `most_handles` of them, or `None` when the other end closed between
    /// messages.
    pub fn receive_with_handles<Message: DeserializeOwned>(
        &mut self,
        most_handles: usize,
    ) -> io::Result<Option<(Message, Vec<OwnedDecodedPictureMemoryHandle>)>> {
        let Some((length_prefix, handles)) =
            read_a_length_prefix_and_the_handles_with_it(&mut self.socket, most_handles)?
        else {
            return Ok(None);
        };
        let message = self.read_the_message_after(length_prefix)?;
        Ok(Some((message, handles.owned_once_the_message_is_read())))
    }
}

fn a_message_longer_than_the_protocol_carries(message_length: usize) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!(
            "a {message_length}-byte message is longer than the \
             {MOST_VIDEO_CODEC_HOST_MESSAGE_BYTES} bytes the video codec host protocol carries"
        ),
    )
}
