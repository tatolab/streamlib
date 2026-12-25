// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Consumer-side timeline semaphore — imports a host-allocated
//! exportable timeline semaphore (an OPAQUE_FD on Linux, a Metal shared
//! event's Mach send right on macOS) and exposes the wait /
//! signal-from-host / counter-read operations.
//!
//! Mirrors [`crate::ConsumerVulkanTexture`] for sync primitives.
//! There is no `new` / `new_exportable` constructor: the consumer
//! never originates a timeline semaphore — it only imports one the
//! host already created.

use std::sync::Arc;

use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;
use vulkanalia::vk::KhrExternalSemaphoreFdExtensionDeviceCommands;

use crate::{ConsumerRhiError, ConsumerVulkanDevice, Result, VulkanTimelineSemaphoreLike};

/// Consumer-side timeline semaphore. See module docs.
pub struct ConsumerVulkanTimelineSemaphore {
    vulkan_device: Arc<ConsumerVulkanDevice>,
    semaphore: vk::Semaphore,
}

impl ConsumerVulkanTimelineSemaphore {
    /// Import a host-side exportable timeline semaphore via OPAQUE_FD.
    ///
    /// The consumer creates a fresh `VkSemaphore` against its own
    /// device, then `vkImportSemaphoreFdKHR` replaces the payload with
    /// the host's timeline state. After import, `wait` /
    /// `signal_host` / `current_value` operate against the same
    /// timeline as the host.
    ///
    /// fd ownership transfers to the Vulkan driver on success — caller
    /// must NOT close `fd` afterwards. On error the caller still owns
    /// it. Refused by name, before any Vulkan call, on a device without
    /// `VK_KHR_external_semaphore_fd`.
    #[cfg(unix)]
    pub fn from_imported_opaque_fd(
        vulkan_device: &Arc<ConsumerVulkanDevice>,
        fd: std::os::unix::io::RawFd,
    ) -> Result<Self> {
        vulkan_device.refuse_unless_device_extension_is_enabled(
            "ConsumerVulkanTimelineSemaphore::from_imported_opaque_fd",
            vk::KHR_EXTERNAL_SEMAPHORE_FD_EXTENSION,
            "no timeline semaphore can be imported from an OPAQUE_FD",
        )?;
        let device = vulkan_device.device();
        let mut type_info = vk::SemaphoreTypeCreateInfo::builder()
            .semaphore_type(vk::SemaphoreType::TIMELINE)
            .initial_value(0)
            .build();
        let info = vk::SemaphoreCreateInfo::builder()
            .push_next(&mut type_info)
            .build();
        let semaphore = unsafe { device.create_semaphore(&info, None) }.map_err(|e| {
            ConsumerRhiError::Gpu(format!(
                "ConsumerVulkanTimelineSemaphore: create_semaphore failed: {e}"
            ))
        })?;

        let import_info = vk::ImportSemaphoreFdInfoKHR::builder()
            .semaphore(semaphore)
            .flags(vk::SemaphoreImportFlags::empty())
            .handle_type(vk::ExternalSemaphoreHandleTypeFlags::OPAQUE_FD)
            .fd(fd)
            .build();

        if let Err(e) = unsafe { device.import_semaphore_fd_khr(&import_info) } {
            unsafe { device.destroy_semaphore(semaphore, None) };
            return Err(ConsumerRhiError::Gpu(format!(
                "ConsumerVulkanTimelineSemaphore: import_semaphore_fd_khr failed: {e}"
            )));
        }

        Ok(Self {
            vulkan_device: Arc::clone(vulkan_device),
            semaphore,
        })
    }

    /// [`Self::from_imported_opaque_fd`] over an fd the caller owns: the
    /// driver takes it on success, and on a refusal it is closed as
    /// `opaque_fd` drops, so no caller handles a raw fd.
    #[cfg(unix)]
    pub fn from_imported_owned_fd(
        vulkan_device: &Arc<ConsumerVulkanDevice>,
        opaque_fd: std::os::fd::OwnedFd,
    ) -> Result<Self> {
        use std::os::fd::{AsRawFd as _, IntoRawFd as _};
        let imported = Self::from_imported_opaque_fd(vulkan_device, opaque_fd.as_raw_fd())?;
        // Imported: the driver owns the fd now.
        let _ = opaque_fd.into_raw_fd();
        Ok(imported)
    }

    /// Import a host-side exportable timeline semaphore from the Mach send
    /// right to its Metal shared event.
    ///
    /// The handle is rebuilt from the right, the event from the handle, and
    /// the event imported through `VkImportMetalSharedEventInfoEXT`. The
    /// caller keeps `send_right`; the event holds its own reference. Errors,
    /// never crashes, when the right names no shared event or the device
    /// lacks `VK_EXT_metal_objects` — the caller then orders host-side.
    #[cfg(target_os = "macos")]
    pub fn from_imported_metal_shared_event_mach_send_right(
        vulkan_device: &Arc<ConsumerVulkanDevice>,
        send_right: &streamlib_surface_client::OwnedMachSendRight,
    ) -> Result<Self> {
        use objc2_metal::{MTLCreateSystemDefaultDevice, MTLDevice};

        let device = vulkan_device.device();
        if !device
            .extensions()
            .contains(&vk::EXT_METAL_OBJECTS_EXTENSION.name)
        {
            return Err(ConsumerRhiError::Gpu(
                "ConsumerVulkanTimelineSemaphore: the consumer device has no \
                 VK_EXT_metal_objects, so a Metal shared event cannot be imported"
                    .into(),
            ));
        }
        let handle =
            streamlib_surface_client::metal_shared_event_handle_of_mach_send_right(send_right)
                .map_err(|e| {
                    ConsumerRhiError::Gpu(format!(
                        "ConsumerVulkanTimelineSemaphore: the send right rebuilt no shared-event \
                 handle: {e}"
                    ))
                })?;
        let shared_event = MTLCreateSystemDefaultDevice()
            .and_then(|metal_device| metal_device.newSharedEventWithHandle(&handle))
            .ok_or_else(|| {
                ConsumerRhiError::Gpu(
                    "ConsumerVulkanTimelineSemaphore: the send right names no live Metal \
                     shared event"
                        .into(),
                )
            })?;

        let mut import_info = vk::ImportMetalSharedEventInfoEXT::builder().build();
        import_info.mtl_shared_event = objc2::rc::Retained::as_ptr(&shared_event).cast_mut().cast();
        // MoltenVK writes the initial value to the shared counter. The event
        // ignores a decrease, so 0 keeps the producer's value; anything larger
        // would silently raise it.
        let mut type_info = vk::SemaphoreTypeCreateInfo::builder()
            .semaphore_type(vk::SemaphoreType::TIMELINE)
            .initial_value(0)
            .build();
        type_info.next = (&mut import_info as *mut _) as *const std::ffi::c_void;
        let info = vk::SemaphoreCreateInfo::builder()
            .push_next(&mut type_info)
            .build();
        // SAFETY: the pNext chain's structs live on this stack frame through
        // the call, and MoltenVK retains the imported event for the
        // semaphore's life, so `shared_event` may drop on return.
        let semaphore = unsafe { device.create_semaphore(&info, None) }.map_err(|e| {
            ConsumerRhiError::Gpu(format!(
                "ConsumerVulkanTimelineSemaphore: create_semaphore importing the shared \
                 event failed: {e}"
            ))
        })?;

        Ok(Self {
            vulkan_device: Arc::clone(vulkan_device),
            semaphore,
        })
    }

    /// Block until the timeline counter has reached or surpassed
    /// `value`. `timeout_ns` of `u64::MAX` means "no timeout". Returns
    /// `Ok(())` only when the value was reached: `vkWaitSemaphores` reports a
    /// timeout as `VK_TIMEOUT`, a positive success code, which is refused
    /// here alongside genuine driver failures.
    pub fn wait(&self, value: u64, timeout_ns: u64) -> Result<()> {
        let semaphores = [self.semaphore];
        let values = [value];
        let info = vk::SemaphoreWaitInfo::builder()
            .flags(vk::SemaphoreWaitFlags::empty())
            .semaphores(&semaphores)
            .values(&values)
            .build();
        let outcome = unsafe {
            self.vulkan_device
                .device()
                .wait_semaphores(&info, timeout_ns)
        }
        .map_err(|e| {
            ConsumerRhiError::Gpu(format!(
                "wait_semaphores(value={value}, timeout_ns={timeout_ns}): {e}"
            ))
        })?;
        if outcome == vk::SuccessCode::TIMEOUT {
            return Err(ConsumerRhiError::Gpu(format!(
                "wait_semaphores(value={value}) timed out after {timeout_ns} ns"
            )));
        }
        Ok(())
    }

    /// Host-side signal: advance the counter to `value` from the CPU.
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
        unsafe { self.vulkan_device.device().signal_semaphore(&info) }
            .map_err(|e| ConsumerRhiError::Gpu(format!("signal_semaphore(value={value}): {e}")))
    }

    /// Read the timeline counter via `vkGetSemaphoreCounterValue`.
    pub fn current_value(&self) -> Result<u64> {
        unsafe {
            self.vulkan_device
                .device()
                .get_semaphore_counter_value(self.semaphore)
        }
        .map_err(|e| ConsumerRhiError::Gpu(format!("get_semaphore_counter_value: {e}")))
    }

    /// Queue a GPU-side wait for this timeline to reach `wait_value`, then a
    /// GPU-side signal of `then_signal` to `signal_value` — an empty
    /// submission that orders one timeline after another with no CPU in the
    /// loop.
    pub fn submit_device_wait_then_signal(
        &self,
        wait_value: u64,
        then_signal: &ConsumerVulkanTimelineSemaphore,
        signal_value: u64,
    ) -> Result<()> {
        if !Arc::ptr_eq(&self.vulkan_device, &then_signal.vulkan_device) {
            return Err(ConsumerRhiError::Gpu(
                "submit_device_wait_then_signal: both timelines must live on one consumer device"
                    .into(),
            ));
        }
        let waits = [vk::SemaphoreSubmitInfo::builder()
            .semaphore(self.semaphore)
            .value(wait_value)
            .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
            .build()];
        let signals = [vk::SemaphoreSubmitInfo::builder()
            .semaphore(then_signal.semaphore)
            .value(signal_value)
            .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
            .build()];
        let submits = [vk::SubmitInfo2::builder()
            .wait_semaphore_infos(&waits)
            .signal_semaphore_infos(&signals)
            .build()];
        // SAFETY: both semaphores live on this device (checked above), and
        // the submission references no command buffer.
        unsafe {
            self.vulkan_device.submit_to_queue(
                self.vulkan_device.queue(),
                &submits,
                vk::Fence::null(),
            )
        }
    }

    /// The device this was imported onto.
    pub fn vulkan_device(&self) -> &Arc<ConsumerVulkanDevice> {
        &self.vulkan_device
    }

    /// Raw `vk::Semaphore` handle for inclusion in queue submit infos.
    pub fn semaphore(&self) -> vk::Semaphore {
        self.semaphore
    }
}

impl Drop for ConsumerVulkanTimelineSemaphore {
    fn drop(&mut self) {
        unsafe {
            self.vulkan_device
                .device()
                .destroy_semaphore(self.semaphore, None)
        };
    }
}

unsafe impl Send for ConsumerVulkanTimelineSemaphore {}
unsafe impl Sync for ConsumerVulkanTimelineSemaphore {}

impl VulkanTimelineSemaphoreLike for ConsumerVulkanTimelineSemaphore {
    fn wait(&self, value: u64, timeout_ns: u64) -> Result<()> {
        ConsumerVulkanTimelineSemaphore::wait(self, value, timeout_ns)
    }
    fn signal_host(&self, value: u64) -> Result<()> {
        ConsumerVulkanTimelineSemaphore::signal_host(self, value)
    }
    fn current_value(&self) -> Result<u64> {
        ConsumerVulkanTimelineSemaphore::current_value(self)
    }
    fn semaphore(&self) -> vk::Semaphore {
        ConsumerVulkanTimelineSemaphore::semaphore(self)
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use objc2_metal::{MTLCreateSystemDefaultDevice, MTLDevice, MTLSharedEvent};

    use super::*;

    fn try_create_device() -> Option<Arc<ConsumerVulkanDevice>> {
        match crate::consumer_vulkan_device::consumer_vulkan_device_on_the_first_device_the_loader_enumerates() {
            Ok(device) => Some(Arc::new(device)),
            Err(unavailable) => {
                println!("Skipping test — ConsumerVulkanDevice unavailable: {unavailable}");
                None
            }
        }
    }

    /// The import joins the producer's timeline at its current value — a
    /// reset to the import's `initialValue` would read 0 — and a host signal
    /// on either side is the value the other reads.
    #[test]
    fn a_shared_event_imports_at_the_producers_value_and_both_sides_observe_each_other() {
        let Some(device) = try_create_device() else {
            return;
        };
        let shared_event = MTLCreateSystemDefaultDevice()
            .and_then(|metal_device| metal_device.newSharedEvent())
            .expect("a Metal shared event");
        shared_event.setSignaledValue(40);
        let send_right = streamlib_surface_client::mach_send_right_of_metal_shared_event_handle(
            &shared_event.newSharedEventHandle(),
        )
        .expect("the handle's send right");

        let imported =
            ConsumerVulkanTimelineSemaphore::from_imported_metal_shared_event_mach_send_right(
                &device,
                &send_right,
            )
            .expect("the shared event imports");

        assert_eq!(imported.current_value().expect("counter"), 40);
        imported.signal_host(41).expect("host signal");
        assert_eq!(shared_event.signaledValue(), 41);
        shared_event.setSignaledValue(45);
        imported
            .wait(45, 1_000_000_000)
            .expect("the consumer observes the producer's signal");
    }

    #[test]
    fn a_device_side_hand_back_refuses_a_timeline_from_another_device() {
        let (Some(device), Some(other_device)) = (try_create_device(), try_create_device()) else {
            return;
        };
        let shared_event = MTLCreateSystemDefaultDevice()
            .and_then(|metal_device| metal_device.newSharedEvent())
            .expect("a Metal shared event");
        let send_right = streamlib_surface_client::mach_send_right_of_metal_shared_event_handle(
            &shared_event.newSharedEventHandle(),
        )
        .expect("the handle's send right");
        let import = |device| {
            ConsumerVulkanTimelineSemaphore::from_imported_metal_shared_event_mach_send_right(
                device,
                &send_right,
            )
            .expect("the shared event imports")
        };
        let on_this_device = import(&device);
        let on_the_other_device = import(&other_device);

        assert!(
            on_this_device
                .submit_device_wait_then_signal(0, &on_the_other_device, 1)
                .is_err()
        );
    }

    #[test]
    fn a_send_right_naming_no_shared_event_refuses_the_import() {
        let Some(device) = try_create_device() else {
            return;
        };
        let unrelated =
            streamlib_surface_client::OwnedMachReceiveRight::allocate().expect("a receive right");
        let send_right = unrelated.make_send_right().expect("a send right");

        let Err(refusal) =
            ConsumerVulkanTimelineSemaphore::from_imported_metal_shared_event_mach_send_right(
                &device,
                &send_right,
            )
        else {
            panic!("a port naming no shared event must not import");
        };
        assert!(
            refusal
                .to_string()
                .contains("names no live Metal shared event"),
            "the refusal names the dead handle: {refusal}"
        );
    }
}
