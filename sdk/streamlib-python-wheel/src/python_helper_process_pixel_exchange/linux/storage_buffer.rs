// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A tensor storage buffer as a helper process holds it: engine-owned
//! DEVICE_LOCAL memory of a declared shape and dtype, imported into CUDA as
//! linear memory the first time it is exported — no staging, no refill, no
//! copy-back — with the completion timeline the engine's batches binding it
//! signal, where it carries one.

use std::os::fd::OwnedFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use parking_lot::Mutex;
use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;
use streamlib::sdk::rhi::TensorStorageBufferLayout;
use streamlib_consumer_rhi::ConsumerVulkanTimelineSemaphore;

use super::super::storage_buffer::tensor_layout_of_a_check_out;
use super::super::tensor_steps_taken::{THE_TENSORS_WRITES_ORDERED, note_a_step_taken};
use super::super::{
    HelperProcessGpuExchangeClient, HelperSurfaceHeldAgainstProducerReuse,
    HelperSurfaceReleaseDebt, TensorRewrite,
};
use super::export_staging::device_tensor_refused_on_a_software_device;
use super::parse_device_uuid;
use super::texture::import_timeline_edge_of_a_check_out;
use crate::python_attached_from_any_thread::detached_from_any_thread;
use crate::python_cuda_pixel_exchange::{
    CudaImportedSurface, import_opaque_fd_into_cuda, synchronize_every_stream_on_the_import_device,
};

/// One tensor storage buffer pool slot as this helper imported it: the
/// OPAQUE_FD the slot was delivered and, once an export asked, CUDA's import
/// of it — shared by every frame over the slot.
pub(crate) struct HelperStorageBufferPoolSlotImport {
    tensor_layout: TensorStorageBufferLayout,
    /// The tensor's `produce_done` timeline, which every batch of the engine
    /// binding it signals once done; `None` where the engine's device exports
    /// no timeline, and each batch writing the tensor completes before its
    /// reply instead.
    produce_done_timeline: Option<ConsumerVulkanTimelineSemaphore>,
    exporting_device_uuid: [u8; 16],
    cuda_import: OnceLock<Arc<CudaImportedSurface>>,
    /// The OPAQUE_FD the checkout delivered, kept until CUDA adopts a dup of
    /// it, so a failed import can be retried.
    opaque_memory_fd_until_cuda_imports_it: Mutex<Option<OwnedFd>>,
}

/// A checked-out tensor storage buffer. Fields drop in declaration order, so
/// CUDA lets go of the memory before the checkout lease frees the slot.
pub(crate) struct HelperCheckedOutStorageBuffer {
    pub(crate) surface_id: String,
    pub(crate) tensor_layout: TensorStorageBufferLayout,
    /// Whether this process may write the tensor: the acquirer may, a
    /// resolver may not.
    pub(crate) writable: bool,
    /// Whether a writable capsule over this tensor went out, whose CUDA writes
    /// every settle, every kernel bound to the tensor and every share let go
    /// of must order. Cleared only once its writes are ordered and no capsule
    /// is left to take another.
    a_writable_capsule_went_out: AtomicBool,
    storage_buffer_pool_slot_import: Arc<HelperStorageBufferPoolSlotImport>,
    /// Present only on an acquired one-off — a pooled tensor belongs to its
    /// pool, and a resolved one to its acquirer.
    pub(crate) release_to_parent: Option<HelperSurfaceReleaseDebt>,
    #[expect(
        dead_code,
        reason = "settled by its own Drop; nothing reads it, and that is the point"
    )]
    held_against_producer_reuse: HelperSurfaceHeldAgainstProducerReuse,
    pub(crate) exchange_client: Arc<HelperProcessGpuExchangeClient>,
}

#[cfg(test)]
impl HelperCheckedOutStorageBuffer {
    /// The slot's shared import this frame reads through.
    pub(crate) fn storage_buffer_pool_slot_import(
        &self,
    ) -> &Arc<HelperStorageBufferPoolSlotImport> {
        &self.storage_buffer_pool_slot_import
    }
}

impl HelperCheckedOutStorageBuffer {
    /// Note that a writable capsule over this tensor goes out.
    pub(crate) fn note_a_writable_capsule_goes_out(&self) {
        self.a_writable_capsule_went_out
            .store(true, Ordering::SeqCst);
    }

    /// Whether a writable capsule over this tensor went out, so writes the
    /// engine knows nothing of may be on the device.
    pub(crate) fn a_writable_capsule_went_out(&self) -> bool {
        self.a_writable_capsule_went_out.load(Ordering::SeqCst)
    }

    /// Note that every write taken through a writable capsule over this
    /// tensor is ordered and no capsule is left to take another, so its last
    /// share has none to order.
    pub(crate) fn note_every_capsule_gone_and_its_writes_ordered(&self) {
        self.a_writable_capsule_went_out
            .store(false, Ordering::SeqCst);
    }

    /// Order the writes a writable capsule may have left on the device, as a
    /// share of the tensor is let go of; nothing where none went out. It can
    /// run in a garbage collector's finalizer or a capsule's deleter, on any
    /// thread, so it asks the parent nothing, waits on the device detached
    /// from the interpreter, so no other Python thread waits with it, and
    /// logs a failure rather than raising it.
    pub(crate) fn order_the_writes_as_a_share_is_let_go_of(&self) {
        if !self.a_writable_capsule_went_out() {
            return;
        }
        if let Err(not_ordered) = detached_from_any_thread(|| self.order_the_device_writes()) {
            tracing::warn!(
                surface_id = %self.surface_id,
                %not_ordered,
                "a let-go tensor's device writes were not ordered"
            );
        }
    }

    /// CUDA's linear-memory import of this tensor, made on first ask. CUDA
    /// maps the tensor's exact byte size, never the allocation's rounded one.
    /// Refused by the import device's name on a software device.
    pub(crate) fn cuda_import(&self) -> Result<Arc<CudaImportedSurface>, String> {
        let imported_slot = &self.storage_buffer_pool_slot_import;
        if let Some(imported) = imported_slot.cuda_import.get() {
            return Ok(Arc::clone(imported));
        }
        let software_device_name = self
            .exchange_client
            .software_import_device_name()
            .map_err(|import_device_failure| import_device_failure.to_string())?;
        if let Some(software_device_name) = software_device_name {
            return Err(device_tensor_refused_on_a_software_device(
                &self.surface_id,
                &software_device_name,
            ));
        }
        let mut opaque_memory_fd = imported_slot.opaque_memory_fd_until_cuda_imports_it.lock();
        if let Some(imported) = imported_slot.cuda_import.get() {
            return Ok(Arc::clone(imported));
        }
        let fd_for_cuda = opaque_memory_fd
            .as_ref()
            .ok_or_else(|| {
                format!(
                    "tensor surface {:?} holds no memory fd to import into CUDA",
                    self.surface_id
                )
            })?
            .try_clone()
            .map_err(|duplicate_failure| {
                format!("could not duplicate tensor surface's memory fd: {duplicate_failure}")
            })?;
        let imported = Arc::new(import_opaque_fd_into_cuda(
            fd_for_cuda,
            imported_slot.tensor_layout.byte_size(),
            imported_slot.exporting_device_uuid,
        )?);
        *opaque_memory_fd = None;
        Ok(Arc::clone(
            imported_slot.cuda_import.get_or_init(|| imported),
        ))
    }

    /// Order every write a CUDA kernel took to this tensor on the device,
    /// where CUDA imported it: the device-wide synchronize. A tensor CUDA
    /// never imported has nothing to order.
    pub(crate) fn order_the_device_writes(&self) -> Result<(), String> {
        let Some(cuda_import) = self.cuda_import_already_made() else {
            return Ok(());
        };
        synchronize_every_stream_on_the_import_device(&cuda_import)?;
        note_a_step_taken(&self.surface_id, THE_TENSORS_WRITES_ORDERED);
        Ok(())
    }

    /// Wait, at most as long as a read waits for its producer's write, until
    /// the tensor's `produce_done` timeline reaches `value`, which the engine
    /// named as the value its batches binding the tensor signal; at once for
    /// 0. Refused by name past the wait, and for a value named on a tensor
    /// imported with no timeline.
    pub(crate) fn wait_for_the_engines_batches_binding_it(&self, value: u64) -> Result<(), String> {
        streamlib_consumer_rhi::wait_for_the_producers_write_at_most(
            self.storage_buffer_pool_slot_import
                .produce_done_timeline
                .as_ref(),
            value,
            self.exchange_client
                .longest_a_read_waits_for_its_producers_write(),
        )
        .map_err(|unwaited| format!("tensor {:?}: {unwaited}", self.surface_id))
    }

    /// Wait, detached from the interpreter, for the value the latest run of
    /// this helper binding the tensor signals on its `produce_done`
    /// timeline, as the descriptor of the pooled frame it reads records it;
    /// at once for a tensor no run of this helper named, or one of no node
    /// output pool. Refused by name past the wait.
    pub(crate) fn wait_for_this_helpers_runs_binding_it(&self, python: Python<'_>) -> PyResult<()> {
        let value_to_wait_for = self
            .exchange_client
            .descriptor_of_the_pooled_gpu_frame_named(&self.surface_id)
            .map_or(0, |descriptor| descriptor.timeline_value);
        python
            .detach(|| self.wait_for_the_engines_batches_binding_it(value_to_wait_for))
            .map_err(crate::python_node_context::gpu_operation_error)
    }

    /// CUDA's import, if an export has already made it.
    pub(crate) fn cuda_import_already_made(&self) -> Option<Arc<CudaImportedSurface>> {
        self.storage_buffer_pool_slot_import
            .cuda_import
            .get()
            .cloned()
    }

    /// Order `rewrite` of this tensor with the engine, as
    /// [`HelperProcessGpuExchangeClient::order_a_tensor_rewrite`] orders it,
    /// and, as it begins, wait detached from the interpreter for the value
    /// the engine names on the tensor's `produce_done` timeline, so the
    /// writes it lets through land after every batch of the engine binding
    /// the tensor. A wait that fails ends the rewrite again before it raises.
    /// Only a handle handing out a writable view of the tensor orders one.
    pub(crate) fn order_a_rewrite(
        &self,
        python: Python<'_>,
        rewrite: TensorRewrite,
    ) -> PyResult<()> {
        let Some(value_to_wait_for) =
            self.exchange_client
                .order_a_tensor_rewrite(python, &self.surface_id, rewrite)?
        else {
            return Ok(());
        };
        let waited =
            python.detach(|| self.wait_for_the_engines_batches_binding_it(value_to_wait_for));
        if let Err(unwaited) = waited {
            if let Err(not_ended) = self.exchange_client.order_a_tensor_rewrite(
                python,
                &self.surface_id,
                TensorRewrite::Ends,
            ) {
                tracing::warn!(
                    surface_id = %self.surface_id,
                    %not_ended,
                    "a rewrite whose wait failed was not ended"
                );
            }
            return Err(crate::python_node_context::gpu_operation_error(unwaited));
        }
        Ok(())
    }
}

impl Drop for HelperCheckedOutStorageBuffer {
    /// The last share of a tensor, past its handle and every capsule over it,
    /// orders the writes a writable capsule left on the device before the
    /// tensor's release and its claim are paid, which run after this as its
    /// fields drop.
    fn drop(&mut self) {
        self.order_the_writes_as_a_share_is_let_go_of();
    }
}

impl HelperProcessGpuExchangeClient {
    /// The storage-buffer arm of a checkout: parse the declared tensor layout,
    /// keep the one OPAQUE_FD for CUDA's import, and import the tensor's
    /// `produce_done` timeline where the checkout carries one.
    pub(super) fn import_checked_out_storage_buffer(
        &self,
        surface_id: &str,
        response: &serde_json::Value,
        plane_fds: Vec<OwnedFd>,
        produce_done_fd: Option<OwnedFd>,
    ) -> PyResult<HelperStorageBufferPoolSlotImport> {
        let tensor_layout = tensor_layout_of_a_check_out(surface_id, response)?;
        let handle_type = response
            .get("handle_type")
            .and_then(|value| value.as_str())
            .unwrap_or("dma_buf");
        if handle_type != "opaque_fd" {
            return Err(PyRuntimeError::new_err(format!(
                "tensor surface {surface_id:?} is registered as {handle_type:?}; CUDA imports a \
                 tensor's memory only as an opaque_fd"
            )));
        }
        let [opaque_memory_fd]: [OwnedFd; 1] = plane_fds.try_into().map_err(|fds: Vec<_>| {
            PyRuntimeError::new_err(format!(
                "tensor surface {surface_id:?} arrived with {} fds; its memory travels as \
                 exactly one",
                fds.len()
            ))
        })?;
        let registered_byte_size = response
            .get("plane_sizes")
            .and_then(|sizes| sizes.get(0))
            .and_then(|size| size.as_u64());
        if registered_byte_size != Some(tensor_layout.byte_size()) {
            return Err(PyRuntimeError::new_err(format!(
                "tensor surface {surface_id:?} registered {registered_byte_size:?} bytes, but \
                 its shape and dtype span {}",
                tensor_layout.byte_size()
            )));
        }
        let exporting_device_uuid = parse_device_uuid(
            response
                .get("exporting_device_uuid")
                .and_then(|value| value.as_str())
                .ok_or_else(|| {
                    PyRuntimeError::new_err(format!(
                        "tensor surface {surface_id:?} carries no exporting device UUID; CUDA \
                         must import onto the GPU that owns the memory"
                    ))
                })?,
        )?;
        let produce_done_timeline = match produce_done_fd {
            Some(produce_done_fd) => import_timeline_edge_of_a_check_out(
                &self.consumer_vulkan_device()?,
                surface_id,
                "produce_done",
                Some(produce_done_fd),
            )?,
            None => None,
        };
        Ok(HelperStorageBufferPoolSlotImport {
            tensor_layout,
            produce_done_timeline,
            exporting_device_uuid,
            cuda_import: OnceLock::new(),
            opaque_memory_fd_until_cuda_imports_it: Mutex::new(Some(opaque_memory_fd)),
        })
    }

    /// One frame over a tensor storage buffer pool slot's import, read-only
    /// until the acquire path claims it, once the slot's `produce_done`
    /// timeline has reached `produce_done_value`, as
    /// [`HelperCheckedOutStorageBuffer::wait_for_the_engines_batches_binding_it`]
    /// waits: the GPU has finished the batches the frame's descriptor names.
    /// A frame reached through a checkout rather than its descriptor passes
    /// 0: the engine's answer to the checkout waited for every batch binding
    /// the tensor submitted before it.
    pub(super) fn storage_buffer_checked_out_over_a_pool_slot_import(
        self: &Arc<Self>,
        surface_id: &str,
        produce_done_value: u64,
        storage_buffer_pool_slot_import: Arc<HelperStorageBufferPoolSlotImport>,
        held_against_producer_reuse: HelperSurfaceHeldAgainstProducerReuse,
    ) -> PyResult<HelperCheckedOutStorageBuffer> {
        let checked_out = HelperCheckedOutStorageBuffer {
            surface_id: surface_id.to_string(),
            tensor_layout: storage_buffer_pool_slot_import.tensor_layout.clone(),
            writable: false,
            a_writable_capsule_went_out: AtomicBool::new(false),
            storage_buffer_pool_slot_import,
            release_to_parent: None,
            held_against_producer_reuse,
            exchange_client: Arc::clone(self),
        };
        checked_out
            .wait_for_the_engines_batches_binding_it(produce_done_value)
            .map_err(PyRuntimeError::new_err)?;
        Ok(checked_out)
    }
}
