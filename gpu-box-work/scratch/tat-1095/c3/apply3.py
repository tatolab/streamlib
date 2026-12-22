exec(open('~/worktrees/scratch/tat-1095/c3/apply1.py').read().split("RG=G+")[0])
O='vulkan/rhi/kernels/vulkan_graphics_kernel/offscreen_drawing.rs'
R(O,('''    /// several passes records each with [`Self::record_offscreen_pass`] into
    /// one command buffer instead, and waits once.''','''    /// several passes records each with
    /// [`Self::record_offscreen_pass_behind_its_barriers`] into one command
    /// buffer instead, and waits once.
    ///
    /// Each attachment enters behind a barrier on every prior stage and
    /// write. A cleared attachment enters from UNDEFINED, discarding what it
    /// held; a kept one enters from the layout its start names, and the draw
    /// goes over its pixels. The targets are left in
    /// `COLOR_ATTACHMENT_OPTIMAL` and `DEPTH_STENCIL_ATTACHMENT_OPTIMAL`,
    /// which the caller tracks.
    ///
    /// A color target draws into one mip level, its `mip_level`, but the entry
    /// barrier covers every level, so the one layout the caller tracks stays
    /// true of each. That is why a texture with a mip chain is refused
    /// [`OffscreenAttachmentStart::ClearTo`], whose UNDEFINED entry would
    /// discard the levels the draw leaves alone, and clears its drawn level
    /// with [`OffscreenAttachmentStart::ClearLevelTo`], which names the layout
    /// every level is in now.'''))
cut(O,'    /// Record one offscreen pass into `command_buffer`, which the caller has\n','    /// `draw`, its viewport and scissor','''    /// Record one offscreen pass into `command_buffer`, which the caller has
    /// begun and submits: whatever `record_its_barriers` records, which
    /// leaves each target's drawn level in its attachment layout with its
    /// earlier accesses waited on, then the rendering scope, and the bind and
    /// draw through slot `frame_index` of the descriptor ring. The layout each
    /// start names is not read, and each drawn level is left in its attachment
    /// layout.
    ///
    /// The targets and the staged state are checked before anything is
    /// recorded, so a refused pass leaves the command buffer as it found it:
    /// the color targets [`Self::resolve_the_color_targets`] takes and the
    /// depth target [`Self::depth_attachment_of`] takes.
    #[expect(
        clippy::too_many_arguments,
        reason = "the pass's command buffer, ring slot, staged state, targets, extent, draw and barriers"
    )]
    pub(crate) fn record_offscreen_pass_behind_its_barriers(
        &self,
        command_buffer: vk::CommandBuffer,
        frame_index: u32,
        staged: PendingState,
        color_targets: &[OffscreenColorTarget<'_>],
        depth_target: Option<OffscreenDepthTarget<'_>>,
        extent: (u32, u32),
        draw: OffscreenDraw,
        record_its_barriers: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let color_attachments = self.resolve_the_color_targets(color_targets, extent)?;
        let depth_attachment = self.depth_attachment_of(depth_target.as_ref(), extent)?;
        let offscreen_draw = Self::draw_over_the_whole_extent(draw, extent);
        let pending = self.check_the_staged_state_for(frame_index, staged, &offscreen_draw)?;
        record_its_barriers()?;
        self.record_the_rendering_scope(
            command_buffer,
            frame_index,
            &pending,
            &color_attachments,
            depth_attachment.as_ref(),
            extent,
            offscreen_draw,
        );
        Ok(())
    }

''')
R(O,('''    /// [`Self::record_offscreen_pass`] of attachments already resolved and
    /// checked, refusing only staged state the draw is missing.''','''    /// Record the pass of [`Self::offscreen_render`], its attachments already
    /// resolved and checked: each one's entry barrier, then the rendering
    /// scope, refusing only staged state the draw is missing.'''))
R('vulkan/rhi/kernels/vulkan_graphics_kernel/mod.rs',('[`VulkanGraphicsKernelInner::record_offscreen_pass`]','[`VulkanGraphicsKernelInner::record_offscreen_pass_behind_its_barriers`]'))
# copies
S='core/context/surfaces_and_their_stores/surface_to_surface_copy.rs'
cut(S,'    /// Refuse a source texture never written, which holds no pixels to copy:','    fn resolve_destination(')
cut(S,'/// The layout the recording of a pass list left each texture\'s image in so','fn destination_takes_no_write_back','''/// Record the copy the two backings need, each texture in the transfer
/// layout its side of a copy is read or written in, behind the barriers of
/// the pass list recording it.
fn record_surface_to_surface_copy(
    recorder: &mut RhiCommandRecorder,
    source: &SurfaceToSurfaceCopyEndpoint,
    destination: &SurfaceToSurfaceCopyEndpoint,
) -> Result<()> {
    let (pixel_width, pixel_height) = source.pixel_extent;
    let whole_image = ImageCopyRegion::tightly_packed(pixel_width, pixel_height);
    match (&source.backing, &destination.backing) {
        (
            ResolvedSurfaceBacking::PixelBuffer(source_buffer),
            ResolvedSurfaceBacking::PixelBuffer(destination_buffer),
        ) => recorder.record_copy_buffer_to_buffer(
            source_buffer,
            destination_buffer,
            source_buffer.plane_size(0),
        ),
        (
            ResolvedSurfaceBacking::PixelBuffer(source_buffer),
            ResolvedSurfaceBacking::RegisteredTexture(destination_registration),
        ) => recorder.record_copy_buffer_to_image(
            source_buffer,
            destination_registration.texture(),
            VulkanLayout::TRANSFER_DST_OPTIMAL,
            whole_image,
        ),
        (
            ResolvedSurfaceBacking::RegisteredTexture(source_registration),
            ResolvedSurfaceBacking::PixelBuffer(destination_buffer),
        ) => recorder.record_copy_image_to_buffer(
            source_registration.texture(),
            VulkanLayout::TRANSFER_SRC_OPTIMAL,
            destination_buffer,
            whole_image,
        ),
        (
            ResolvedSurfaceBacking::RegisteredTexture(source_registration),
            ResolvedSurfaceBacking::RegisteredTexture(destination_registration),
        ) => recorder
            .host_inner_mut()
            .record_copy_image_to_image_in_transfer_layouts(
                source_registration.texture(),
                destination_registration.texture(),
            ),
        // `resolve` refuses a storage buffer by its pixel format before any
        // copy is recorded; this names it again rather than copying bytes as
        // an image.
        (ResolvedSurfaceBacking::StorageBuffer(_), _) => {
            Err(ResolvedSurfaceBacking::refusal_of_pixels_from_a_storage_buffer(&source.surface_id))
        }
        (_, ResolvedSurfaceBacking::StorageBuffer(_)) => Err(
            ResolvedSurfaceBacking::refusal_of_pixels_from_a_storage_buffer(
                &destination.surface_id,
            ),
        ),
    }
}

''')
cut(S,'    /// Record the copy in its pass list\'s recording, each texture it names','impl GpuContext {','''    /// Refuse, before its barriers are recorded, a copy between two textures
    /// that no recorder may record. Whether the source holds pixels is the
    /// render graph's to refuse, which knows what the passes ahead of the copy
    /// wrote.
    pub(crate) fn refuse_what_no_recorder_copies(
        &self,
        recorder: &mut RhiCommandRecorder,
    ) -> Result<()> {
        let (Some((_, source)), Some((_, destination))) =
            (self.source_texture(), self.destination_texture())
        else {
            return Ok(());
        };
        recorder
            .host_inner_mut()
            .refuse_an_image_to_image_copy_it_cannot_record(
                source.texture(),
                VulkanLayout::TRANSFER_SRC_OPTIMAL,
                destination.texture(),
            )
    }

    /// Record the copy behind its pass's barriers, which left each texture it
    /// names in the transfer layout its side is copied in.
    pub(crate) fn record_in_the_transfer_layouts(
        &self,
        recorder: &mut RhiCommandRecorder,
    ) -> Result<()> {
        record_surface_to_surface_copy(recorder, &self.source, &self.destination)
    }
}

''')
R(S,('use crate::core::context::texture_pools_and_rings::texture_registration::TextureLayoutSettledByThisCopy;\n',''))
print('ok')
