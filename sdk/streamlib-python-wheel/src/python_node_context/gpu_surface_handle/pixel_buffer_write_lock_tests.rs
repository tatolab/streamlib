// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A write lock on a pixel buffer this helper acquired, or on another handle
//! resolving its surface id, waits for the GPU's reads of it a list of this
//! helper left running: `lock(read_only=False)` asks the parent to wait for
//! them, and a read-only lock asks nothing. The
//! pixel buffer is the engine's own, checked in with a surface-share service;
//! a fake parent answers the acquire, the list and the wait.

use pyo3::types::{PyDict, PyModule};
use streamlib::sdk::context::SurfaceStore;
use streamlib::sdk::engine::host_rhi::{HostVulkanBuffer, HostVulkanDevice};
use streamlib::sdk::rhi::{PixelBuffer, PixelFormat};

use super::*;
use crate::python_helper_process_pixel_exchange::{
    HelperProcessGpuExchangeClient, copy_pass_wire_entry,
};
use crate::python_surface_share_service_for_tests::SurfaceShareUnderTest;

const SIDE: u32 = 16;
const TEXTURE: &str = "texture-copied-into";

/// Stands in for the parent's escalate channel: answers an acquire with the
/// pixel buffer `pixel_buffer_surface_id` names, a list with a reply naming
/// that pixel buffer read after it, and a wait for its reads; records every
/// op it is asked.
const SCRIPTED_PARENT_SOURCE: &std::ffi::CStr = c"
class ScriptedParent:
    def __init__(self, pixel_buffer_surface_id):
        self.pixel_buffer_surface_id = pixel_buffer_surface_id
        self.asked = []

    def __call__(self, op, timeout_seconds=None):
        self.asked.append(op['op'])
        if op['op'] == 'acquire_pixel_buffer':
            return {'handle_id': self.pixel_buffer_surface_id}
        if op['op'] == 'declare_frame_program':
            return {
                'batch_number': 7,
                'pixel_buffers_read_after_the_reply': [self.pixel_buffer_surface_id],
                'gpu_times_of_completed_batches': [],
            }
        if op['op'] == 'wait_for_the_gpu_reads_of_a_pixel_buffer':
            return {'handle_id': op['surface_id']}
        raise RuntimeError('the scripted parent was asked ' + op['op'])
";

/// A pixel buffer of the engine's checked in with a surface-share service,
/// and a helper whose fake parent hands it out on an acquire.
pub(super) struct APixelBufferThisHelperAcquires {
    pub(super) host_device: std::sync::Arc<HostVulkanDevice>,
    pub(super) share: SurfaceShareUnderTest,
    parent: Py<PyAny>,
    _engine_pixel_buffer: PixelBuffer,
    _engine_surface_store: SurfaceStore,
}

impl APixelBufferThisHelperAcquires {
    /// `None` where this machine has no Vulkan device exporting an OPAQUE_FD
    /// buffer.
    pub(super) fn checked_in() -> Option<Self> {
        let host_device = HostVulkanDevice::new()
            .inspect_err(|unavailable| {
                tracing::warn!("skipping: no host Vulkan device ({unavailable})")
            })
            .ok()?;
        let exported = HostVulkanBuffer::new_opaque_fd_export(
            &host_device,
            u64::from(SIDE) * u64::from(SIDE) * 4,
        )
        .inspect_err(|unavailable| {
            tracing::warn!("skipping: no OPAQUE_FD buffer export on this device ({unavailable})")
        })
        .ok()?;
        let engine_pixel_buffer = PixelBuffer::from_host_vulkan_buffer(
            std::sync::Arc::new(exported),
            SIDE,
            SIDE,
            4,
            PixelFormat::Bgra32,
        );
        let share = SurfaceShareUnderTest::start("pixel-buffer-write-lock");
        let engine_surface_store = SurfaceStore::new(
            share.socket_path.to_string_lossy().into_owned(),
            "engine:pixel-buffer-write-lock-under-test".to_string(),
        );
        engine_surface_store
            .connect()
            .expect("the engine's store connects");
        let surface_id = engine_surface_store
            .check_in(&engine_pixel_buffer)
            .expect("the engine checks the pixel buffer in");
        Python::initialize();
        let parent = Python::attach(|python| {
            PyModule::from_code(
                python,
                SCRIPTED_PARENT_SOURCE,
                c"scripted_parent.py",
                c"scripted_parent",
            )
            .expect("the fake parent's source compiles")
            .getattr("ScriptedParent")
            .expect("the module defines it")
            .call1((surface_id,))
            .expect("the fake parent constructs")
            .unbind()
        });
        Some(Self {
            host_device,
            share,
            parent,
            _engine_pixel_buffer: engine_pixel_buffer,
            _engine_surface_store: engine_surface_store,
        })
    }

    /// Each op the fake parent was asked, in order.
    fn ops_asked(&self, python: Python<'_>) -> Vec<String> {
        self.parent
            .bind(python)
            .getattr("asked")
            .expect("the fake parent records what it was asked")
            .extract()
            .expect("each record is an op's name")
    }

    /// A helper whose fake parent hands the pixel buffer out on an acquire.
    pub(super) fn helper(&self) -> Arc<HelperProcessGpuExchangeClient> {
        Python::attach(|python| {
            self.share.exchange_client_labeled_importing_on_answered_by(
                "pixel-buffer-write-lock",
                Ok(self.host_device.physical_device_uuid()),
                self.parent.clone_ref(python),
            )
        })
    }

    /// Acquire the pixel buffer, send a list copying out of it, and lock it
    /// as `read_only` says, through the handle the acquire answered or, where
    /// `through_a_resolved_alias` says so, through another one resolving its
    /// surface id; answers every op the parent was asked after the list.
    fn asked_by_a_lock_after_a_copy_out(
        &self,
        read_only: bool,
        through_a_resolved_alias: bool,
    ) -> Vec<String> {
        let exchange_client = self.helper();
        Python::attach(|python| {
            let acquired = exchange_client
                .acquire_pixel_buffer(python, SIDE, SIDE, "bgra32")
                .expect("the pixel buffer acquires and imports");
            let pixel_buffer_surface_id: String = self
                .parent
                .bind(python)
                .getattr("pixel_buffer_surface_id")
                .and_then(|surface_id| surface_id.extract())
                .expect("the fake parent names the pixel buffer");
            let copy = copy_pass_wire_entry(python, &pixel_buffer_surface_id, TEXTURE, None)
                .expect("a copy's wire entry");
            exchange_client
                .run_one_pass(python, &copy)
                .expect("the parent answers the list");
            let asked_before_the_lock = self.ops_asked(python).len();

            let acquired = HelperCheckedOutSurface::PixelBuffer(acquired);
            let (locked, _acquired_held) = if through_a_resolved_alias {
                let resolved = exchange_client
                    .resolve_surface(python, &pixel_buffer_surface_id)
                    .expect("the pixel buffer resolves by its surface id");
                (resolved, Some(acquired))
            } else {
                (acquired, None)
            };
            let handle = Bound::new(
                python,
                PythonGpuSurfaceHandle::from_helper_checked_out_surface(locked),
            )
            .expect("the handle binds");
            let lock_arguments = PyDict::new(python);
            lock_arguments
                .set_item("read_only", read_only)
                .expect("a keyword argument");
            handle
                .call_method("lock", (), Some(&lock_arguments))
                .expect("the lock is taken");
            handle.call_method0("unlock").expect("the lock is let go");
            self.ops_asked(python)[asked_before_the_lock..].to_vec()
        })
    }
}

/// A write lock on a pixel buffer a list of this helper copied out of, whose
/// reply names it read after the reply, asks the parent to wait for those
/// reads before the lock is taken.
///
/// Mental-revert: take the write lock without the wait, and the parent is
/// asked nothing.
#[test]
fn a_write_lock_on_a_pixel_buffer_a_list_still_reads_waits_for_the_reads() {
    let Some(pixel_buffer) = APixelBufferThisHelperAcquires::checked_in() else {
        return;
    };
    assert_eq!(
        pixel_buffer.asked_by_a_lock_after_a_copy_out(false, false),
        vec!["wait_for_the_gpu_reads_of_a_pixel_buffer".to_string()],
    );
}

/// A write lock through another handle resolving the same pixel buffer's
/// surface id waits for the same reads: it writes the same pages.
///
/// Mental-revert: resolve the pixel buffer with nothing to wait through, and
/// the parent is asked nothing.
#[test]
fn a_write_lock_through_a_resolved_alias_of_a_pixel_buffer_a_list_still_reads_waits_for_the_reads()
{
    let Some(pixel_buffer) = APixelBufferThisHelperAcquires::checked_in() else {
        return;
    };
    assert_eq!(
        pixel_buffer.asked_by_a_lock_after_a_copy_out(false, true),
        vec!["wait_for_the_gpu_reads_of_a_pixel_buffer".to_string()],
    );
}

/// A read-only lock on the same pixel buffer asks the parent nothing.
#[test]
fn a_read_only_lock_on_a_pixel_buffer_a_list_still_reads_asks_nothing() {
    let Some(pixel_buffer) = APixelBufferThisHelperAcquires::checked_in() else {
        return;
    };
    assert!(
        pixel_buffer
            .asked_by_a_lock_after_a_copy_out(true, false)
            .is_empty()
    );
}
