// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use pyo3::prelude::*;

#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::sync::Arc;

#[cfg(any(target_os = "linux", target_os = "macos"))]
use parking_lot::Mutex;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use streamlib_consumer_rhi::ConsumerVulkanDevice;

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod checked_out_surface;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod foreign_surface_adoption;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod frame_program_round_trips;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod geometry_buffer_refill;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod gpu_kernels;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
mod mip_chain_fill;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod parent_and_surface_share_round_trips;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod pixel_buffer_reads_still_running;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod pooled_gpu_frame_claims;
#[cfg(target_os = "linux")]
mod raw_handle_export;
#[cfg(all(test, target_os = "linux"))]
mod release_once_the_interpreter_is_gone_tests;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod storage_buffer;
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod storage_buffer_rewrite_order_tests;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod surface_color_conversion;
mod surface_copy;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) mod tensor_steps_taken;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod vk_image_creation_recipe_wire_parse;

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) use checked_out_surface::{
    HelperCheckedOutPixelSurface, HelperCheckedOutSurface, HelperSurfaceCheckOutLeaseDebt,
    HelperSurfaceHeldAgainstProducerReuse, HelperSurfaceReleaseDebt,
    a_tensor_surface_is_not_a_pixel_surface,
};
#[cfg(any(target_os = "linux", target_os = "macos"))]
use parent_and_surface_share_round_trips::{
    escalate_round_trip_answered_whenever_the_parent_gets_to_it, escalate_round_trip_to_parent,
    escalate_round_trip_waiting_on_the_gpu_to_parent, hand_a_release_handle_to_the_release_worker,
    refuse_check_out_the_service_declined, required_positive_u32_check_out_metadata_field,
    response_field, write_copied_into_by_a_frame_program_onto_escalate_op,
    write_stays_in_the_node_onto_escalate_op,
};
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
pub(crate) use pixel_buffer_reads_still_running::PIXEL_BUFFERS_KEPT_WITH_THEIR_BATCH;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) use pixel_buffer_reads_still_running::{
    EngineThreadRunningABatch, HelperPixelBufferWritesWaitForTheGpuReads,
    PixelBufferReadsOfThisHelpersLists,
};
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) use pooled_gpu_frame_claims::pooled_frame_an_acquire_answered;
#[cfg(target_os = "linux")]
pub(crate) use raw_handle_export::SurfaceHandedOutAsARawHandle;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) use storage_buffer::TensorRewrite;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use vk_image_creation_recipe_wire_parse::vk_image_creation_recipe_of_check_out;

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
pub(crate) use gpu_kernels::DESCRIPTOR_SETS_OF_ONE_GRAPHICS_KERNEL;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) use gpu_kernels::{
    DRAWS_OF_ONE_GRAPHICS_KERNEL_IN_A_BATCH, HelperProcessGraphicsDraw,
    HelperProcessGraphicsDrawIndices, HelperProcessGraphicsKernelRegistration,
    HelperProcessRayTracingKernelRegistration, HelperProcessUniformBufferFill,
    PassesWithTheirResourcesNumbered, ResourcesNumbered, copy_pass_wire_entry,
    dispatch_pass_wire_entry, draw_pass_wire_entry, graphics_kernel_registration_op,
    mip_chain_fill_pass_wire_entry, passes_with_their_resources_numbered,
};

#[cfg(target_os = "linux")]
pub(crate) use linux::{
    CpuReadbackCopyDirection, DRM_FORMAT_MOD_LINEAR, DeviceExportCopy,
    ForeignDmaBufTextureWithATiledModifier, HelperAcquiredTexture, HelperCheckedOutStorageBuffer,
    HelperCheckedOutTextureSurface, HelperCpuReadbackExport, HelperDeviceExport,
    HelperForeignSurfaceUnregisterDebt, OpaqueFdAllocationExportDescription,
    foreign_dma_buf_plane_layout,
};
#[cfg(target_os = "linux")]
use linux::{
    HelperPixelBufferPoolSlotImport, HelperPoolSlotImport,
    surface_share_connection_over_the_channel_named,
};
#[cfg(target_os = "macos")]
pub(crate) use macos::{
    HelperCheckedOutStorageBuffer, HelperCheckedOutTextureSurface, HelperParentOnlyTexture,
    IOSurfaceMachPortExportDescription, a_texture_that_never_crosses_has_no_pixels,
};
#[cfg(target_os = "macos")]
use macos::{
    HelperIOSurfaceCpuLock, HelperIOSurfacePixelBufferPoolSlotImport, HelperIOSurfaceUseCountClaim,
    HelperPoolSlotImport, surface_share_connection_over_the_channel_named,
};
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) use streamlib_gpu_frame_import_client::GpuPoolSlotFrameClaimOfThisImporter;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use streamlib_gpu_frame_import_client::{
    GpuPoolClaimTablesOfThisImporter, SurfaceShareConnectionOfThisImporter,
};

/// The width, height and format a pixel surface carries.
#[derive(Clone, Copy)]
pub(crate) struct PixelSurfaceGeometry {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) format_wire_name: &'static str,
}

/// What a surface is shaped as: pixels, or a tensor storage buffer's declared
/// shape and dtype — never both, never neither.
#[derive(Clone)]
pub(crate) enum GpuSurfaceGeometry {
    Pixels(PixelSurfaceGeometry),
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    TensorStorageBuffer(streamlib::sdk::rhi::TensorStorageBufferLayout),
}

/// What an acquired texture's image is: one flat image, a cube's six faces,
/// or a volume of `depth` slices. A cube or a volume stays in the parent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AcquiredTextureShape {
    Flat,
    Cube,
    Volume { depth: u32 },
}

impl AcquiredTextureShape {
    /// The shape `cube` and `depth` name, refused when they name both.
    pub(crate) fn of(cube: bool, depth: Option<u32>) -> pyo3::PyResult<Self> {
        match (cube, depth) {
            (false, None) => Ok(Self::Flat),
            (true, None) => Ok(Self::Cube),
            (false, Some(depth)) => Ok(Self::Volume { depth }),
            (true, Some(_)) => Err(pyo3::exceptions::PyValueError::new_err(
                "a texture is a cube or a volume of `depth` slices, not both",
            )),
        }
    }

    /// Write the shape onto an acquire op: nothing for a flat image, which the
    /// wire reads as the default.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn write_onto_escalate_op(
        self,
        op: &pyo3::Bound<'_, pyo3::types::PyDict>,
    ) -> pyo3::PyResult<()> {
        use pyo3::types::PyDictMethods as _;
        match self {
            Self::Flat => Ok(()),
            Self::Cube => op.set_item("texture_shape", "cube"),
            Self::Volume { depth } => {
                op.set_item("texture_shape", "volume")?;
                op.set_item("depth", depth)
            }
        }
    }
}

/// What a parent's answer to an acquire names of the texture it allocated,
/// with the extent, format, mip chain and shape the texture was asked for:
/// an `acquire_texture`'s answer, or a pass list's for a frame it exported.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) struct AcquireAnswered<'format, 'py> {
    pub(crate) handle_id: String,
    /// The pool-slot descriptor of a frame of a node output pool, which its
    /// writes carry; `None` for a texture acquired from no pool, and for a
    /// frame a pass list exported, whose run already noted its descriptor.
    pub(crate) gpu_pool_slot_frame: Option<Bound<'py, PyAny>>,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) format: &'format str,
    /// Read on macOS alone, where a texture with a mip chain stays in the
    /// parent.
    #[cfg_attr(
        target_os = "linux",
        expect(
            dead_code,
            reason = "a Linux helper holds every texture an acquire answers by its id alone"
        )
    )]
    pub(crate) mip_level_count: u32,
    /// Read on macOS alone, where a cube or a volume stays in the parent.
    #[cfg_attr(
        target_os = "linux",
        expect(
            dead_code,
            reason = "a Linux helper holds every texture an acquire answers by its id alone"
        )
    )]
    pub(crate) shape: AcquiredTextureShape,
}

#[derive(Clone, Copy)]
pub(crate) struct NodeOutputPoolRequest<'pool_key> {
    pub(crate) pool_key: &'pool_key str,
    pub(crate) rotation_depth: u32,
}

/// The child-side client that fulfills `ctx.gpu_limited_access` calls by
/// crossing to the parent: escalate for allocation, surface-share for the
/// memory, one consumer Vulkan device per child for the import.
pub(crate) struct HelperProcessGpuExchangeClient {
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        expect(dead_code, reason = "only the Linux and macOS builds use it")
    )]
    escalate_request_to_parent: Py<PyAny>,
    /// The bridge's door for a release that must not wait on its answer where
    /// it is owed — every release a drop owes.
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        expect(dead_code, reason = "only the Linux and macOS builds use it")
    )]
    release_to_parent_without_waiting: Py<PyAny>,
    /// The connection to the runtime's surface-sharing service — its socket
    /// on Linux, its Mach service on macOS — and the pool slot imports made
    /// over it.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    surface_share_connection: SurfaceShareConnectionOfThisImporter<HelperPoolSlotImport>,
    /// The runtime id this client's foreign-surface adoptions register and
    /// release under. Deliberately **not** the node's own runtime id: the
    /// service's crash watchdog releases every surface a disconnected
    /// subprocess registered *by runtime id*, so a child registering under
    /// the node's id would have its crash sweep the parent's own
    /// registrations. A child-scoped id makes the sweep exactly this
    /// child's adoptions.
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        expect(dead_code, reason = "only the Linux and macOS builds use it")
    )]
    foreign_surface_registration_runtime_id: String,
    /// The claim tables this helper was handed, mapped once per pool, and the
    /// claims its frames hold in them.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    gpu_pool_claim_tables: GpuPoolClaimTablesOfThisImporter,
    /// The `deviceUUID` the runtime named at spawn, or why this child has
    /// none — what its import device is built on, and the refusal of every
    /// import when it is absent.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    vulkan_device_uuid_the_runtime_named_at_spawn: streamlib_consumer_rhi::Result<[u8; 16]>,
    /// One Vulkan device per child, created at first import.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    consumer_vulkan_device: Mutex<Option<Arc<ConsumerVulkanDevice>>>,
    /// Device exports memoised per surface id: the CUDA import and the
    /// timeline import are per-surface setup costs, never per-frame ones.
    ///
    /// Keyed by the source surface's id and held for this child's
    /// lifetime. The parent can evict a staging (its surface was
    /// unregistered), and this side cannot observe that — the next
    /// refill's escalate round trip fails by name instead, which is the
    /// honest answer to a surface that is gone.
    #[cfg(target_os = "linux")]
    device_exports_by_surface: Mutex<std::collections::HashMap<String, Arc<HelperDeviceExport>>>,
    /// CPU-readback exports memoised on the same key, for the same reason:
    /// the checkout and the Vulkan import are per-pool-slot setup costs,
    /// never per-frame ones.
    ///
    /// Its own map rather than a shared one because a surface can be
    /// reached through both doors in one helper process, and the two are
    /// different imports of two stagings the engine keeps at two
    /// residencies.
    #[cfg(target_os = "linux")]
    cpu_readback_exports_by_pool_slot:
        Mutex<std::collections::HashMap<String, Arc<HelperCpuReadbackExport>>>,
    /// The engine's write-back answer memoised per pool slot, seeded by
    /// whichever door asks first — both exports carry the same mint-time
    /// answer — so no two doors disagree about one frame.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    write_back_answers_by_pool_slot: Mutex<std::collections::HashMap<String, bool>>,
    /// The pool slots whose staging holds an edit a handle has not published
    /// yet: the stagings above are shared by every handle over a slot.
    #[cfg(target_os = "linux")]
    pool_slots_holding_a_staged_edit:
        Arc<crate::python_gpu_surface_pixel_exchange::PoolSlotsHoldingAStagedEdit>,
    /// Each foreign DMA-BUF this helper adopted, with whether a
    /// `convert_surface_into` named it as its source — the parent then holds
    /// what it resolved until the adoption's release says to drop it. Every
    /// other source is a surface whose own release already tells the parent.
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        expect(dead_code, reason = "only the Linux and macOS builds use it")
    )]
    foreign_adoptions_and_whether_a_conversion_named_them:
        Mutex<std::collections::HashMap<String, bool>>,
    /// The pixel buffer geometry buffers are filled through, acquired at the
    /// first refill and kept, out of its cell while a refill uses it.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    geometry_buffer_staging: Mutex<Option<HelperCheckedOutPixelSurface>>,
    /// GPU times of this helper's pass lists a reply carried to a call that
    /// hands none on, as a lone draw, dispatch, copy or mip-chain fill does,
    /// kept for the next `pass_list()` to hand on.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    gpu_times_no_list_handed_on_yet: Mutex<Vec<crate::python_node_context::PythonPassListGpuTimes>>,
    /// The pixel buffers this helper's lists answered at their submit still
    /// copy out of on the GPU, which a CPU write of one waits for.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pixel_buffer_reads_of_this_helpers_lists: Arc<PixelBufferReadsOfThisHelpersLists>,
    /// The latest value this helper's runs signal on the completion timeline
    /// of each tensor they bind that is not a frame of a node output pool,
    /// keyed by its surface id; a pooled tensor's value rides its frame's
    /// descriptor instead.
    #[cfg(target_os = "linux")]
    latest_run_completion_of_each_tensor_outside_a_pool:
        Mutex<std::collections::HashMap<String, u64>>,
    /// The iceoryx2 node this helper's data plane opened, which its frame
    /// program channel opens on.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    iceoryx2_node_of_this_helper: std::sync::OnceLock<streamlib::sdk::iceoryx2::Iceoryx2Node>,
    /// The frame program this node keeps under each name, kept as long as
    /// the helper process, which hosts this one node (`helper:{node_id}`).
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    frame_programs_of_this_node: Mutex<
        std::collections::HashMap<String, Py<crate::python_node_context::PythonFrameProgram>>,
    >,
    /// The channel every delta of this helper's retained frame programs
    /// travels, once the first declaration's reply named it.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    frame_program_channel: Mutex<
        Option<Arc<crate::helper_process_frame_program_channel::HelperProcessFrameProgramChannel>>,
    >,
    /// The bound a test sets in place of the one a frame read waits for its
    /// producer's write, to see the read refused while the write is undone.
    #[cfg(all(test, target_os = "linux"))]
    longest_a_read_waits_for_its_producers_write_a_test_set: Mutex<Option<std::time::Duration>>,
}

impl HelperProcessGpuExchangeClient {
    /// `surface_share_channel_name` is the socket path on Linux and the
    /// Mach service name on macOS, and `vulkan_device_uuid_the_runtime_named_at_spawn`
    /// the runtime's device — what the parent put in the helper's environment.
    pub(crate) fn new(
        escalate_request_to_parent: Py<PyAny>,
        release_to_parent_without_waiting: Py<PyAny>,
        surface_share_channel_name: impl Into<std::ffi::OsString>,
        vulkan_device_uuid_the_runtime_named_at_spawn: streamlib_consumer_rhi::Result<[u8; 16]>,
        foreign_surface_registration_runtime_id: String,
    ) -> Self {
        let surface_share_channel_name: std::ffi::OsString = surface_share_channel_name.into();
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        let _ = (
            surface_share_channel_name,
            vulkan_device_uuid_the_runtime_named_at_spawn,
        );
        Self {
            escalate_request_to_parent,
            release_to_parent_without_waiting,
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            surface_share_connection: surface_share_connection_over_the_channel_named(
                surface_share_channel_name,
            ),
            foreign_surface_registration_runtime_id,
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            gpu_pool_claim_tables: GpuPoolClaimTablesOfThisImporter::default(),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            vulkan_device_uuid_the_runtime_named_at_spawn,
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            consumer_vulkan_device: Mutex::new(None),
            #[cfg(target_os = "linux")]
            device_exports_by_surface: Mutex::new(std::collections::HashMap::new()),
            #[cfg(target_os = "linux")]
            cpu_readback_exports_by_pool_slot: Mutex::new(std::collections::HashMap::new()),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            write_back_answers_by_pool_slot: Mutex::new(std::collections::HashMap::new()),
            #[cfg(target_os = "linux")]
            pool_slots_holding_a_staged_edit: Arc::default(),
            foreign_adoptions_and_whether_a_conversion_named_them: Mutex::new(
                std::collections::HashMap::new(),
            ),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            geometry_buffer_staging: Mutex::new(None),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            gpu_times_no_list_handed_on_yet: Mutex::new(Vec::new()),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            pixel_buffer_reads_of_this_helpers_lists: Arc::default(),
            #[cfg(target_os = "linux")]
            latest_run_completion_of_each_tensor_outside_a_pool: Mutex::new(
                std::collections::HashMap::new(),
            ),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            iceoryx2_node_of_this_helper: std::sync::OnceLock::new(),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            frame_programs_of_this_node: Mutex::default(),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            frame_program_channel: Mutex::new(None),
            #[cfg(all(test, target_os = "linux"))]
            longest_a_read_waits_for_its_producers_write_a_test_set: Mutex::new(None),
        }
    }
}

#[cfg(target_os = "linux")]
impl HelperProcessGpuExchangeClient {
    /// The longest a frame read waits for its producer's write:
    /// [`streamlib_consumer_rhi::LONGEST_A_READ_WAITS_FOR_ITS_PRODUCERS_WRITE`],
    /// or the bound a test set.
    pub(crate) fn longest_a_read_waits_for_its_producers_write(&self) -> std::time::Duration {
        #[cfg(test)]
        if let Some(longest_wait) = *self
            .longest_a_read_waits_for_its_producers_write_a_test_set
            .lock()
        {
            return longest_wait;
        }
        streamlib_consumer_rhi::LONGEST_A_READ_WAITS_FOR_ITS_PRODUCERS_WRITE
    }

    /// Have every later frame read wait at most `longest_wait` for its
    /// producer's write, or the bound it waits by default again for `None`.
    #[cfg(test)]
    pub(crate) fn read_waits_for_its_producers_write_at_most(
        &self,
        longest_wait: Option<std::time::Duration>,
    ) {
        *self
            .longest_a_read_waits_for_its_producers_write_a_test_set
            .lock() = longest_wait;
    }

    /// The pool slots whose staging holds an edit a handle has not
    /// published yet.
    pub(crate) fn pool_slots_holding_a_staged_edit(
        &self,
    ) -> &Arc<crate::python_gpu_surface_pixel_exchange::PoolSlotsHoldingAStagedEdit> {
        &self.pool_slots_holding_a_staged_edit
    }
}

/// The lease against a real surface-share service.
///
/// The RAII floor of the lifetime contract: a checkout claims the frame, and
/// the debt's drop releases it. Provable without a GPU — the wheel's device
/// tests are `requires_gpu` and CI declares no GPU runner, so the lease's
/// balance has to hold here or it is not protected anywhere.
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod surface_check_out_lease_debt_tests;

/// A run's reply stamped on the pooled frame a helper writes: the layout and
/// the completion value it names.
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod pooled_gpu_frame_claims_tests;

/// Python threads asking for a helper's frame program channel at once.
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod frame_program_round_trips_tests;
