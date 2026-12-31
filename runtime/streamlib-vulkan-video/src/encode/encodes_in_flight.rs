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
use std::sync::Arc;
use std::time::{Duration, Instant};

use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;

use crate::rgb_to_nv12::RgbToNv12Converter;
use crate::{
    TimesOnAVideoQueue, VideoError, VideoResult, VulkanVideoBitstreamBuffer, VulkanVideoCodecDevice,
};

use super::SimpleEncoder;
use super::config::{EncodePacket, FrameType};

/// The most frames an encoder has on the GPU at once.
pub const ENCODES_IN_FLIGHT: usize = 3;

/// The longest the CPU waits for one encode before the encode is reported
/// stalled rather than waited on further.
pub const LONGEST_AN_ENCODE_IS_WAITED_FOR: Duration = Duration::from_secs(2);

/// The longest an encoder's teardown waits for the GPU to finish its work
/// before it hands what the GPU still uses to the process's reaper of stalled
/// teardowns, rather than destroy it under the GPU.
pub const LONGEST_A_TEARDOWN_WAITS: Duration = Duration::from_secs(5);

/// Whatever keeps alive what the GPU reads: dropped once the GPU is done with
/// it, and left alive for as long as the GPU is not.
pub type KeptUntilTheGpuIsDoneWithIt = Arc<dyn Send + Sync>;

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

/// A frame the encoder did not take, and what the GPU still reads of it
/// when its conversion reached the GPU before its encode was refused.
#[derive(Debug)]
pub struct FrameNotHandedToTheEncoder {
    pub why: VideoError,
    pub still_read_by_the_gpu: Option<SourceStillReadByTheGpu>,
}

/// A frame's source the GPU reads, and the encoder keeps, until
/// [`SimpleEncoder::first_frame_the_gpu_still_holds`] is past `submission`,
/// and the layout the conversion leaves it in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceStillReadByTheGpu {
    pub submission: EncodeSubmission,
    pub source_left_in: streamlib_consumer_rhi::VulkanLayout,
}

impl From<VideoError> for FrameNotHandedToTheEncoder {
    fn from(why: VideoError) -> Self {
        Self {
            why,
            still_read_by_the_gpu: None,
        }
    }
}

impl From<FrameNotHandedToTheEncoder> for VideoError {
    fn from(not_handed: FrameNotHandedToTheEncoder) -> Self {
        not_handed.why
    }
}

impl std::fmt::Display for FrameNotHandedToTheEncoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.why.fmt(f)
    }
}

/// One slot of the ring: what a frame's encode records into and writes.
pub(crate) struct EncodeSlot {
    pub(crate) command_buffer: vk::CommandBuffer,
    pub(crate) bitstream_buffer: VulkanVideoBitstreamBuffer,
}

/// A frame on the GPU: the slot it encodes through, the value that says the
/// GPU is done with that slot and the frame's source, and what its packet is
/// built from.
pub(crate) struct EncodeInFlight {
    pub(crate) submission: EncodeSubmission,
    pub(crate) slot_index: usize,
    /// Its encode's value on the encoder's timeline or, for a frame whose
    /// encode never reached the queue, its conversion's: only once it is
    /// reached may the slot be written again or the source let go of.
    pub(crate) done_on_the_gpu: TimelineValueOnTheGpu,
    pub(crate) frame_type: FrameType,
    pub(crate) display_pts: u64,
    pub(crate) timestamp_ns: Option<i64>,
    /// Whether its packet, or why it has none, was handed out already: a
    /// frame reported before the GPU was done with it stays in the ring,
    /// holding its slot, until it is.
    pub(crate) handed_out: bool,
    /// The frame not encoded that this one predicts from: it is reported
    /// not encoded too, its packet never handed out.
    pub(crate) predicts_from_a_frame_not_encoded: Option<EncodeSubmission>,
    /// The source the frame's conversion reads, let go of with the frame;
    /// `None` for a frame uploaded into the encoder's own source image.
    pub(crate) _source_kept: Option<KeptUntilTheGpuIsDoneWithIt>,
}

/// Where the next frame encodes: its slot and the value its encode
/// signals. A slot is handed out only once the ring has read, on the CPU,
/// that the GPU is done with the frame that held it before, whatever that
/// frame's encode came to, so nothing written into it waits on the GPU for
/// that frame: a frame whose encode never reached the queue signals no
/// value on the encoder's timeline to wait for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NextEncodeSlot {
    pub(crate) slot_index: usize,
    pub(crate) encoded_value: u64,
}

/// The ring, the encoder's timeline, and the frames on the GPU, oldest first.
pub(crate) struct EncodesInFlight {
    slots: Vec<EncodeSlot>,
    /// How long the encoder took over each frame, in the place of the frame's slot.
    pub(crate) times_on_the_encode_queue: TimesOnAVideoQueue,
    encoded_timeline: vk::Semaphore,
    last_encoded_value_submitted: u64,
    in_flight: VecDeque<EncodeInFlight>,
}

impl EncodesInFlight {
    /// The ring over `slots`, encodes completing on `encoded_timeline`, a
    /// timeline at 0 nothing has signaled.
    pub(crate) fn new(
        slots: Vec<EncodeSlot>,
        times_on_the_encode_queue: TimesOnAVideoQueue,
        encoded_timeline: vk::Semaphore,
    ) -> Self {
        Self {
            slots,
            times_on_the_encode_queue,
            encoded_timeline,
            last_encoded_value_submitted: 0,
            in_flight: VecDeque::new(),
        }
    }

    /// Slot `slot_index` of the ring.
    pub(crate) fn slot(&self, slot_index: usize) -> VideoResult<&EncodeSlot> {
        self.slots.get(slot_index).ok_or_else(|| {
            VideoError::Rhi(format!(
                "the encoder has {} encode slots, not slot {slot_index}",
                self.slots.len()
            ))
        })
    }

    /// `value` on the encoder's timeline.
    pub(crate) fn encoded_at(&self, value: u64) -> TimelineValueOnTheGpu {
        TimelineValueOnTheGpu {
            timeline: self.encoded_timeline,
            value,
        }
    }

    /// Where the next frame encodes.
    pub(crate) fn next_slot(&self) -> NextEncodeSlot {
        next_encode_slot_after(self.last_encoded_value_submitted, self.slots.len())
    }

    /// Whether the next frame's slot still holds a frame.
    pub(crate) fn the_next_slot_is_held(&self) -> bool {
        self.in_flight.len() >= self.slots.len()
    }

    /// Record `encode` as submitted: it took [`Self::next_slot`].
    pub(crate) fn submitted(&mut self, encode: EncodeInFlight, encoded_value: u64) {
        self.last_encoded_value_submitted = encoded_value;
        self.in_flight.push_back(encode);
    }

    /// How many frames the GPU still holds.
    pub(crate) fn count(&self) -> usize {
        self.in_flight.len()
    }

    /// The oldest frame the GPU still holds.
    pub(crate) fn oldest(&self) -> Option<&EncodeInFlight> {
        self.in_flight.front()
    }

    /// The encoder's timeline value every frame the GPU still holds on it
    /// is done at, the latest of theirs.
    pub(crate) fn every_encode_on_the_gpu(&self) -> Option<TimelineValueOnTheGpu> {
        self.in_flight
            .iter()
            .map(|encode| encode.done_on_the_gpu)
            .filter(|done| done.timeline == self.encoded_timeline)
            .max_by_key(|done| done.value)
    }

    /// Let go of every frame, oldest first, that was handed out and that the
    /// GPU is done with, read without waiting; a frame the GPU still holds
    /// holds every frame after it, as it holds its slot.
    pub(crate) fn let_go_of_the_frames_the_gpu_is_done_with(
        &mut self,
        device: &vulkanalia::Device,
    ) -> VideoResult<()> {
        while let Some(oldest) = self.in_flight.front() {
            if !oldest.handed_out || !oldest.done_on_the_gpu.is_reached(device)? {
                break;
            }
            self.in_flight.pop_front();
        }
        Ok(())
    }

    /// Mark every frame after the one at `index_not_encoded` that predicts
    /// from it — each up to the first sync point on the GPU — as not encoded.
    pub(crate) fn every_frame_predicting_from_one_not_encoded(&mut self, index_not_encoded: usize) {
        let Some(not_encoded) = self.in_flight.get(index_not_encoded).map(|e| e.submission) else {
            return;
        };
        for later in self.in_flight.iter_mut().skip(index_not_encoded + 1) {
            if later.frame_type == FrameType::Idr {
                break;
            }
            later
                .predicts_from_a_frame_not_encoded
                .get_or_insert(not_encoded);
        }
    }

    /// Destroy the encoder's timeline; the slots' buffers go with the ring.
    ///
    /// # Safety
    /// Nothing on the GPU signals or waits on the timeline any more.
    pub(crate) unsafe fn destroy(self, device: &vulkanalia::Device) {
        unsafe { device.destroy_semaphore(self.encoded_timeline, None) };
    }
}

/// One frame handed to the encode queue: the picture it reads, the slot it
/// encodes through, and, when another queue wrote the picture, the timeline
/// value that write signals, which the encode waits for on the GPU.
/// `source_kept` is what that write reads, kept until the GPU is done with the frame.
pub(crate) struct FrameSubmittedForEncode {
    pub(crate) source_view: vk::ImageView,
    pub(crate) frame_type: FrameType,
    pub(crate) display_pts: u64,
    pub(crate) timestamp_ns: Option<i64>,
    pub(crate) slot: NextEncodeSlot,
    pub(crate) source_written_on_the_gpu: Option<TimelineValueOnTheGpu>,
    pub(crate) source_kept: Option<KeptUntilTheGpuIsDoneWithIt>,
}

/// A timeline semaphore and the value a GPU wait waits for it to reach.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TimelineValueOnTheGpu {
    pub(crate) timeline: vk::Semaphore,
    pub(crate) value: u64,
}

impl TimelineValueOnTheGpu {
    /// This value as a submission waits for it or signals it at `stage`.
    pub(crate) fn submit_info(self, stage: vk::PipelineStageFlags2) -> vk::SemaphoreSubmitInfo {
        vk::SemaphoreSubmitInfo::builder()
            .semaphore(self.timeline)
            .value(self.value)
            .stage_mask(stage)
            .build()
    }

    /// Whether the timeline has reached this value, read without waiting.
    pub(crate) fn is_reached(self, device: &vulkanalia::Device) -> VideoResult<bool> {
        Ok(unsafe { device.get_semaphore_counter_value(self.timeline) }? >= self.value)
    }

    /// Wait at most `longest_wait` for the timeline to reach this value, and
    /// answer how long the CPU waited, or `None` when it was not reached.
    pub(crate) fn wait_at_most(
        self,
        device: &vulkanalia::Device,
        longest_wait: Duration,
    ) -> VideoResult<Option<Duration>> {
        wait_for_every_value_at_most(device, &[self], longest_wait)
    }
}

/// Wait at most `longest_wait` for every one of `values` to be reached, and
/// answer how long the CPU waited, or `None` when one was not reached.
pub(crate) fn wait_for_every_value_at_most(
    device: &vulkanalia::Device,
    values: &[TimelineValueOnTheGpu],
    longest_wait: Duration,
) -> VideoResult<Option<Duration>> {
    if values.is_empty() {
        return Ok(Some(Duration::ZERO));
    }
    let wait_started = Instant::now();
    let semaphores: Vec<vk::Semaphore> = values.iter().map(|value| value.timeline).collect();
    let counts: Vec<u64> = values.iter().map(|value| value.value).collect();
    let wait_info = vk::SemaphoreWaitInfo::builder()
        .semaphores(&semaphores)
        .values(&counts);
    let timeout_ns = u64::try_from(longest_wait.as_nanos()).unwrap_or(u64::MAX);
    let answered = unsafe { device.wait_semaphores(&wait_info, timeout_ns) }?;
    Ok((answered != vk::SuccessCode::TIMEOUT).then(|| wait_started.elapsed()))
}

/// Whether every one of `values` is reached, read without waiting.
pub(super) fn every_value_is_reached(
    device: &vulkanalia::Device,
    values: &[TimelineValueOnTheGpu],
) -> VideoResult<bool> {
    for value in values {
        if !value.is_reached(device)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The value each of an encoder's timelines reaches once the GPU is done with
/// everything submitted on it: the encodes `encodes_in_flight` holds and every
/// conversion of `converter`.
pub(super) fn every_value_the_gpu_signals_last(
    encodes_in_flight: Option<&EncodesInFlight>,
    converter: Option<&RgbToNv12Converter>,
) -> Vec<TimelineValueOnTheGpu> {
    encodes_in_flight
        .and_then(EncodesInFlight::every_encode_on_the_gpu)
        .into_iter()
        .chain(converter.and_then(RgbToNv12Converter::every_conversion_submitted))
        .collect()
}

/// A timeline semaphore at 0, which nothing has signaled.
///
/// # Safety
/// `device` is live; the caller destroys the semaphore.
pub(crate) unsafe fn create_timeline_at_zero(
    device: &vulkanalia::Device,
) -> VideoResult<vk::Semaphore> {
    let mut timeline_type = vk::SemaphoreTypeCreateInfo::builder()
        .semaphore_type(vk::SemaphoreType::TIMELINE)
        .initial_value(0);
    Ok(unsafe {
        device.create_semaphore(
            &vk::SemaphoreCreateInfo::builder().push_next(&mut timeline_type),
            None,
        )
    }?)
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
/// `encoded` once it completes. No fence: nothing waits for it here. With no
/// command buffer, the submission only signals `encoded` once the source is
/// written, so the slot is let go of in the queue's order.
///
/// # Safety
/// `command_buffer` is recorded, on a pool of `encode_queue`'s family, and
/// both timelines live on `codec_device`.
pub(crate) unsafe fn submit_the_encode(
    codec_device: &dyn VulkanVideoCodecDevice,
    encode_queue: vk::Queue,
    command_buffer: Option<vk::CommandBuffer>,
    source_written_on_the_gpu: Option<TimelineValueOnTheGpu>,
    encoded: TimelineValueOnTheGpu,
) -> VideoResult<()> {
    let command_buffers: Vec<vk::CommandBufferSubmitInfo> = command_buffer
        .into_iter()
        .map(|command_buffer| {
            vk::CommandBufferSubmitInfo::builder()
                .command_buffer(command_buffer)
                .build()
        })
        .collect();
    // Every command waits, so the encoder's time begins once the source is written.
    let waits: Vec<vk::SemaphoreSubmitInfo> = source_written_on_the_gpu
        .into_iter()
        .map(|written| written.submit_info(vk::PipelineStageFlags2::ALL_COMMANDS))
        .collect();
    let signals = [encoded.submit_info(vk::PipelineStageFlags2::ALL_COMMANDS)];
    let submit = vk::SubmitInfo2::builder()
        .wait_semaphore_infos(&waits)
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
    NextEncodeSlot {
        slot_index: (last_encoded_value_submitted % slot_count as u64) as usize,
        encoded_value: last_encoded_value_submitted + 1,
    }
}

impl SimpleEncoder {
    /// The ring of encode slots, refused for an encoder never configured.
    pub(crate) fn the_encodes_in_flight(&self) -> VideoResult<&EncodesInFlight> {
        self.encodes_in_flight
            .as_ref()
            .ok_or_else(|| VideoError::Rhi("the encoder has no ring of encode slots".into()))
    }

    /// The ring of encode slots, to change, refused for an encoder never
    /// configured.
    pub(crate) fn the_encodes_in_flight_mut(&mut self) -> VideoResult<&mut EncodesInFlight> {
        self.encodes_in_flight
            .as_mut()
            .ok_or_else(|| VideoError::Rhi("the encoder has no ring of encode slots".into()))
    }

    /// Hand out every frame whose encode has completed, oldest first,
    /// without waiting on the GPU: a frame still encoding is handed out
    /// later, and so is every frame handed after it.
    pub fn take_the_finished_encodes(&mut self) -> Vec<EncodeFinished> {
        let mut finished = std::mem::take(&mut self.finished_and_not_yet_taken);
        let mut index = 0;
        while let Some(encode) = self.encode_at(index) {
            if !encode.handed_out {
                match encode.done_on_the_gpu.is_reached(&self.device) {
                    Ok(true) => finished.extend(self.hand_out(index)),
                    Ok(false) => break,
                    Err(unread) => {
                        finished.extend(self.hand_out_as_not_encoded(index, unread));
                        break;
                    }
                }
            }
            index += 1;
        }
        self.let_go_of_the_frames_the_gpu_is_done_with();
        finished
    }

    /// Hand out every frame the GPU holds, oldest first, waiting for each at
    /// most [`LONGEST_AN_ENCODE_IS_WAITED_FOR`].
    pub fn wait_for_every_encode_in_flight(&mut self) -> Vec<EncodeFinished> {
        self.wait_for_every_encode_in_flight_at_most(LONGEST_AN_ENCODE_IS_WAITED_FOR)
    }

    /// Hand out every frame the GPU holds, oldest first, waiting for each at
    /// most `longest_wait`. A frame that has not completed by then is
    /// reported as [`VideoError::EncodeStalled`], and every frame after it
    /// that predicts from it as not encoded; the next frame starts a new
    /// group. Such frames keep their slots, and their sources stay read,
    /// until the GPU is done with them: see
    /// [`first_frame_the_gpu_still_holds`](Self::first_frame_the_gpu_still_holds).
    pub fn wait_for_every_encode_in_flight_at_most(
        &mut self,
        longest_wait: Duration,
    ) -> Vec<EncodeFinished> {
        let mut finished = std::mem::take(&mut self.finished_and_not_yet_taken);
        let mut index = 0;
        while let Some(encode) = self.encode_at(index) {
            if !encode.handed_out {
                finished.extend(self.wait_for_it_and_hand_it_out(index, longest_wait));
            }
            index += 1;
        }
        self.let_go_of_the_frames_the_gpu_is_done_with();
        finished
    }

    /// The oldest frame the GPU still holds, every one handed before it let
    /// go of: whatever a frame handed before it read may be let go of too.
    pub fn first_frame_the_gpu_still_holds(&self) -> Option<EncodeSubmission> {
        self.encodes_in_flight
            .as_ref()
            .and_then(EncodesInFlight::oldest)
            .map(|oldest| oldest.submission)
    }

    /// Hand out every frame the GPU holds now, as
    /// [`wait_for_every_encode_in_flight`](Self::wait_for_every_encode_in_flight)
    /// does, with the next frames taken; refused while the GPU still holds a
    /// frame, whose source must stay as it is.
    pub(crate) fn hand_out_every_encode_in_flight_later(&mut self) -> VideoResult<()> {
        let finished = self.wait_for_every_encode_in_flight();
        self.finished_and_not_yet_taken = finished;
        match self.first_frame_the_gpu_still_holds() {
            None => Ok(()),
            Some(held) => Err(VideoError::EncodeSlotStillOnTheGpu {
                frame_holding_it: held.number,
            }),
        }
    }

    /// How many frames the GPU holds, handed out or not.
    pub fn frames_in_flight(&self) -> usize {
        self.encodes_in_flight
            .as_ref()
            .map_or(0, EncodesInFlight::count)
    }

    fn encode_at(&self, index: usize) -> Option<&EncodeInFlight> {
        self.encodes_in_flight.as_ref()?.in_flight.get(index)
    }

    fn let_go_of_the_frames_the_gpu_is_done_with(&mut self) {
        let device = self.device.clone();
        if let Some(encodes_in_flight) = self.encodes_in_flight.as_mut()
            && let Err(unread) =
                encodes_in_flight.let_go_of_the_frames_the_gpu_is_done_with(&device)
        {
            tracing::warn!("the encoder could not read its timeline: {unread}");
        }
    }

    /// Wait at most `longest_wait` for the frame at `index`, then hand it
    /// out, or report it stalled with every frame predicting from it.
    fn wait_for_it_and_hand_it_out(
        &mut self,
        index: usize,
        longest_wait: Duration,
    ) -> Vec<EncodeFinished> {
        let Some(encode) = self.encode_at(index) else {
            return Vec::new();
        };
        let (submission, done_on_the_gpu) = (encode.submission, encode.done_on_the_gpu);
        match done_on_the_gpu.wait_at_most(&self.device, longest_wait) {
            Ok(Some(waited)) => {
                if !waited.is_zero() {
                    tracing::debug!(
                        waited_ms = waited.as_secs_f64() * 1000.0,
                        frames_in_flight = self.frames_in_flight(),
                        "the encoder's thread waited on the GPU for an encode"
                    );
                }
                self.hand_out(index).into_iter().collect()
            }
            Ok(None) => {
                let stalled = VideoError::EncodeStalled {
                    submission_number: submission.number,
                    waited: longest_wait,
                };
                tracing::warn!("{stalled}");
                self.hand_out_as_not_encoded(index, stalled)
            }
            Err(unread) => self.hand_out_as_not_encoded(index, unread),
        }
    }

    /// Hand out the frame at `index`, which the GPU is done with: its packet,
    /// or, for one predicting from a frame not encoded, why it has none.
    fn hand_out(&mut self, index: usize) -> Option<EncodeFinished> {
        let encode = self.encode_at(index)?;
        if let Some(frame_not_encoded) = encode.predicts_from_a_frame_not_encoded {
            let not_encoded = VideoError::EncodedFromAFrameNotEncoded {
                submission_number: encode.submission.number,
                frame_not_encoded: frame_not_encoded.number,
            };
            return self
                .hand_out_as_not_encoded(index, not_encoded)
                .into_iter()
                .next();
        }
        // Decided as the packet is handed out, not as the frame is submitted,
        // so an IDR never handed out, as one that stalled, leaves the header
        // to the next IDR handed out.
        let prepends_the_header = encode.frame_type == FrameType::Idr
            && (self.prepend_header || !self.a_header_was_handed_out);
        let packet = match self.read_back(encode, prepends_the_header) {
            Ok(packet) => {
                self.a_header_was_handed_out |= prepends_the_header;
                packet
            }
            Err(unread) => {
                return self
                    .hand_out_as_not_encoded(index, unread)
                    .into_iter()
                    .next();
            }
        };
        let encode = self
            .the_encodes_in_flight_mut()
            .ok()?
            .in_flight
            .get_mut(index)?;
        encode.handed_out = true;
        Some(EncodeFinished {
            submission: encode.submission,
            outcome: Ok(packet),
        })
    }

    /// Hand out the frame at `index` as not encoded, for `why`, and every
    /// frame after it that predicts from it, the GPU done with them or not;
    /// the next frame starts a new group. Each keeps its slot until the GPU
    /// is done with it.
    fn hand_out_as_not_encoded(&mut self, index: usize, why: VideoError) -> Vec<EncodeFinished> {
        self.force_idr_flag = true;
        let Some(encodes_in_flight) = self.encodes_in_flight.as_mut() else {
            return Vec::new();
        };
        encodes_in_flight.every_frame_predicting_from_one_not_encoded(index);
        let mut not_encoded = Vec::new();
        let Some(encode) = encodes_in_flight.in_flight.get_mut(index) else {
            return not_encoded;
        };
        encode.handed_out = true;
        not_encoded.push(EncodeFinished {
            submission: encode.submission,
            outcome: Err(why),
        });
        let stalled = matches!(
            not_encoded[0].outcome,
            Err(VideoError::EncodeStalled { .. })
        );
        if stalled {
            // A frame encoded behind a stalled one is stalled behind it too,
            // so each predicting from it is reported now, not waited on.
            for later in encodes_in_flight.in_flight.iter_mut().skip(index + 1) {
                let Some(frame_not_encoded) = later.predicts_from_a_frame_not_encoded else {
                    break;
                };
                if later.handed_out {
                    continue;
                }
                later.handed_out = true;
                not_encoded.push(EncodeFinished {
                    submission: later.submission,
                    outcome: Err(VideoError::EncodedFromAFrameNotEncoded {
                        submission_number: later.submission.number,
                        frame_not_encoded: frame_not_encoded.number,
                    }),
                });
            }
        }
        not_encoded
    }

    fn read_back(
        &self,
        encode: &EncodeInFlight,
        prepends_the_header: bool,
    ) -> VideoResult<EncodePacket> {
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
            .the_encodes_in_flight()?
            .slot(encode.slot_index)?
            .bitstream_buffer;
        if offset + size > bitstream_buffer.size() as usize {
            return Err(VideoError::BitstreamError(format!(
                "the encoder's feedback names {size} bytes at offset {offset}, past the \
                 {}-byte bitstream buffer",
                bitstream_buffer.size()
            )));
        }
        let read_back_started = Instant::now();
        let mut data = Vec::with_capacity(size + self.cached_header.len());
        if prepends_the_header {
            data.extend_from_slice(&self.cached_header);
        }
        let header_length = data.len();
        data.resize(header_length + size, 0);
        if size > 0 {
            // SAFETY: the encode that wrote these bytes completed, the range
            // lies inside the persistently mapped buffer, and nothing writes
            // the slot again before the frame is let go of.
            unsafe {
                ptr::copy_nonoverlapping(
                    bitstream_buffer.mapped_ptr().add(offset),
                    data[header_length..].as_mut_ptr(),
                    size,
                );
            }
        }
        tracing::debug!(
            submission = encode.submission.number,
            offset,
            size,
            read_back_ms = read_back_started.elapsed().as_secs_f64() * 1000.0,
            "Encode feedback"
        );
        Ok(EncodePacket {
            data,
            frame_type: encode.frame_type,
            pts: encode.display_pts,
            is_keyframe: encode.frame_type == FrameType::Idr,
            timestamp_ns: encode.timestamp_ns,
            time_on_the_encoder: self
                .the_encodes_in_flight()?
                .times_on_the_encode_queue
                .how_long_a_picture_took(encode.slot_index as u32),
        })
    }

    /// Hand the next frame a slot. A full ring first hands out its oldest
    /// frame, waiting for it at most [`LONGEST_AN_ENCODE_IS_WAITED_FOR`],
    /// and what it hands out goes with the next frames taken; refused while
    /// the GPU still holds the slot, as it does a frame reported stalled,
    /// read without waiting again.
    pub(crate) fn free_the_next_encode_slot(&mut self) -> VideoResult<NextEncodeSlot> {
        if self.the_encodes_in_flight()?.the_next_slot_is_held() {
            let oldest_handed_out = self.encode_at(0).is_some_and(|oldest| oldest.handed_out);
            if !oldest_handed_out {
                let handed_out =
                    self.wait_for_it_and_hand_it_out(0, LONGEST_AN_ENCODE_IS_WAITED_FOR);
                self.finished_and_not_yet_taken.extend(handed_out);
            }
            let device = self.device.clone();
            self.the_encodes_in_flight_mut()?
                .let_go_of_the_frames_the_gpu_is_done_with(&device)?;
        }
        let encodes_in_flight = self.the_encodes_in_flight()?;
        if encodes_in_flight.the_next_slot_is_held() {
            let frame_holding_it = encodes_in_flight
                .oldest()
                .map_or(0, |oldest| oldest.submission.number);
            return Err(VideoError::EncodeSlotStillOnTheGpu { frame_holding_it });
        }
        Ok(encodes_in_flight.next_slot())
    }

    /// Hand out every frame the GPU holds and answer their packets in order;
    /// for a frame not encoded, answer why instead, and keep every other
    /// frame's outcome, packets included, to hand out with the next frames
    /// taken.
    pub(crate) fn every_packet_once_every_encode_in_flight_finished(
        &mut self,
    ) -> VideoResult<Vec<EncodePacket>> {
        let mut finished = self.wait_for_every_encode_in_flight();
        let Some(first_not_encoded) = finished
            .iter()
            .position(|encode_finished| encode_finished.outcome.is_err())
        else {
            return Ok(finished
                .into_iter()
                .filter_map(|encode_finished| encode_finished.outcome.ok())
                .collect());
        };
        let not_encoded = finished.remove(first_not_encoded);
        finished.append(&mut self.finished_and_not_yet_taken);
        self.finished_and_not_yet_taken = finished;
        match not_encoded.outcome {
            Err(why) => Err(why),
            Ok(_) => Err(VideoError::Rhi(
                "a frame not encoded was answered with a packet".into(),
            )),
        }
    }

    /// Wait at most [`LONGEST_A_TEARDOWN_WAITS`] for every encode and
    /// conversion the encoder submitted; `false` when the GPU still holds
    /// one, whose resources must then be left alive until it is done.
    pub fn the_gpu_is_done_with_every_submission(&self) -> bool {
        match wait_for_every_value_at_most(
            &self.device,
            &self.every_value_the_gpu_signals_last(),
            LONGEST_A_TEARDOWN_WAITS,
        ) {
            Ok(Some(_)) => true,
            Ok(None) => {
                tracing::error!(
                    "the GPU still holds the encoder's work after {LONGEST_A_TEARDOWN_WAITS:?}"
                );
                false
            }
            Err(unread) => {
                tracing::error!("the encoder could not wait for its work: {unread}");
                false
            }
        }
    }

    /// Whether the GPU is done with every encode and conversion the encoder
    /// submitted, read without waiting.
    pub(crate) fn the_gpu_is_done_with_every_submission_by_now(&self) -> VideoResult<bool> {
        every_value_is_reached(&self.device, &self.every_value_the_gpu_signals_last())
    }

    fn every_value_the_gpu_signals_last(&self) -> Vec<TimelineValueOnTheGpu> {
        every_value_the_gpu_signals_last(self.encodes_in_flight.as_ref(), self.rgb_to_nv12.as_ref())
    }
}
