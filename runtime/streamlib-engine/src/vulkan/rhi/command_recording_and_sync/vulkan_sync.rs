// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Vulkan synchronization primitives.

use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;

use streamlib_consumer_rhi::opaque_handle::{
    OPAQUE_HANDLE_SEMAPHORE_EXTENSION, OPAQUE_SEMAPHORE_HANDLE_TYPE,
    OpaqueHandleKeptBetweenExports, OwnedOpaqueHandle, export_an_opaque_handle_to_a_semaphore,
    import_an_opaque_handle_into_a_semaphore,
};

use crate::core::{Error, Result};
use crate::vulkan::rhi::device::device_loss::with_a_loss_noted;
use crate::vulkan::rhi::device::host_waits_on_gpu_work::HostWaitsOnGpuWorkTimed;

/// Vulkan **timeline** semaphore wrapper.
///
/// Timeline semaphores carry a monotonically-increasing 64-bit counter.
/// Submitters wait on a value and signal a higher value; the wait
/// completes when the counter has reached or surpassed the requested
/// value. This is the synchronization primitive used by surface
/// adapters: each per-surface acquire/release pair advances the counter.
///
/// Created with `VkSemaphoreTypeCreateInfo` chained into the standard
/// `VkSemaphoreCreateInfo`. Optionally created with
/// `VkExportSemaphoreCreateInfo` so [`Self::export_opaque_handle`] can hand an
/// opaque handle to a subprocess, which imports it via
/// [`Self::from_imported_opaque_handle`] into its own `VkDevice`. The two
/// processes then signal/wait the same timeline.
///
/// Host-internal. The public exportable-timeline surface is the
/// `#[repr(C)]` `HostTimelineSemaphore` handle, minted by the FullAccess
/// `create_exportable_timeline_semaphore` slot which builds one of these
/// via [`Self::new_exportable`]. That host-side backing is why the
/// `new` / `new_exportable` / `create` constructor bodies must stay free
/// of any `host_inner()` guard.
pub struct HostVulkanTimelineSemaphore {
    device: vulkanalia::Device,
    semaphore: vk::Semaphore,
    /// Whether the caller asked for cross-process export via
    /// [`Self::new_exportable`].
    ///
    /// What was asked for, not what the object can do: where the platform or
    /// driver has no export mechanism the request is honored without the
    /// export declaration, and the export methods refuse.
    cross_process_export_was_requested: bool,
    opaque_handle_kept_between_exports: OpaqueHandleKeptBetweenExports,
    /// Whether `VkExportMetalObjectCreateInfoEXT{METAL_SHARED_EVENT}` was
    /// chained at creation, so MoltenVK hands the backing `MTLSharedEvent`
    /// to [`Self::export_metal_shared_event_mach_send_right`].
    #[cfg(target_os = "macos")]
    metal_shared_event_export_was_declared: bool,
}

/// Whether `device` enabled the extension that exports a semaphore as an opaque handle. Declaring the export without the
/// extension makes `vkCreateSemaphore` refuse, and exporting is then vulkanalia's panicking stub for
/// a command the loader never resolved.
fn device_enables_the_opaque_handle_semaphore_extension(device: &vulkanalia::Device) -> bool {
    device
        .extensions()
        .contains(&OPAQUE_HANDLE_SEMAPHORE_EXTENSION.name)
}

impl HostVulkanTimelineSemaphore {
    /// Create an in-process timeline semaphore (no export).
    ///
    /// Pair with [`Self::wait`] / [`Self::signal_host`] for
    /// single-process work, or pass the raw [`Self::semaphore`] handle
    /// to a `vkQueueSubmit2` `signal_semaphore_infos` slot for
    /// GPU-side advance — the
    /// [`RhiCommandRecorder`](crate::vulkan::rhi::RhiCommandRecorder) `submit_signaling_timeline`
    /// path is the canonical entry point.
    /// Use [`Self::new_exportable`] when the timeline must be shared
    /// with a subprocess.
    pub fn new(device: &vulkanalia::Device, initial_value: u64) -> Result<Self> {
        Self::create(device, initial_value, false)
    }

    /// Create an exportable timeline semaphore.
    ///
    /// On Linux and Windows each [`Self::export_opaque_handle`] call answers
    /// a handle of its own, which the caller owns. On macOS the backing
    /// `MTLSharedEvent` is declared exportable, and
    /// [`Self::export_metal_shared_event_mach_send_right`] mints a Mach send
    /// right to it.
    pub fn new_exportable(device: &vulkanalia::Device, initial_value: u64) -> Result<Self> {
        Self::create(device, initial_value, true)
    }

    fn create(
        device: &vulkanalia::Device,
        initial_value: u64,
        cross_process_export_was_requested: bool,
    ) -> Result<Self> {
        let mut type_info = vk::SemaphoreTypeCreateInfo::builder()
            .semaphore_type(vk::SemaphoreType::TIMELINE)
            .initial_value(initial_value)
            .build();
        let mut export_info = vk::ExportSemaphoreCreateInfo::builder()
            .handle_types(OPAQUE_SEMAPHORE_HANDLE_TYPE)
            .build();
        let mut metal_export_info = vk::ExportMetalObjectCreateInfoEXT::builder()
            .export_object_type(vk::ExportMetalObjectTypeFlagsEXT::METAL_SHARED_EVENT)
            .build();
        let metal_shared_event_export_is_declared = cfg!(target_os = "macos")
            && cross_process_export_was_requested
            && device
                .extensions()
                .contains(&vk::EXT_METAL_OBJECTS_EXTENSION.name);

        // Each export struct is chained ahead of `type_info` by hand: the
        // builder's pNext takes `&mut` and would borrow `type_info` for the
        // struct's life.
        let info = if cross_process_export_was_requested
            && device_enables_the_opaque_handle_semaphore_extension(device)
        {
            export_info.next = (&mut type_info as *mut _) as *mut std::ffi::c_void;
            vk::SemaphoreCreateInfo::builder()
                .push_next(&mut export_info)
                .build()
        } else if metal_shared_event_export_is_declared {
            metal_export_info.next = (&mut type_info as *mut _) as *mut std::ffi::c_void;
            vk::SemaphoreCreateInfo::builder()
                .push_next(&mut metal_export_info)
                .build()
        } else {
            vk::SemaphoreCreateInfo::builder()
                .push_next(&mut type_info)
                .build()
        };

        let semaphore = unsafe { device.create_semaphore(&info, None) }.map_err(|e| {
            Error::GpuError(format!(
                "Failed to create timeline semaphore \
                 (exportable={cross_process_export_was_requested}): {e}"
            ))
        })?;

        Ok(Self {
            device: device.clone(),
            semaphore,
            cross_process_export_was_requested,
            opaque_handle_kept_between_exports: Default::default(),
            #[cfg(target_os = "macos")]
            metal_shared_event_export_was_declared: metal_shared_event_export_is_declared,
        })
    }

    /// Import the timeline semaphore another device exported with
    /// [`Self::export_opaque_handle`], for good.
    pub fn from_imported_opaque_handle(
        device: &vulkanalia::Device,
        opaque_handle: OwnedOpaqueHandle,
    ) -> Result<Self> {
        let receiving_semaphore = Self::create(device, 0, false)?;
        // SAFETY: a timeline semaphore just made on `device`, in no submission, receives a timeline's
        // payload.
        unsafe {
            import_an_opaque_handle_into_a_semaphore(
                device,
                receiving_semaphore.semaphore,
                opaque_handle,
            )
        }
        .map_err(|e| {
            Error::GpuError(format!("the timeline's opaque handle did not import: {e}"))
        })?;
        Ok(receiving_semaphore)
    }

    /// A new opaque handle to the semaphore, for another process to import.
    pub fn export_opaque_handle(&self) -> Result<OwnedOpaqueHandle> {
        if !self.cross_process_export_was_requested {
            return Err(Error::GpuError(
                "HostVulkanTimelineSemaphore::export_opaque_handle: semaphore was not created with `new_exportable`".into(),
            ));
        }
        if !device_enables_the_opaque_handle_semaphore_extension(&self.device) {
            #[cfg(not(target_os = "macos"))]
            let where_to_go_instead = "its timelines cannot cross a process boundary";
            #[cfg(target_os = "macos")]
            let where_to_go_instead = "the Apple cross-process timeline is a Metal shared event \
                 (export_metal_shared_event_mach_send_right)";
            return Err(Error::GpuError(format!(
                "HostVulkanTimelineSemaphore::export_opaque_handle: the device did not enable {}, \
                 so {where_to_go_instead}",
                OPAQUE_HANDLE_SEMAPHORE_EXTENSION.name
            )));
        }
        // SAFETY: this device made the semaphore exportable, with the extension enabled.
        unsafe {
            export_an_opaque_handle_to_a_semaphore(
                &self.device,
                self.semaphore,
                &self.opaque_handle_kept_between_exports,
            )
        }
        .map_err(|e| Error::GpuError(format!("the timeline did not export an opaque handle: {e}")))
    }

    /// Block until the timeline counter has reached or surpassed `value`.
    ///
    /// `timeout_ns` is the per-call timeout; pass `u64::MAX` for "no
    /// timeout". Returns `Ok(())` only when the value was reached:
    /// `vkWaitSemaphores` reports a timeout as `VK_TIMEOUT` — a *positive*
    /// success code — which maps to [`Error::GpuError`] here, alongside
    /// genuine driver failures.
    pub fn wait(&self, value: u64, timeout_ns: u64) -> Result<()> {
        let semaphores = [self.semaphore];
        let values = [value];
        let info = vk::SemaphoreWaitInfo::builder()
            .flags(vk::SemaphoreWaitFlags::empty())
            .semaphores(&semaphores)
            .values(&values)
            .build();
        let outcome =
            unsafe { self.device.wait_semaphores_timed(&info, timeout_ns) }.map_err(|e| {
                Error::GpuError(format!(
                    "vkWaitSemaphores(value={value}, timeout_ns={timeout_ns}): {e}"
                ))
            })?;
        if outcome == vk::SuccessCode::TIMEOUT {
            return Err(Error::GpuError(format!(
                "vkWaitSemaphores(value={value}) timed out after {timeout_ns} ns"
            )));
        }
        Ok(())
    }

    /// Host-side signal: advance the counter to `value` from the CPU.
    /// Used when the producer has finished writing on the host side
    /// and wants to release the surface to the next consumer.
    ///
    /// Single-writer-per-edge per
    /// the single-writer-per-edge timeline rule: only
    /// one process ever signals a given timeline, so `value` is
    /// strictly greater than the current value by construction and
    /// VUID-VkSemaphoreSignalInfo-value-03258 holds without runtime
    /// clamping.
    pub fn signal_host(&self, value: u64) -> Result<()> {
        let info = vk::SemaphoreSignalInfo::builder()
            .semaphore(self.semaphore)
            .value(value)
            .build();
        with_a_loss_noted(unsafe { self.device.signal_semaphore(&info) })
            .map_err(|e| Error::GpuError(format!("vkSignalSemaphore(value={value}): {e}")))
    }

    /// Read the current timeline counter value via
    /// `vkGetSemaphoreCounterValue`; refused on a lost device, whose value
    /// proves no work was done.
    pub fn current_value(&self) -> Result<u64> {
        unsafe {
            self.device
                .semaphore_counter_value_unless_lost(self.semaphore)
        }
        .map_err(|e| Error::GpuError(format!("vkGetSemaphoreCounterValue: {e}")))
    }

    /// Raw `vk::Semaphore` handle for inclusion in queue submit infos.
    pub fn semaphore(&self) -> vk::Semaphore {
        self.semaphore
    }

    /// Whether cross-process export was requested at creation.
    pub fn is_exportable(&self) -> bool {
        self.cross_process_export_was_requested
    }

    /// A Mach send right to the `MTLSharedEvent` MoltenVK backs this timeline
    /// with — the macOS peer of [`Self::export_opaque_handle`]. The Vulkan value
    /// is the event's `signaledValue`, one to one. Errors when the export was
    /// not declared at creation (no [`Self::new_exportable`], or no
    /// `VK_EXT_metal_objects`) or MoltenVK hands back no event; the caller
    /// then orders host-side.
    #[cfg(target_os = "macos")]
    pub fn export_metal_shared_event_mach_send_right(
        &self,
    ) -> Result<streamlib_surface_client::OwnedMachSendRight> {
        use objc2_metal::MTLSharedEvent;
        use vulkanalia::vk::ExtMetalObjectsExtensionDeviceCommands;

        if !self.metal_shared_event_export_was_declared {
            return Err(Error::GpuError(
                "HostVulkanTimelineSemaphore: no Metal shared-event export was declared at \
                 creation (not new_exportable, or the device lacks VK_EXT_metal_objects)"
                    .into(),
            ));
        }
        let mut shared_event_info = vk::ExportMetalSharedEventInfoEXT::builder()
            .semaphore(self.semaphore)
            .build();
        let mut objects_info = vk::ExportMetalObjectsInfoEXT::builder().build();
        objects_info.next = (&mut shared_event_info as *mut _) as *const std::ffi::c_void;
        // SAFETY: the extension is enabled (checked at creation) and the chain
        // names this semaphore; MoltenVK writes the event pointer back.
        unsafe { self.device.export_metal_objects_ext(&mut objects_info) };

        let shared_event_pointer = shared_event_info.mtl_shared_event
            as *mut objc2::runtime::ProtocolObject<dyn MTLSharedEvent>;
        // SAFETY: MoltenVK returns the semaphore's own `MTLSharedEvent`,
        // alive for the semaphore's lifetime and not retained for the caller.
        let shared_event = unsafe { shared_event_pointer.as_ref() }.ok_or_else(|| {
            Error::GpuError(
                "vkExportMetalObjectsEXT returned no MTLSharedEvent for the timeline".into(),
            )
        })?;
        streamlib_surface_client::mach_send_right_of_metal_shared_event_handle(
            &shared_event.newSharedEventHandle(),
        )
        .map_err(|e| {
            Error::GpuError(format!(
                "the timeline's MTLSharedEvent did not yield a Mach send right: {e}"
            ))
        })
    }
}

impl Drop for HostVulkanTimelineSemaphore {
    fn drop(&mut self) {
        unsafe { self.device.destroy_semaphore(self.semaphore, None) };
    }
}

unsafe impl Send for HostVulkanTimelineSemaphore {}
unsafe impl Sync for HostVulkanTimelineSemaphore {}

impl crate::vulkan::rhi::VulkanTimelineSemaphoreLike for HostVulkanTimelineSemaphore {
    fn wait(&self, value: u64, timeout_ns: u64) -> streamlib_consumer_rhi::Result<()> {
        HostVulkanTimelineSemaphore::wait(self, value, timeout_ns)
            .map_err(|e| streamlib_consumer_rhi::ConsumerRhiError::Gpu(e.to_string()))
    }
    fn signal_host(&self, value: u64) -> streamlib_consumer_rhi::Result<()> {
        HostVulkanTimelineSemaphore::signal_host(self, value)
            .map_err(|e| streamlib_consumer_rhi::ConsumerRhiError::Gpu(e.to_string()))
    }
    fn current_value(&self) -> streamlib_consumer_rhi::Result<u64> {
        HostVulkanTimelineSemaphore::current_value(self)
            .map_err(|e| streamlib_consumer_rhi::ConsumerRhiError::Gpu(e.to_string()))
    }
    fn semaphore(&self) -> vulkanalia::vk::Semaphore {
        HostVulkanTimelineSemaphore::semaphore(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vulkan::rhi::HostVulkanDevice;

    /// `vkWaitSemaphores` reports timeout as `VK_TIMEOUT` — a *positive*
    /// success code — so a wrapper that only checks `Err` silently converts
    /// a timed-out wait into `Ok`. Mental-revert: with the `SuccessCode::
    /// TIMEOUT` mapping removed from [`HostVulkanTimelineSemaphore::wait`],
    /// this test fails at the `expect_err`.
    #[cfg_attr(
        not(feature = "hardware-tests"),
        ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
    )]
    #[test]
    fn timeline_semaphore_bounded_wait_reports_timeout_as_error() {
        let device = match HostVulkanDevice::new() {
            Ok(d) => d,
            Err(_) => {
                println!("Skipping test - Vulkan not available");
                return;
            }
        };
        let sem = HostVulkanTimelineSemaphore::new(device.device(), 0)
            .expect("create timeline semaphore");
        let timeout_error = sem
            .wait(1, 1_000_000)
            .expect_err("a 1 ms wait on a never-signaled value must be an error, not Ok");
        assert!(
            format!("{timeout_error}").contains("timed out"),
            "error names the timeout: {timeout_error}"
        );
    }

    #[cfg_attr(
        not(feature = "hardware-tests"),
        ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
    )]
    #[test]
    fn timeline_semaphore_host_signal_advances_counter() {
        let device = match HostVulkanDevice::new() {
            Ok(d) => d,
            Err(_) => {
                println!("Skipping test - Vulkan not available");
                return;
            }
        };
        let sem = HostVulkanTimelineSemaphore::new(device.device(), 0)
            .expect("create timeline semaphore");
        assert_eq!(sem.current_value().unwrap(), 0);
        sem.signal_host(7).expect("host signal");
        assert_eq!(sem.current_value().unwrap(), 7);
        // wait on a value already reached returns immediately.
        sem.wait(7, 0).expect("wait on already-reached value");
    }

    /// A process that only reads a surface waits on its `produce_done` through a
    /// handle with no right to signal, and refuses a frame whose timeline stands
    /// at its last value, where a driver leaves it once the process drawing the
    /// frame is gone.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    #[cfg_attr(
        not(feature = "hardware-tests"),
        ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
    )]
    #[test]
    fn a_reader_waits_through_the_handle_it_is_given_and_refuses_a_timeline_at_its_last_value() {
        let device = std::sync::Arc::new(
            HostVulkanDevice::new().expect("the rig must produce a Vulkan device"),
        );
        if crate::core::test_support::rig_only_capability_skip::skip_unless_this_machine_has(
            crate::core::test_support::rig_only_capability_skip::RigOnlyCapability::TimelineSemaphoreExport,
            device.supports_semaphore_export(),
        ) {
            return;
        }
        let consumer_device = std::sync::Arc::new(
            streamlib_consumer_rhi::ConsumerVulkanDevice::new_on_the_device_the_runtime_named(
                device.physical_device_uuid(),
            )
            .expect("a consumer device on the host's GPU"),
        );
        let wait_for_the_first_write_on = |produced: &HostVulkanTimelineSemaphore| {
            let handle_of_a_reader =
                crate::linux_and_windows_surface_share::state::ProduceDoneHandlesOfASurface::keeping(
                    produced
                        .export_opaque_handle()
                        .expect("the timeline's handle"),
                )
                .expect("the readers' handle opens")
                .for_a_process(false)
                .try_clone()
                .expect("a handle of the reader's own");
            let imported =
                streamlib_consumer_rhi::ConsumerVulkanTimelineSemaphore::from_imported_opaque_handle(
                    &consumer_device,
                    handle_of_a_reader,
                )
                .expect("the timeline imports onto the consumer");
            streamlib_consumer_rhi::wait_for_the_producers_write_at_most(
                Some(&imported),
                1,
                std::time::Duration::from_secs(1),
            )
        };
        let written = HostVulkanTimelineSemaphore::new_exportable(device.device(), 0)
            .expect("an exportable timeline");
        written.signal_host(1).expect("the host signals the value");
        let left_by_a_dead_process =
            HostVulkanTimelineSemaphore::new_exportable(device.device(), u64::MAX)
                .expect("an exportable timeline at its last value");

        wait_for_the_first_write_on(&written).expect("the write is done");
        let refusal = wait_for_the_first_write_on(&left_by_a_dead_process)
            .expect_err("the program drawing it is gone");

        assert!(
            refusal.to_string().contains("that program is gone"),
            "{refusal}"
        );
    }

    /// A consumer device's wait on a timeline it imported refuses a value
    /// never signaled once its bound passes, as the host's does, rather than
    /// answering as if the value was reached: a reader waiting on a picture's
    /// completion would otherwise read it undrawn. Skipped, naming the
    /// capability, where the device says it exports no timeline semaphore.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    #[cfg_attr(
        not(feature = "hardware-tests"),
        ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
    )]
    #[test]
    fn a_consumer_wait_on_an_imported_timeline_never_signaled_times_out_as_an_error() {
        let device = std::sync::Arc::new(
            HostVulkanDevice::new().expect("the rig must produce a Vulkan device"),
        );
        if crate::core::test_support::rig_only_capability_skip::skip_unless_this_machine_has(
            crate::core::test_support::rig_only_capability_skip::RigOnlyCapability::TimelineSemaphoreExport,
            device.supports_semaphore_export(),
        ) {
            return;
        }
        let consumer_device = std::sync::Arc::new(
            streamlib_consumer_rhi::ConsumerVulkanDevice::new_on_the_device_the_runtime_named(
                device.physical_device_uuid(),
            )
            .expect("a consumer device on the host's GPU"),
        );
        let produced = HostVulkanTimelineSemaphore::new_exportable(device.device(), 0)
            .expect("an exportable timeline");
        let imported =
            streamlib_consumer_rhi::ConsumerVulkanTimelineSemaphore::from_imported_opaque_handle(
                &consumer_device,
                produced.export_opaque_handle().expect("the timeline's fd"),
            )
            .expect("the timeline imports onto the consumer");

        let timeout_error = imported
            .wait(1, 1_000_000)
            .expect_err("a 1 ms wait on a never-signaled value must be an error, not Ok");
        assert!(
            format!("{timeout_error}").contains("timed out"),
            "error names the timeout: {timeout_error}"
        );
        produced.signal_host(1).expect("the host signals the value");
        imported
            .wait(1, 1_000_000_000)
            .expect("a wait on a signaled value returns");
    }

    /// The device's `supports_semaphore_export` is the gate every engine
    /// minter of a cross-process timeline asks first, so it must be exact:
    /// where it says yes, an exportable timeline creates and exports an opaque
    /// handle; where it says no (lavapipe), the driver refuses or the
    /// export refuses by name — never a handle, and never vulkanalia's
    /// panicking stub for an unloaded command. Cross-process
    /// import is exercised by the surface-adapter integration tests in
    /// `streamlib-adapter-vulkan`.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    #[cfg_attr(
        not(feature = "hardware-tests"),
        ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
    )]
    #[test]
    fn a_timeline_exports_as_an_opaque_handle_exactly_where_the_device_says_it_can() {
        let device = HostVulkanDevice::new().expect("the rig must produce a Vulkan device");
        let device_name = device.name();
        let exportable = HostVulkanTimelineSemaphore::new_exportable(device.device(), 0);
        if device.supports_semaphore_export() {
            let semaphore = exportable.unwrap_or_else(|creation_failure| {
                panic!(
                    "{device_name} says it exports a timeline but refused one: {creation_failure}"
                )
            });
            for export in 1..=2 {
                semaphore.export_opaque_handle().unwrap_or_else(|refusal| {
                    panic!("export {export} of one timeline on {device_name}: {refusal}")
                });
            }
        } else if let Ok(semaphore) = exportable {
            assert!(
                semaphore.export_opaque_handle().is_err(),
                "{device_name} says it exports no timeline, yet handed one out"
            );
        }
    }

    /// Where the fd handle type does not exist, export refuses by name. Without
    /// the guard this reaches `vkGetSemaphoreFdKHR`, which the loader never
    /// resolved — vulkanalia's unloaded-command stub panics, and a panic in this
    /// position aborts the whole test binary rather than failing one case.
    #[cfg(target_os = "macos")]
    #[cfg_attr(
        not(feature = "hardware-tests"),
        ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
    )]
    #[test]
    fn timeline_semaphore_export_refuses_where_there_is_no_fd_handle_type() {
        let device = HostVulkanDevice::new().expect("the rig must produce a Vulkan device");
        let semaphore = HostVulkanTimelineSemaphore::new_exportable(device.device(), 0)
            .expect("a timeline semaphore must still be creatable without fd export");

        let refusal = semaphore
            .export_opaque_handle()
            .expect_err("a platform without vkGetSemaphoreFdKHR must refuse the export");
        assert!(
            refusal
                .to_string()
                .contains("did not enable VK_KHR_external_semaphore_fd"),
            "the refusal must say why rather than blaming the caller: {refusal}"
        );
    }

    /// The exported send right names the timeline's own `MTLSharedEvent`:
    /// a value set on either side is the value the other reads.
    #[cfg(target_os = "macos")]
    #[cfg_attr(
        not(feature = "hardware-tests"),
        ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
    )]
    #[test]
    fn timeline_semaphore_exports_its_metal_shared_event_as_a_mach_send_right() {
        use objc2_metal::{MTLCreateSystemDefaultDevice, MTLDevice, MTLSharedEvent};

        let device = HostVulkanDevice::new().expect("the rig must produce a Vulkan device");
        let semaphore = HostVulkanTimelineSemaphore::new_exportable(device.device(), 3)
            .expect("an exportable timeline");
        let send_right = semaphore
            .export_metal_shared_event_mach_send_right()
            .expect("MoltenVK exports the timeline's shared event");
        let handle =
            streamlib_surface_client::metal_shared_event_handle_of_mach_send_right(&send_right)
                .expect("the send right rebuilds a handle");
        let shared_event = MTLCreateSystemDefaultDevice()
            .expect("a Metal device")
            .newSharedEventWithHandle(&handle)
            .expect("the handle names a live shared event");

        assert_eq!(shared_event.signaledValue(), 3);
        semaphore.signal_host(5).expect("host signal");
        assert_eq!(shared_event.signaledValue(), 5);
        shared_event.setSignaledValue(9);
        assert_eq!(semaphore.current_value().expect("counter"), 9);
    }

    #[cfg(target_os = "macos")]
    #[cfg_attr(
        not(feature = "hardware-tests"),
        ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
    )]
    #[test]
    fn a_timeline_not_created_exportable_refuses_the_metal_shared_event_export() {
        let device = HostVulkanDevice::new().expect("the rig must produce a Vulkan device");
        let semaphore =
            HostVulkanTimelineSemaphore::new(device.device(), 0).expect("an in-process timeline");
        let refusal = semaphore
            .export_metal_shared_event_mach_send_right()
            .expect_err("no export was declared");
        assert!(
            refusal
                .to_string()
                .contains("no Metal shared-event export was declared"),
            "the refusal names the missing declaration: {refusal}"
        );
    }
}
