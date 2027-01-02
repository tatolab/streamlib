// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The two fixed-size records one tick of a retained frame program travels
//! in: the [`FrameProgramDelta`] a helper hands the engine for each frame,
//! and the [`FrameProgramTickAnswered`] the engine hands back.
//!
//! Both are plain `repr(C)` records of integers and byte arrays, read and
//! written in place by the engine and every helper, so their sizes, field
//! offsets and alignments are pinned by the asserts below and by the layout
//! test, and every multi-byte value travels in the machine's own byte order,
//! which every supported target holds little-endian.

use iceoryx2::prelude::*;

mod arena_values;

pub use arena_values::{
    FRAME_PROGRAM_DRAW_COUNTS_BYTES, FRAME_PROGRAM_GROUP_COUNT_BYTES,
    FRAME_PROGRAM_VIEWPORT_SCISSOR_BYTES, FrameProgramArenaValue, FrameProgramDrawCounts,
    FrameProgramGroupCount, FrameProgramViewportScissor,
};

#[cfg(not(target_endian = "little"))]
compile_error!(
    "a frame program's delta and answer carry their values little-endian, as every arena value \
     the helper packs is"
);

/// The bytes of a delta's arena, which holds the per-frame values of a
/// program's passes and the candidate each of its selectors chooses.
pub const FRAME_PROGRAM_DELTA_ARENA_BYTES: usize = 16 * 1024;

/// The [`FrameProgramDelta::flags`] bit set when the run handing the delta over
/// is on a tick of its project's beat, which
/// [`FrameProgramDelta::beat_tick_index`] names.
pub const FRAME_PROGRAM_DELTA_FLAG_NAMES_A_BEAT_TICK: u32 = 1 << 0;

/// The imported slots one delta names, at most.
pub const FRAME_PROGRAM_DELTA_IMPORTED_SLOTS: usize = 16;

/// The enable bits one program's passes name, at most: one per enable flag,
/// which any number of its passes share.
pub const FRAME_PROGRAM_DELTA_ENABLE_BITS: usize = 128;

/// The temporal histories one program names, at most: one reset bit each.
pub const FRAME_PROGRAM_DELTA_HISTORIES: usize = 64;

/// The textures one program exports, at most: one exported frame each in an
/// answer.
pub const FRAME_PROGRAM_ANSWER_EXPORTED_FRAMES: usize = 8;

/// The GPU times of passes one answer carries, at most.
pub const FRAME_PROGRAM_ANSWER_GPU_TIMES: usize = 64;

/// The pixel buffers the GPU reads after its answer one answer names, at
/// most: a tick reading more is answered once it is done.
pub const FRAME_PROGRAM_ANSWER_PIXEL_BUFFERS_READ: usize = 8;

/// The bytes of a GPU pool slot frame's descriptor body an exported frame
/// carries: the `GPU_POOL_SLOT_FRAME_BODY_USED_BYTES` the body packs.
pub const FRAME_PROGRAM_ANSWER_EXPORTED_BODY_BYTES: usize =
    crate::GPU_POOL_SLOT_FRAME_BODY_USED_BYTES;

/// The alignment of each per-frame value in a delta's arena; a selector's
/// candidate is one byte, packed after every value.
pub const FRAME_PROGRAM_DELTA_ARENA_VALUE_ALIGNMENT_BYTES: usize = 16;

/// Byte offset of [`FrameProgramDelta::history_reset`].
pub const FRAME_PROGRAM_DELTA_HISTORY_RESET_OFFSET: usize = 64;
/// Byte offset of [`FrameProgramDelta::imported`].
pub const FRAME_PROGRAM_DELTA_IMPORTED_OFFSET: usize = 80;
/// Byte offset of [`FrameProgramDelta::message_that_brought_each_import`].
pub const FRAME_PROGRAM_DELTA_MESSAGES_OFFSET: usize = 592;
/// Byte offset of [`FrameProgramDelta::arena`].
pub const FRAME_PROGRAM_DELTA_ARENA_OFFSET: usize = 736;
/// Bytes of one [`FrameProgramDelta`].
pub const FRAME_PROGRAM_DELTA_BYTES: usize = 17_120;

/// Byte offset of [`FrameProgramTickAnswered::exported`].
pub const FRAME_PROGRAM_ANSWER_EXPORTED_OFFSET: usize = 136;
/// Byte offset of [`FrameProgramTickAnswered::gpu_times`].
pub const FRAME_PROGRAM_ANSWER_GPU_TIMES_OFFSET: usize = 488;
/// Byte offset of [`FrameProgramTickAnswered::imports_read`].
pub const FRAME_PROGRAM_ANSWER_IMPORTS_READ_OFFSET: usize = 2_024;
/// Byte offset of
/// [`FrameProgramTickAnswered::pixel_buffers_read_after_the_answer`].
pub const FRAME_PROGRAM_ANSWER_PIXEL_BUFFERS_READ_OFFSET: usize = 2_536;
/// Bytes of one [`FrameProgramTickAnswered`].
pub const FRAME_PROGRAM_ANSWER_BYTES: usize = 2_568;

/// The pass an entry of [`FrameProgramTickAnswered::gpu_times`] names when it
/// carries the GPU's time on its tick's whole submission rather than on one
/// pass. An answer names no pass at or past this place; the time of such a
/// pass is counted in [`FrameProgramTickAnswered::gpu_times_lost`].
pub const FRAME_PROGRAM_ANSWER_WHOLE_TICK_PASS: u16 = u16::MAX;

/// One frame of a GPU pool slot a retained program imports for one tick, or
/// that an answer says an imported slot read: the pool's claim-table UUID, the
/// slot's row in it and the generation of the frame, as a `GpuPoolSlotFrame`
/// descriptor names it. A slot the tick does not import is all zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ZeroCopySend)]
#[type_name("FrameProgramDeltaImportedSlot")]
#[repr(C)]
pub struct FrameProgramDeltaImportedSlot {
    pub pool: [u8; 16],
    pub slot: u32,
    /// 1 where the frame comes from a node on another rate, so a tick that
    /// finds it not ready, or retired, reads the frame the slot read before,
    /// unless the project's clock is stepped; 0 where the tick reads this
    /// frame, ordered after its writes. A delta naming anything else is
    /// refused. It means nothing in an answer.
    pub ready_or_previous: u32,
    pub generation: u64,
}

impl FrameProgramDeltaImportedSlot {
    /// A slot naming no frame.
    pub const NONE: Self = Self {
        pool: [0; 16],
        slot: 0,
        ready_or_previous: 0,
        generation: 0,
    };

    /// Whether this and `other` name one frame, its generation included,
    /// however each says it may be read.
    pub fn names_the_same_frame_as(&self, other: &Self) -> bool {
        (self.pool, self.slot, self.generation) == (other.pool, other.slot, other.generation)
    }
}

/// The enable bits of a delta, one per enable bit a pass names, bit `n` at
/// word `n / 64` bit `n % 64`: a pass whose bit is clear is skipped.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ZeroCopySend)]
#[type_name("FrameProgramPassEnableBits")]
#[repr(C)]
pub struct FrameProgramPassEnableBits {
    words: [u64; 2],
}

impl FrameProgramPassEnableBits {
    /// How many enable bits a delta holds: one per enable flag a program's
    /// passes may name.
    pub const BITS: u32 = 2 * u64::BITS;
    /// Every bit set: every pass runs.
    pub const ALL: Self = Self::from_words([u64::MAX; 2]);
    /// No bit set: only a pass naming no enable bit runs.
    pub const NONE: Self = Self::from_words([0; 2]);

    /// The bits `words` hold, bit `n` at word `n / 64` bit `n % 64`.
    pub const fn from_words(words: [u64; 2]) -> Self {
        Self { words }
    }

    /// The words holding these bits, bit `n` at word `n / 64` bit `n % 64`.
    pub const fn words(self) -> [u64; 2] {
        self.words
    }

    /// Whether the enable bit `bit` is set; a bit past the [`Self::BITS`]
    /// these hold is not.
    pub fn enables(self, bit: u32) -> bool {
        let word = (bit / u64::BITS) as usize;
        self.words
            .get(word)
            .is_some_and(|bits| bits & (1 << (bit % u64::BITS)) != 0)
    }

    /// Clear the enable bit `bit`; a bit past the [`Self::BITS`] these hold
    /// is left.
    pub fn disable(&mut self, bit: u32) {
        let word = (bit / u64::BITS) as usize;
        if let Some(bits) = self.words.get_mut(word) {
            *bits &= !(1 << (bit % u64::BITS));
        }
    }

    /// Set the enable bit `bit`; a bit past the [`Self::BITS`] these hold is
    /// left.
    pub fn enable(&mut self, bit: u32) {
        let word = (bit / u64::BITS) as usize;
        if let Some(bits) = self.words.get_mut(word) {
            *bits |= 1 << (bit % u64::BITS);
        }
    }
}

/// One tick of a retained frame program, as its helper hands it over: which
/// program and which declaration of it the tick runs, the tick's number and
/// the frame it runs in, the extent its extent-following textures and render
/// areas come to, which passes run, which temporal histories read their
/// fallback, the frame each imported slot names, and the arena of per-frame
/// values laid out as the declaration's reply laid them out.
///
/// The first 64 bytes are its header.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ZeroCopySend)]
#[type_name("FrameProgramDelta")]
#[repr(C)]
pub struct FrameProgramDelta {
    /// The program, as its declaration's reply named it.
    pub program_id: u64,
    /// The declaration of the program the tick runs, as its reply named it.
    pub epoch: u32,
    /// The layout of the arena the declaration's reply named.
    pub layout_version: u32,
    /// The helper's count of the program's ticks.
    pub tick: u64,
    /// The call of the node's per-frame function the tick runs in, counted
    /// against the project's budget of frames in flight; 0 for a tick
    /// outside a frame, which is not counted.
    pub frame_number: u64,
    /// The width and height an extent-following texture or render area comes
    /// to; zero for a program no rule of which follows an extent.
    pub extent: [u32; 2],
    /// The bytes of `arena` the tick fills: the arena the layout lays out.
    pub arena_bytes_used: u32,
    /// [`FRAME_PROGRAM_DELTA_FLAG_NAMES_A_BEAT_TICK`]; a delta naming any other
    /// flag is refused.
    pub flags: u32,
    /// The enable bits the passes name: a pass whose bit is clear is
    /// skipped.
    pub pass_enabled: FrameProgramPassEnableBits,
    /// One bit per temporal history, in the order the reply names them: a
    /// history whose bit is set reads its fallback this tick, as one no frame
    /// has written does.
    pub history_reset: u64,
    /// The tick of the project's beat the run handing the delta over is on,
    /// read only while [`FRAME_PROGRAM_DELTA_FLAG_NAMES_A_BEAT_TICK`] is set;
    /// zero otherwise, and a delta naming one without the flag is refused.
    pub beat_tick_index: i64,
    /// The frame each imported slot of the program reads this tick, in the
    /// order the program declares them.
    pub imported: [FrameProgramDeltaImportedSlot; FRAME_PROGRAM_DELTA_IMPORTED_SLOTS],
    /// The number of the message that brought the helper each frame `imported`
    /// names, by its slot, counted by the helper from 1; 0 for a frame no message
    /// brought. A producer may write a frame again in place and send it again, so
    /// only the same frame brought by the same message holds the same pixels.
    pub message_that_brought_each_import: [u64; FRAME_PROGRAM_DELTA_IMPORTED_SLOTS],
    /// How many times the helper wrote a frame a message brought it itself. A
    /// slot may read the frame before the one `imported` names, so a copy of any
    /// frame made at an earlier count is not known to hold its pixels.
    pub writes_of_brought_frames: u64,
    /// The number that joins the helper's wait for this tick's answer to the engine's handling of
    /// it in a recording; zero while the project is not recorded.
    pub number_as_a_request: u64,
    /// The per-frame values and selector choices, at the offsets the layout
    /// names.
    pub arena: [u8; FRAME_PROGRAM_DELTA_ARENA_BYTES],
}

impl FrameProgramDelta {
    /// A delta of every field zero.
    pub const fn zeroed() -> Self {
        Self {
            program_id: 0,
            epoch: 0,
            layout_version: 0,
            tick: 0,
            frame_number: 0,
            extent: [0; 2],
            arena_bytes_used: 0,
            flags: 0,
            pass_enabled: FrameProgramPassEnableBits::NONE,
            history_reset: 0,
            beat_tick_index: 0,
            imported: [FrameProgramDeltaImportedSlot::NONE; FRAME_PROGRAM_DELTA_IMPORTED_SLOTS],
            message_that_brought_each_import: [0; FRAME_PROGRAM_DELTA_IMPORTED_SLOTS],
            writes_of_brought_frames: 0,
            number_as_a_request: 0,
            arena: [0; FRAME_PROGRAM_DELTA_ARENA_BYTES],
        }
    }

    /// Name `beat_tick` as the tick of the project's beat the run handing this
    /// delta over is on, or none.
    pub fn name_the_beat_tick(&mut self, beat_tick: Option<i64>) {
        self.flags = match beat_tick {
            Some(_) => self.flags | FRAME_PROGRAM_DELTA_FLAG_NAMES_A_BEAT_TICK,
            None => self.flags & !FRAME_PROGRAM_DELTA_FLAG_NAMES_A_BEAT_TICK,
        };
        self.beat_tick_index = beat_tick.unwrap_or(0);
    }

    /// The tick of the project's beat the run handing this delta over is on;
    /// `None` for a run on none.
    pub fn beat_tick(&self) -> Option<i64> {
        (self.flags & FRAME_PROGRAM_DELTA_FLAG_NAMES_A_BEAT_TICK != 0)
            .then_some(self.beat_tick_index)
    }

    /// Whether every flag set is one a delta has, and a beat tick is named only
    /// with the flag that says so.
    pub fn names_only_what_its_flags_say(&self) -> bool {
        self.flags & !FRAME_PROGRAM_DELTA_FLAG_NAMES_A_BEAT_TICK == 0
            && (self.beat_tick().is_some() || self.beat_tick_index == 0)
    }
}

/// How the engine answered one tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum FrameProgramTickOutcome {
    /// Submitted to the queue; its work runs on.
    Submitted = 1,
    /// Submitted and complete: its writes are visible.
    Completed = 2,
    /// Dropped: its frame is past the project's budget of frames in flight.
    DroppedAtTheFramesInFlightBudget = 3,
    /// Dropped: every slot of a node output pool it exports through is held.
    EveryOutputSlotHeld = 4,
    /// Refused: the delta names a declaration other than the program's
    /// current one; `current_epoch` names the latest.
    StaleEpoch = 5,
    /// Refused: a resource the program names was released since it was
    /// declared, so it runs no more; the refusal names the resource.
    Invalidated = 6,
    /// Refused: the delta or a resource it names was refused, as
    /// `refusal_reason` says.
    Refused = 7,
}

/// A code no [`FrameProgramTickOutcome`] or [`FrameProgramTickRefusal`]
/// carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnknownFrameProgramCode(pub u32);

impl TryFrom<u32> for FrameProgramTickOutcome {
    type Error = UnknownFrameProgramCode;

    fn try_from(code: u32) -> Result<Self, Self::Error> {
        [
            Self::Submitted,
            Self::Completed,
            Self::DroppedAtTheFramesInFlightBudget,
            Self::EveryOutputSlotHeld,
            Self::StaleEpoch,
            Self::Invalidated,
            Self::Refused,
        ]
        .into_iter()
        .find(|outcome| *outcome as u32 == code)
        .ok_or(UnknownFrameProgramCode(code))
    }
}

/// Why a tick was refused or invalidated, carried beside the outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum FrameProgramTickRefusal {
    /// Nothing was refused.
    None = 0,
    /// No program of the node is numbered `program_id`.
    NoSuchProgram = 1,
    /// The delta's layout version or arena bytes are not the layout's, a
    /// value it lays out is not within its arena, or it names a flag no delta
    /// has or a beat tick without its flag.
    LayoutNotTheProgramsLayout = 2,
    /// The delta's extent holds no pixel where a rule follows it, or names
    /// one where none does.
    ExtentRefused = 3,
    /// A selector's choice is past its candidates; `refused_subject` is the
    /// selector.
    SelectorChoicePastItsCandidates = 4,
    /// An imported slot names a frame no claim table here publishes;
    /// `refused_subject` is the import.
    ImportedFrameNotPublished = 5,
    /// An imported slot names a frame its slot has since retired, and holds
    /// none it may read instead; `refused_subject` is the import.
    ImportedFrameRetired = 6,
    /// An imported frame is not of the kind, format or usage its slot
    /// declares; `refused_subject` is the import.
    ImportedFrameOfAnotherShape = 7,
    /// A static resource the program names was released since it was
    /// declared; `refused_subject` is the resource.
    ResourceReleased = 8,
    /// A kernel a pass runs was released since the program was declared;
    /// `refused_pass` is the pass.
    KernelReleased = 9,
    /// The tick's run was refused; the engine's log names why,
    /// `refused_pass` the pass that refused it, where a pass did, and
    /// `refused_subject` the import whose frame could not be copied into the
    /// texture its passes sample, where that did.
    RunRefused = 10,
    /// A draw's viewport or scissor is not finite, holds no pixel, names a
    /// depth outside [0, 1], or a scissor starts before the render area or
    /// ends past it; `refused_pass` is the pass.
    ViewportOrScissorRefused = 11,
    /// A pass the tick runs reads an imported slot the delta names no frame
    /// for; `refused_pass` is the pass, and `refused_subject` the import.
    ImportedSlotNamesNoFrame = 12,
    /// The engine could not hold a texture the program holds under a name,
    /// a transient's or a temporal history's, as when the GPU refused its
    /// memory; the engine's log names why, and `refused_subject` is the
    /// resource.
    ResourceNotHeld = 13,
    /// The delta's tick is not later than the latest the program was handed.
    TickAlreadyPast = 14,
}

impl TryFrom<u32> for FrameProgramTickRefusal {
    type Error = UnknownFrameProgramCode;

    fn try_from(code: u32) -> Result<Self, Self::Error> {
        [
            Self::None,
            Self::NoSuchProgram,
            Self::LayoutNotTheProgramsLayout,
            Self::ExtentRefused,
            Self::SelectorChoicePastItsCandidates,
            Self::ImportedFrameNotPublished,
            Self::ImportedFrameRetired,
            Self::ImportedFrameOfAnotherShape,
            Self::ResourceReleased,
            Self::KernelReleased,
            Self::RunRefused,
            Self::ViewportOrScissorRefused,
            Self::ImportedSlotNamesNoFrame,
            Self::ResourceNotHeld,
            Self::TickAlreadyPast,
        ]
        .into_iter()
        .find(|refusal| *refusal as u32 == code)
        .ok_or(UnknownFrameProgramCode(code))
    }
}

/// The place an answer names when it names no pass or subject.
pub const FRAME_PROGRAM_ANSWER_NAMES_NONE: u32 = u32::MAX;

/// The frame one tick published for one texture its program exports.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ZeroCopySend)]
#[type_name("FrameProgramAnsweredExportedFrame")]
#[repr(C)]
pub struct FrameProgramAnsweredExportedFrame {
    /// The export, by its place among the program's resources.
    pub export_index: u32,
    /// The frame's `GpuPoolSlotFrame` descriptor body bytes, its timeline
    /// value and image layout as the tick leaves it; all zero for a frame no
    /// claim table covers.
    pub body: [u8; FRAME_PROGRAM_ANSWER_EXPORTED_BODY_BYTES],
}

impl FrameProgramAnsweredExportedFrame {
    /// An entry naming no frame.
    pub const NONE: Self = Self {
        export_index: FRAME_PROGRAM_ANSWER_NAMES_NONE,
        body: [0; FRAME_PROGRAM_ANSWER_EXPORTED_BODY_BYTES],
    };

    /// The entry naming `frame`, which the export at `export_index`
    /// published.
    pub fn of(export_index: u32, frame: &crate::GpuPoolSlotFrameDescriptorBody) -> Self {
        let mut body = [0u8; FRAME_PROGRAM_ANSWER_EXPORTED_BODY_BYTES];
        body.copy_from_slice(
            &frame.to_descriptor_body()[..FRAME_PROGRAM_ANSWER_EXPORTED_BODY_BYTES],
        );
        Self { export_index, body }
    }

    /// The frame this entry names.
    pub fn gpu_pool_slot_frame(&self) -> crate::GpuPoolSlotFrameDescriptorBody {
        let mut descriptor_body = [0u8; crate::DATA_CHANNEL_PAYLOAD_DESCRIPTOR_BODY_BYTES];
        descriptor_body[..FRAME_PROGRAM_ANSWER_EXPORTED_BODY_BYTES].copy_from_slice(&self.body);
        crate::GpuPoolSlotFrameDescriptorBody::from_descriptor_body(&descriptor_body)
    }
}

impl From<FrameProgramDeltaImportedSlot> for crate::GpuPoolSlotFrameDescriptorBody {
    /// The frame an imported slot names, with no timeline value or layout.
    fn from(slot: FrameProgramDeltaImportedSlot) -> Self {
        Self {
            pool: slot.pool,
            slot: slot.slot,
            generation: slot.generation,
            timeline_value: 0,
            image_layout: 0,
        }
    }
}

/// How long the GPU spent on one pass of one completed tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ZeroCopySend)]
#[type_name("FrameProgramAnsweredGpuTime")]
#[repr(C)]
pub struct FrameProgramAnsweredGpuTime {
    pub tick: u64,
    /// The pass, by its place in the program.
    pub pass: u16,
    /// Zero.
    pub pad: [u8; 2],
    /// In the entry of a whole tick, how many passes the tick ran whose times
    /// the answer had no room for; 0 in the entry of a pass.
    pub passes_left_out: u32,
    pub gpu_ns: u64,
}

impl FrameProgramAnsweredGpuTime {
    /// An entry naming no time.
    pub const NONE: Self = Self {
        tick: 0,
        pass: 0,
        pad: [0; 2],
        passes_left_out: 0,
        gpu_ns: 0,
    };

    /// The entry carrying the GPU's time on the pass at `pass` of `tick`,
    /// `gpu_ns`; `None` for the place of the whole tick's sentinel, which no
    /// entry of a pass names.
    pub const fn of_a_pass(tick: u64, pass: u16, gpu_ns: u64) -> Option<Self> {
        if pass == FRAME_PROGRAM_ANSWER_WHOLE_TICK_PASS {
            return None;
        }
        Some(Self {
            tick,
            pass,
            pad: [0; 2],
            passes_left_out: 0,
            gpu_ns,
        })
    }

    /// The entry carrying the GPU's time on the whole submission of `tick`,
    /// `gpu_ns`, from its first timestamp to its last, `passes_left_out` of
    /// whose passes the answer had no room for the times of.
    pub const fn of_the_whole_tick(tick: u64, gpu_ns: u64, passes_left_out: u32) -> Self {
        Self {
            tick,
            pass: FRAME_PROGRAM_ANSWER_WHOLE_TICK_PASS,
            pad: [0; 2],
            passes_left_out,
            gpu_ns,
        }
    }

    /// Whether this entry carries its tick's whole submission rather than
    /// one pass.
    pub const fn is_of_the_whole_tick(&self) -> bool {
        self.pass == FRAME_PROGRAM_ANSWER_WHOLE_TICK_PASS
    }
}

/// The engine's answer to one tick: how it went, what it refused and why,
/// the frame each export published, the frame each imported slot read, and the
/// GPU times of earlier ticks found complete since the last answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ZeroCopySend)]
#[type_name("FrameProgramTickAnswered")]
#[repr(C)]
pub struct FrameProgramTickAnswered {
    pub program_id: u64,
    pub tick: u64,
    /// The epoch the delta named.
    pub epoch: u32,
    /// A [`FrameProgramTickOutcome`] code.
    pub outcome: u32,
    /// A [`FrameProgramTickRefusal`] code.
    pub refusal_reason: u32,
    /// The pass refused, by its place in the program; or
    /// [`FRAME_PROGRAM_ANSWER_NAMES_NONE`].
    pub refused_pass: u32,
    /// The selector, import or resource refused, by its place as
    /// `refusal_reason` says; or [`FRAME_PROGRAM_ANSWER_NAMES_NONE`].
    pub refused_subject: u32,
    /// The program's latest epoch.
    pub current_epoch: u32,
    /// How many entries of `exported` are filled.
    pub exported_count: u32,
    /// How many entries of `gpu_times` are filled.
    pub gpu_times_count: u32,
    /// How many GPU times found complete did not fit.
    pub gpu_times_lost: u32,
    /// How many of the node's frames were still running on the GPU when the
    /// tick was answered, its own among them while it still ran or was still to
    /// be submitted; 0 where none did or the engine could not tell.
    pub frames_in_flight: u32,
    /// The number the tick's submission is counted under among the helper's.
    pub batch_number: u64,
    /// The CPU's time through the submit, recording included, in nanoseconds;
    /// up to the answer for a tick answered before its passes were recorded.
    pub cpu_ns_through_the_submit: u64,
    /// The time from just before the submit until the tick was answered, in
    /// nanoseconds: 0 where the tick was answered before its submit.
    pub gpu_wait_ns: u64,
    /// The CPU's time resolving the tick's resources and passes before it was
    /// recorded, in nanoseconds.
    pub binding_resolution_ns: u64,
    /// A diagnostic: the bytes the engine had read from the helper when it
    /// answered the tick, over its bridge, its native code's socket and its
    /// surface-share connections, counted from the helper's start. A helper
    /// whose frames all run as ticks writes nothing on them, so the count
    /// holds from one answer to the next.
    pub bytes_read_from_the_helpers_sockets: u64,
    /// The engine's handling of the tick, from taking its delta to answering
    /// it, in nanoseconds.
    pub handled_ns: u64,
    /// The engine's time reading and checking the tick's delta against the
    /// program's layout, in nanoseconds.
    pub decode_ns: u64,
    /// A diagnostic: of `bytes_read_from_the_helpers_sockets`, the bytes of the
    /// requests the helper waits on an answer to, its log records and its
    /// replies left out.
    pub bytes_of_requests_read_from_the_helpers_sockets: u64,
    /// How long the engine's threads blocked on the GPU's work for this
    /// helper, in nanoseconds: in this tick, and in every request and tick it
    /// handled for the helper since it last answered one that ran.
    pub host_waits_on_gpu_work_ns: u64,
    /// Of `host_waits_on_gpu_work_ns`, how long the engine blocked on this
    /// tick's own submission, in nanoseconds: 0 where the tick was answered
    /// at its submit or before it.
    pub host_waits_on_gpu_work_in_the_submission_ns: u64,
    pub exported: [FrameProgramAnsweredExportedFrame; FRAME_PROGRAM_ANSWER_EXPORTED_FRAMES],
    pub gpu_times: [FrameProgramAnsweredGpuTime; FRAME_PROGRAM_ANSWER_GPU_TIMES],
    /// The frame each imported slot of a tick that ran read, at the slot's
    /// place in the delta: the one the delta named there, or for a slot named
    /// ready-or-previous, one an earlier delta named. All zero for a slot the
    /// delta named no frame for, and throughout for a tick that did not run.
    pub imports_read: [FrameProgramDeltaImportedSlot; FRAME_PROGRAM_DELTA_IMPORTED_SLOTS],
    /// Each pixel buffer the GPU copies out of after this answer, by the
    /// place among the program's resources that names it, then
    /// [`FRAME_PROGRAM_ANSWER_NAMES_NONE`]. A CPU write of one waits for the
    /// tick's submission.
    pub pixel_buffers_read_after_the_answer: [u32; FRAME_PROGRAM_ANSWER_PIXEL_BUFFERS_READ],
}

impl FrameProgramTickAnswered {
    /// The answer to the tick `tick` of the program `program_id` at `epoch`,
    /// `outcome`, naming nothing else.
    pub const fn of(
        program_id: u64,
        epoch: u32,
        tick: u64,
        outcome: FrameProgramTickOutcome,
    ) -> Self {
        Self {
            program_id,
            tick,
            epoch,
            outcome: outcome as u32,
            refusal_reason: FrameProgramTickRefusal::None as u32,
            refused_pass: FRAME_PROGRAM_ANSWER_NAMES_NONE,
            refused_subject: FRAME_PROGRAM_ANSWER_NAMES_NONE,
            current_epoch: epoch,
            exported_count: 0,
            gpu_times_count: 0,
            gpu_times_lost: 0,
            frames_in_flight: 0,
            batch_number: 0,
            cpu_ns_through_the_submit: 0,
            gpu_wait_ns: 0,
            binding_resolution_ns: 0,
            bytes_read_from_the_helpers_sockets: 0,
            handled_ns: 0,
            decode_ns: 0,
            bytes_of_requests_read_from_the_helpers_sockets: 0,
            host_waits_on_gpu_work_ns: 0,
            host_waits_on_gpu_work_in_the_submission_ns: 0,
            exported: [FrameProgramAnsweredExportedFrame::NONE;
                FRAME_PROGRAM_ANSWER_EXPORTED_FRAMES],
            gpu_times: [FrameProgramAnsweredGpuTime::NONE; FRAME_PROGRAM_ANSWER_GPU_TIMES],
            imports_read: [FrameProgramDeltaImportedSlot::NONE; FRAME_PROGRAM_DELTA_IMPORTED_SLOTS],
            pixel_buffers_read_after_the_answer: [FRAME_PROGRAM_ANSWER_NAMES_NONE;
                FRAME_PROGRAM_ANSWER_PIXEL_BUFFERS_READ],
        }
    }

    /// This answer refusing for `refusal`, naming `pass` and `subject` where
    /// it names them, and [`FRAME_PROGRAM_ANSWER_NAMES_NONE`] where not.
    pub fn refusing(
        mut self,
        refusal: FrameProgramTickRefusal,
        pass: Option<u32>,
        subject: Option<u32>,
    ) -> Self {
        self.refusal_reason = refusal as u32;
        self.refused_pass = pass.unwrap_or(FRAME_PROGRAM_ANSWER_NAMES_NONE);
        self.refused_subject = subject.unwrap_or(FRAME_PROGRAM_ANSWER_NAMES_NONE);
        self
    }

    /// The outcome the answer carries; `None` for a code no outcome carries.
    pub fn outcome(&self) -> Option<FrameProgramTickOutcome> {
        FrameProgramTickOutcome::try_from(self.outcome).ok()
    }

    /// The refusal the answer carries; `None` for a code no refusal carries.
    pub fn refusal(&self) -> Option<FrameProgramTickRefusal> {
        FrameProgramTickRefusal::try_from(self.refusal_reason).ok()
    }

    /// The filled exported frames.
    pub fn exported_frames(&self) -> &[FrameProgramAnsweredExportedFrame] {
        &self.exported[..(self.exported_count as usize).min(FRAME_PROGRAM_ANSWER_EXPORTED_FRAMES)]
    }

    /// The filled GPU times.
    pub fn gpu_times_carried(&self) -> &[FrameProgramAnsweredGpuTime] {
        &self.gpu_times[..(self.gpu_times_count as usize).min(FRAME_PROGRAM_ANSWER_GPU_TIMES)]
    }

    /// The place among the program's resources of each pixel buffer the GPU
    /// reads after this answer.
    pub fn resources_of_the_pixel_buffers_read_after_the_answer(
        &self,
    ) -> impl Iterator<Item = u32> + '_ {
        self.pixel_buffers_read_after_the_answer
            .iter()
            .copied()
            .take_while(|resource| *resource != FRAME_PROGRAM_ANSWER_NAMES_NONE)
    }
}

const _: () = assert!(std::mem::size_of::<FrameProgramDeltaImportedSlot>() == 32);
const _: () = assert!(std::mem::align_of::<FrameProgramDeltaImportedSlot>() == 8);
const _: () = assert!(std::mem::size_of::<FrameProgramDelta>() == FRAME_PROGRAM_DELTA_BYTES);
const _: () = assert!(std::mem::align_of::<FrameProgramDelta>() == 8);
const _: () = assert!(
    std::mem::offset_of!(FrameProgramDelta, history_reset)
        == FRAME_PROGRAM_DELTA_HISTORY_RESET_OFFSET
);
const _: () = assert!(
    std::mem::offset_of!(FrameProgramDelta, imported) == FRAME_PROGRAM_DELTA_IMPORTED_OFFSET
);
const _: () = assert!(FRAME_PROGRAM_DELTA_IMPORTED_OFFSET.is_multiple_of(16));
const _: () = assert!(
    std::mem::offset_of!(FrameProgramDelta, message_that_brought_each_import)
        == FRAME_PROGRAM_DELTA_MESSAGES_OFFSET
);
const _: () = assert!(FRAME_PROGRAM_DELTA_ARENA_OFFSET.is_multiple_of(16));
const _: () = assert!(std::mem::size_of::<FrameProgramPassEnableBits>() == 16);
const _: () =
    assert!(std::mem::offset_of!(FrameProgramDelta, arena) == FRAME_PROGRAM_DELTA_ARENA_OFFSET);
const _: () = assert!(std::mem::size_of::<FrameProgramAnsweredExportedFrame>() == 44);
const _: () = assert!(std::mem::align_of::<FrameProgramAnsweredExportedFrame>() == 4);
const _: () = assert!(std::mem::size_of::<FrameProgramAnsweredGpuTime>() == 24);
const _: () = assert!(std::mem::align_of::<FrameProgramAnsweredGpuTime>() == 8);
const _: () =
    assert!(std::mem::size_of::<FrameProgramTickAnswered>() == FRAME_PROGRAM_ANSWER_BYTES);
const _: () = assert!(std::mem::align_of::<FrameProgramTickAnswered>() == 8);
const _: () = assert!(
    std::mem::offset_of!(FrameProgramTickAnswered, exported)
        == FRAME_PROGRAM_ANSWER_EXPORTED_OFFSET
);
const _: () = assert!(
    std::mem::offset_of!(FrameProgramTickAnswered, gpu_times)
        == FRAME_PROGRAM_ANSWER_GPU_TIMES_OFFSET
);
const _: () = assert!(
    std::mem::offset_of!(FrameProgramTickAnswered, imports_read)
        == FRAME_PROGRAM_ANSWER_IMPORTS_READ_OFFSET
);
const _: () = assert!(
    std::mem::offset_of!(
        FrameProgramTickAnswered,
        pixel_buffers_read_after_the_answer
    ) == FRAME_PROGRAM_ANSWER_PIXEL_BUFFERS_READ_OFFSET
);
const _: () = assert!(FRAME_PROGRAM_DELTA_ENABLE_BITS == FrameProgramPassEnableBits::BITS as usize);
const _: () = assert!(FRAME_PROGRAM_DELTA_HISTORIES == u64::BITS as usize);
const _: () = assert!(FRAME_PROGRAM_DELTA_ARENA_BYTES <= u32::MAX as usize);

#[cfg(test)]
mod tests;
