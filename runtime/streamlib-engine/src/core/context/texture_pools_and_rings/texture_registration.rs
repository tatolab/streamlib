// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::ffi::c_void;
use std::sync::Arc;

use crate::core::rhi::Texture;

#[cfg(any(target_os = "linux", target_os = "macos"))]
use streamlib_consumer_rhi::VulkanLayout;

#[cfg(any(target_os = "linux", target_os = "macos"))]
use super::surface_completion_timeline::SurfaceCompletionTimeline;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use super::texture_access_left::TextureAccessLeft;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::core::context::gpu_context::render_graph_compile::{
    SubresourceState, SubresourcesWritten,
};
#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::host_rhi::HostTextureExt as _;

/// Rich data backing a [`TextureRegistration`], reached through the
/// registration's opaque handle.
pub(crate) struct TextureRegistrationInner {
    pub(crate) texture: Texture,
    /// What the latest submission touching the texture left it in: its
    /// layout, and the stages and accesses the next access waits on, with
    /// which of its levels and layers anything has written. Noted
    /// once the submission is made, under the lock pass lists submit under
    /// where the writer takes it.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    access_left: parking_lot::Mutex<(TextureAccessLeft, SubresourcesWritten)>,
    /// The timeline the texture's writes signal as they complete, for a
    /// texture another process imports with one; `None` for every other.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) completion_timeline: Option<Arc<SurfaceCompletionTimeline>>,
    /// Whether the texture was allocated to stay in this process, as
    /// [`crate::core::context::TextureCrossProcessImportability::StaysInTheAllocatingProcess`]
    /// allocates one: no other process imports it, whatever its format and
    /// shape.
    pub(crate) stays_in_the_allocating_process: bool,
}

/// Per-surface registration record held by
/// [`crate::core::context::GpuContext`]'s texture cache.
///
/// Cheap to clone — semantically `Arc::clone` over the opaque handle.
pub struct TextureRegistration {
    /// Opaque handle to the host's `Arc<TextureRegistrationInner>`
    /// (produced by `Arc::into_raw`).
    pub(crate) handle: *const c_void,
}

// SAFETY: `handle` points at an `Arc<TextureRegistrationInner>` whose
// interior is Send+Sync (Texture is Send+Sync per its own unsafe
// impls; the access left is plain data behind a mutex).
unsafe impl Send for TextureRegistration {}
unsafe impl Sync for TextureRegistration {}

impl TextureRegistration {
    /// Construct a registration of a texture left as `access_left` names.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub fn new(texture: Texture, access_left: TextureAccessLeft) -> Self {
        Self::with_completion_timeline(texture, access_left, None)
    }

    /// Construct a registration of a texture left as `access_left` names,
    /// whose writes signal `completion_timeline`, where it has one, as they
    /// complete.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn with_completion_timeline(
        texture: Texture,
        access_left: TextureAccessLeft,
        completion_timeline: Option<Arc<SurfaceCompletionTimeline>>,
    ) -> Self {
        let inner = TextureRegistrationInner {
            texture,
            access_left: parking_lot::Mutex::new((access_left, SubresourcesWritten::default())),
            completion_timeline,
            stays_in_the_allocating_process: false,
        };
        Self::from_arc_into_raw(Arc::new(inner))
    }

    /// Construct a registration, left as `access_left` names, of a texture
    /// allocated to stay in this process, which no other process imports and whose
    /// writes signal no completion timeline.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn of_a_texture_staying_in_the_allocating_process(
        texture: Texture,
        access_left: TextureAccessLeft,
    ) -> Self {
        let inner = TextureRegistrationInner {
            texture,
            access_left: parking_lot::Mutex::new((access_left, SubresourcesWritten::default())),
            completion_timeline: None,
            stays_in_the_allocating_process: true,
        };
        Self::from_arc_into_raw(Arc::new(inner))
    }

    /// Construct a registration on platforms without Vulkan layout tracking.
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    pub fn new(texture: Texture) -> Self {
        let inner = TextureRegistrationInner {
            texture,
            stays_in_the_allocating_process: false,
        };
        Self::from_arc_into_raw(Arc::new(inner))
    }

    /// Internal helper: leak an initial Arc strong count via
    /// `Arc::into_raw` and wrap it as the opaque handle.
    pub(crate) fn from_arc_into_raw(arc: Arc<TextureRegistrationInner>) -> Self {
        let handle = Arc::into_raw(arc) as *const c_void;
        Self { handle }
    }

    /// Engine-internal borrow of the host-owned `TextureRegistrationInner`.
    pub(crate) fn host_inner(&self) -> &TextureRegistrationInner {
        // SAFETY: `self.handle` is `Arc::into_raw(Arc<TextureRegistrationInner>)`.
        // The leaked strong count keeps the inner alive at least until Drop.
        unsafe { &*(self.handle as *const TextureRegistrationInner) }
    }

    /// How many shares of this registration exist — the texture cache's and
    /// every resolver's.
    ///
    /// Engine-internal — a lease-aware pool reads it to tell whether a holder
    /// in this process still has the slot.
    pub(crate) fn strong_count(&self) -> usize {
        // SAFETY: `handle` is `Arc::into_raw(Arc<TextureRegistrationInner>)`
        // (see `from_arc_into_raw`), its count held until Drop.
        unsafe {
            crate::core::rhi::leaked_arc_strong_count::strong_count_of_leaked_arc::<
                TextureRegistrationInner,
            >(self.handle)
        }
    }

    /// Borrow the underlying texture. The returned reference is valid
    /// for the lifetime of `self` — the `Arc` keeps the inner alive.
    pub fn texture(&self) -> &Texture {
        if self.handle.is_null() {
            panic!("TextureRegistration::texture() called on a null-handle registration");
        }
        &self.host_inner().texture
    }

    /// Whether another process may import the texture: none can a texture
    /// allocated to stay in this process, a depth texture, a mip chain, a cube
    /// or a volume, which stay in the process that allocates them, nor a null
    /// handle.
    pub(crate) fn may_cross_a_process(&self) -> bool {
        if self.handle.is_null() {
            return false;
        }
        let inner = self.host_inner();
        !inner.stays_in_the_allocating_process && !inner.texture.never_crosses_a_process()
    }

    /// The timeline the texture's writes signal as they complete; `None` for
    /// a texture no other process imports with one.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn completion_timeline(&self) -> Option<&Arc<SurfaceCompletionTimeline>> {
        if self.handle.is_null() {
            return None;
        }
        self.host_inner().completion_timeline.as_ref()
    }

    /// Last-known `VkImageLayout` the texture is in.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub fn current_layout(&self) -> VulkanLayout {
        self.access_left().layout()
    }

    /// What the latest submission touching the texture left it in.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub fn access_left(&self) -> TextureAccessLeft {
        if self.handle.is_null() {
            return TextureAccessLeft::never_written();
        }
        self.host_inner().access_left.lock().0
    }

    /// The state the latest submission touching the texture left it in, with
    /// which of its levels and layers anything has written.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn state_left_and_subresources_written(
        &self,
    ) -> (SubresourceState, SubresourcesWritten) {
        if self.handle.is_null() {
            return (
                SubresourceState::never_written(),
                SubresourcesWritten::default(),
            );
        }
        let (access_left, written) = &*self.host_inner().access_left.lock();
        (access_left.state(), written.clone())
    }

    /// The layout a reader barriers the texture from: the last-known one,
    /// except on macOS while that is still UNDEFINED.
    ///
    /// A macOS texture is an IOSurface that a node's CPU lock or a Metal write
    /// through DLPack fills without Vulkan, so its last-known layout can still
    /// be UNDEFINED while it holds pixels. There it is read from GENERAL: the
    /// IOSurface's memory has no layout of its own, and MoltenVK keeps what it
    /// holds across the barrier. On Linux every write goes through Vulkan, so
    /// UNDEFINED still means the texture was never written.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub fn layout_a_reader_barriers_from(&self) -> VulkanLayout {
        let last_known_layout = self.current_layout();
        if cfg!(target_os = "macos") && last_known_layout == VulkanLayout::UNDEFINED {
            VulkanLayout::GENERAL
        } else {
            last_known_layout
        }
    }

    /// Note what a submission writing the texture outside a pass list left it
    /// in, the texture whole: every level and layer counts as written from
    /// here on, or none where nothing wrote the texture.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub fn note_the_access_a_write_left(&self, access_left: TextureAccessLeft) {
        if self.handle.is_null() {
            return;
        }
        *self.host_inner().access_left.lock() = (access_left, SubresourcesWritten::default());
    }

    /// Note what a submission that only read the texture outside a pass list
    /// left it in: each level and layer counts as written where it did.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn note_the_access_a_read_left(&self, access_left: TextureAccessLeft) {
        self.note_the_access_of_its_first_level_left(access_left, false);
    }

    /// Note that an upload into level 0 of layer 0, outside a pass list, left
    /// the texture as `access_left` names, having discarded every other level
    /// and layer.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn note_the_access_an_upload_of_its_first_level_left(
        &self,
        access_left: TextureAccessLeft,
    ) {
        if self.handle.is_null() {
            return;
        }
        let written =
            SubresourcesWritten::default().once_the_first_is(true, self.subresource_count(), true);
        *self.host_inner().access_left.lock() = (access_left, written);
    }

    /// How many levels its layers have between them.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn subresource_count(&self) -> usize {
        let texture = self.texture().vulkan_inner();
        (texture.mip_level_count() * texture.array_layer_count()) as usize
    }

    /// Whether `state`, the one it was left in, says no pixels were written to
    /// it. A macOS texture another process may hold is filled without Vulkan,
    /// so there none says so.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn holds_nothing_left_in(&self, state: SubresourceState) -> bool {
        state.was_never_written() && !(cfg!(target_os = "macos") && self.may_cross_a_process())
    }

    /// Note that a submission touching level 0 of layer 0 alone, outside a pass
    /// list, left the texture as `access_left` names: that one counts as
    /// written, where the submission `wrote` it, and every other as it did.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn note_the_access_of_its_first_level_left(
        &self,
        access_left: TextureAccessLeft,
        wrote: bool,
    ) {
        if self.handle.is_null() {
            return;
        }
        let subresources = self.subresource_count();
        let mut kept = self.host_inner().access_left.lock();
        let (state_before, written_before) = &*kept;
        let written = written_before.once_the_first_is(
            wrote,
            subresources,
            self.holds_nothing_left_in(state_before.state()),
        );
        *kept = (access_left, written);
    }

    /// Note the state a pass list left the texture in, and which of its
    /// levels and layers anything has written.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn note_the_state_left(
        &self,
        state: SubresourceState,
        written: SubresourcesWritten,
    ) {
        if self.handle.is_null() {
            return;
        }
        *self.host_inner().access_left.lock() = (state.into(), written);
    }
}

impl Clone for TextureRegistration {
    fn clone(&self) -> Self {
        if !self.handle.is_null() {
            // SAFETY: `handle` is `Arc::into_raw(Arc<TextureRegistrationInner>)`
            // (see `from_arc_into_raw`); balanced by the Drop impl below.
            unsafe {
                Arc::increment_strong_count(self.handle as *const TextureRegistrationInner);
            }
        }
        Self {
            handle: self.handle,
        }
    }
}

/// A registration-layout update the copy being submitted makes true.
///
/// Returned by the record step and applied only after the submission
/// succeeds: the barriers that settle the layout execute only then, so
/// recording it earlier would let a failed submit leave the cell naming
/// a layout the image never reached — and the next copy's barrier would
/// name a wrong source.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) struct TextureLayoutSettledByThisCopy {
    pub(crate) registration: TextureRegistration,
    pub(crate) settled_layout: VulkanLayout,
    /// Whether the copy wrote the texture, not read it.
    pub(crate) wrote_the_texture: bool,
}

impl Drop for TextureRegistration {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            // SAFETY: matched with the `Arc::into_raw` in
            // `from_arc_into_raw` and any `Clone` increment.
            unsafe {
                Arc::decrement_strong_count(self.handle as *const TextureRegistrationInner);
            }
        }
    }
}

#[cfg(all(test, target_pointer_width = "64"))]
mod layout_tests {
    use super::*;

    #[test]
    fn texture_registration_is_send_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<TextureRegistration>();
    }
}

#[cfg(test)]
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod tests {
    use super::*;
    use crate::core::context::GpuContext;
    use crate::core::rhi::{TextureDescriptor, TextureFormat, TextureUsages};
    use std::thread;

    fn fresh_texture() -> Option<Texture> {
        let gpu = GpuContext::init_for_platform().ok()?;
        let desc = TextureDescriptor::new(64, 64, TextureFormat::Rgba8Unorm)
            .with_usage(TextureUsages::TEXTURE_BINDING);
        gpu.device().create_texture(&desc).ok()
    }

    /// Only a flat color texture not allocated to stay in its process may be
    /// imported by another process, so a batch publishes the layout of that
    /// one alone to the surface store.
    #[test]
    fn only_a_flat_color_texture_may_cross_a_process() {
        let Ok(gpu) = GpuContext::init_for_platform() else {
            println!("Skipping - no GPU device available");
            return;
        };
        let registration_of = |desc: TextureDescriptor<'_>| {
            TextureRegistration::new(
                gpu.device().create_texture(&desc).expect("a texture"),
                TextureAccessLeft::never_written(),
            )
        };
        let flat = registration_of(
            TextureDescriptor::new(64, 64, TextureFormat::Rgba8Unorm)
                .with_usage(TextureUsages::TEXTURE_BINDING),
        );
        // The pool allocates a mip chain device-local, where it can have levels.
        let mip_chain_held = gpu
            .acquire_texture(
                &crate::core::context::TexturePoolDescriptor::new(
                    64,
                    64,
                    TextureFormat::Rgba8Unorm,
                )
                .with_usage(TextureUsages::TEXTURE_BINDING | TextureUsages::RENDER_ATTACHMENT)
                .with_mip_level_count(4),
            )
            .expect("a mip chain");
        let mip_chain = TextureRegistration::new(
            mip_chain_held.texture().clone(),
            TextureAccessLeft::never_written(),
        );
        let depth = registration_of(
            TextureDescriptor::new(64, 64, TextureFormat::Depth32Float)
                .with_usage(TextureUsages::DEPTH_ATTACHMENT),
        );
        assert!(
            flat.may_cross_a_process(),
            "a flat color texture may be imported"
        );
        assert!(
            !mip_chain.may_cross_a_process(),
            "a mip chain stays in its process"
        );
        assert!(
            !depth.may_cross_a_process(),
            "a depth texture stays in its process"
        );
        let flat_staying_in_this_process =
            TextureRegistration::of_a_texture_staying_in_the_allocating_process(
                gpu.device()
                    .create_texture_local(
                        &TextureDescriptor::new(64, 64, TextureFormat::Rgba8Unorm)
                            .with_usage(TextureUsages::TEXTURE_BINDING),
                    )
                    .expect("a flat color texture staying in this process"),
                TextureAccessLeft::never_written(),
            );
        assert!(
            !flat_staying_in_this_process.may_cross_a_process(),
            "a flat color texture allocated to stay in its process stays there"
        );
    }

    #[test]
    fn current_layout_round_trip() {
        let Some(texture) = fresh_texture() else {
            println!("Skipping - no GPU device available");
            return;
        };
        let reg = TextureRegistration::new(texture, TextureAccessLeft::never_written());
        assert_eq!(reg.current_layout(), VulkanLayout::UNDEFINED);
        reg.note_the_access_a_write_left(TextureAccessLeft::visible_to_every_later_command(
            VulkanLayout::SHADER_READ_ONLY_OPTIMAL,
        ));
        assert_eq!(reg.current_layout(), VulkanLayout::SHADER_READ_ONLY_OPTIMAL);
        reg.note_the_access_a_write_left(TextureAccessLeft::visible_to_every_later_command(
            VulkanLayout::GENERAL,
        ));
        assert_eq!(reg.current_layout(), VulkanLayout::GENERAL);
    }

    /// Which of the two levels of a texture count as written once `touched`
    /// has noted what it did to one nothing wrote.
    fn levels_written_once(touched: impl FnOnce(&TextureRegistration)) -> Option<[bool; 2]> {
        let gpu = GpuContext::init_for_platform().ok()?;
        let texture = gpu
            .device()
            .create_texture_local(
                &TextureDescriptor::new(64, 64, TextureFormat::Rgba8Unorm)
                    .with_mip_level_count(2)
                    .with_usage(TextureUsages::TEXTURE_BINDING),
            )
            .expect("a texture of two levels");
        let registration = TextureRegistration::new(texture, TextureAccessLeft::never_written());
        touched(&registration);
        let (state, written) = registration.state_left_and_subresources_written();
        Some(match written {
            SubresourcesWritten::AsTheirStateSays => [!state.was_never_written(); 2],
            SubresourcesWritten::Each(each) => [each[0], each[1]],
        })
    }

    /// Fail-without-fix: tell a read by the state it leaves, and one of a
    /// texture an export left visible to every later command, or of one nothing
    /// wrote, has every level count as written.
    #[test]
    fn a_read_or_an_upload_of_the_first_level_leaves_the_others_unwritten() {
        let visible = || {
            TextureAccessLeft::visible_to_every_later_command(
                VulkanLayout::SHADER_READ_ONLY_OPTIMAL,
            )
        };
        let Some(read_alone) =
            levels_written_once(|one| one.note_the_access_a_read_left(visible()))
        else {
            println!("Skipping - no GPU device available");
            return;
        };
        assert_eq!(read_alone, [false, false]);
        let exported_then_read = levels_written_once(|one| {
            one.note_the_access_of_its_first_level_left(visible(), true);
            one.note_the_access_of_its_first_level_left(visible(), false);
            one.note_the_access_a_read_left(visible());
        });
        assert_eq!(exported_then_read, Some([true, false]));
        let uploaded_over_a_whole_write = levels_written_once(|one| {
            one.note_the_access_a_write_left(visible());
            one.note_the_access_an_upload_of_its_first_level_left(visible());
        });
        assert_eq!(uploaded_over_a_whole_write, Some([true, false]));
    }

    #[test]
    fn a_reader_barriers_from_the_last_known_layout_and_on_macos_reads_an_untracked_one_as_general()
    {
        let Some(texture) = fresh_texture() else {
            println!("Skipping - no GPU device available");
            return;
        };
        let reg = TextureRegistration::new(texture, TextureAccessLeft::never_written());
        let expected_for_an_untracked_texture = if cfg!(target_os = "macos") {
            VulkanLayout::GENERAL
        } else {
            VulkanLayout::UNDEFINED
        };
        assert_eq!(
            reg.layout_a_reader_barriers_from(),
            expected_for_an_untracked_texture
        );
        reg.note_the_access_a_write_left(TextureAccessLeft::visible_to_every_later_command(
            VulkanLayout::SHADER_READ_ONLY_OPTIMAL,
        ));
        assert_eq!(
            reg.layout_a_reader_barriers_from(),
            VulkanLayout::SHADER_READ_ONLY_OPTIMAL
        );
    }

    #[test]
    fn concurrent_updates_dont_tear() {
        let Some(texture) = fresh_texture() else {
            println!("Skipping - no GPU device available");
            return;
        };
        let reg = TextureRegistration::new(texture, TextureAccessLeft::never_written());
        let layouts = [
            VulkanLayout::GENERAL,
            VulkanLayout::SHADER_READ_ONLY_OPTIMAL,
            VulkanLayout::TRANSFER_SRC_OPTIMAL,
            VulkanLayout::TRANSFER_DST_OPTIMAL,
            VulkanLayout::COLOR_ATTACHMENT_OPTIMAL,
        ];
        let handles: Vec<_> = layouts
            .iter()
            .map(|&layout| {
                let reg = reg.clone();
                thread::spawn(move || {
                    for _ in 0..1000 {
                        reg.note_the_access_a_write_left(
                            TextureAccessLeft::visible_to_every_later_command(layout),
                        );
                    }
                })
            })
            .collect();
        for h in handles {
            h.join().expect("thread join");
        }
        // Final value is one of the written layouts — atomic guarantees no torn reads.
        let final_layout = reg.current_layout();
        assert!(
            layouts.contains(&final_layout),
            "final layout {:?} is not one of the written values",
            final_layout
        );
    }
}
