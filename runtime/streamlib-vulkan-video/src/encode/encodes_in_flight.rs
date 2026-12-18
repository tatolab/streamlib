// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The encodes the GPU has been handed and not yet read back. Each frame
//! encodes through one slot of a ring — its command buffer, its feedback
//! query and its bitstream buffer — and the encode queue signals the
//! encoder's timeline as each one completes. A frame is read back once its
//! value is reached, never right after its submit: the ring holds at most
//! [`ENCODES_IN_FLIGHT`] frames, and only a submit into a full ring waits on
//! the CPU, for the oldest, at most [`LONGEST_AN_ENCODE_IS_WAITED_FOR`].

use std::collections::VecDeque;
use std::ptr;
use std::time::{Duration, Instant};

use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;

use crate::{VideoError, VideoResult, VulkanVideoBitstreamBuffer, VulkanVideoCodecDevice};

use super::SimpleEncoder;
use super::config::{EncodePacket, FrameType};

/// The most frames an encoder has on the GPU at once.
pub const ENCODES_IN_FLIGHT: usize = 3;

/// The longest the CPU waits for one encode before the encode is reported
/// stalled rather than waited on further.
pub const LONGEST_AN_ENCODE_IS_WAITED_FOR: Duration = Duration::from_secs(2);

/// Names one frame handed to the encoder, in the order frames were handed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EncodeSubmission {
    pub number: u64,
}

/// What one submitted frame came to once the encoder read it back, or why
/// it was not read back.
#[derive(Debug)]
pub struct EncodeFinished {
    pub submission: EncodeSubmission,
    pub outcome: VideoResult<EncodePacket>,
}

/// One slot of the ring: what a frame's encode records into and writes.
pub(crate) struct EncodeSlot {
    pub(crate) command_buffer: vk::CommandBuffer,
    pub(crate) bitstream_buffer: VulkanVideoBitstreamBuffer,
}

/// A frame on the GPU: the slot it encodes through, the value the encode
/// queue signals once it completes, and what its packet is built from.
pub(crate) struct EncodeInFlight {
    pub(crate) submission: EncodeSubmission,
    pub(crate) slot_index: usize,
    pub(crate) encoded_value: u64,
    pub(crate) frame_type: FrameType,
    pub(crate) display_pts: u64,
    pub(crate) timestamp_ns: Option<i64>,
    pub(crate) prepends_the_header: bool,
}

/// Where the next frame encodes: its slot, the value its encode signals,
/// and the value the slot's previous encode signaled, 0 for a slot never
/// used, which whatever the frame writes into the slot waits for first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NextEncodeSlot {
    pub(crate) slot_index: usize,
    pub(crate) encoded_value: u64,
    pub(crate) previous_encoded_value_of_the_slot: u64,
}

/// The ring, the encoder's timeline, and the frames on the GPU, oldest first.
pub(crate) struct EncodesInFlight {
    pub(crate) slots: Vec<EncodeSlot>,
    pub(crate) encoded_timeline: vk::Semaphore,
    last_encoded_value_submitted: u64,
    in_flight: VecDeque<EncodeInFlight>,
}

impl EncodesInFlight {
    /// The ring over `slots`, encodes completing on `encoded_timeline`, a
    /// timeline at 0 nothing has signaled.
    pub(crate) fn new(slots: Vec<EncodeSlot>, encoded_timeline: vk::Semaphore) -> Self {
        Self {
            slots,
            encoded_timeline,
            last_encoded_value_submitted: 0,
            in_flight: VecDeque::new(),
        }
    }

    /// Where the next frame encodes.
    pub(crate) fn next_slot(&self) -> NextEncodeSlot {
        next_encode_slot_after(self.last_encoded_value_submitted, self.slots.len())
    }

    /// Whether the next frame's slot still holds a frame not read back.
    pub(crate) fn the_next_slot_is_held(&self) -> bool {
        self.in_flight.len() >= self.slots.len()
    }

    /// Record `encode` as submitted: it took [`Self::next_slot`].
    pub(crate) fn submitted(&mut self, encode: EncodeInFlight) {
        self.last_encoded_value_submitted = encode.encoded_value;
        self.in_flight.push_back(encode);
    }

    /// How many frames are on the GPU and not yet read back.
    pub(crate) fn count(&self) -> usize {
        self.in_flight.len()
    }

    /// Whether the oldest frame on the GPU has completed, read without
    /// waiting.
    pub(crate) fn the_oldest_has_completed(
        &self,
        device: &vulkanalia::Device,
    ) -> VideoResult<bool> {
        let Some(oldest) = self.in_flight.front() else {
            return Ok(false);
        };
        let reached = unsafe { device.get_semaphore_counter_value(self.encoded_timeline) }?;
        Ok(reached >= oldest.encoded_value)
    }

    /// Wait at most `longest_wait` for the oldest frame on the GPU to
    /// complete, and answer how long the CPU waited; refused, naming the
    /// frame, when it has not completed by then.
    pub(crate) fn wait_for_the_oldest(
        &self,
        device: &vulkanalia::Device,
        longest_wait: Duration,
    ) -> VideoResult<Duration> {
        let Some(oldest) = self.in_flight.front() else {
            return Ok(Duration::ZERO);
        };
        let wait_started = Instant::now();
        let semaphores = [self.encoded_timeline];
        let values = [oldest.encoded_value];
        let wait_info = vk::SemaphoreWaitInfo::builder()
            .semaphores(&semaphores)
            .values(&values);
        let timeout_ns = u64::try_from(longest_wait.as_nanos()).unwrap_or(u64::MAX);
        let answered = unsafe { device.wait_semaphores(&wait_info, timeout_ns) }?;
        let waited = wait_started.elapsed();
        if answered == vk::SuccessCode::TIMEOUT {
            return Err(VideoError::EncodeStalled {
                submission_number: oldest.submission.number,
                waited,
            });
        }
        Ok(waited)
    }

    /// Let go of the oldest frame on the GPU, to read it back or report it.
    pub(crate) fn take_the_oldest(&mut self) -> Option<EncodeInFlight> {
        self.in_flight.pop_front()
    }
}

/// One frame handed to the encode queue: the picture it reads, the slot it
/// encodes through, and, when another queue wrote the picture, the timeline
/// value that write signals, which the encode waits for on the GPU.
pub(crate) struct FrameSubmittedForEncode {
    pub(crate) source_view: vk::ImageView,
    pub(crate) frame_type: FrameType,
    pub(crate) display_pts: u64,
    pub(crate) timestamp_ns: Option<i64>,
    pub(crate) slot: NextEncodeSlot,
    pub(crate) source_written_on_the_gpu: Option<TimelineValueOnTheGpu>,
}

/// A timeline semaphore and the value a GPU wait waits for it to reach.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TimelineValueOnTheGpu {
    pub(crate) timeline: vk::Semaphore,
    pub(crate) value: u64,
}

/// Record, at the top of an encode's command buffer, the wait for every
/// encode before it on the queue: those may still be writing the reference
/// pictures this one reads, and reading the ones it overwrites, since nothing
/// waits for them on the CPU.
///
/// # Safety
/// `command_buffer` is recording on the encode queue's family.
pub(crate) unsafe fn record_the_wait_for_every_earlier_encode(
    device: &vulkanalia::Device,
    command_buffer: vk::CommandBuffer,
) {
    let encode_reads_and_writes =
        vk::AccessFlags2::VIDEO_ENCODE_WRITE_KHR | vk::AccessFlags2::VIDEO_ENCODE_READ_KHR;
    let after_every_earlier_encode = [vk::MemoryBarrier2::builder()
        .src_stage_mask(vk::PipelineStageFlags2::VIDEO_ENCODE_KHR)
        .src_access_mask(encode_reads_and_writes)
        .dst_stage_mask(vk::PipelineStageFlags2::VIDEO_ENCODE_KHR)
        .dst_access_mask(encode_reads_and_writes)
        .build()];
    unsafe {
        device.cmd_pipeline_barrier2(
            command_buffer,
            &vk::DependencyInfo::builder().memory_barriers(&after_every_earlier_encode),
        )
    };
}

/// Record, after an encode, its bitstream's hand-off to the CPU, which reads
/// it once the timeline says the encode completed.
///
/// # Safety
/// `command_buffer` is recording on the encode queue's family.
pub(crate) unsafe fn record_the_bitstream_handed_to_the_host(
    device: &vulkanalia::Device,
    command_buffer: vk::CommandBuffer,
    bitstream_buffer: vk::Buffer,
) {
    let bitstream_to_the_host = [vk::BufferMemoryBarrier2::builder()
        .src_stage_mask(vk::PipelineStageFlags2::VIDEO_ENCODE_KHR)
        .src_access_mask(vk::AccessFlags2::VIDEO_ENCODE_WRITE_KHR)
        .dst_stage_mask(vk::PipelineStageFlags2::HOST)
        .dst_access_mask(vk::AccessFlags2::HOST_READ)
        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .buffer(bitstream_buffer)
        .offset(0)
        .size(vk::WHOLE_SIZE)
        .build()];
    unsafe {
        device.cmd_pipeline_barrier2(
            command_buffer,
            &vk::DependencyInfo::builder().buffer_memory_barriers(&bitstream_to_the_host),
        )
    };
}

/// Submit an encode's `command_buffer` on `encode_queue`, waiting on the GPU
/// for its source's write when another queue wrote it, and signaling
/// `encoded` once it completes. No fence: nothing waits for it here.
///
/// # Safety
/// `command_buffer` is recorded, on a pool of `encode_queue`'s family, and
/// both timelines live on `codec_device`.
pub(crate) unsafe fn submit_the_encode(
    codec_device: &dyn VulkanVideoCodecDevice,
    encode_queue: vk::Queue,
    command_buffer: vk::CommandBuffer,
    source_written_on_the_gpu: Option<TimelineValueOnTheGpu>,
    encoded: TimelineValueOnTheGpu,
) -> VideoResult<()> {
    let command_buffers = [vk::CommandBufferSubmitInfo::builder()
        .command_buffer(command_buffer)
        .build()];
    let source_written = source_written_on_the_gpu.map(|written| {
        vk::SemaphoreSubmitInfo::builder()
            .semaphore(written.timeline)
            .value(written.value)
            .stage_mask(vk::PipelineStageFlags2::VIDEO_ENCODE_KHR)
            .build()
    });
    let waits: &[vk::SemaphoreSubmitInfo] = match &source_written {
        Some(source_written) => std::slice::from_ref(source_written),
        None => &[],
    };
    let signals = [vk::SemaphoreSubmitInfo::builder()
        .semaphore(encoded.timeline)
        .value(encoded.value)
        .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
        .build()];
    let submit = vk::SubmitInfo2::builder()
        .wait_semaphore_infos(waits)
        .command_buffer_infos(&command_buffers)
        .signal_semaphore_infos(&signals)
        .build();
    unsafe { codec_device.submit_to_queue(encode_queue, &[submit], vk::Fence::null()) }
}

/// The slot of a ring of `slot_count` the encode after the one that
/// signaled `last_encoded_value_submitted` takes.
pub(super) fn next_encode_slot_after(
    last_encoded_value_submitted: u64,
    slot_count: usize,
) -> NextEncodeSlot {
    let encoded_value = last_encoded_value_submitted + 1;
    let slot_count = slot_count as u64;
    NextEncodeSlot {
        slot_index: (last_encoded_value_submitted % slot_count) as usize,
        encoded_value,
        previous_encoded_value_of_the_slot: encoded_value.saturating_sub(slot_count),
    }
}

impl SimpleEncoder {
    /// Read back every frame whose encode has completed, oldest first,
    /// without waiting on the GPU: a frame still encoding stays in flight,
    /// and so does every frame handed after it.
    pub fn take_the_finished_encodes(&mut self) -> Vec<EncodeFinished> {
        let mut finished = std::mem::take(&mut self.finished_and_not_yet_taken);
        loop {
            let Some(encodes_in_flight) = self.encodes_in_flight.as_ref() else {
                return finished;
            };
            match encodes_in_flight.the_oldest_has_completed(&self.device) {
                Ok(true) => {}
                Ok(false) => return finished,
                Err(unread) => {
                    finished.extend(self.the_oldest_reported_as(unread));
                    return finished;
                }
            }
            finished.extend(self.read_back_the_oldest());
        }
    }

    /// Read back every frame on the GPU, oldest first, waiting for each at
    /// most [`LONGEST_AN_ENCODE_IS_WAITED_FOR`].
    pub fn wait_for_every_encode_in_flight(&mut self) -> Vec<EncodeFinished> {
        self.wait_for_every_encode_in_flight_at_most(LONGEST_AN_ENCODE_IS_WAITED_FOR)
    }

    /// Read back every frame on the GPU, oldest first, waiting for each at
    /// most `longest_wait`. A frame that has not completed by then is
    /// reported as [`VideoError::EncodeStalled`] and let go of — the next
    /// frame starts a new group, since its reference may never be written —
    /// and the wait moves on to the next.
    pub fn wait_for_every_encode_in_flight_at_most(
        &mut self,
        longest_wait: Duration,
    ) -> Vec<EncodeFinished> {
        let mut finished = std::mem::take(&mut self.finished_and_not_yet_taken);
        while self.frames_in_flight() > 0 {
            finished.extend(self.wait_for_the_oldest_and_read_it_back(longest_wait));
        }
        finished
    }

    /// Read back every frame on the GPU now, as
    /// [`wait_for_every_encode_in_flight`](Self::wait_for_every_encode_in_flight)
    /// does, and hand them out with the next frames taken: whatever they read
    /// may then be let go of.
    pub(crate) fn read_back_every_encode_in_flight_to_hand_out_later(&mut self) {
        let finished = self.wait_for_every_encode_in_flight();
        self.finished_and_not_yet_taken = finished;
    }

    /// How many frames are on the GPU and not yet read back.
    pub fn frames_in_flight(&self) -> usize {
        self.encodes_in_flight
            .as_ref()
            .map_or(0, EncodesInFlight::count)
    }

    /// Wait at most `longest_wait` for the oldest frame on the GPU, then
    /// read it back or report it stalled.
    pub(crate) fn wait_for_the_oldest_and_read_it_back(
        &mut self,
        longest_wait: Duration,
    ) -> Option<EncodeFinished> {
        let waited = self
            .encodes_in_flight
            .as_ref()?
            .wait_for_the_oldest(&self.device, longest_wait);
        match waited {
            Ok(waited) => {
                if !waited.is_zero() {
                    tracing::debug!(
                        waited_ms = waited.as_secs_f64() * 1000.0,
                        frames_in_flight = self.frames_in_flight(),
                        "the encoder's thread waited on the GPU for its oldest encode"
                    );
                }
                self.read_back_the_oldest()
            }
            Err(stalled) => {
                tracing::warn!("{stalled}");
                self.the_oldest_reported_as(stalled)
            }
        }
    }

    /// Let go of the oldest frame, reporting it as `unread`; the next frame
    /// starts a new group.
    fn the_oldest_reported_as(&mut self, unread: VideoError) -> Option<EncodeFinished> {
        let oldest = self.encodes_in_flight.as_mut()?.take_the_oldest()?;
        self.force_idr_flag = true;
        Some(EncodeFinished {
            submission: oldest.submission,
            outcome: Err(unread),
        })
    }

    /// Read back the oldest frame, whose encode has completed: its feedback
    /// query names where in its slot's bitstream buffer it was written and
    /// how much.
    fn read_back_the_oldest(&mut self) -> Option<EncodeFinished> {
        let oldest = self.encodes_in_flight.as_mut()?.take_the_oldest()?;
        let outcome = self.read_back(&oldest);
        if outcome.is_err() {
            self.force_idr_flag = true;
        }
        Some(EncodeFinished {
            submission: oldest.submission,
            outcome,
        })
    }

    fn read_back(&self, encode: &EncodeInFlight) -> VideoResult<EncodePacket> {
        let feedback = self
            .query_pool
            .as_ref()
            .ok_or_else(|| VideoError::Rhi("the encoder has no feedback query pool".into()))?
            .fetch_video_encode_feedback(encode.slot_index as u32)
            .map_err(|e| VideoError::BitstreamError(format!("encoder feedback: {e}")))?;
        let offset = feedback.bitstream_buffer_offset.ok_or_else(|| {
            VideoError::BitstreamError("the encoder's feedback names no bitstream offset".into())
        })? as usize;
        let size = feedback.bitstream_bytes_written.ok_or_else(|| {
            VideoError::BitstreamError("the encoder's feedback names no bitstream size".into())
        })? as usize;
        let bitstream_buffer = &self
            .encodes_in_flight
            .as_ref()
            .ok_or_else(|| VideoError::Rhi("the encoder has no ring of encode slots".into()))?
            .slots[encode.slot_index]
            .bitstream_buffer;
        if offset + size > bitstream_buffer.size() as usize {
            return Err(VideoError::BitstreamError(format!(
                "the encoder's feedback names {size} bytes at offset {offset}, past the \
                 {}-byte bitstream buffer",
                bitstream_buffer.size()
            )));
        }
        tracing::debug!(
            submission = encode.submission.number,
            offset,
            size,
            "Encode feedback"
        );
        let mut data = Vec::with_capacity(size + self.cached_header.len());
        if encode.prepends_the_header {
            data.extend_from_slice(&self.cached_header);
        }
        let header_length = data.len();
        data.resize(header_length + size, 0);
        if size > 0 {
            // SAFETY: the encode that wrote these bytes completed, the range
            // lies inside the persistently mapped buffer, and nothing writes
            // the slot again before this frame is read back.
            unsafe {
                ptr::copy_nonoverlapping(
                    bitstream_buffer.mapped_ptr().add(offset),
                    data[header_length..].as_mut_ptr(),
                    size,
                );
            }
        }
        Ok(EncodePacket {
            data,
            frame_type: encode.frame_type,
            pts: encode.display_pts,
            is_keyframe: encode.frame_type == FrameType::Idr,
            timestamp_ns: encode.timestamp_ns,
        })
    }

    /// Hand the next frame a slot: a full ring first reads back its oldest
    /// frame, waiting for it at most [`LONGEST_AN_ENCODE_IS_WAITED_FOR`], so
    /// the slot is free. What was read back is handed out with the next
    /// frames taken.
    pub(crate) fn free_the_next_encode_slot(&mut self) -> VideoResult<NextEncodeSlot> {
        let encodes_in_flight = self
            .encodes_in_flight
            .as_ref()
            .ok_or_else(|| VideoError::Rhi("the encoder has no ring of encode slots".into()))?;
        if encodes_in_flight.the_next_slot_is_held()
            && let Some(read_back) =
                self.wait_for_the_oldest_and_read_it_back(LONGEST_AN_ENCODE_IS_WAITED_FOR)
        {
            self.finished_and_not_yet_taken.push(read_back);
        }
        self.encodes_in_flight
            .as_ref()
            .map(EncodesInFlight::next_slot)
            .ok_or_else(|| VideoError::Rhi("the encoder has no ring of encode slots".into()))
    }

    /// Read back every frame on the GPU and answer the packets in order, or
    /// the first frame that failed.
    pub(crate) fn every_packet_once_every_encode_in_flight_finished(
        &mut self,
    ) -> VideoResult<Vec<EncodePacket>> {
        self.wait_for_every_encode_in_flight()
            .into_iter()
            .map(|encode_finished| encode_finished.outcome)
            .collect()
    }

    /// Destroy the ring's timeline; its slots' buffers go with the ring.
    pub(crate) fn destroy_the_encodes_in_flight(&mut self) {
        if let Some(encodes_in_flight) = self.encodes_in_flight.take() {
            unsafe {
                self.device
                    .destroy_semaphore(encodes_in_flight.encoded_timeline, None)
            };
        }
    }
}
