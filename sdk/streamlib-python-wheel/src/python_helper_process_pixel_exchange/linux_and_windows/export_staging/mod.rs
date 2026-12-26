// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;
use pyo3::types::PyDict;
use streamlib::sdk::rhi::PixelFormat;
use streamlib_consumer_rhi::ConsumerVulkanBuffer;
use streamlib_consumer_rhi::ConsumerVulkanTimelineSemaphore;
use streamlib_gpu_frame_import_client::SurfaceShareTransferredHandle;

use crate::helper_process_native_escalate_channel::HelperProcessNativeEscalateChannel;
use crate::python_cuda_pixel_exchange::CudaImportedSurface;
use crate::python_helper_process_pixel_exchange::{
    HelperProcessGpuExchangeClient, escalate_round_trip_to_parent,
    refuse_check_out_the_service_declined,
};

use super::{
    decimal_string_field, memory_type_index_stated_by_an_opaque_fd_registration,
    optional_decimal_string_field, parse_device_uuid, registration_states_a_timeline_fd,
    response_field,
};

/// The pixel geometry a staging was sized for, as the parent answers it.
///
/// A struct rather than positional values: `bytes_per_row` and the
/// staging's byte size are both `u64` and `width`/`height` are both `u32`,
/// so a transposition compiles clean and lands as a wrong stride.
#[derive(Clone, Copy, Debug)]
pub(crate) struct StagedPixelGeometry {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) format: PixelFormat,
    pub(crate) bytes_per_row: u64,
}

/// What the parent answered when asked to open a surface's device export.
struct DeviceExportStagingDescription {
    /// The surface-share id the staging and its timeline are published
    /// under — what the check-out names, not the source surface's id.
    staging_share_id: String,
    staging_byte_size: u64,
    exporting_device_uuid: [u8; 16],
    /// `None` for a tensor storage buffer's staging, which holds its bytes
    /// with no pixel shape.
    pixel_geometry: Option<StagedPixelGeometry>,
    writable: bool,
}

/// A published export staging, checked out and validated, with its copy
/// timeline already imported where the device exports one — everything both
/// export arms need before they diverge on how the memory itself is
/// imported.
struct CheckedOutExportStaging {
    /// The memory type index the exporter allocated from, off the
    /// registration. Validated here rather than per arm: it is mandatory
    /// on exactly the OPAQUE_FD flavor this checkout already insisted on,
    /// so one wire contract is checked in one place.
    stated_memory_type_index: u32,
    /// Handed to the memory import, which adopts it; never closed here.
    staging_fd: SurfaceShareTransferredHandle,
    /// `None` on a device that exports no timeline semaphore: there every
    /// copy is retired on the host before the parent replies.
    copy_done: Option<ConsumerVulkanTimelineSemaphore>,
}

/// What a helper process holds of a surface's device export: CUDA's
/// import of the parent's staging buffer, and the timeline every refill
/// signals where the device exports one.
///
/// The staging itself belongs to the parent's `GpuContext` and is cached
/// there per surface. This is the consumer half — one import per surface
/// per child, memoised on the exchange client, because
/// `cudaImportExternalMemory` is not a per-frame cost.
pub(crate) struct HelperDeviceExport {
    pub(crate) cuda_import: Arc<CudaImportedSurface>,
    refill_done: Option<ConsumerVulkanTimelineSemaphore>,
    pub(crate) pixel_geometry: StagedPixelGeometry,
    pub(crate) writable: bool,
}

/// What a helper process holds of a surface's CPU-readback export: this
/// child's mapped import of the parent's host-visible staging, and the
/// timeline every copy signals where the device exports one.
///
/// The mapped sibling of [`HelperDeviceExport`] — same staging machinery,
/// same surface-share transport, same per-pool-slot memoisation — holding
/// a `ConsumerVulkanBuffer` where the device arm holds a CUDA import,
/// because the reader here is numpy and the child needs no GPU package to
/// have one. Pixel bytes never cross the escalate socket: this mapping is
/// how they are reached.
pub(crate) struct HelperCpuReadbackExport {
    pub(crate) consumer_buffer: ConsumerVulkanBuffer,
    copy_done: Option<ConsumerVulkanTimelineSemaphore>,
    /// `None` for a tensor storage buffer's staging, read under the tensor's
    /// own shape and type.
    pixel_geometry: Option<StagedPixelGeometry>,
    /// How many bytes of the staging the parent fills.
    pub(crate) staging_byte_size: u64,
    pub(crate) writable: bool,
}

impl HelperCpuReadbackExport {
    /// The pixel geometry the staging was sized for, or the refusal naming
    /// `surface_id` when it holds a tensor's bytes, which have none.
    pub(crate) fn pixel_geometry(&self, surface_id: &str) -> Result<StagedPixelGeometry, String> {
        self.pixel_geometry.ok_or_else(|| {
            format!(
                "surface {surface_id:?} is a tensor storage buffer: its readback staging holds \
                 numbers of the tensor's shape, not pixels"
            )
        })
    }
}

/// Which way one CPU-readback staging copy runs.
///
/// The readback op carries its direction as a wire field, where the device
/// pair spells each direction its own op name.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum CpuReadbackCopyDirection {
    /// The frame's current pixels into the staging — what entering the CPU
    /// door always runs, a pure write included. Why it is unconditional is
    /// at
    /// [`read_the_frame_into_its_cpu_staging`](crate::python_gpu_surface_pixel_exchange::read_the_frame_into_its_cpu_staging).
    SurfaceIntoStaging,
    /// The staged edit back into the surface's own allocation, so every
    /// other holder observes it.
    StagingBackIntoSurface,
    /// A staging written in full over every pixel of the surface, with no
    /// frame read in first.
    WholeStagingOverTheSurface,
}

impl CpuReadbackCopyDirection {
    fn wire_name(self) -> &'static str {
        match self {
            Self::SurfaceIntoStaging => "image_to_buffer",
            Self::StagingBackIntoSurface => "buffer_to_image",
            Self::WholeStagingOverTheSurface => "whole_buffer_to_image",
        }
    }
}

/// Which way a device-export copy runs, which decides whether this helper
/// waits for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DeviceExportCopy {
    /// The surface's current pixels into the staging, which CUDA reads and
    /// writes only once this helper has waited for the copy.
    RefillTheStagingFromTheSurface,
    /// The staging's edit back into the surface, not waited for here: what
    /// reads after it reads the surface, and learns when the copy is done
    /// from the surface's completion timeline, whose value the reply names;
    /// and CUDA next writes the staging only after a refill this helper waits
    /// for, which runs after the copy on the parent's queue.
    CopyTheStagingBackIntoTheSurface,
}

impl DeviceExportCopy {
    fn escalate_op_name(self) -> &'static str {
        match self {
            Self::RefillTheStagingFromTheSurface => "refill_device_export_staging",
            Self::CopyTheStagingBackIntoTheSurface => "copy_device_export_staging_back_to_surface",
        }
    }

    fn whether_this_helper_waits_for_it(self) -> WhetherTheHelperWaitsForTheCopy {
        match self {
            Self::RefillTheStagingFromTheSurface => {
                WhetherTheHelperWaitsForTheCopy::WaitsBeforeTouchingTheStaging
            }
            Self::CopyTheStagingBackIntoTheSurface => {
                WhetherTheHelperWaitsForTheCopy::LeavesItToTheSurfacesReaders
            }
        }
    }
}

/// Whether a helper waits, on its import of the staging's timeline, for a
/// staging copy it asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WhetherTheHelperWaitsForTheCopy {
    /// It reads or writes the staging next, so it waits for the copy first.
    WaitsBeforeTouchingTheStaging,
    /// What reads after the copy reads the surface, and learns when the copy
    /// is done from the surface's completion timeline.
    LeavesItToTheSurfacesReaders,
}

/// Which of the engine's two export-staging residencies a helper is
/// opening — the child-side mirror of the parent's own
/// `SurfaceExportStagingResidency`.
///
/// Carried rather than spelled at each call so the wire op name and the
/// noun refusals use cannot drift apart between the two arms.
#[derive(Clone, Copy)]
pub(crate) enum HelperExportStagingResidency {
    /// Device-local, consumed by an external device API's import.
    DeviceLocal,
    /// Host-visible, mapped into this child and read by the CPU doors.
    HostVisible,
}

impl HelperExportStagingResidency {
    fn escalate_open_op_name(self) -> &'static str {
        match self {
            Self::DeviceLocal => "open_device_export_staging",
            Self::HostVisible => "open_cpu_readback_staging",
        }
    }

    /// How a refusal names the staging it is about.
    fn named_in_refusals(self) -> &'static str {
        match self {
            Self::DeviceLocal => "device-export",
            Self::HostVisible => "readback",
        }
    }
}

/// Why `surface_id` cannot be handed out as a device tensor on the software
/// device `software_device_name`, and the door that reads it instead.
pub(super) fn device_tensor_refused_on_a_software_device(
    surface_id: &str,
    software_device_name: &str,
) -> String {
    format!(
        "surface {surface_id:?} cannot be handed out as a device tensor: this runtime runs on \
         {software_device_name}, a software Vulkan device, and no GPU package can import its \
         memory — read the pixels on the CPU with `cpu()` or `as_numpy()` instead"
    )
}

/// Bound on the wait for a refill the parent said it signaled. The copy
/// is VRAM→VRAM; reaching this bound means the parent's queue is wedged,
/// not that the copy is slow.
const DEVICE_EXPORT_REFILL_WAIT_TIMEOUT_NS: u64 = 2_000_000_000;

impl HelperProcessGpuExchangeClient {
    /// Open this surface's device export, importing the parent's staging
    /// into CUDA on first ask and memoising it for this child.
    ///
    /// Two channels again, same division as the host path: escalate asks
    /// the parent to allocate and publish the staging, and the
    /// surface-share check-out carries the memory — the staging's
    /// OPAQUE_FD and, where the device exports one, the refill timeline's
    /// fd, in that order.
    pub(crate) fn open_device_export(
        &self,
        python: Python<'_>,
        surface_id: &str,
    ) -> PyResult<Arc<HelperDeviceExport>> {
        if let Some(software_device_name) = python.detach(|| self.software_import_device_name())? {
            return Err(crate::python_node_context::gpu_operation_error(
                device_tensor_refused_on_a_software_device(surface_id, &software_device_name),
            ));
        }
        // Memoised per pool slot: the parent's staging (and this CUDA
        // import of it) spans every frame the slot publishes, while each
        // refill names — and the parent validates — the specific frame id.
        let source_pool_slot_key = streamlib::sdk::rhi::pool_slot_key_of_surface_id(surface_id);
        if let Some(already_open) = self
            .device_exports_by_surface
            .lock()
            .get(source_pool_slot_key)
        {
            return Ok(Arc::clone(already_open));
        }

        let described = self.ask_the_parent_to_publish_the_export_staging(
            python,
            HelperExportStagingResidency::DeviceLocal,
            surface_id,
            source_pool_slot_key,
        )?;
        let opened = python.detach(|| -> PyResult<Arc<HelperDeviceExport>> {
            Ok(Arc::new(
                self.check_out_and_import_device_export(&described)?,
            ))
        })?;
        Ok(Arc::clone(
            self.device_exports_by_surface
                .lock()
                .entry(source_pool_slot_key.to_string())
                .or_insert(opened),
        ))
    }

    /// The name of this child's import device — the device the runtime
    /// named at spawn — when it is a software device, the one device a
    /// device tensor is refused on: no GPU package imports its memory. Both
    /// device-tensor doors ask before they touch CUDA, and the device export
    /// asks before anything escalates, so no staging opens for a tensor
    /// nothing could read.
    pub(super) fn software_import_device_name(&self) -> PyResult<Option<String>> {
        let import_device = self.consumer_vulkan_device()?;
        Ok(import_device
            .device_is_software()
            .then(|| import_device.name().to_string()))
    }

    /// Open this surface's CPU-readback export, checking the parent's
    /// host-visible staging out and mapping it on first ask, memoised for
    /// this child.
    ///
    /// The readback twin of [`Self::open_device_export`] — same two
    /// channels, same per-pool-slot memo — reached by every CPU door over
    /// a texture-backed surface. It maps; it runs no copy: the read-in is
    /// the door's, because only the door knows which frame it is about to
    /// hand out.
    pub(crate) fn open_cpu_readback_export(
        &self,
        python: Python<'_>,
        surface_id: &str,
    ) -> PyResult<Arc<HelperCpuReadbackExport>> {
        let source_pool_slot_key = streamlib::sdk::rhi::pool_slot_key_of_surface_id(surface_id);
        if let Some(already_open) = self
            .cpu_readback_exports_by_pool_slot
            .lock()
            .get(source_pool_slot_key)
        {
            return Ok(Arc::clone(already_open));
        }

        let described = self.ask_the_parent_to_publish_the_export_staging(
            python,
            HelperExportStagingResidency::HostVisible,
            surface_id,
            source_pool_slot_key,
        )?;
        let opened = python.detach(|| -> PyResult<Arc<HelperCpuReadbackExport>> {
            Ok(Arc::new(
                self.check_out_and_import_cpu_readback_export(&described)?,
            ))
        })?;
        Ok(Arc::clone(
            self.cpu_readback_exports_by_pool_slot
                .lock()
                .entry(source_pool_slot_key.to_string())
                .or_insert(opened),
        ))
    }

    /// The readback export this child already opened for `surface_id`, or
    /// `None` if no CPU door has opened one.
    ///
    /// A memo read: no round trip, no import, and no GIL — which is what
    /// lets the plane view stay a pure question the accessors can ask
    /// detached.
    pub(crate) fn cpu_readback_export_already_open(
        &self,
        surface_id: &str,
    ) -> Option<Arc<HelperCpuReadbackExport>> {
        self.cpu_readback_exports_by_pool_slot
            .lock()
            .get(streamlib::sdk::rhi::pool_slot_key_of_surface_id(surface_id))
            .map(Arc::clone)
    }

    /// Whether an edit written back into `surface_id` publishes at all —
    /// the engine's own answer, from the same mint-time derivation the
    /// export stagings carry: a write-back belongs to a pooled frame whose
    /// allocation is its only backing, or to a registered texture that
    /// takes a recorded copy in; a frame its producer still owns answers
    /// no.
    ///
    /// Seeded by the device door when it opens first — `open_device_export`
    /// records the same mint-time answer — and otherwise asked over the
    /// CPU-readback staging op, the residency with no CUDA anywhere in it;
    /// the staging the parent mints to answer is cached engine-side per
    /// pool slot, and the answer is memoised here on the same key, so this
    /// costs at most one round trip per slot lifetime.
    pub(crate) fn surface_can_take_write_back(
        &self,
        python: Python<'_>,
        surface_id: &str,
    ) -> PyResult<bool> {
        let source_pool_slot_key = streamlib::sdk::rhi::pool_slot_key_of_surface_id(surface_id);
        if let Some(already_answered) = self
            .write_back_answers_by_pool_slot
            .lock()
            .get(source_pool_slot_key)
        {
            return Ok(*already_answered);
        }
        let op = PyDict::new(python);
        op.set_item("op", "open_cpu_readback_staging")?;
        op.set_item("surface_id", surface_id)?;
        let response = escalate_round_trip_to_parent(python, &self.escalate_request_to_parent, &op)
            .map_err(|failure| {
                PyRuntimeError::new_err(format!(
                    "could not ask the engine whether surface {surface_id:?} takes a \
                         write-back: {failure}"
                ))
            })?;
        let can_take_write_back: bool = response_field(&response, "writable")?.extract()?;
        self.write_back_answers_by_pool_slot
            .lock()
            .insert(source_pool_slot_key.to_string(), can_take_write_back);
        Ok(can_take_write_back)
    }

    /// Ask the parent to run one device-export copy, and wait for the
    /// timeline value it answers with where `copy` is waited for.
    pub(crate) fn run_device_export_copy(
        &self,
        python: Python<'_>,
        copy: DeviceExportCopy,
        surface_id: &str,
        export: &HelperDeviceExport,
    ) -> PyResult<()> {
        self.send_a_device_export_copy(python, copy, surface_id, export.refill_done.as_ref())
    }

    /// [`Self::run_device_export_copy`] over the staging's imported
    /// `refill_done` timeline, which every copy of the staging signals.
    fn send_a_device_export_copy(
        &self,
        python: Python<'_>,
        copy: DeviceExportCopy,
        surface_id: &str,
        refill_done: Option<&ConsumerVulkanTimelineSemaphore>,
    ) -> PyResult<()> {
        if copy == DeviceExportCopy::CopyTheStagingBackIntoTheSurface {
            self.note_the_engine_writes_a_brought_frame(surface_id);
        }
        let op = PyDict::new(python);
        op.set_item("op", copy.escalate_op_name())?;
        op.set_item("surface_id", surface_id)?;
        self.send_a_staging_copy(
            python,
            &op,
            copy.escalate_op_name(),
            surface_id,
            refill_done,
            copy.whether_this_helper_waits_for_it(),
        )
    }

    /// Ask the parent to run one CPU-readback staging copy and wait for
    /// the timeline value it answers with.
    ///
    /// The readback twin of [`Self::run_device_export_copy`], differing
    /// in that one wire op serves both directions, so the direction
    /// travels as a field, and that every copy is waited for: the CPU writes
    /// the staging with no wait of its own.
    pub(crate) fn run_cpu_readback_copy(
        &self,
        python: Python<'_>,
        direction: CpuReadbackCopyDirection,
        surface_id: &str,
        export: &HelperCpuReadbackExport,
    ) -> PyResult<()> {
        self.note_a_readback_copy_writes_the_surface(direction, surface_id);
        let op = PyDict::new(python);
        op.set_item("op", "run_cpu_readback_copy")?;
        op.set_item("surface_id", surface_id)?;
        op.set_item("direction", direction.wire_name())?;
        self.send_a_staging_copy(
            python,
            &op,
            "run_cpu_readback_copy",
            surface_id,
            export.copy_done.as_ref(),
            WhetherTheHelperWaitsForTheCopy::WaitsBeforeTouchingTheStaging,
        )
    }

    /// Send the copy of a device-tensor scope's edit back into `surface_id`,
    /// its staging checked out with no timeline.
    #[cfg(test)]
    pub(crate) fn copy_a_staged_edit_back_with_no_timeline_of_a_test(
        &self,
        python: Python<'_>,
        surface_id: &str,
    ) -> PyResult<()> {
        self.send_a_device_export_copy(
            python,
            DeviceExportCopy::CopyTheStagingBackIntoTheSurface,
            surface_id,
            None,
        )
    }

    fn note_a_readback_copy_writes_the_surface(
        &self,
        direction: CpuReadbackCopyDirection,
        surface_id: &str,
    ) {
        if direction == CpuReadbackCopyDirection::StagingBackIntoSurface {
            self.note_the_engine_writes_a_brought_frame(surface_id);
        }
    }

    /// The round trip every staging copy shares: send the op, record the
    /// layout it left a texture in and the value it signals on the texture's
    /// completion timeline, which a frame of the texture this helper writes
    /// carries, then, where `waits` says this helper waits, wait on this child's
    /// imported timeline for the value the parent signaled on the staging.
    ///
    /// The parent answers a device-export copy at its submit where every
    /// reader after it learns when it is done from a timeline, and retires
    /// any other on the host before it replies. Where the device exports a
    /// timeline the reply names a value on it; where it exports none the
    /// reply carries no value and the parent's retirement is the whole
    /// ordering contract. A reply and a check-out that disagree about whether
    /// a timeline crossed are refused, never read past.
    fn send_a_staging_copy(
        &self,
        python: Python<'_>,
        op: &Bound<'_, PyDict>,
        escalate_op: &str,
        surface_id: &str,
        copy_done: Option<&ConsumerVulkanTimelineSemaphore>,
        waits: WhetherTheHelperWaitsForTheCopy,
    ) -> PyResult<()> {
        let response = escalate_round_trip_to_parent(python, &self.escalate_request_to_parent, op)?;
        self.note_the_texture_layouts_a_run_left(&response);
        let answered = optional_decimal_string_field(&response, "timeline_value")?;
        let (copy_done, signaled) = match (copy_done, answered) {
            (None, None) => return Ok(()),
            (Some(copy_done), Some(signaled)) => (copy_done, signaled),
            (None, Some(signaled)) => {
                return Err(crate::python_node_context::gpu_operation_error(format!(
                    "{escalate_op} of surface {surface_id:?} answered timeline value \
                         {signaled}, but its staging was checked out with no timeline to wait \
                         on"
                )));
            }
            (Some(_), None) => {
                return Err(crate::python_node_context::gpu_operation_error(format!(
                    "{escalate_op} of surface {surface_id:?} answered no timeline value, but \
                         its staging was checked out with a timeline the copy should have \
                         signaled"
                )));
            }
        };
        if waits == WhetherTheHelperWaitsForTheCopy::LeavesItToTheSurfacesReaders {
            return Ok(());
        }
        python.detach(|| {
            copy_done
                .wait(signaled, DEVICE_EXPORT_REFILL_WAIT_TIMEOUT_NS)
                .map_err(|wait_failure| {
                    crate::python_node_context::gpu_operation_error(format!(
                        "waiting for {escalate_op} of surface {surface_id:?} to reach timeline \
                         value {signaled} failed: {wait_failure}"
                    ))
                })
        })
    }

    /// Check the published staging out and import it: the memory into
    /// CUDA, the timeline into this child's Vulkan device.
    fn check_out_and_import_device_export(
        &self,
        described: &DeviceExportStagingDescription,
    ) -> PyResult<HelperDeviceExport> {
        let checked_out = self.check_out_the_published_export_staging(
            described,
            HelperExportStagingResidency::DeviceLocal,
        )?;
        let pixel_geometry = described.pixel_geometry.ok_or_else(|| {
            crate::python_node_context::gpu_operation_error(format!(
                "the device export staging {:?} holds a tensor's bytes with no pixel shape; a \
                 tensor reaches CUDA as itself, never through a pixel staging",
                described.staging_share_id
            ))
        })?;
        let cuda_import = crate::python_cuda_pixel_exchange::import_exported_memory_into_cuda(
            checked_out.staging_fd,
            described.staging_byte_size,
            described.exporting_device_uuid,
        )
        .map(Arc::new)
        .map_err(crate::python_node_context::gpu_operation_error)?;

        Ok(HelperDeviceExport {
            cuda_import,
            refill_done: checked_out.copy_done,
            pixel_geometry,
            writable: described.writable,
        })
    }

    /// Check the published readback staging out and map it: the memory as
    /// a host-visible `VkBuffer` on this child's device, the timeline
    /// beside it.
    ///
    /// The memory binds the **exporter's** memory type index, off the
    /// registration — a conforming OPAQUE_FD import has no fd-properties
    /// query to discover it, and a first-match guess agrees with the host
    /// only by coincidence once the engine allocates readback stagings
    /// from a cached pool the write paths don't use.
    fn check_out_and_import_cpu_readback_export(
        &self,
        described: &DeviceExportStagingDescription,
    ) -> PyResult<HelperCpuReadbackExport> {
        let staging_share_id = described.staging_share_id.as_str();
        let checked_out = self.check_out_the_published_export_staging(
            described,
            HelperExportStagingResidency::HostVisible,
        )?;

        let vulkan_device = self.consumer_vulkan_device()?;
        let stated_memory_type_index = checked_out.stated_memory_type_index;
        let consumer_buffer = ConsumerVulkanBuffer::from_opaque_handle_at_stated_memory_type_index(
            &vulkan_device,
            checked_out.staging_fd,
            described.staging_byte_size,
            stated_memory_type_index,
        )
        .map_err(|import_failure| {
            crate::python_node_context::gpu_operation_error(format!(
                "this helper could not map the readback staging {staging_share_id:?} at memory \
                 type index {stated_memory_type_index}: {import_failure}"
            ))
        })?;
        if consumer_buffer.mapped_ptr().is_null() {
            return Err(crate::python_node_context::gpu_operation_error(format!(
                "the readback staging {staging_share_id:?} imported without a host mapping; \
                     the CPU doors read the mapping, so there is nothing to hand out"
            )));
        }

        Ok(HelperCpuReadbackExport {
            consumer_buffer,
            copy_done: checked_out.copy_done,
            pixel_geometry: described.pixel_geometry,
            staging_byte_size: described.staging_byte_size,
            writable: described.writable,
        })
    }

    /// Ask the parent to allocate and publish this surface's export
    /// staging at `residency`, and read the contract it answers with.
    ///
    /// The wire half both export arms share: one op shape, one set of
    /// response fields, one write-back seed — so a field that changes
    /// changes for both, rather than for whichever arm someone remembered.
    fn ask_the_parent_to_publish_the_export_staging(
        &self,
        python: Python<'_>,
        residency: HelperExportStagingResidency,
        surface_id: &str,
        source_pool_slot_key: &str,
    ) -> PyResult<DeviceExportStagingDescription> {
        let op = PyDict::new(python);
        op.set_item("op", residency.escalate_open_op_name())?;
        op.set_item("surface_id", surface_id)?;
        let response =
            escalate_round_trip_to_parent(python, &self.escalate_request_to_parent, &op)?;
        let exporting_device_uuid: String =
            response_field(&response, "exporting_device_uuid")?.extract()?;
        // A tensor storage buffer's staging answers no format, and with it no
        // pixel geometry at all.
        let format_name: Option<String> = response
            .get_item("format")
            .ok()
            .filter(|format| !format.is_none())
            .map(|format| format.extract())
            .transpose()?;
        let pixel_geometry = format_name
            .map(|format_name| -> PyResult<StagedPixelGeometry> {
                Ok(StagedPixelGeometry {
                    width: response_field(&response, "width")?.extract()?,
                    height: response_field(&response, "height")?.extract()?,
                    format: crate::python_node_context::parse_pixel_format_name(&format_name)?,
                    bytes_per_row: decimal_string_field(&response, "bytes_per_row")?,
                })
            })
            .transpose()?;
        let described = DeviceExportStagingDescription {
            staging_share_id: response_field(&response, "handle_id")?.extract()?,
            staging_byte_size: decimal_string_field(&response, "staging_byte_size")?,
            exporting_device_uuid: parse_device_uuid(&exporting_device_uuid)?,
            pixel_geometry,
            writable: response_field(&response, "writable")?.extract()?,
        };
        // Seeds the shared answer so a later `surface_can_take_write_back`
        // costs no round trip of its own — the same mint-time answer, from
        // whichever arm opened first.
        self.write_back_answers_by_pool_slot
            .lock()
            .insert(source_pool_slot_key.to_string(), described.writable);
        Ok(described)
    }

    /// The checkout both export arms share: take the published staging,
    /// refuse what the service declined, insist on the OPAQUE_FD flavor,
    /// and import the copy timeline where the registration carries one —
    /// leaving each arm only the memory import its own consumer needs.
    fn check_out_the_published_export_staging(
        &self,
        described: &DeviceExportStagingDescription,
        residency: HelperExportStagingResidency,
    ) -> PyResult<CheckedOutExportStaging> {
        let staging_share_id = described.staging_share_id.as_str();
        let staging_kind = residency.named_in_refusals();
        // The staging's own claim is never released: it is memoised for this
        // child's lifetime and is escalate-allocated rather than pool-backed,
        // so the lease pins no producer's slot. A pool-backed staging would
        // owe a debt here.
        let (registration, received_fds) = self.check_out_surface(staging_share_id)?;
        refuse_check_out_the_service_declined(
            format_args!("the {staging_kind} staging {staging_share_id:?}"),
            &registration,
        )?;
        let handle_type = registration
            .get("handle_type")
            .and_then(|value| value.as_str())
            .unwrap_or("dma_buf");
        if handle_type != "opaque_fd" {
            return Err(crate::python_node_context::gpu_operation_error(format!(
                "the {staging_kind} staging {staging_share_id:?} is registered as \
                 {handle_type:?}; an export staging imports OPAQUE_FD, and importing one \
                 flavor through the other hands the driver a handle of the wrong type"
            )));
        }
        let stated_memory_type_index = memory_type_index_stated_by_an_opaque_fd_registration(
            format_args!("the {staging_kind} staging {staging_share_id:?}"),
            &registration,
        )?;
        // A device that exports no timeline registers the staging alone. The
        // staging's memory fd comes first, then the copy timeline's — the
        // order the registration published them in.
        let copy_timeline_crosses =
            registration_states_a_timeline_fd(&registration, "has_produce_done_fd");
        let received_fd_count = received_fds.len();
        let mut received_fds = received_fds.into_iter();
        let (staging_fd, copy_done_fd) = match (
            received_fds.next(),
            received_fds.next(),
            received_fds.next(),
            copy_timeline_crosses,
        ) {
            (Some(staging_fd), None, None, false) => (staging_fd, None),
            (Some(staging_fd), Some(copy_done_fd), None, true) => (staging_fd, Some(copy_done_fd)),
            _ => {
                return Err(crate::python_node_context::gpu_operation_error(format!(
                    "check_out of the {staging_kind} staging {staging_share_id:?} returned \
                         {received_fd_count} fds; its registration states the staging's \
                         memory{}",
                    if copy_timeline_crosses {
                        " and its copy timeline"
                    } else {
                        " alone"
                    },
                )));
            }
        };
        let copy_done = copy_done_fd
            .map(|copy_done_fd| {
                self.import_the_staging_copy_timeline(copy_done_fd, staging_share_id)
            })
            .transpose()?;
        Ok(CheckedOutExportStaging {
            stated_memory_type_index,
            staging_fd,
            copy_done,
        })
    }

    /// Import a checked-out staging's copy timeline into this child's
    /// device.
    fn import_the_staging_copy_timeline(
        &self,
        copy_done_fd: SurfaceShareTransferredHandle,
        staging_share_id: &str,
    ) -> PyResult<ConsumerVulkanTimelineSemaphore> {
        let vulkan_device = self.consumer_vulkan_device()?;
        ConsumerVulkanTimelineSemaphore::from_imported_opaque_handle(&vulkan_device, copy_done_fd)
            .map_err(|import_failure| {
                crate::python_node_context::gpu_operation_error(format!(
                    "this helper could not import the copy timeline of {staging_share_id:?}: \
                     {import_failure}"
                ))
            })
    }
}

/// The CPU-readback staging reached from a helper's native code, over its
/// native escalate channel, with no Python attached on either end.
impl HelperProcessGpuExchangeClient {
    /// The readback export of `surface_id`, opened and mapped on first ask and
    /// memoised on the pool-slot key the CPU doors share.
    pub(crate) fn open_cpu_readback_export_from_native_code(
        &self,
        native_escalate_channel: &HelperProcessNativeEscalateChannel,
        surface_id: &str,
    ) -> Result<Arc<HelperCpuReadbackExport>, String> {
        let source_pool_slot_key = streamlib::sdk::rhi::pool_slot_key_of_surface_id(surface_id);
        if let Some(already_open) = self
            .cpu_readback_exports_by_pool_slot
            .lock()
            .get(source_pool_slot_key)
        {
            return Ok(Arc::clone(already_open));
        }
        let answer = native_escalate_channel.request_from_parent(serde_json::json!({
            "op": HelperExportStagingResidency::HostVisible.escalate_open_op_name(),
            "surface_id": surface_id,
        }))?;
        let described = DeviceExportStagingDescription::from_native_escalate_answer(&answer)?;
        self.write_back_answers_by_pool_slot
            .lock()
            .insert(source_pool_slot_key.to_string(), described.writable);
        let opened = Arc::new(
            self.check_out_and_import_cpu_readback_export(&described)
                .map_err(|import_failure| import_failure.to_string())?,
        );
        Ok(Arc::clone(
            self.cpu_readback_exports_by_pool_slot
                .lock()
                .entry(source_pool_slot_key.to_string())
                .or_insert(opened),
        ))
    }

    /// Run one CPU-readback staging copy for native code and wait for the
    /// timeline value the parent answers with, where it answers one.
    pub(crate) fn run_cpu_readback_copy_from_native_code(
        &self,
        native_escalate_channel: &HelperProcessNativeEscalateChannel,
        direction: CpuReadbackCopyDirection,
        surface_id: &str,
        export: &HelperCpuReadbackExport,
    ) -> Result<(), String> {
        self.note_a_readback_copy_writes_the_surface(direction, surface_id);
        let answer = native_escalate_channel.request_from_parent(serde_json::json!({
            "op": "run_cpu_readback_copy",
            "surface_id": surface_id,
            "direction": direction.wire_name(),
        }))?;
        let answered = optional_decimal_string_of_a_native_answer(&answer, "timeline_value")?;
        match (export.copy_done.as_ref(), answered) {
            (None, None) => Ok(()),
            (Some(copy_done), Some(signaled)) => copy_done
                .wait(signaled, DEVICE_EXPORT_REFILL_WAIT_TIMEOUT_NS)
                .map_err(|wait_failure| {
                    format!(
                        "waiting for run_cpu_readback_copy of surface {surface_id:?} to reach \
                         timeline value {signaled} failed: {wait_failure}"
                    )
                }),
            (None, Some(signaled)) => Err(format!(
                "run_cpu_readback_copy of surface {surface_id:?} answered timeline value \
                 {signaled}, but its staging was checked out with no timeline to wait on"
            )),
            (Some(_), None) => Err(format!(
                "run_cpu_readback_copy of surface {surface_id:?} answered no timeline value, \
                 but its staging was checked out with a timeline the copy should have \
                 signaled"
            )),
        }
    }
}

impl DeviceExportStagingDescription {
    /// The staging contract the parent answers `open_cpu_readback_staging`
    /// with, as the native escalate channel hands it back.
    fn from_native_escalate_answer(answer: &serde_json::Value) -> Result<Self, String> {
        let text_field = |field: &str| {
            answer
                .get(field)
                .and_then(|value| value.as_str())
                .ok_or_else(|| format!("the parent's staging answer carried no {field}: {answer}"))
        };
        let u32_field = |field: &str| {
            answer
                .get(field)
                .and_then(|value| value.as_u64())
                .and_then(|value| u32::try_from(value).ok())
                .ok_or_else(|| format!("the parent's staging answer carried no {field}: {answer}"))
        };
        let decimal_field = |field: &str| {
            optional_decimal_string_of_a_native_answer(answer, field)?
                .ok_or_else(|| format!("the parent's staging answer carried no {field}: {answer}"))
        };
        let exporting_device_uuid = text_field("exporting_device_uuid")?;
        Ok(Self {
            staging_share_id: text_field("handle_id")?.to_string(),
            staging_byte_size: decimal_field("staging_byte_size")?,
            exporting_device_uuid: streamlib_consumer_rhi::vulkan_device_uuid_from_hex(
                exporting_device_uuid,
            )
            .ok_or_else(|| {
                format!(
                    "the parent reported the exporting device UUID as \
                     {exporting_device_uuid:?}, which is not 32 hex characters"
                )
            })?,
            pixel_geometry: Some(StagedPixelGeometry {
                width: u32_field("width")?,
                height: u32_field("height")?,
                format: PixelFormat::parse_wire_name(text_field("format")?)?,
                bytes_per_row: decimal_field("bytes_per_row")?,
            }),
            writable: answer
                .get("writable")
                .and_then(|value| value.as_bool())
                .ok_or_else(|| {
                    format!("the parent's staging answer carried no writable: {answer}")
                })?,
        })
    }
}

/// A decimal-string u64 a native escalate answer may leave out; `None` when it
/// did.
fn optional_decimal_string_of_a_native_answer(
    answer: &serde_json::Value,
    field: &str,
) -> Result<Option<u64>, String> {
    match answer.get(field) {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(serde_json::Value::String(as_written)) => as_written.parse().map(Some).map_err(|_| {
            format!("the parent's {field} was {as_written:?}, which is not a decimal u64")
        }),
        Some(other) => Err(format!(
            "the parent's {field} was {other}, where a decimal string was expected"
        )),
    }
}

/// The readback staging's wire spellings: the copy direction's token and the
/// exporter's memory-type index a registration must state.
#[cfg(test)]
mod export_staging_wire_tests;

/// A staging checked out with or without its copy timeline, read after the
/// parent's reply, and the device door refused on a software device.
#[cfg(test)]
mod export_staging_check_out_tests;
