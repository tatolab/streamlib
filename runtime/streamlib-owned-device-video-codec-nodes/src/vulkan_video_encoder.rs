// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! H.264 or H.265 encode with Vulkan Video: each frame is encoded in the
//! machine's video codec host, on the one encode device it shares among every
//! encoder on the GPU, and its access units are published here.

use streamlib_consumer_rhi::runtime_vulkan_device_uuid_named_at_spawn;
use tatolab_module_sdk::ModuleHost;

use crate::encoded_video_publication::{EncodedVideoOutputPort, EncodedVideoPublication};
use crate::image_frame_on_the_video_port::ImageFrameReadByTheEncoder;
use crate::video_codec_host_protocol::{
    VIDEO_CODEC_HOST_PROTOCOL_VERSION, VideoCodecHostRequest, VideoEncodeSessionRequest,
};
use crate::video_codec_host_session_of_the_node::{
    VideoCodecHostSessionConnection, VideoCodecHostSessionOfTheNode, VideoCodecHostSessionOpening,
};
use crate::video_codec_retry_gate::VideoCodecRefusal;
use crate::video_encode_on_a_device::{
    VideoFrameEncodeOutcome, VideoFrameEncoded, VideoFrameToEncode,
};
use crate::video_encoder_settings::VideoEncoderSettings;
use crate::{VideoCodecNodeIdentity, VideoFrameNotEncoded};

const SURFACE_SHARE_SOCKET_ENVIRONMENT_VARIABLE: &str = "STREAMLIB_SURFACE_SOCKET";

const ENCODE_PROGRESS_LOG_INTERVAL_FRAMES: u64 = 300;

/// A video encoder node's native half: where its frames are encoded, and the
/// publication of their access units on its `encoded_video` port.
pub struct VulkanVideoEncoder {
    node: VideoCodecNodeIdentity,
    session: VideoCodecHostSessionOfTheNode,
    next_frame_must_be_a_sync_point: bool,
    publication: EncodedVideoPublication,
    frames_encoded: u64,
    publication_refusals: u64,
}

impl VulkanVideoEncoder {
    /// Open a session in the machine's video codec host on the GPU the runtime
    /// named.
    pub fn open(
        node: VideoCodecNodeIdentity,
        module_host: &ModuleHost,
        settings: VideoEncoderSettings,
    ) -> Result<Self, String> {
        let node_type_name = node.node_type_name;
        let vulkan_device_uuid = runtime_vulkan_device_uuid_named_at_spawn()
            .map_err(|refusal| format!("{node_type_name}: {refusal}"))?;
        let surface_share_socket_path = match std::env::var(
            SURFACE_SHARE_SOCKET_ENVIRONMENT_VARIABLE,
        ) {
            Ok(surface_share_socket_path) => surface_share_socket_path,
            Err(std::env::VarError::NotPresent) => {
                return Err(format!(
                    "{node_type_name}: {SURFACE_SHARE_SOCKET_ENVIRONMENT_VARIABLE} is not set, so \
                     no published frame can be checked out"
                ));
            }
            Err(std::env::VarError::NotUnicode(_)) => {
                return Err(format!(
                    "{node_type_name}: {SURFACE_SHARE_SOCKET_ENVIRONMENT_VARIABLE} is not UTF-8, so \
                     the video codec host cannot be told where frames are checked out"
                ));
            }
        };
        let session = VideoCodecHostSessionOfTheNode::open(
            node,
            module_host,
            VideoCodecHostSessionOpening::Encode(VideoEncodeSessionRequest {
                protocol_version: VIDEO_CODEC_HOST_PROTOCOL_VERSION,
                elementary_stream: node.elementary_stream.into(),
                settings,
                vulkan_device_uuid,
                surface_share_socket_path,
            }),
        )
        .map_err(VideoCodecRefusal::into_message)?;
        Ok(Self {
            node,
            session,
            next_frame_must_be_a_sync_point: false,
            publication: EncodedVideoPublication::new(node.elementary_stream),
            frames_encoded: 0,
            publication_refusals: 0,
        })
    }

    /// Encode `frame` and publish its access units on `encoded_video`. A
    /// frame its producer recycled before the check-out is skipped; a frame
    /// arriving while no session is minted is discarded.
    pub fn encode_and_publish(
        &mut self,
        frame: &ImageFrameReadByTheEncoder,
        encoded_video: &dyn EncodedVideoOutputPort,
    ) -> Result<(), VideoFrameNotEncoded> {
        let node_type_name = self.node.node_type_name;
        let opened_again =
            self.session.connected()? == VideoCodecHostSessionConnection::OpenedAgain;
        let request = VideoCodecHostRequest::EncodeFrame {
            frame: VideoFrameToEncode::of_the_frame_read(frame),
            as_a_sync_point: self.next_frame_must_be_a_sync_point || opened_again,
        };
        let (reply, _) = self.session.ask(&request, 0)?;
        let Some(encoded) = the_frame_encoded_or_why_not(reply.into_the_encode()?)? else {
            return Ok(());
        };
        self.next_frame_must_be_a_sync_point = false;
        if encoded.minted_a_session {
            self.publication.session_minted();
        }
        let published = self.publication.publish(
            encoded_video,
            &encoded.access_units,
            frame.stated.timestamp_ns,
            encoded.coded_extent,
        );
        if published.next_frame_must_be_a_sync_point {
            self.next_frame_must_be_a_sync_point = true;
        }
        if let Some(refusal) = published.refusal {
            self.publication_refusals += 1;
            if self.publication_refusals.is_power_of_two() {
                tracing::warn!(
                    publication_refusals = self.publication_refusals,
                    access_units_dropped = self.publication.access_units_dropped_after_a_refusal(),
                    "{node_type_name}: {refusal}; dropping to the next sync point and encoding the \
                     next frame as one"
                );
            }
        }

        self.frames_encoded += 1;
        if self.frames_encoded == 1 {
            tracing::info!("{node_type_name}: first frame encoded");
        } else if self
            .frames_encoded
            .is_multiple_of(ENCODE_PROGRESS_LOG_INTERVAL_FRAMES)
        {
            tracing::info!(
                frames_encoded = self.frames_encoded,
                "{node_type_name}: encode progress"
            );
        }
        Ok(())
    }
}

/// The frame `outcome` encoded, `None` for one only skipped, and a refusal that fails the node
/// for a frame of a format the encoder never reads.
pub fn the_frame_encoded_or_why_not(
    outcome: VideoFrameEncodeOutcome,
) -> Result<Option<VideoFrameEncoded>, VideoFrameNotEncoded> {
    match outcome {
        VideoFrameEncodeOutcome::Encoded(encoded) => Ok(Some(encoded)),
        VideoFrameEncodeOutcome::NotCheckedOut
        | VideoFrameEncodeOutcome::DiscardedWithoutASession => Ok(None),
        VideoFrameEncodeOutcome::RefusedForItsFormat { refusal } => {
            Err(VideoFrameNotEncoded::EveryFrameOfItsProducer(refusal))
        }
    }
}
