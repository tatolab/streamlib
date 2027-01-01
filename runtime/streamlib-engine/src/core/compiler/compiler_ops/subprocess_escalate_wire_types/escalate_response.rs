// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Responses the host writes back to a helper process over the escalate
//! bridge. Same wire contract as [`super::escalate_request`].

use serde::{Deserialize, Serialize};

/// Polyglot subprocess escalate-on-behalf response (host → subprocess)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "result")]
#[expect(
    clippy::large_enum_variant,
    reason = "one response per escalate round trip; boxing buys nothing measurable"
)]
pub(crate) enum EscalateResponse {
    #[serde(rename = "err")]
    Err(EscalateResponseErr),

    #[serde(rename = "ok")]
    Ok(EscalateResponseOk),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateResponseErr {
    /// Human-readable error message from the host side.
    pub(crate) message: String,

    /// Correlates response with request.
    pub(crate) request_id: String,
}

/// One binding of a registered kernel of any pipeline kind, as reflection
/// found it.
///
/// `kind` is the wire spelling rather than one of the three request enums,
/// because compute, graphics and ray tracing do not name the same set of kinds
/// and a caller only ever echoes this value back on the next dispatch. The
/// bytes are identical either way.
///
/// Stages are deliberately absent: a binding's stage visibility is settled at
/// construction, and no dispatch carries it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateResponseKernelBinding {
    /// Resource kind, in the same spelling the request's binding arrays use.
    pub(crate) kind: String,

    /// The shader's own name for the binding — what a dispatch supplies it by.
    pub(crate) name: String,
}

/// The descriptor a pooled frame is claimed by, as an acquire response states
/// it: the pool's claim table UUID in hex, the slot's row, and the frame's
/// generation as a decimal string, because JSON has no 64-bit integer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateResponseGpuPoolSlotFrame {
    pub(crate) pool: String,
    pub(crate) slot: u32,
    pub(crate) generation: String,
}

impl EscalateResponseGpuPoolSlotFrame {
    pub(crate) fn of_the_body(body: streamlib_ipc_types::GpuPoolSlotFrameDescriptorBody) -> Self {
        Self {
            pool: streamlib_surface_client::gpu_pool_uuid_wire_name(&body.pool),
            slot: body.slot,
            generation: body.generation.to_string(),
        }
    }
}

/// The `VkImageLayout` a run left one bound texture in, as its raw value, and
/// the value the run signals on the texture's `produce_done` timeline once its
/// writes of it are done: what a producer stamps on the frame descriptor of a
/// pooled texture it publishes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateResponseTextureLayoutAfterTheRun {
    pub(crate) surface_id: String,
    pub(crate) image_layout: i32,
    /// Decimal-string-encoded u64, the convention `timeline_value` on the
    /// response follows. Absent for a texture the run does not write, or one
    /// with no `produce_done` timeline; a reader on another device then reads
    /// once the run's reply has arrived.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) timeline_value: Option<String>,
}

/// The value a run signals on the `produce_done` timeline of one tensor it
/// binds once its reads and writes of it are done: what a producer stamps on
/// the frame descriptor of a pooled tensor it publishes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateResponseTensorCompletionAfterTheRun {
    pub(crate) surface_id: String,
    /// Decimal-string-encoded u64, the convention `timeline_value` on the
    /// response follows.
    pub(crate) timeline_value: String,
}

/// The frame a `declare_frame_program` published for one texture it exports:
/// the `<slot>#<generation>` id it is published under, the descriptor its
/// writes carry, and the value the list signals on its `produce_done` timeline
/// once its writes of it are done.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateResponseExportedFrame {
    /// The export's place in the list's resources.
    pub(crate) resource: u32,
    pub(crate) handle_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) gpu_pool_slot_frame: Option<EscalateResponseGpuPoolSlotFrame>,
    /// Decimal-string-encoded u64; absent where the texture has no
    /// `produce_done` timeline, and a reader on another device reads once the
    /// reply has arrived.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) timeline_value: Option<String>,
}

/// How long the GPU spent on one pass of a completed pass list, by the name
/// the pass was given.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateResponseGpuTimeOfOnePass {
    pub(crate) name: String,
    pub(crate) ms: f64,
}

/// How long the GPU spent on one completed `declare_frame_program`, named by
/// the number its own reply carried.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateResponseGpuTimesOfACompletedBatch {
    pub(crate) batch_number: u64,
    /// How long the GPU spent on each pass, in the list's order, copies and
    /// mip-chain fills among them. Absent when the queue writes no
    /// timestamps.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) gpu_time_of_each_pass: Option<Vec<EscalateResponseGpuTimeOfOnePass>>,
    /// How long the GPU spent on the batch's whole submission, in
    /// milliseconds. Absent when the queue writes no timestamps.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) gpu_execution_ms: Option<f64>,
}

/// A retained frame program a `declare_frame_program` naming one kept: the
/// id and epoch each of its deltas names it by, how a delta lays out the
/// values the program takes per frame, and the channel its deltas travel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    try_from = "EscalateResponseFrameProgramRetainedOnTheWire",
    into = "EscalateResponseFrameProgramRetainedOnTheWire"
)]
pub(crate) struct EscalateResponseFrameProgramRetained {
    pub(crate) program_id: u64,
    /// The declaration this reply answers; a delta naming it runs it, the
    /// first one from the tick it arrives at.
    pub(crate) epoch: u32,
    /// The version of the rules each value is packed into the arena by.
    pub(crate) layout_version: u32,
    /// The bytes of the arena the layout lays out, which each delta fills.
    pub(crate) arena_bytes: u32,
    /// Each per-frame value of each pass, in the program's order.
    pub(crate) slots: Vec<EscalateResponseFrameProgramSlot>,
    /// The byte each selector's choice is at, in the program's order.
    pub(crate) selectors: Vec<EscalateResponseFrameProgramSelectorSlot>,
    /// Each temporal history the program names, by name: history `n` reads
    /// its fallback in a delta whose `history_reset` bit `n` is set.
    pub(crate) histories: Vec<String>,
    /// The place in the program's resources of each imported slot: imported
    /// slot `n` of a delta names the frame resource `imports[n]` reads.
    pub(crate) imports: Vec<u32>,
    /// The shared-memory channel the helper hands each delta of its
    /// programs over; `None` where the engine opened the helper no channel.
    pub(crate) channel: Option<crate::iceoryx2::FrameProgramChannelServiceNames>,
}

/// [`EscalateResponseFrameProgramRetained`] as the wire carries it: the
/// channel's two service names each a key of their own, both present or
/// both absent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct EscalateResponseFrameProgramRetainedOnTheWire {
    program_id: u64,
    epoch: u32,
    layout_version: u32,
    arena_bytes: u32,
    slots: Vec<EscalateResponseFrameProgramSlot>,
    selectors: Vec<EscalateResponseFrameProgramSelectorSlot>,
    histories: Vec<String>,
    imports: Vec<u32>,
    /// The service the helper publishes each delta on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    delta_service_name: Option<String>,
    /// The service the engine publishes each delta's answer on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    answer_service_name: Option<String>,
}

impl TryFrom<EscalateResponseFrameProgramRetainedOnTheWire>
    for EscalateResponseFrameProgramRetained
{
    type Error = String;

    fn try_from(wire: EscalateResponseFrameProgramRetainedOnTheWire) -> Result<Self, Self::Error> {
        let channel = match (wire.delta_service_name, wire.answer_service_name) {
            (Some(delta), Some(answer)) => {
                Some(crate::iceoryx2::FrameProgramChannelServiceNames { delta, answer })
            }
            (None, None) => None,
            _ => {
                return Err(
                    "a retained frame program's reply names one of its channel's two services \
                     without the other"
                        .to_string(),
                );
            }
        };
        Ok(Self {
            program_id: wire.program_id,
            epoch: wire.epoch,
            layout_version: wire.layout_version,
            arena_bytes: wire.arena_bytes,
            slots: wire.slots,
            selectors: wire.selectors,
            histories: wire.histories,
            imports: wire.imports,
            channel,
        })
    }
}

impl From<EscalateResponseFrameProgramRetained> for EscalateResponseFrameProgramRetainedOnTheWire {
    fn from(retained: EscalateResponseFrameProgramRetained) -> Self {
        let (delta_service_name, answer_service_name) = match retained.channel {
            Some(channel) => (Some(channel.delta), Some(channel.answer)),
            None => (None, None),
        };
        Self {
            program_id: retained.program_id,
            epoch: retained.epoch,
            layout_version: retained.layout_version,
            arena_bytes: retained.arena_bytes,
            slots: retained.slots,
            selectors: retained.selectors,
            histories: retained.histories,
            imports: retained.imports,
            delta_service_name,
            answer_service_name,
        }
    }
}

/// What one per-frame value of a pass is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum EscalateResponseFrameProgramSlotKind {
    /// The push-constant bytes.
    PushConstants,
    /// The bytes of the uniform buffer `uniform_buffer` names.
    UniformBuffer,
    /// The vertex count, first vertex, index count, first index, vertex
    /// offset (signed), instance count and first instance, each four bytes.
    DrawCounts,
    /// The viewport's x, y, width, height, min depth and max depth, each a
    /// four-byte float, then the scissor's x and y (signed), width and
    /// height, each four bytes.
    ViewportScissor,
    /// The three group counts, each four bytes.
    GroupCount,
}

/// Where one per-frame value of one pass is in a delta's arena.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateResponseFrameProgramSlot {
    /// The pass, by its place in the program.
    pub(crate) pass: u32,
    pub(crate) kind: EscalateResponseFrameProgramSlotKind,
    /// The uniform buffer's name, as the shaders name it; only with `kind`
    /// `uniform_buffer`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) uniform_buffer: Option<String>,
    pub(crate) offset: u32,
    pub(crate) size: u32,
}

/// The byte of a delta's arena one selector's choice is at: the index of the
/// candidate it chooses this frame among its `candidates`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateResponseFrameProgramSelectorSlot {
    pub(crate) name: String,
    pub(crate) offset: u32,
    pub(crate) candidates: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateResponseOk {
    /// Opaque handle returned by the host. For acquire_pixel_buffer this is
    /// the surface-share check-in id (or, with no store, the acquisition's
    /// published frame id). For acquire_texture this is a host-side UUID keying the
    /// EscalateHandleRegistry's texture slot. For register_compute_kernel this
    /// is the SHA-256 hex of the SPIR-V blob — re-registering identical SPIR-V
    /// returns the same handle_id and re-uses the cached `VulkanComputeKernel`.
    /// For release_handle this echoes the released id.
    pub(crate) handle_id: String,

    /// Correlates response with request. Matches request_id in EscalateRequest.
    pub(crate) request_id: String,

    /// The kernel's binding shape as reflection found it, in slot order. Set on
    /// every `register_*_kernel` response.
    ///
    /// The caller needs it to dispatch: bindings resolve by name, and only the
    /// shader knows which kind each name is. Without this the caller would have
    /// to guess a kind for every binding it supplies.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) bindings: Option<Vec<EscalateResponseKernelBinding>>,

    /// Decimal-string-encoded u64 row pitch of the device-export staging,
    /// derived from the staging's own geometry rather than from the requesting
    /// surface's — the staging is the object the byte span was sized for. Set
    /// on `open_device_export_staging` responses.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) bytes_per_row: Option<String>,

    /// The current stream facts of the output port feeding the input port a
    /// `read_inbound_link_stream_facts` named. Absent when that port states
    /// none or nothing feeds the input.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) stream_facts: Option<streamlib_node_schema::PortStreamFacts>,

    /// Element type of the acquired tensor storage buffer. Set on
    /// `acquire_storage_buffer` responses.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) dtype: Option<String>,

    /// The Unix socket a leased shared native service accepts on. Set on
    /// `acquire_shared_native_service_lease` responses.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) endpoint_socket_path: Option<String>,

    /// Lowercase hex of the exporting Vulkan device's
    /// `VkPhysicalDeviceIDProperties::deviceUUID` (32 characters, no
    /// separators). Set on `open_device_export_staging` responses. The external
    /// device API must import onto the GPU that owns the memory; matching
    /// this UUID is the entire device-binding contract, and falling through to
    /// device ordinal 0 corrupts silently on a multi-GPU host.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) exporting_device_uuid: Option<String>,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) gpu_pool_slot_frame: Option<EscalateResponseGpuPoolSlotFrame>,

    /// Resolved pixel or texture format identifier.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) format: Option<String>,

    /// Height in pixels (set on acquire_pixel_buffer and acquire_texture
    /// responses).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) height: Option<u32>,

    /// Why a leased shared native service failed for good. Set alongside a
    /// `failed` state.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) shared_native_service_failure: Option<String>,

    /// `running`, `starting_again` or `failed`. Set on
    /// `acquire_shared_native_service_lease` and
    /// `read_shared_native_service_lease_state` responses.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) shared_native_service_state: Option<String>,

    /// Dimensions of the acquired tensor storage buffer, outermost first. Set
    /// on `acquire_storage_buffer` responses.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) shape: Option<Vec<u64>>,

    /// Decimal-string-encoded u64 byte size of the device-export staging
    /// buffer — the span an imported device pointer covers. Set on
    /// `open_device_export_staging` responses. JSON has no 64-bit integer; same
    /// decimal-string convention as `timeline_value`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) staging_byte_size: Option<String>,

    /// Decimal-string-encoded u64 timeline value the host signaled
    /// on the surface's shared timeline semaphore at end-of-submit.
    /// Set on `run_cpu_readback_copy` responses, and on
    /// `refill_device_export_staging` / `copy_device_export_staging_back_to_surface`
    /// responses, where the timeline is the staging's own `refill_done`. The
    /// subprocess waits on its imported `ConsumerVulkanTimelineSemaphore` for
    /// this value before reading or writing the staging buffer mapped at
    /// registration time; a device export's copy back it does not wait for,
    /// as it next writes the staging only after a refill it waits for. JSON
    /// has no 64-bit integer — wire form is decimal-string, parsed back to u64
    /// on the subprocess side. Absent on those copy responses where the device
    /// exports no timeline semaphore: the copy was retired on the host before
    /// the reply, and the subprocess waits on nothing. Set too on an
    /// `order_a_storage_buffer_rewrite` beginning a rewrite of a tensor that
    /// carries a completion timeline, as the value every batch binding the
    /// tensor so far signals on it, which the helper waits for on the
    /// tensor's imported `produce_done` before it writes; absent where no
    /// batch bound it, or where the tensor carries none and the engine waited
    /// for those batches before its reply.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) timeline_value: Option<String>,

    /// The project a shared native service lease was granted to, which the
    /// service keeps that project's state apart by. Set on
    /// `acquire_shared_native_service_lease` responses.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) tenant_project_id: Option<String>,

    /// The layout each bound texture was left in. Set on
    /// `declare_frame_program` and `run_ray_tracing_kernel` responses, and on
    /// the responses of the surface-export staging copies of a registered
    /// texture, naming the value a copy back signals on its completion
    /// timeline.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) texture_layouts_after_the_run: Option<Vec<EscalateResponseTextureLayoutAfterTheRun>>,

    /// The value a `declare_frame_program` naming no program signals on the
    /// completion timeline of each tensor it binds that carries one. Set where
    /// it binds any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) tensor_completions_after_the_run:
        Option<Vec<EscalateResponseTensorCompletionAfterTheRun>>,

    /// The number a `declare_frame_program` is counted under among its
    /// helper's batches, which the GPU times of a later reply name it by.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) batch_number: Option<u64>,

    /// The frame a `declare_frame_program` published for each texture it
    /// exports, in the order its resources name them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) exported_frames: Option<Vec<EscalateResponseExportedFrame>>,

    /// The surface id of each pixel buffer a `declare_frame_program`
    /// answered at its submit copies out of, which the GPU reads after the
    /// reply: until a later reply names the batch among
    /// `gpu_times_of_completed_batches`, the helper sends
    /// `wait_for_the_gpu_reads_of_a_pixel_buffer` before it writes one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) pixel_buffers_read_after_the_reply: Option<Vec<String>>,

    /// Whether a `declare_frame_program` was dropped, its frame past the
    /// project's budget of frames in flight, or a texture it exports finding
    /// every slot of its node output pool held: nothing of it was submitted.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) dropped_at_the_frames_in_flight_budget: Option<bool>,

    /// How many of the node's frames still ran on the GPU as a
    /// `declare_frame_program` that ran was answered, its own among them; left
    /// out where the engine could not tell.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) frames_in_flight: Option<u32>,

    /// The GPU times of the helper's batches found complete since its last
    /// reply that drew, each named by its batch number: a
    /// `declare_frame_program` returns once the queue has it, and its GPU times
    /// are read once it has completed. A batch waited on before its reply names
    /// its own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) gpu_times_of_completed_batches:
        Option<Vec<EscalateResponseGpuTimesOfACompletedBatch>>,

    /// The retained frame program a `declare_frame_program` naming one kept.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) frame_program: Option<EscalateResponseFrameProgramRetained>,

    /// How long the CPU spent on a `declare_frame_program` until it handed
    /// the recording to the queue, recording included, in milliseconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) cpu_ms_through_the_submit: Option<f64>,

    /// How long a `declare_frame_program` took from just before its submit
    /// until it was answered, in milliseconds: the submit alone for a batch
    /// answered at its submit, and the submit, the GPU's own execution and
    /// whatever was queued ahead of it for one waited on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) gpu_wait_ms: Option<f64>,

    /// How long the parent took to resolve a `declare_frame_program`'s
    /// kernels, bindings, geometry, attachments and copies before recording
    /// it, in milliseconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) binding_resolution_ms: Option<f64>,

    /// How long the parent took to decode a `declare_frame_program` request
    /// from its parsed frame into the typed request, in milliseconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) parent_decode_ms: Option<f64>,

    /// How long the parent spent on a `declare_frame_program` from its
    /// decode to its reply, in milliseconds; the helper's round trip less this
    /// is the wire: both sides' encoding and parsing and the socket each way.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) parent_handled_ms: Option<f64>,

    /// Resolved usage tokens (set on acquire_texture responses). Array reflects
    /// the exact flags the host honored.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) usage: Option<Vec<String>>,

    /// Width in pixels (set on acquire_pixel_buffer and acquire_texture
    /// responses).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) width: Option<u32>,

    /// Whether the host can honor a write-back for this export. Set on
    /// `open_device_export_staging` responses. True only when the surface's
    /// sole backing is its own pooled allocation: a frame its producer also
    /// published as a registered texture is still the producer's, and a
    /// texture-backed export has no write-back path at all. A subprocess
    /// that takes a write lock over a read-only export is refused rather
    /// than silently dropping the edit at unlock.
    ///
    /// This is the capability at open time, and it is revocable: pool slots
    /// keep their ids across reuse, so a slot that was the surface's sole
    /// backing here can be re-acquired by a texture-registering producer
    /// while this export is still held. The host re-tests when the
    /// write-back is asked for, and refuses then — so `true` promises the
    /// write-back was available, never that it still is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) writable: Option<bool>,

    /// The value the node keeps under the key a `read_node_store_key` named. Absent when it
    /// keeps none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) node_store_value: Option<serde_json::Value>,

    /// The tick of the project's beat a `decide_the_beat_tick_of_a_device_frame` decided the
    /// frame is written on. Absent when the project's beat source does not name the node.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) beat_tick_of_a_device_frame: Option<EscalateResponseBeatTickOfADeviceFrame>,

    /// Whether a `report_the_device_frame_written` reported the frame; `false` when its report no
    /// longer waited, a later frame's tick decided or the beat handed to its timer meanwhile.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) device_frame_reported: Option<bool>,
}

/// The tick of the project's beat a device frame is written on, as a run on it reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateResponseBeatTickOfADeviceFrame {
    pub(crate) index: i64,
    pub(crate) pace_ns: i64,
    pub(crate) dt_ns: i64,
    pub(crate) ticks_skipped: u64,
}

impl From<crate::core::execution::continuous_schedule::TickOfARun>
    for EscalateResponseBeatTickOfADeviceFrame
{
    fn from(tick: crate::core::execution::continuous_schedule::TickOfARun) -> Self {
        Self {
            index: tick.index,
            pace_ns: tick.pace_ns,
            dt_ns: tick.dt_ns,
            ticks_skipped: tick.ticks_skipped,
        }
    }
}
