import re
exec(open('~/worktrees/scratch/tat-1095/c3/apply1.py').read().split("RG=G+")[0])
def RX(p,pat,new,n=1):
    s=open(p).read(); s2,k=re.subn(pat,new,s,flags=re.S); assert k>=n,(p,pat,k); open(p,'w').write(s2)
# registration
T='core/context/texture_pools_and_rings/texture_registration.rs'
R(T,('''use std::sync::atomic::{AtomicI32, Ordering};
#[cfg(any(target_os = "linux", target_os = "macos"))]
use streamlib_consumer_rhi::VulkanLayout;
''','''use streamlib_consumer_rhi::VulkanLayout;
'''),('use super::surface_completion_timeline::SurfaceCompletionTimeline;\n','use super::surface_completion_timeline::SurfaceCompletionTimeline;\n#[cfg(any(target_os = "linux", target_os = "macos"))]\nuse super::texture_access_left::TextureAccessLeft;\n'),
('''    /// Last-known Vulkan image layout. Producers update after their
    /// final layout transition; consumers read before issuing their
    /// own barrier and update after.
    ///
    /// Multi-consumer races are tolerated: Vulkan barriers are
    /// serialized by the queue mutex, so the GPU work each consumer
    /// submits is correct regardless of which one wins the atomic
    /// update; the field tracks "best-known stable layout for the
    /// next reader."
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) current_layout: AtomicI32,''','''    /// What the latest submission touching the texture left it in: its
    /// layout, and the stages and accesses the next access waits on. A
    /// writer notes it under the lock it submits under, so it names the
    /// submission the queue runs last.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    access_left: parking_lot::Mutex<TextureAccessLeft>,'''),
('// impls; AtomicI32 is Send+Sync by definition).','// impls; the access left is plain data behind a mutex).'),
('/// Construct a registration with an initial layout.\n','/// Construct a registration of a texture left as `access_left` names.\n'),
('/// Construct a registration with an initial layout whose writes signal\n    /// `completion_timeline`','/// Construct a registration of a texture left as `access_left` names,\n    /// whose writes signal `completion_timeline`'),
('/// Construct a registration with an initial layout of a texture allocated\n    /// to stay in this process','/// Construct a registration, left as `access_left` names, of a texture\n    /// allocated to stay in this process'),
('initial_layout: VulkanLayout','access_left: TextureAccessLeft'),
('Self::with_completion_timeline(texture, initial_layout, None)','Self::with_completion_timeline(texture, access_left, None)'),
('current_layout: AtomicI32::new(initial_layout.0),','access_left: parking_lot::Mutex::new(access_left),'),
('''        if self.handle.is_null() {
            return VulkanLayout::UNDEFINED;
        }
        VulkanLayout(self.host_inner().current_layout.load(Ordering::Acquire))
    }''','''        self.access_left().layout()
    }

    /// What the latest submission touching the texture left it in.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub fn access_left(&self) -> TextureAccessLeft {
        if self.handle.is_null() {
            return TextureAccessLeft::never_written();
        }
        *self.host_inner().access_left.lock()
    }'''),
('''    /// Record a new last-known layout.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub fn update_layout(&self, new_layout: VulkanLayout) {''','''    /// Note what a submission touching the texture outside a pass list left
    /// it in, or what a pass list did.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub fn note_the_access_left(&self, access_left: TextureAccessLeft) {'''),
('''        self.host_inner()
            .current_layout
            .store(new_layout.0, Ordering::Release);''','''        *self.host_inner().access_left.lock() = access_left;'''))
R('core/context/texture_pools_and_rings/mod.rs',('pub mod texture_pool;','#[cfg(any(target_os = "linux", target_os = "macos"))]\npub(crate) mod texture_access_left;\npub mod texture_pool;'))
R('core/context/mod.rs',('pub use texture_pools_and_rings::texture_registration::TextureRegistration;','#[cfg(any(target_os = "linux", target_os = "macos"))]\npub use texture_pools_and_rings::texture_access_left::TextureAccessLeft;\npub use texture_pools_and_rings::texture_registration::TextureRegistration;'))
# GpuContext
for f in ('full_access','limited_access'):
    R(G+f+'.rs',('    /// Register a texture with a declared initial Vulkan image layout.','    /// Register a texture with the layout and the access it was left in.'),
     ('initial_layout: VulkanLayout,','access_left: TextureAccessLeft,'),('texture, initial_layout)','texture, access_left)'),
     ('    /// Update a registered texture\'s tracked layout after a transition.','    /// Note what a submission left a registered texture in: its layout, and\n    /// the access its next reader or writer waits on.'),
     ('id: &str, layout: VulkanLayout)','id: &str, access_left: TextureAccessLeft)'),('_layout(id, layout)','_layout(id, access_left)'))
X=G+'texture_registration.rs'
R(X,('TextureRegistration::new(texture, VulkanLayout::UNDEFINED)','TextureRegistration::new(texture, TextureAccessLeft::never_written())'),
 ('''    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub fn register_texture_with_layout(''','''    /// Register a texture with the layout and the access its last writer left
    /// it in, which the first pass reading it waits on.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub fn register_texture_with_layout('''),
 ('initial_layout: VulkanLayout,','access_left: TextureAccessLeft,'),('(texture, initial_layout)','(texture, access_left)'),
 ('            VulkanLayout::UNDEFINED,\n','            TextureAccessLeft::never_written(),\n'),
 ('registration.update_layout(layout_the_helper_released_in);','registration.note_the_access_left(TextureAccessLeft::visible_to_every_later_command(\n                layout_the_helper_released_in,\n            ));'),
 ('|_| registration.update_layout(layout_the_helper_released_in),','|_| {\n                registration.note_the_access_left(\n                    TextureAccessLeft::visible_to_every_later_command(\n                        layout_the_helper_released_in,\n                    ),\n                )\n            },'),
 ('''    /// Refresh the registration's `current_layout` for a given
    /// `surface_id`. No-op if the surface_id isn't in the cache.
    /// Used by producers after a layout transition''','''    /// Note what a submission left the texture registered for `surface_id`
    /// in. No-op if the surface_id isn't in the cache.
    /// Used by producers after a layout transition'''),
 ('id: &str, layout: VulkanLayout)','id: &str, access_left: TextureAccessLeft)'),('reg.update_layout(layout);','reg.note_the_access_left(access_left);'),
 ('return Ok(TextureRegistration::new(texture, resolved_layout));','return Ok(TextureRegistration::new(\n                    texture,\n                    TextureAccessLeft::visible_to_every_later_command(resolved_layout),\n                ));'))
R(G+'pixel_buffers.rs',('            upload.final_texture_layout,\n        ))','            TextureAccessLeft::visible_to_every_later_command(upload.final_texture_layout),\n        ))'),
 ('self.register_texture_with_layout(surface_id, texture, upload.final_texture_layout);','self.register_texture_with_layout(\n            surface_id,\n            texture,\n            TextureAccessLeft::visible_to_every_later_command(upload.final_texture_layout),\n        );'),
 ('registration.update_layout(upload.final_texture_layout);','registration.note_the_access_left(\n                            TextureAccessLeft::visible_to_every_later_command(\n                                upload.final_texture_layout,\n                            ),\n                        );'))
R(G+'resource_acquisition.rs',('                VulkanLayout::UNDEFINED,\n            );','                TextureAccessLeft::never_written(),\n            );'))
R(G+'mod.rs',('#[cfg(any(target_os = "linux", target_os = "macos"))]\nuse crate::core::rhi::KernelShaderStageMask;','#[cfg(any(target_os = "linux", target_os = "macos"))]\nuse crate::core::context::TextureAccessLeft;\n#[cfg(any(target_os = "linux", target_os = "macos"))]\nuse crate::core::rhi::KernelShaderStageMask;'))
R('core/context/texture_pools_and_rings/texture_ring.rs',('.update_texture_registration_layout(slot.surface_id(), upload.final_texture_layout);','.update_texture_registration_layout(\n                slot.surface_id(),\n                TextureAccessLeft::visible_to_every_later_command(upload.final_texture_layout),\n            );'))
R(G+'surface_export_staging/staging_copy_submission_and_refusals.rs',('settled.registration.update_layout(settled.settled_layout);','settled.registration.note_the_access_left(\n                            TextureAccessLeft::visible_to_every_later_command(\n                                settled.settled_layout,\n                            ),\n                        );'))
C='core/context/surfaces_and_their_stores/surface_color_conversion/'
vis='TextureAccessLeft::visible_to_every_later_command(\n                    VulkanLayout::SHADER_READ_ONLY_OPTIMAL,\n                )'
def rd(l): return f'TextureAccessLeft::read_in(\n                    {l},\n                    VulkanStage::COMPUTE_SHADER,\n                    VulkanAccess::SHADER_SAMPLED_READ,\n                )'
R(C+'mod.rs',('|| destination.update_layout(VulkanLayout::SHADER_READ_ONLY_OPTIMAL),',f'|| destination.note_the_access_left({vis}),'))
R(C+'rgba_texture_conversion_recording.rs',('TextureRegistration::new(texture, layout_the_producer_left_it_in)','TextureRegistration::new(\n                texture,\n                TextureAccessLeft::visible_to_every_later_command(layout_the_producer_left_it_in),\n            )'),
 ('source.update_layout(LAYOUT_THE_IMAGE_TO_IMAGE_KERNEL_SAMPLES_IN);',f'source.note_the_access_left({rd("LAYOUT_THE_IMAGE_TO_IMAGE_KERNEL_SAMPLES_IN")});'),
 ('destination.update_layout(VulkanLayout::SHADER_READ_ONLY_OPTIMAL);',f'destination.note_the_access_left({vis});'))
for f in ('yuyv_pixel_buffer_conversion_recording','adopted_nv12_iosurface_conversion_recording'):
    R(C+f+'.rs',('|| source.update_layout(LAYOUT_THE_CONVERSION_SAMPLES_IN),',f'|| source.note_the_access_left({rd("LAYOUT_THE_CONVERSION_SAMPLES_IN")}),'))
R(C+'yuyv_pixel_buffer_conversion_recording.rs',('''                    VulkanStage::HOST,
                    VulkanAccess::SHADER_WRITE,
                    VulkanAccess::HOST_READ,''','''                    VulkanStage::ALL_COMMANDS | VulkanStage::HOST,
                    VulkanAccess::SHADER_WRITE,
                    VulkanAccess::MEMORY_READ | VulkanAccess::HOST_READ,'''))
R('core/context/surfaces_and_their_stores/rgba_or_bgra_image_frame_to_pooled_rgba_conversion_stage.rs',('registration.update_layout(LAYOUT_THE_IMAGE_TO_IMAGE_KERNEL_SAMPLES_IN);',f'registration.note_the_access_left({rd("LAYOUT_THE_IMAGE_TO_IMAGE_KERNEL_SAMPLES_IN")});'))
R('core/context/capture_and_playback_devices/captured_video_frame_to_pooled_rgba_conversion_stage.rs',('.record_buffer_barrier_before_a_host_read(&pooled_pixel_buffer)','.record_buffer_barrier_publishing_a_transfer_write(&pooled_pixel_buffer)'),('pixel-buffer host-read barrier','pixel-buffer publishing barrier'))
# fixture
F='../../../packages/test-fixtures/nodes/escalate_smoke_test_node.rs'
R(F,('#[cfg(target_os = "linux")]\nuse streamlib::engine_internal::sdk::rhi::VulkanLayout;','#[cfg(target_os = "linux")]\nuse streamlib::engine_internal::sdk::context::TextureAccessLeft;\n#[cfg(target_os = "linux")]\nuse streamlib::engine_internal::sdk::rhi::VulkanLayout;'),
 ('        VulkanLayout::SHADER_READ_ONLY_OPTIMAL,\n    );','        TextureAccessLeft::visible_to_every_later_command(VulkanLayout::SHADER_READ_ONLY_OPTIMAL),\n    );'))
# recorder
V='vulkan/rhi/command_recording_and_sync/vulkan_command_recorder/'
cut(V+'command_recorder_clears.rs','    /// Clear every mip level of every layer of `texture` to `value`, the\n','    /// `texture`\'s image and every subresource','''    /// Record `barriers`, which leave every level and layer of `texture` in
    /// `TRANSFER_DST_OPTIMAL`, then clear each to `value` and leave it there.
    /// Refused before anything is recorded for a texture with no image, one
    /// allocated without `copy_dst` usage, and a value of the other aspect
    /// than its format.
    #[tracing::instrument(level = "trace", skip(self, texture, barriers), fields(label = %self.label))]
    pub(crate) fn record_clear_of_a_whole_texture_behind_its_barriers(
        &mut self,
        texture: &Texture,
        value: WholeTextureClearedTo,
        barriers: &BarrierBatch,
    ) -> Result<()> {
        let (image, every_subresource) = self.refuse_a_clear_it_cannot_record(texture, value)?;
        self.record_barrier_batch(barriers)?;
        self.record_the_clear(image, every_subresource, value);
        Ok(())
    }

''')
R(V+'command_recorder_clears.rs',('use super::*;\n','use super::*;\nuse crate::vulkan::rhi::BarrierBatch;\n'),('record_clear_of_a_whole_texture"','record_clear_of_a_whole_texture_behind_its_barriers"'),('record_clear_of_a_whole_texture: ','record_clear_of_a_whole_texture_behind_its_barriers: '))
M=V+'command_recorder_mip_chain.rs'
R(M,('''    /// Blit each level of `texture`'s `image` below''','''    /// Record `barriers`, which leave level 0 of every layer of `texture` in
    /// `TRANSFER_SRC_OPTIMAL` and every level below it in
    /// `TRANSFER_DST_OPTIMAL`, then fill each level below level 0 from the one
    /// above it. Each level but the last is left in `TRANSFER_SRC_OPTIMAL`,
    /// read by the blit below it, and the last in `TRANSFER_DST_OPTIMAL`.
    /// Refused before anything is recorded as
    /// [`Self::record_mip_chain_from_its_first_level`] refuses.
    #[tracing::instrument(level = "trace", skip(self, texture, barriers), fields(label = %self.label))]
    pub(crate) fn record_mip_chain_fill_behind_its_barriers(
        &mut self,
        texture: &Texture,
        barriers: &BarrierBatch,
    ) -> Result<()> {
        self.expect_recording("record_mip_chain_fill_behind_its_barriers")?;
        let image = self.refuse_a_mip_fill_it_cannot_record(
            texture,
            VulkanLayout::TRANSFER_SRC_OPTIMAL,
            VulkanLayout::TRANSFER_DST_OPTIMAL,
        )?;
        self.record_barrier_batch(barriers)?;
        self.record_mip_chain_blits_between_its_levels(texture, image);
        Ok(())
    }

    /// Blit each level of `texture`'s `image` below'''))
H=V+'rhi_command_recorder_handle.rs'
cut(H,'    /// Clear every level and layer of `texture`, in `layout_now`','    /// Fill every mip level of `texture` below level 0')
R(H,('its attachments\' entry barriers, its rendering\n    /// scope and its draw. A refused pass records nothing.','then `barriers`, which\n    /// leave each target\'s drawn level in its attachment layout, its\n    /// rendering scope and its draw. A refused pass records nothing.'),
 ('''        draw: crate::vulkan::rhi::OffscreenDraw,
    ) -> Result<()> {''','''        draw: crate::vulkan::rhi::OffscreenDraw,
        barriers: &crate::vulkan::rhi::BarrierBatch,
    ) -> Result<()> {'''),('            extent,\n            draw,\n        )','            extent,\n            draw,\n            barriers,\n        )'))
D=V+'command_recorder_dispatch_and_submission.rs'
R(D,('::record_offscreen_pass`].','::record_offscreen_pass_behind_its_barriers`].'),('''        draw: crate::vulkan::rhi::OffscreenDraw,
    ) -> Result<()> {''','''        draw: crate::vulkan::rhi::OffscreenDraw,
        barriers: &crate::vulkan::rhi::BarrierBatch,
    ) -> Result<()> {'''),
 ('''        draw_bindings.kernel().host_inner().record_offscreen_pass(
            self.command_buffer,
            slot,
            staged,
            color_targets,
            depth_target,
            extent,
            draw,
        )''','''        draw_bindings
            .kernel()
            .host_inner()
            .record_offscreen_pass_behind_its_barriers(
                self.command_buffer,
                slot,
                staged,
                color_targets,
                depth_target,
                extent,
                draw,
                || self.record_barrier_batch(barriers),
            )'''))
O='vulkan/rhi/kernels/vulkan_graphics_kernel/offscreen_drawing.rs'
print("ok")
