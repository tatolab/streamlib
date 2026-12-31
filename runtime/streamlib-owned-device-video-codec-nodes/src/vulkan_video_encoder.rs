// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! H.264 or H.265 encode with Vulkan Video: each frame is encoded in the
//! machine's video codec host, on the one encode device it shares among every
//! encoder on the GPU, and its access units are published here once its
//! encode has finished — with the answer to a later frame, or when the node
//! collects them.

use std::time::Instant;

use streamlib_consumer_rhi::runtime_vulkan_device_uuid_named_at_spawn;
use tatolab_module_sdk::ModuleHost;

use crate::encoded_video_publication::{
    EncodedFramesCollected, EncodedVideoOutputPort, EncodedVideoPublication,
};
use crate::figures_of_video_coding::{FiguresOfAVideoEncoder, ShowsBlocksAndValues};
use crate::image_frame_on_the_video_port::ImageFrameReadByTheEncoder;
use crate::video_codec_host_protocol::{
    VIDEO_CODEC_HOST_PROTOCOL_VERSION, VideoCodecHostRequest, VideoEncodeSessionRequest,
};
use crate::video_codec_host_session_of_the_node::{
    VideoCodecHostSessionConnection, VideoCodecHostSessionOfTheNode, VideoCodecHostSessionOpening,
};
use crate::video_codec_retry_gate::VideoCodecRefusal;
use crate::video_encode_on_a_device::{
    VideoEncodeAnswer, VideoFrameEncodeOutcome, VideoFrameEncoded, VideoFrameToEncode,
};
use crate::video_encoder_settings::VideoEncoderSettings;
use crate::{VideoCodecNodeIdentity, VideoFrameNotEncoded};

const SURFACE_SHARE_SOCKET_ENVIRONMENT_VARIABLE: &str = "STREAMLIB_SURFACE_SOCKET";

const ENCODE_PROGRESS_LOG_INTERVAL_FRAMES: u64 = 300;

/// A video encoder node's native half: where its frames are encoded, and the
/// publication of their access units on its `encoded_video` port.
pub struct VulkanVideoEncoder {
    session: VideoCodecHostSessionOfTheNode,
    answers: EncodeAnswersOfTheHost,
}

/// What a video encoder node makes of the video codec host's answers: the
/// publication of the frames encoded, and whether the next frame it sends
/// must be a sync point.
pub(crate) struct EncodeAnswersOfTheHost {
    node: VideoCodecNodeIdentity,
    next_frame_must_be_a_sync_point: bool,
    publication: EncodedVideoPublication,
    frames_encoded: u64,
    first_frame_reported: bool,
    publication_refusals: u64,
    /// How many frames the video codec host last said are on its GPU.
    frames_in_flight: u32,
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
            session,
            answers: EncodeAnswersOfTheHost::new(node),
        })
    }

    /// Hand `frame` to the video codec host and publish on `encoded_video`
    /// the access units of every earlier frame whose encode has finished,
    /// each with its own frame's timestamp and in the order the frames were
    /// sent; this frame's come with a later answer. A frame its producer
    /// recycled before the check-out is skipped; a frame arriving while no
    /// session is minted is discarded.
    pub fn encode_and_publish(
        &mut self,
        frame: &ImageFrameReadByTheEncoder,
        encoded_video: &dyn EncodedVideoOutputPort,
        figures: &mut FiguresOfAVideoEncoder<impl ShowsBlocksAndValues>,
    ) -> Result<(), VideoFrameNotEncoded> {
        let opened_again =
            self.session.connected()? == VideoCodecHostSessionConnection::OpenedAgain;
        let request = VideoCodecHostRequest::EncodeFrame {
            frame: VideoFrameToEncode::of_the_frame_read(frame),
            as_a_sync_point: self.answers.the_next_frame_must_be_a_sync_point() || opened_again,
        };
        let asked = Instant::now();
        figures.handed_over_a_picture();
        let answered = self
            .session
            .ask(&request, 0)
            .and_then(|(reply, _)| reply.into_the_encode())
            .inspect_err(|_| figures.the_encoder_still_has(0));
        let answer = answered?;
        tracing::debug!(
            asked_ms = asked.elapsed().as_secs_f64() * 1000.0,
            frames_encoded = answer.frames_encoded.len(),
            frames_in_flight = answer.frames_in_flight,
            "{}: a frame was handed to the video codec host",
            self.answers.node.node_type_name
        );
        self.answers
            .take_the_answer_to_the_frame_sent(answer, encoded_video, figures)
    }

    /// Publish on `encoded_video` the frames `collected` names of those the
    /// video codec host has on its GPU. Asks nothing while no frame is on the
    /// GPU.
    pub fn publish_the_frames_encoded(
        &mut self,
        encoded_video: &dyn EncodedVideoOutputPort,
        collected: EncodedFramesCollected,
        figures: &mut FiguresOfAVideoEncoder<impl ShowsBlocksAndValues>,
    ) -> Result<(), VideoFrameNotEncoded> {
        if !self.has_frames_on_the_gpu() {
            return Ok(());
        }
        let request = VideoCodecHostRequest::CollectEncodedFrames { collected };
        // None are left to collect once the host fails to answer; an answer states how many are.
        self.answers.frames_in_flight = 0;
        let answered = self
            .session
            .ask(&request, 0)
            .and_then(|(reply, _)| reply.into_the_encode())
            .inspect_err(|_| figures.the_encoder_still_has(0));
        self.answers
            .publish_what_the_host_answered(answered?, encoded_video, figures);
        if collected == EncodedFramesCollected::EveryFrameInFlight {
            // The session ends, so what it did not hand back by now never comes.
            figures.the_encoder_still_has(0);
        }
        Ok(())
    }

    /// Whether the video codec host last said it has frames on its GPU.
    pub fn has_frames_on_the_gpu(&self) -> bool {
        self.answers.frames_in_flight > 0
    }
}

impl EncodeAnswersOfTheHost {
    pub(crate) fn new(node: VideoCodecNodeIdentity) -> Self {
        Self {
            node,
            next_frame_must_be_a_sync_point: false,
            publication: EncodedVideoPublication::new(node.elementary_stream),
            frames_encoded: 0,
            first_frame_reported: false,
            publication_refusals: 0,
            frames_in_flight: 0,
        }
    }

    /// Whether the next frame sent must be a sync point.
    pub(crate) fn the_next_frame_must_be_a_sync_point(&self) -> bool {
        self.next_frame_must_be_a_sync_point
    }

    /// Take the host's `answer` to a frame sent: publish the frames it names
    /// on `encoded_video`, and say why the frame sent was not encoded.
    pub(crate) fn take_the_answer_to_the_frame_sent(
        &mut self,
        mut answer: VideoEncodeAnswer,
        encoded_video: &dyn EncodedVideoOutputPort,
        figures: &mut FiguresOfAVideoEncoder<impl ShowsBlocksAndValues>,
    ) -> Result<(), VideoFrameNotEncoded> {
        let the_frame_sent = answer.the_frame_sent.take();
        // Consumed before the answer's frames are published, so a frame
        // published now that asks for a sync point asks for the next.
        self.next_frame_must_be_a_sync_point = a_sync_point_is_still_asked_for(
            self.next_frame_must_be_a_sync_point,
            the_frame_sent.as_ref(),
        );
        if !matches!(the_frame_sent, Some(Ok(VideoFrameEncodeOutcome::Submitted))) {
            figures.the_encoder_did_not_take_it();
        }
        self.publish_what_the_host_answered(answer, encoded_video, figures);
        match the_frame_sent {
            Some(Ok(outcome)) => why_the_frame_sent_was_not_encoded(outcome),
            Some(Err(refusal)) => Err(VideoFrameNotEncoded::ThisFrame(refusal)),
            None => Ok(()),
        }
    }

    pub(crate) fn publish_what_the_host_answered(
        &mut self,
        answer: VideoEncodeAnswer,
        encoded_video: &dyn EncodedVideoOutputPort,
        figures: &mut FiguresOfAVideoEncoder<impl ShowsBlocksAndValues>,
    ) {
        let node_type_name = self.node.node_type_name;
        self.frames_in_flight = answer.frames_in_flight;
        figures.the_encoder_still_has(answer.frames_in_flight as usize);
        for not_encoded in &answer.frames_not_encoded {
            tracing::error!("{not_encoded}; the next frame is a sync point");
        }
        if !answer.frames_not_encoded.is_empty() {
            self.next_frame_must_be_a_sync_point = true;
        }
        for encoded in answer.frames_encoded {
            self.publish_one_frame(&encoded, encoded_video, figures);
        }
        if self.frames_encoded > 0 && !self.first_frame_reported {
            self.first_frame_reported = true;
            tracing::info!("{node_type_name}: first frame encoded");
        }
    }

    fn publish_one_frame(
        &mut self,
        encoded: &VideoFrameEncoded,
        encoded_video: &dyn EncodedVideoOutputPort,
        figures: &mut FiguresOfAVideoEncoder<impl ShowsBlocksAndValues>,
    ) {
        let node_type_name = self.node.node_type_name;
        if let Some(nanoseconds) = encoded.nanoseconds_on_the_encoder {
            figures.the_encoder_itself_took(nanoseconds);
        }
        if encoded.minted_a_session {
            self.publication.session_minted();
        }
        let published = self.publication.publish(
            encoded_video,
            &encoded.access_units,
            encoded.timestamp_ns,
            encoded.coded_extent,
        );
        if published.bytes_written > 0 {
            figures.sent_a_picture(published.bytes_written);
        }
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
        if self
            .frames_encoded
            .is_multiple_of(ENCODE_PROGRESS_LOG_INTERVAL_FRAMES)
        {
            tracing::info!(
                frames_encoded = self.frames_encoded,
                "{node_type_name}: encode progress"
            );
        }
    }
}

/// Whether the next frame must still be a sync point after the frame sent,
/// as `the_frame_sent` came to: a frame on the GPU took the request; a
/// frame refused or skipped leaves it for the next.
pub fn a_sync_point_is_still_asked_for(
    asked_for: bool,
    the_frame_sent: Option<&Result<VideoFrameEncodeOutcome, String>>,
) -> bool {
    asked_for && !matches!(the_frame_sent, Some(Ok(VideoFrameEncodeOutcome::Submitted)))
}

/// Why the frame sent was not encoded, as `outcome` says: `Ok` for a frame
/// on the GPU or one only skipped, and a refusal that fails the node for a
/// frame of a format the encoder never reads.
pub fn why_the_frame_sent_was_not_encoded(
    outcome: VideoFrameEncodeOutcome,
) -> Result<(), VideoFrameNotEncoded> {
    match outcome {
        VideoFrameEncodeOutcome::Submitted
        | VideoFrameEncodeOutcome::NotCheckedOut
        | VideoFrameEncodeOutcome::DiscardedWithoutASession => Ok(()),
        VideoFrameEncodeOutcome::RefusedForItsFormat { refusal } => {
            Err(VideoFrameNotEncoded::EveryFrameOfItsProducer(refusal))
        }
    }
}
