// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The frames an encoder session has handed the GPU, oldest first. Each
//! texture frame keeps its surface checked out — so its producer never
//! rewrites it while the GPU reads it — until the GPU is done with it: once
//! its encode is read back, or, for a frame reported not encoded, once the
//! encoder says the GPU lets it go. Only then is the layout it was left in
//! published and the check-out let go of. Access units wait for the next
//! answer.

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

use streamlib_consumer_rhi::VulkanLayout;
use streamlib_surface_client::{
    SurfaceShareConnection, publish_image_layout_on_surface_share,
    release_check_out_on_surface_share,
};
use streamlib_vulkan_video::{EncodeFinished, EncodePacket, EncodeSubmission, VideoError};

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
    /// Nanoseconds the GPU's own encoder took over it, where its queue writes times.
    pub nanoseconds_on_the_encoder: Option<u64>,
}

/// The surface a frame keeps checked out while the GPU reads it in place,
/// and the layout the encode leaves it in, published when the GPU lets the
/// frame go, when it differs from the one it was published in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SurfaceHeldUntilTheGpuLetsGo {
    pub(crate) surface_id: String,
    pub(crate) layout_to_publish: Option<VulkanLayout>,
}

/// A frame on the GPU.
pub(crate) struct VideoFrameOnTheGpu {
    pub(crate) submission: EncodeSubmission,
    pub(crate) surface_held: Option<SurfaceHeldUntilTheGpuLetsGo>,
    pub(crate) timestamp_ns: i64,
    pub(crate) coded_extent: (u32, u32),
    pub(crate) minted_a_session: bool,
}

/// The frames on the GPU, and those read back since the last answer.
#[derive(Default)]
pub(crate) struct VideoFramesOnTheGpu {
    /// Frames whose encodes are not yet read back.
    in_flight: VecDeque<VideoFrameOnTheGpu>,
    /// Frames reported not encoded that the GPU may still read, each held
    /// until the encoder says the GPU let it go.
    reported_and_still_held: VecDeque<VideoFrameOnTheGpu>,
    encoded: Vec<VideoFrameEncoded>,
    not_encoded: Vec<String>,
    /// A frame that opened a minted session was not encoded, so the next
    /// frame encoded opens it.
    minted_session_not_yet_answered: bool,
    /// The surfaces whose pixel buffers a copy still on the GPU may read,
    /// each kept checked out until the canvas's last copy lands: the canvas
    /// takes a copy only once the one before landed, so every earlier copy
    /// has landed by then.
    pixel_buffers_a_copy_still_reads: Vec<String>,
}

impl VideoFramesOnTheGpu {
    /// Keep `frame`, just handed to the GPU.
    pub(crate) fn handed(&mut self, frame: VideoFrameOnTheGpu) {
        self.in_flight.push_back(frame);
    }

    /// Keep `frame`, refused by the encoder after the GPU began to read it,
    /// reported not encoded for `why` and held until the GPU lets it go.
    pub(crate) fn refused_while_the_gpu_reads_it(
        &mut self,
        node_type_name: &str,
        frame: VideoFrameOnTheGpu,
        why: &str,
    ) {
        self.not_encoded_and_held(node_type_name, frame, why);
    }

    /// How many frames the GPU still holds, read back or not: a frame
    /// reported not encoded keeps its surface checked out until a later
    /// collection sees the GPU let it go, so it counts until then.
    pub(crate) fn frames_the_gpu_holds(&self) -> usize {
        self.in_flight.len() + self.still_held_after_they_were_reported()
    }

    /// How many frames reported not encoded the GPU may still read, each
    /// pixel buffer a copy still on the GPU may read included.
    pub(crate) fn still_held_after_they_were_reported(&self) -> usize {
        self.reported_and_still_held.len() + self.pixel_buffers_a_copy_still_reads.len()
    }

    /// Why surface `surface_id`'s pixel buffer was not handed to the GPU,
    /// for `encode_failure`. Refused while the canvas's last copy is still
    /// on the GPU, as `a_copy_is_still_on_the_gpu` says — a copy that
    /// stalled, or any refusal after the queue took the copy — the copy may
    /// read it, so the surface stays checked out until that copy lands.
    pub(crate) fn a_pixel_buffer_not_handed(
        &mut self,
        node_type_name: &str,
        surface_id: &str,
        encode_failure: &VideoError,
        a_copy_is_still_on_the_gpu: bool,
    ) -> String {
        if a_copy_is_still_on_the_gpu && !self.a_copy_still_reads(surface_id) {
            self.pixel_buffers_a_copy_still_reads
                .push(surface_id.to_owned());
        }
        format!("{node_type_name}: encode failed: {encode_failure}")
    }

    /// Whether a copy still on the GPU may read surface `surface_id`'s pixel
    /// buffer, so it stays checked out.
    pub(crate) fn a_copy_still_reads(&self, surface_id: &str) -> bool {
        self.pixel_buffers_a_copy_still_reads
            .iter()
            .any(|held| held == surface_id)
    }

    /// Let go of surface `surface_id`'s check-out after its frame was handed
    /// over, unless the GPU still reads it: in place, as
    /// `a_frame_on_the_gpu_reads_it` says, or through a copy of its pixel
    /// buffer still on the GPU. Whether it was let go of.
    pub(crate) fn let_go_of_the_check_out_unless_the_gpu_reads_it(
        &mut self,
        node_type_name: &str,
        surface_share_connection: &SurfaceShareConnection,
        surface_id: &str,
        a_frame_on_the_gpu_reads_it: bool,
    ) -> bool {
        if a_frame_on_the_gpu_reads_it || self.a_copy_still_reads(surface_id) {
            return false;
        }
        if let Err(release_refusal) =
            release_check_out_on_surface_share(surface_share_connection, surface_id)
        {
            tracing::warn!("{node_type_name}: {release_refusal}");
        }
        true
    }

    /// Let go of every surface a copy still on the GPU may have read once
    /// the encoder says the canvas's last copy is no longer on it. The
    /// surfaces let go of.
    pub(crate) fn let_go_of_the_pixel_buffers_once_their_copies_landed(
        &mut self,
        node_type_name: &str,
        surface_share_connection: &SurfaceShareConnection,
        the_last_copy_is_still_on_the_gpu: bool,
    ) -> Vec<String> {
        if the_last_copy_is_still_on_the_gpu {
            return Vec::new();
        }
        let let_go_of = std::mem::take(&mut self.pixel_buffers_a_copy_still_reads);
        for surface_id in &let_go_of {
            if let Err(release_refusal) =
                release_check_out_on_surface_share(surface_share_connection, surface_id)
            {
                tracing::warn!("{node_type_name}: {release_refusal}");
            }
        }
        let_go_of
    }

    /// Match each of `finished` — read back oldest first — to its frame by
    /// its submission: keep its access units under its own frame's timestamp
    /// and extent, or why it was not encoded, for the next answer. A frame
    /// encoded is let go of now: its encode, and so its conversion, is done.
    /// A frame not encoded is held until `first_frame_the_gpu_still_holds`
    /// is past it; so is a frame the encoder skipped, reported as never read
    /// back. A packet no frame on the GPU names is reported and dropped.
    pub(crate) fn finished(
        &mut self,
        node_type_name: &str,
        surface_share_connection: &SurfaceShareConnection,
        finished: Vec<EncodeFinished>,
        first_frame_the_gpu_still_holds: Option<EncodeSubmission>,
    ) {
        for encode_finished in finished {
            let number = encode_finished.submission.number;
            while let Some(skipped) = oldest_if(&mut self.in_flight, |oldest| {
                oldest.submission.number < number
            }) {
                let why = format!(
                    "the encoder never read it back, and read back frame {number} after it"
                );
                self.not_encoded_and_held(node_type_name, skipped, &why);
            }
            let Some(frame) = oldest_if(&mut self.in_flight, |oldest| {
                oldest.submission == encode_finished.submission
            }) else {
                self.not_encoded.push(format!(
                    "{node_type_name}: the encoder read back frame {number}, which no frame on \
                     the GPU names, so its packet is dropped"
                ));
                continue;
            };
            match encode_finished.outcome {
                Ok(packet) => {
                    self.let_go_of_what_the_frame_holds(
                        node_type_name,
                        surface_share_connection,
                        &frame,
                    );
                    self.encoded.push(VideoFrameEncoded {
                        nanoseconds_on_the_encoder: packet
                            .time_on_the_encoder
                            .map(|time| time.as_nanos() as u64),
                        timestamp_ns: frame.timestamp_ns,
                        access_units: vec![access_unit_of(packet)],
                        coded_extent: frame.coded_extent,
                        minted_a_session: frame.minted_a_session
                            || std::mem::take(&mut self.minted_session_not_yet_answered),
                    });
                }
                Err(not_encoded) => {
                    self.not_encoded_and_held(node_type_name, frame, &not_encoded.to_string());
                }
            }
        }
        self.let_go_of_the_frames_the_gpu_is_done_with(
            node_type_name,
            surface_share_connection,
            first_frame_the_gpu_still_holds,
        );
    }

    /// Let go of every frame reported not encoded that comes before
    /// `first_frame_the_gpu_still_holds`, or of every one when the GPU holds
    /// none.
    pub(crate) fn let_go_of_the_frames_the_gpu_is_done_with(
        &mut self,
        node_type_name: &str,
        surface_share_connection: &SurfaceShareConnection,
        first_frame_the_gpu_still_holds: Option<EncodeSubmission>,
    ) {
        while let Some(done) = oldest_if(&mut self.reported_and_still_held, |held| {
            first_frame_the_gpu_still_holds
                .is_none_or(|first_held| held.submission.number < first_held.number)
        }) {
            self.let_go_of_what_the_frame_holds(node_type_name, surface_share_connection, &done);
        }
    }

    /// Let go of every surface still held, the GPU done with every frame
    /// reported not encoded and every pixel buffer's copy.
    pub(crate) fn let_go_of_every_surface_the_gpu_is_done_with(
        &mut self,
        node_type_name: &str,
        surface_share_connection: &SurfaceShareConnection,
    ) {
        self.let_go_of_the_frames_the_gpu_is_done_with(
            node_type_name,
            surface_share_connection,
            None,
        );
        self.let_go_of_the_pixel_buffers_once_their_copies_landed(
            node_type_name,
            surface_share_connection,
            false,
        );
    }

    fn not_encoded_and_held(&mut self, node_type_name: &str, frame: VideoFrameOnTheGpu, why: &str) {
        self.minted_session_not_yet_answered |= frame.minted_a_session;
        self.not_encoded.push(format!(
            "{node_type_name}: the frame stamped {} was not encoded: {why}",
            frame.timestamp_ns
        ));
        self.reported_and_still_held.push_back(frame);
    }

    fn let_go_of_what_the_frame_holds(
        &mut self,
        node_type_name: &str,
        surface_share_connection: &SurfaceShareConnection,
        frame: &VideoFrameOnTheGpu,
    ) {
        let Some(SurfaceHeldUntilTheGpuLetsGo {
            surface_id,
            layout_to_publish,
        }) = &frame.surface_held
        else {
            return;
        };
        if let Some(layout_left_in) = layout_to_publish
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

/// Take the oldest of `frames` when `taken` holds for it.
fn oldest_if(
    frames: &mut VecDeque<VideoFrameOnTheGpu>,
    taken: impl FnOnce(&VideoFrameOnTheGpu) -> bool,
) -> Option<VideoFrameOnTheGpu> {
    if frames.front().is_some_and(taken) {
        frames.pop_front()
    } else {
        None
    }
}

fn access_unit_of(packet: EncodePacket) -> EncodedVideoAccessUnit {
    EncodedVideoAccessUnit {
        annex_b_access_unit_bytes: packet.data,
        is_sync_point: packet.is_keyframe,
    }
}
