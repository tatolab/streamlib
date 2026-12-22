// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The kernels one helper draws and dispatches through: each over the pipeline
//! the context's kernel cache shares among every helper registering the same
//! shaders, with a descriptor ring of the helper's own, so one helper's passes
//! never take another's slots.

use std::collections::HashMap;
use std::ops::Deref;
use std::sync::{Arc, MutexGuard, PoisonError};

use crate::core::Result;
use crate::core::context::GpuContext;
use crate::vulkan::rhi::{KernelOverASharedPipeline, VulkanComputeKernel, VulkanGraphicsKernel};

use super::EscalateHandleRegistry;

/// A kernel a helper's pass lists run: the helper's own, or the one the cache
/// shares among helpers under the same kernel id.
pub(crate) struct KernelTheHelperRuns<Kernel> {
    kernel: Arc<Kernel>,
    /// Whether `kernel` has a descriptor ring of the helper's own.
    is_the_helpers_own: bool,
}

impl<Kernel> KernelTheHelperRuns<Kernel> {
    /// The helper's own kernel, or else the one the cache holds.
    fn own_or_else_cached(
        own: Option<Arc<Kernel>>,
        cached: impl FnOnce() -> Option<Arc<Kernel>>,
    ) -> Option<Self> {
        let is_the_helpers_own = own.is_some();
        Some(Self {
            kernel: own.or_else(cached)?,
            is_the_helpers_own,
        })
    }

    /// Run the helper's own kernel from now on, where `own` finds one and the
    /// kernel is not it already; whether that changed the kernel.
    pub(in super::super) fn run_the_helpers_own(
        &mut self,
        own: impl FnOnce() -> Option<Arc<Kernel>>,
    ) -> bool {
        if self.is_the_helpers_own {
            return false;
        }
        let Some(own) = own() else {
            return false;
        };
        self.kernel = own;
        self.is_the_helpers_own = true;
        true
    }
}

impl<Kernel> Deref for KernelTheHelperRuns<Kernel> {
    type Target = Arc<Kernel>;

    fn deref(&self) -> &Self::Target {
        &self.kernel
    }
}

/// The helper's own kernel over each kernel it registered, by kernel id.
#[derive(Default)]
pub(crate) struct KernelsOverTheHelpersOwnDescriptorRings {
    graphics: HashMap<String, Arc<VulkanGraphicsKernel>>,
    compute: HashMap<String, Arc<VulkanComputeKernel>>,
}

/// Hold in `held` a kernel of the helper's own over `cached`, which the cache
/// holds under `kernel_id`, unless one is already held.
fn hold_the_helpers_own_kernel_over<Kernel: KernelOverASharedPipeline>(
    held: &mut HashMap<String, Arc<Kernel>>,
    kernel_id: &str,
    cached: &Kernel,
) -> Result<()> {
    if !held.contains_key(kernel_id) {
        let own = cached.sharing_the_pipeline_with_a_descriptor_ring_of_its_own()?;
        held.insert(kernel_id.to_string(), Arc::new(own));
    }
    Ok(())
}

impl EscalateHandleRegistry {
    /// Hold the helper's own kernel over the graphics kernel `cached`, which
    /// the cache holds under `kernel_id`: made at the helper's first
    /// registration of it, kept at every later one.
    pub(in super::super) fn hold_the_helpers_own_graphics_kernel_over(
        &self,
        kernel_id: &str,
        cached: &VulkanGraphicsKernel,
    ) -> Result<()> {
        let mut held = self.locked_kernels_over_the_helpers_own_descriptor_rings();
        hold_the_helpers_own_kernel_over(&mut held.graphics, kernel_id, cached)
    }

    /// Hold one more registration of the compute kernel `cached`, which the
    /// cache holds under `kernel_id`, with the helper's own kernel over it:
    /// made at the first registration the helper holds, kept until it
    /// releases the last. Taken under the same lock as that release's let-go,
    /// so a registration on the kernel build worker never finds its own kernel
    /// let go of by a release on the escalate worker.
    pub(in super::super) fn hold_a_compute_kernel_registration_over_the_helpers_own_kernel(
        &self,
        kernel_id: &str,
        cached: &VulkanComputeKernel,
    ) -> Result<()> {
        let mut held = self.locked_kernels_over_the_helpers_own_descriptor_rings();
        hold_the_helpers_own_kernel_over(&mut held.compute, kernel_id, cached)?;
        self.hold_compute_kernel_registration_for_the_helper(kernel_id);
        Ok(())
    }

    /// The kernel the helper's draws of the graphics kernel `kernel_id` run:
    /// its own where it registered that kernel, else the one the cache holds,
    /// whose ring every helper drawing it without registering it shares.
    pub(in super::super) fn graphics_kernel_the_helper_draws(
        &self,
        host_gpu_context: &GpuContext,
        kernel_id: &str,
    ) -> Option<KernelTheHelperRuns<VulkanGraphicsKernel>> {
        KernelTheHelperRuns::own_or_else_cached(
            self.the_helpers_own_graphics_kernel(kernel_id),
            || host_gpu_context.graphics_kernel_by_id(kernel_id),
        )
    }

    /// The kernel the helper's dispatches of the compute kernel `kernel_id`
    /// run: its own while it holds a registration of that kernel, else the one
    /// the cache holds, whose sets every helper dispatching it without holding
    /// one shares.
    pub(in super::super) fn compute_kernel_the_helper_dispatches(
        &self,
        host_gpu_context: &GpuContext,
        kernel_id: &str,
    ) -> Option<KernelTheHelperRuns<VulkanComputeKernel>> {
        KernelTheHelperRuns::own_or_else_cached(
            self.the_helpers_own_compute_kernel(kernel_id),
            || host_gpu_context.compute_kernel_by_id(kernel_id),
        )
    }

    /// The helper's own kernel over the graphics kernel `kernel_id`; `None`
    /// until it registers that kernel.
    pub(in super::super) fn the_helpers_own_graphics_kernel(
        &self,
        kernel_id: &str,
    ) -> Option<Arc<VulkanGraphicsKernel>> {
        self.locked_kernels_over_the_helpers_own_descriptor_rings()
            .graphics
            .get(kernel_id)
            .cloned()
    }

    /// The helper's own kernel over the compute kernel `kernel_id`; `None`
    /// while it holds no registration of that kernel.
    pub(in super::super) fn the_helpers_own_compute_kernel(
        &self,
        kernel_id: &str,
    ) -> Option<Arc<VulkanComputeKernel>> {
        self.locked_kernels_over_the_helpers_own_descriptor_rings()
            .compute
            .get(kernel_id)
            .cloned()
    }

    /// Let go of the helper's own kernel over the compute kernel `kernel_id`,
    /// once the helper holds no registration of it, without waiting on the
    /// GPU: it is kept until the submissions that recorded it complete.
    pub(super) fn let_go_of_the_helpers_own_compute_kernel_once_unregistered(
        &self,
        host_gpu_context: &GpuContext,
        kernel_id: &str,
    ) {
        let own = {
            let mut held = self.locked_kernels_over_the_helpers_own_descriptor_rings();
            if self.compute_kernel_hold_of(kernel_id).is_some() {
                return;
            }
            held.compute.remove(kernel_id)
        };
        if let Some(own) = own {
            host_gpu_context.let_go_of_a_kernel_once_its_submissions_complete(own);
        }
    }

    /// Let go of every kernel over a descriptor ring of the torn-down helper's
    /// own, without waiting on the GPU: each is kept until the submissions
    /// that recorded it complete.
    pub(super) fn let_go_of_every_kernel_over_the_helpers_own_descriptor_rings(
        &self,
        host_gpu_context: &GpuContext,
    ) {
        let KernelsOverTheHelpersOwnDescriptorRings { graphics, compute } =
            std::mem::take(&mut *self.locked_kernels_over_the_helpers_own_descriptor_rings());
        for own in graphics.into_values() {
            host_gpu_context.let_go_of_a_kernel_once_its_submissions_complete(own);
        }
        for own in compute.into_values() {
            host_gpu_context.let_go_of_a_kernel_once_its_submissions_complete(own);
        }
    }

    /// Taken for one lookup, insert, removal or drain, so it recovers rather
    /// than panics when poisoned.
    fn locked_kernels_over_the_helpers_own_descriptor_rings(
        &self,
    ) -> MutexGuard<'_, KernelsOverTheHelpersOwnDescriptorRings> {
        self.kernels_over_the_helpers_own_descriptor_rings
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}
