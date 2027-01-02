// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! GOP (Group of Pictures) frame type decisions and B-frame reorder buffer.

use crate::VideoError;
use crate::vk_video_encoder::vk_video_gop_structure::{FrameType as GopFrameType, GopPosition};

use super::SimpleEncoder;
use super::config::{EncodePacket, FrameType, SimpleEncoderConfig};

/// Entry in the B-frame reorder buffer.
pub(crate) struct ReorderEntry {
    /// Raw NV12 pixel data (copied from the caller's buffer).
    pub(crate) nv12_data: Vec<u8>,
    /// Display-order timestamp (frame index in input order).
    pub(crate) display_pts: u64,
    /// Monotonic timestamp from the caller (passthrough).
    pub(crate) timestamp_ns: Option<i64>,
}

impl SimpleEncoder {
    /// Handle B-frame reordering and encode.
    ///
    /// For IP-only GOP (no B-frames), this encodes immediately and returns
    /// one packet. For IBBP GOP, B-frames are buffered until their future
    /// reference (P/I/IDR) arrives, then the reference is encoded first
    /// followed by the buffered B-frames.
    pub(crate) unsafe fn submit_frame_reordered(
        &mut self,
        nv12_data: &[u8],
        timestamp_ns: Option<i64>,
    ) -> Result<Vec<EncodePacket>, VideoError> {
        // A frame the GPU still holds reads the one source image, so the
        // upload is refused before the group decides this frame's type: a
        // refusal leaves an IDR the group owes to the next frame taken.
        if self.frames_in_flight() > 0 {
            self.hand_out_every_encode_in_flight_later()?;
        }
        unsafe {
            let display_pts = self.frame_counter;
            let frame_type = self.decide_frame_type(timestamp_ns);

            if frame_type == FrameType::B {
                // Buffer the B-frame — it needs a future reference that hasn't
                // been encoded yet.
                self.reorder_buffer.push(ReorderEntry {
                    nv12_data: nv12_data.to_vec(),
                    display_pts,
                    timestamp_ns,
                });
                self.frame_counter += 1;
                return Ok(Vec::new());
            }

            // Non-B frame (IDR/I/P): encode it first (it's the future reference
            // for any buffered B-frames), then encode the buffered B-frames.
            let mut packets = Vec::new();

            // Encode the reference frame
            packets.extend(self.upload_and_encode(
                nv12_data,
                frame_type,
                display_pts,
                timestamp_ns,
            )?);
            self.frame_counter += 1;

            // Now encode buffered B-frames in display order
            let buffered: Vec<ReorderEntry> = std::mem::take(&mut self.reorder_buffer);
            for entry in buffered {
                packets.extend(self.upload_and_encode(
                    &entry.nv12_data,
                    FrameType::B,
                    entry.display_pts,
                    entry.timestamp_ns,
                )?);
            }

            Ok(packets)
        }
    }

    /// Flush any remaining frames.
    ///
    /// For IP-only GOP (no B-frames), this is a no-op and returns an empty
    /// vec.  For GOP structures with B-frames, this flushes the reorder
    /// buffer by encoding remaining B-frames as P-frames.
    pub fn finish(&mut self) -> Result<Vec<EncodePacket>, VideoError> {
        // Flush any remaining B-frames in the reorder buffer.
        // These B-frames lack a future reference, so encode them as P-frames
        // (they still have backward references from the DPB).
        let mut packets = Vec::new();
        let buffered: Vec<ReorderEntry> = std::mem::take(&mut self.reorder_buffer);
        for entry in buffered {
            packets.extend(unsafe {
                self.upload_and_encode(
                    &entry.nv12_data,
                    FrameType::P,
                    entry.display_pts,
                    entry.timestamp_ns,
                )?
            });
        }
        Ok(packets)
    }

    /// Decide the frame type for the frame of time `timestamp_ns`: an IDR when one is asked for or
    /// due by the clock, and what the GOP structure says otherwise.
    pub(crate) fn decide_frame_type(&mut self, timestamp_ns: Option<i64>) -> FrameType {
        let an_idr_is_due = self.idrs_by_the_clock.one_is_due_at(timestamp_ns);
        let frame_type = self.frame_type_of_the_next_in_the_group(an_idr_is_due);
        if frame_type == FrameType::Idr {
            self.idrs_by_the_clock.one_is_encoded_at(timestamp_ns);
        }
        frame_type
    }

    fn frame_type_of_the_next_in_the_group(&mut self, an_idr_is_due: bool) -> FrameType {
        if self.force_idr_flag || an_idr_is_due {
            self.force_idr_flag = false;
            // Reset GOP state for new IDR sequence
            self.gop_state = Default::default();
            // Advance past the IDR position so next call continues from 1
            let mut pos = GopPosition::new(0);
            self.gop
                .get_position_in_gop(&mut self.gop_state, &mut pos, true, u32::MAX);
            return FrameType::Idr;
        }

        let first_frame = self.frame_counter == 0;
        let mut pos = GopPosition::new(self.gop_state.position_in_input_order);

        self.gop
            .get_position_in_gop(&mut self.gop_state, &mut pos, first_frame, u32::MAX);

        match pos.picture_type {
            GopFrameType::Idr => FrameType::Idr,
            GopFrameType::I => FrameType::I,
            GopFrameType::P => FrameType::P,
            GopFrameType::B => FrameType::B,
            _ => FrameType::P,
        }
    }
}

const NANOSECONDS_PER_SECOND: i64 = 1_000_000_000;

/// When a live stream's next IDR is due by its frames' own times. Counted in frames alone, the
/// IDRs of a stream slower than the rate its encoder was told come too far apart.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct IdrsByTheClock {
    /// The interval asked for less half a frame, so that times rounded to the nanosecond put no
    /// IDR a frame late; `None` for an encode whose IDRs are counted in frames alone.
    shortest_interval_ns: Option<i64>,
    last_idr_at_ns: Option<i64>,
}

impl IdrsByTheClock {
    pub(crate) fn of(config: &SimpleEncoderConfig) -> Self {
        Self {
            shortest_interval_ns: config.encoder_use.is_live().then(|| {
                i64::from(config.idr_interval_secs)
                    .saturating_mul(NANOSECONDS_PER_SECOND)
                    .saturating_sub(
                        NANOSECONDS_PER_SECOND / i64::from(config.fps.max(1)).saturating_mul(2),
                    )
            }),
            last_idr_at_ns: None,
        }
    }

    /// Whether the frame at `timestamp_ns` is an interval or more past the last IDR. Times that
    /// went back, as when a source starts over, are counted from there on.
    pub(crate) fn one_is_due_at(&mut self, timestamp_ns: Option<i64>) -> bool {
        let (Some(shortest_interval_ns), Some(last_idr_at_ns), Some(now_ns)) =
            (self.shortest_interval_ns, self.last_idr_at_ns, timestamp_ns)
        else {
            return false;
        };
        if now_ns < last_idr_at_ns {
            self.last_idr_at_ns = Some(now_ns);
            return false;
        }
        now_ns.saturating_sub(last_idr_at_ns) >= shortest_interval_ns
    }

    pub(crate) fn one_is_encoded_at(&mut self, timestamp_ns: Option<i64>) {
        self.last_idr_at_ns = timestamp_ns;
    }
}
