// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

impl GpuContext {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub fn gpu_capabilities(&self) -> GpuCapabilitiesSnapshot {
        let dev = &self.device.inner;
        GpuCapabilitiesSnapshot {
            device_name: dev.name(),
            supports_external_memory: dev.supports_external_memory(),
            device_is_software: dev.device_is_software(),
            supports_dma_buf_export: dev.supports_dma_buf_export(),
            supports_semaphore_export: dev.supports_semaphore_export(),
            supports_cross_device_dma_buf_probe: dev.supports_cross_device_dma_buf_probe(),
            supports_ray_tracing_pipeline: dev.supports_ray_tracing_pipeline(),
        }
    }

    /// How many times this context has actually run the Slang compiler.
    ///
    /// What a cache-hit assertion counts; elapsed time cannot stand in for it,
    /// since re-creating a kernel is free of compilation while still
    /// allocating handles.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[must_use]
    pub fn slang_shader_compiler_invocation_count(&self) -> u64 {
        self.slang_shader_source_compiler.invocation_count()
    }

    /// How many render graphs this context has compiled into barriers and
    /// rendering scopes, refused ones among them and a retained program's reused
    /// compiles not.
    ///
    /// What an assertion that a program's ticks share a compile counts:
    /// elapsed time cannot stand in for it on a loaded machine.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[must_use]
    pub fn render_graph_compile_count(&self) -> u64 {
        self.render_graph_compiles_counted
            .compiled
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// How many times a tick of a retained program ran through a compile an
    /// earlier one's graph made, beside [`Self::render_graph_compile_count`].
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[must_use]
    pub fn render_graph_compiles_reused_count(&self) -> u64 {
        self.render_graph_compiles_counted
            .reused
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// How many queue submissions this context's device has made.
    ///
    /// What a batching assertion counts. Elapsed time cannot stand in for it:
    /// a batch is faster than N dispatches for reasons a loaded machine can
    /// hide, while the submission count says outright whether the work went
    /// out as one command buffer or N.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[must_use]
    pub fn queue_submission_count(&self) -> usize {
        self.device.inner.queue_submission_count()
    }

    /// How many times a command recorder, a compute kernel or a compute
    /// dispatch has blocked on its GPU work — the stalls a batch exists to
    /// collapse.
    ///
    /// Recorder-wide, not compute-only: present, staging and the tone mapper
    /// drain recorders too, so a reading is only about a batch when nothing
    /// else on this device is recording. See [`Self::queue_submission_count`]
    /// on why this is counted, not timed.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[must_use]
    pub fn counted_host_waits_on_gpu_work_count(&self) -> usize {
        self.device.inner.counted_host_waits_on_gpu_work_count()
    }

    /// Have every tensor a helper acquires later carry no completion
    /// timeline, as on a device that exports none.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn have_tensors_acquired_carry_no_completion_timeline(&self) {
        self.tensors_acquired_carry_no_completion_timeline
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// Whether a test had every tensor a helper acquires carry no completion
    /// timeline.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn tensors_acquired_carry_no_completion_timeline_under_test(&self) -> bool {
        self.tensors_acquired_carry_no_completion_timeline
            .load(std::sync::atomic::Ordering::SeqCst)
    }
}
