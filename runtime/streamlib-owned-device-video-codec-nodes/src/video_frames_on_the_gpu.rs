// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The frames an encoder session has handed the GPU and not yet read back,
//! oldest first. Each texture frame keeps its surface checked out — so its
//! producer never rewrites it while the GPU reads it — until its encode is
//! read back; then the layout it was left in is published, the check-out is
//! let go of, and its access units wait for the next answer.

use std::collections::VecDeque;
use std::os::unix::net::UnixStream;

use serde::{Deserialize, Serialize};

use streamlib_consumer_rhi::VulkanLayout;
use streamlib_surface_client::{
    publish_image_layout_on_surface_share, release_check_out_on_surface_share,
};
use streamlib_vulkan_video::{EncodeFinished, EncodePacket, EncodeSubmission};

use crate::encoded_video_publication::EncodedVideoAccessUnit;

/// One frame's access units, the timestamp its message carried and the
/// session they were coded in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoFrameEncoded {
    /// Monotonic nanoseconds, the stamp the frame's message carried.
    pub timestamp_ns: i64,
    pub access_units: Vec<EncodedVideoAccessUnit>,
    /// The session's coded extent, aligned up from the frame's.
    pub coded_extent: (u32, u32),
    /// Whether this is the first frame of a newly minted session, so its
    /// first access unit opens a new coded sequence.
    pub minted_a_session: bool,
}

/// A frame on the GPU.
pub(crate) struct VideoFrameOnTheGpu {
    pub(crate) submission: EncodeSubmission,
    /// The surface the frame keeps checked out until it is read back, when
    /// the GPU reads it in place.
    pub(crate) surface_id_checked_out: Option<String>,
    /// The layout the encode leaves the texture in, published once it is
    /// read back, when it differs from the one it was published in.
    pub(crate) layout_to_publish: Option<VulkanLayout>,
    pub(crate) timestamp_ns: i64,
    pub(crate) coded_extent: (u32, u32),
    pub(crate) minted_a_session: bool,
}

/// The frames on the GPU, and those read back since the last answer.
#[derive(Default)]
pub(crate) struct VideoFramesOnTheGpu {
    in_flight: VecDeque<VideoFrameOnTheGpu>,
    encoded: Vec<VideoFrameEncoded>,
    not_encoded: Vec<String>,
    /// A frame that opened a minted session was not encoded, so the next
    /// frame encoded opens it.
    minted_session_not_yet_answered: bool,
}

impl VideoFramesOnTheGpu {
    /// Keep `frame`, just handed to the GPU.
    pub(crate) fn handed(&mut self, frame: VideoFrameOnTheGpu) {
        self.in_flight.push_back(frame);
    }

    /// How many frames are on the GPU.
    pub(crate) fn count(&self) -> usize {
        self.in_flight.len()
    }

    /// Match each of `finished` — read back oldest first — to its frame:
    /// publish the layout the frame left its texture in, let go of its
    /// check-out, and keep its access units, or why it was not encoded, for
    /// the next answer.
    pub(crate) fn finished(
        &mut self,
        node_type_name: &str,
        surface_share_connection: &UnixStream,
        finished: Vec<EncodeFinished>,
    ) {
        for encode_finished in finished {
            let Some(frame) = self.in_flight.pop_front() else {
                self.not_encoded.push(format!(
                    "{node_type_name}: the encoder read back frame {} that no frame on the GPU \
                     names",
                    encode_finished.submission.number
                ));
                continue;
            };
            if frame.submission != encode_finished.submission {
                self.not_encoded.push(format!(
                    "{node_type_name}: the encoder read back frame {} where frame {} was the \
                     oldest on the GPU",
                    encode_finished.submission.number, frame.submission.number
                ));
            }
            self.let_go_of_what_the_frame_holds(node_type_name, surface_share_connection, &frame);
            match encode_finished.outcome {
                Ok(packet) => self.encoded.push(VideoFrameEncoded {
                    timestamp_ns: frame.timestamp_ns,
                    access_units: vec![access_unit_of(packet)],
                    coded_extent: frame.coded_extent,
                    minted_a_session: frame.minted_a_session
                        || std::mem::take(&mut self.minted_session_not_yet_answered),
                }),
                Err(not_encoded) => {
                    self.minted_session_not_yet_answered |= frame.minted_a_session;
                    self.not_encoded.push(format!(
                        "{node_type_name}: the frame stamped {} was not encoded: {not_encoded}",
                        frame.timestamp_ns
                    ));
                }
            }
        }
    }

    fn let_go_of_what_the_frame_holds(
        &mut self,
        node_type_name: &str,
        surface_share_connection: &UnixStream,
        frame: &VideoFrameOnTheGpu,
    ) {
        let Some(surface_id) = &frame.surface_id_checked_out else {
            return;
        };
        if let Some(layout_left_in) = frame.layout_to_publish
            && let Err(refusal) = publish_image_layout_on_surface_share(
                surface_share_connection,
                surface_id,
                layout_left_in.0,
            )
        {
            self.not_encoded.push(format!(
                "{node_type_name}: the layout texture {surface_id:?} was left in could not be \
                 published: {refusal}"
            ));
        }
        if let Err(release_refusal) =
            release_check_out_on_surface_share(surface_share_connection, surface_id)
        {
            tracing::warn!("{node_type_name}: {release_refusal}");
        }
    }

    /// Hand out what was read back since the last answer.
    pub(crate) fn take_what_was_read_back(&mut self) -> (Vec<VideoFrameEncoded>, Vec<String>) {
        (
            std::mem::take(&mut self.encoded),
            std::mem::take(&mut self.not_encoded),
        )
    }
}

fn access_unit_of(packet: EncodePacket) -> EncodedVideoAccessUnit {
    EncodedVideoAccessUnit {
        annex_b_access_unit_bytes: packet.data,
        is_sync_point: packet.is_keyframe,
    }
}
