import subprocess,sys,os,re
R=os.path.expanduser('~/worktrees/tat-1095/runtime/streamlib-engine/src/')
G='core/context/gpu_context/'; S='core/context/surfaces_and_their_stores/'; P='core/compiler/compiler_ops/subprocess_escalate/'
NW='TextureAccessLeft::never_written()'
C='surface_color_conversion/'
L={
'pixbuf':(G+'pixel_buffers.rs','for registration in &written {','for registration in written.iter().take(0) {','test(a_list_samples_what_a_pixel_buffer_copy)'),
'convdst':(S+C+'mod.rs','destination.note_the_access_left(TextureAccessLeft','drop(TextureAccessLeft','test(a_list_samples_what_a_color_conversion)'),
'convsrc':(S+C+'yuyv_pixel_buffer_conversion_recording.rs','source.note_the_access_left(TextureAccessLeft::read_in(','drop(TextureAccessLeft::read_in(','test(a_list_samples_a_texture_a_color)'),
'staging':(G+'surface_export_staging/staging_copy_submission_and_refusals.rs','settled.registration.note_the_access_left(','drop(','test(a_list_waits_for_a_staging)'),
'acqback':(G+'texture_registration.rs','            |_| {\n                registration.note_the_access_left(','            |_| {\n                drop(','test(a_list_samples_a_texture_acquired) | test(acquired_back)'),
'rgbadst':(S+C+'rgba_texture_conversion_recording.rs','destination.note_the_access_left(','drop(','test(a_pass_list_samples_what_an_rgba)'),
'import':(G+'texture_registration.rs','TextureAccessLeft::visible_to_every_later_command(resolved_layout)','{ let _ = resolved_layout; '+NW+' }','test(a_pass_list_samples_what_an_rgba)'),
'ring':('core/context/texture_pools_and_rings/texture_ring.rs','self.gpu.note_the_access_left_on_a_registered_texture(','let _ = (','test(a_pass_list_samples_what_an_upload)'),
'stage':(S+'rgba_or_bgra_image_frame_to_pooled_rgba_conversion_stage.rs','registration.note_the_access_left(TextureAccessLeft::read_in(','drop(TextureAccessLeft::read_in(','test(a_pass_list_samples_the_texture_a_conversion_read)'),
'upload':(G+'pixel_buffers.rs','            TextureAccessLeft::visible_to_every_later_command(upload.final_texture_layout),\n        );\n        Ok(())','            { let _ = upload; '+NW+' },\n        );\n        Ok(())','test(a_list_samples_a_pixel_buffer_uploaded)'),
'fallback':(G+'pixel_buffers.rs','            TextureAccessLeft::visible_to_every_later_command(upload.final_texture_layout),\n        ))','            { let _ = upload; '+NW+' },\n        ))','test(a_list_samples_a_pixel_buffer_uploaded)'),
'rtstage':(P+'ray_tracing/linux_and_macos.rs','VulkanStage::RAY_TRACING_SHADER','VulkanStage::COMPUTE_SHADER','test(a_trace) | test(waits_for_a_trace)'),
'tracenote':(P+'surface_bound_kernel_binding.rs','.note_the_access_left(bound.left_by_the_run.into())','.note_the_access_left(crate::core::context::TextureAccessLeft::visible_to_every_later_command(bound.left_by_the_run.layout))','test(a_trace) | test(waits_for_a_trace)'),
'traceentry':(P+'surface_bound_kernel_binding.rs','                    barrier.src,\n','                    { let _ = barrier.src; crate::vulkan::rhi::StagesAndAccesses::NOTHING },\n','test(a_trace) | test(waits_for_a_trace)'),
'closing':(G+'pass_recording.rs','.record_barrier_batch(&compiled.closing_barriers)?','.record_barrier_batch(&BarrierBatch { images: Vec::new(), buffers: Vec::new() })?','test(a_list_samples_the_export)'),
'before':(G+'render_graph_of_the_lowered_passes.rs','                .copied()\n                .unwrap_or_else(','                .copied()\n                .filter(|_| false)\n                .unwrap_or_else(','test(subprocess_escalate::graphics) | test(pass_list) | test(compile_point)'),
'holds':(G+'pass_recording.rs','let records_the_same = compiled_now.records_what(&self.compiled);','let records_the_same = true | compiled_now.records_what(&self.compiled);','test(subprocess_escalate::graphics) | test(pass_list) | test(compile_point)'),
'host':(S+C+'yuyv_pixel_buffer_conversion_recording.rs','VulkanStage::ALL_COMMANDS | VulkanStage::HOST','VulkanStage::ALL_COMMANDS','test(yuyv)'),
'foreign':(G+'render_graph_compile/subresource_states.rs','        Self::written_in(layout, StagesAndAccesses::NOTHING)','        Self::visible_to_every_later_command(layout)','test(render_graph_compile)'),
'slice':(G+'pass_lowering/accesses_of_a_lowered_pass.rs','leaves_texels_alone: a_draw_leaves_texels_alone(access, resource, &pass.kind),','leaves_texels_alone: { let _ = a_draw_leaves_texels_alone(access, resource, &pass.kind); false },','test(a_draw_over_one_slice)'),
'slicescope':(G+'render_graph_compile/mod.rs','discards: scope.discards && !self.leaves_texels_alone,','discards: scope.discards,','test(render_graph_compile)'),
'bufentry':(G+'render_graph_of_the_lowered_passes.rs','            buffer.usages().contains(BufferUsages::STORAGE)\n','            false && buffer.usages().contains(BufferUsages::STORAGE)\n','test(a_list_reads_the_buffer_a_dispatch)'),
'pixentry':(G+'render_graph_of_the_lowered_passes.rs','    let entry = if written_by_dispatches_or_copies {','    let entry = if matches!(access.resource, BoundResource::PixelBuffer(_)) { SubresourceState::written_outside_every_queue(VulkanLayout::UNDEFINED) } else if written_by_dispatches_or_copies {','test(a_list_copies_the_pixel_buffer)'),
'tracebuf':('vulkan/rhi/kernels/vulkan_ray_tracing_kernel/ray_tracing_kernel_trace_recording.rs','if !bound_buffers.is_empty() {','if false && !bound_buffers.is_empty() {','test(a_pass_list_reads_the_buffer_a_trace)'),
'pixbufscope':('vulkan/rhi/device/vulkan_device/ownership_transfer_and_uploads.rs','            .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)\n            .dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)\n            .dst_access_mask(vk::AccessFlags2::MEMORY_READ | vk::AccessFlags2::MEMORY_WRITE)\n','            .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)\n            .dst_stage_mask(vk::PipelineStageFlags2::VERTEX_SHADER)\n            .dst_access_mask(vk::AccessFlags2::SHADER_SAMPLED_READ)\n','test(a_list_samples_what_a_pixel_buffer_copy)'),
'acqbackscope':('vulkan/rhi/device/vulkan_device/ownership_transfer_and_uploads.rs','            .src_access_mask(vk::AccessFlags2::empty())\n            .dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)\n            .dst_access_mask(vk::AccessFlags2::MEMORY_READ | vk::AccessFlags2::MEMORY_WRITE)\n','            .src_access_mask(vk::AccessFlags2::empty())\n            .dst_stage_mask(vk::PipelineStageFlags2::VERTEX_SHADER)\n            .dst_access_mask(vk::AccessFlags2::SHADER_SAMPLED_READ)\n','test(a_list_samples_a_texture_acquired)'),
'convdstscope':(S+C+'mod.rs','                    VulkanLayout::SHADER_READ_ONLY_OPTIMAL,\n                    VulkanStage::COMPUTE_SHADER,\n                    VulkanStage::ALL_COMMANDS,\n','                    VulkanLayout::SHADER_READ_ONLY_OPTIMAL,\n                    VulkanStage::COMPUTE_SHADER,\n                    VulkanStage::VERTEX_SHADER,\n','test(a_list_samples_what_a_color_conversion)'),
'rgbadstscope':(S+C+'rgba_texture_conversion_recording.rs','                    VulkanLayout::SHADER_READ_ONLY_OPTIMAL,\n                    VulkanStage::COMPUTE_SHADER,\n                    VulkanStage::ALL_COMMANDS,\n','                    VulkanLayout::SHADER_READ_ONLY_OPTIMAL,\n                    VulkanStage::COMPUTE_SHADER,\n                    VulkanStage::VERTEX_SHADER,\n','test(a_pass_list_samples_what_an_rgba)'),
'kindname':(G+'render_graph_compile/scope_of_an_access.rs','Some(VulkanLayout::SHADER_READ_ONLY_OPTIMAL)','is_an_image.then_some(VulkanLayout::SHADER_READ_ONLY_OPTIMAL)','test(render_graph_compile)'),
'hostfull':(S+C+'yuyv_pixel_buffer_conversion_recording.rs','VulkanStage::ALL_COMMANDS | VulkanStage::HOST,\n                    VulkanAccess::SHADER_WRITE,\n                    VulkanAccess::MEMORY_READ | VulkanAccess::HOST_READ','VulkanStage::ALL_COMMANDS,\n                    VulkanAccess::SHADER_WRITE,\n                    VulkanAccess::MEMORY_READ','test(yuyv) | test(outside_it_left)'),
'hostnarrow':(S+C+'yuyv_pixel_buffer_conversion_recording.rs','VulkanStage::ALL_COMMANDS | VulkanStage::HOST,\n                    VulkanAccess::SHADER_WRITE,\n                    VulkanAccess::MEMORY_READ | VulkanAccess::HOST_READ','VulkanStage::HOST,\n                    VulkanAccess::SHADER_WRITE,\n                    VulkanAccess::HOST_READ','test(yuyv) | test(outside_it_left)'),
}
names=sys.argv[1:] or list(L)
for n in names:  # every pattern must match exactly once before anything runs
    f,o,_,_=L[n]; c=open(R+f).read().count(o); assert c==1,(n,c)
sc=os.path.expanduser('~/worktrees/scratch/tat-1095/')
for n in names:
    f,o,w,flt=L[n]
    env=dict(os.environ,ENVV='STREAMLIB_VULKAN_SYNC_VALIDATION=1'+(' STREAMLIB_VULKAN_VALIDATION_ABORT_ON_ERROR=1' if os.environ.get('ABORT') else ''),FEAT='--features=streamlib-engine/hardware-tests')
    subprocess.run([sc+'revert.sh',n,f,o,w,flt],env=env,stdout=subprocess.DEVNULL)
    log=open(os.path.expanduser(f'~/worktrees/logs/tat-1095-revert-{n}.log')).read()
    print('#',n,(re.findall(r'Summary.*',log) or re.findall(r'^error.*(?:\n.*){6}',log,re.M)[:3] or ['no summary'])[-1])
    print('   ',' | '.join(sorted({x.split('::')[-1] for x in re.findall(r'^\s+(?:FAIL|SIGABRT|TIMEOUT) .*',log,re.M)}))[:700])
    for m in sorted({x[:330] for x in re.findall(r"panicked at .*\n(.*(?:\n.*)?)",log)})[:3]: print('      >',m.replace('\n',' '))
    for m in sorted({x[:900] for x in re.findall(r'ABORT_ON_ERROR is set — (.*)',log)})[:3]: print('      *',m)
    for m in sorted(set(re.findall(r'SYNC-HAZARD-[A-Z-]+|VUID-[A-Za-z0-9-]+',log)))[:4]: print('      !',m)
    sys.stdout.flush()
