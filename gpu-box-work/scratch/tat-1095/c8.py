import re,os
R=os.path.expanduser('~/worktrees/tat-1095-draft/runtime/streamlib-engine/src/')
K=R+'vulkan/rhi/kernels/vulkan_graphics_kernel/'; CR=R+'vulkan/rhi/command_recording_and_sync/vulkan_command_recorder/'
rd=lambda p:open(p).read()
def wr(p,s): open(p,'w').write(s)
def E(p,*prs):
    s=rd(p)
    for a,b in prs:
        assert s.count(a)==1,(p,s.count(a),a); s=s.replace(a,b)
    wr(p,s)
def cut(s,a,b,new=''):
    assert s.count(a)==1,(s.count(a),a); i=s.index(a); j=s.index(b,i); return s[:i]+new+s[j:]
# --- the kernel
p=K+'offscreen_drawing.rs'; s=rd(p)
s=cut(s,'    /// Render into one or more offscreen color attachments, and the depth','    /// Check one offscreen pass and flush its staged state')
s=cut(s,'    /// Record the pass of [`Self::offscreen_render`], already checked: each','    /// Begin the rendering scope `pass` is the first of')
s=cut(s,'    fn offscreen_scaffold(&self)','    fn flush_descriptor_writes(')
s=cut(s,'#[derive(Clone, Copy)]\nstruct OffscreenScaffoldHandles','#[derive(Clone, Copy)]\nenum DrawKind')
s=s.replace('use crate::vulkan::rhi::device::host_waits_on_gpu_work::HostWaitsOnGpuWorkTimed;\n','').replace('''use super::offscreen_attachment_entry::{
    ResolvedColorAttachment, ResolvedDepthAttachment, attachment_entry_barrier,
    layout_the_attachment_enters_from,
};''','use super::offscreen_attachment_entry::{ResolvedColorAttachment, ResolvedDepthAttachment};').replace('OffscreenScaffold, ','').replace('\nuse super::pipeline_creation::{allocate_command_buffer, create_command_pool};\n','')
wr(p,s)
p=K+'offscreen_attachment_entry.rs'; s=rd(p)
i=s.index('/// The layout an attachment\'s entry barrier leaves'); s=s[:i].rstrip()+'\n'
wr(p,s)
p=K+'mod.rs'; s=rd(p)
s=s.replace('''//! A draw stages a descriptor-ring slot through the `set_*` setters, then
//! renders into offscreen color attachments with
//! [`VulkanGraphicsKernel::offscreen_render`], which owns its command buffer,
//! the render-pass scope and the submit. Layout transitions on inputs stay the
//! caller's.''','''//! A draw stages its bindings on the value [`VulkanGraphicsKernel::begin_draw`]
//! answers, and a [`crate::vulkan::rhi::RhiCommandRecorder`] records it: the
//! kernel records and submits nothing of its own. Layout transitions on inputs
//! stay the caller's.''').replace("exposes typed setters by slot","exposes typed setters by draw")
s=cut(s,'    /// Per-slot pending state for staged setters','    /// The bytes each uniform buffer the shaders declare')
s=s.replace('''    /// sets: its own offscreen renders', and those of each command recorder
    /// that recorded a pass of it.''','''    /// sets, noted by each command recorder that recorded a pass of it.''')
s=cut(s,'struct OffscreenScaffold {','/// One color attachment for')
s=s.replace('for [`VulkanGraphicsKernel::offscreen_render`]','of an offscreen pass')
s=cut(s,'    /// Bind a sampled texture at `(frame_index, binding)`, read','    /// Stage a sampled texture into')
s=cut(s,'    /// Bind a storage buffer at `(frame_index, binding)`; see','    /// Stage a storage buffer into')
s=cut(s,'    /// Bind a uniform buffer at `(frame_index, binding)`: a\n    /// [`crate::core::rhi::Buffer`] created for uniforms.\n    pub(crate)','    fn stage_uniform_buffer(')
s=cut(s,'    /// Bind a storage image at `(frame_index, binding)`; see','    /// Stage a storage image into')
s=cut(s,'    /// Fill the uniform buffer at `(frame_index, binding)` with `bytes`, at\n','    /// Fill the buffer this kernel holds')
s=cut(s,'    /// Stage push constants for `frame_index`; see','    /// Stage push constants into')
s=cut(s,'    /// Convenience: stage a `Copy` value','    /// Stage a vertex buffer into')
s=cut(s,'    /// Bind an index buffer at `frame_index`; see','    /// Stage an index buffer into')
s=cut(s,'    fn with_slot<R>(','}\n\nimpl Drop for VulkanGraphicsKernelInner')
s=s.replace('        Ok(())\n    }\n\n}\n\nimpl Drop for V','        Ok(())\n    }\n}\n\nimpl Drop for V')
s=cut(s,'            if let Some(scaffold) = self.offscreen','            self.device\n                .destroy_descriptor_pool')
s=s.replace('''//   - `descriptor_sets[i]` is logically owned by frame slot `i`; serialized
//     across threads by `pending` mutex.
//   - `offscreen` scaffold is fence-protected for serial use.
''','''//   - `descriptor_sets[i]` is owned by whichever recording draws through slot
//     `i`, which its caller answers for.
''')
s=cut(s,'    pub fn set_sampled_texture(\n','    /// The bytes the uniform buffer at `binding` holds, as the shaders lay it\n    /// out; `None` for a binding that is no uniform buffer.\n    pub fn')
s=cut(s,'    /// Fill the uniform buffer at `(frame_index, binding)` with `bytes` and','    /// Refuse filling the uniform buffer at `binding` with `len` bytes; see')
s=cut(s,'    /// Bind a uniform buffer (UBO) at','}\n\nimpl Clone for VulkanGraphicsKernel').replace('refuse_a_short_uniform_fill(binding, len)\n    }\n\n}','refuse_a_short_uniform_fill(binding, len)\n    }\n}')
s=s.replace('pub(crate) use staged_kernel_bindings::StagedKernelBindings;','pub use staged_kernel_bindings::StagedKernelBindings;')
s=s.replace('''/// What a rendering scope leaves of an attachment as it ends.''','''impl<V> OffscreenAttachmentStart<V> {
    /// The layout an attachment starting so enters its pass from: UNDEFINED
    /// for one the pass clears whole, which discards what it held, and the
    /// layout it is in for any other.
    pub(crate) fn layout_it_enters_from(&self) -> VulkanLayout {
        match self {
            Self::ClearTo(_) => VulkanLayout::UNDEFINED,
            Self::Keep { layout_now }
            | Self::ClearLevelTo { layout_now, .. }
            | Self::DontCare { layout_now } => *layout_now,
        }
    }
}

/// What a rendering scope leaves of an attachment as it ends.''')
wr(p,s)
p=K+'staged_kernel_bindings.rs'; s=rd(p)
s=s.replace('pub(crate) struct','pub struct').replace('pub(crate) fn','pub fn').replace('pub fn staged_through_slot','pub(crate) fn staged_through_slot').replace('''    /// Stage one draw of this kernel apart from the kernel's own staging.
''','''    /// Stage one draw of this kernel, apart from every other.
''')
s=s.replace('''    /// Bind `texture` as element''','''    /// Bind `texture` as the sampled texture at `binding`.
    pub fn set_sampled_texture(&mut self, binding: u32, texture: &Texture) -> Result<()> {
        self.set_sampled_texture_element(binding, 0, texture)
    }

    /// Bind `texture` as element''')
s=s.replace('''    /// Bind the vertex buffer the pipeline's''','''    /// Stage the bytes of `value` as this draw's push constants, its size
    /// exactly the kernel's declared one.
    pub fn set_push_constants_value<T: Copy>(&mut self, value: &T) -> Result<()> {
        // SAFETY: `value` is a live `T`, read as its own bytes.
        let bytes = unsafe {
            std::slice::from_raw_parts(std::ptr::from_ref(value).cast::<u8>(), size_of::<T>())
        };
        self.set_push_constants(bytes)
    }

    /// Bind the vertex buffer the pipeline's''')
wr(p,s)
E(K+'descriptor_ring_of_its_own.rs',
 ('ring, the pool they are allocated from and each slot\'s staged state.','ring, and the pool they are allocated from.'),
 ('    pub(super) pending: Vec<PendingState>,\n',''),
 ('            pending: (0..descriptor_sets_in_flight)\n                .map(|_| PendingState::new())\n                .collect(),\n',''),
 ('            pending,\n',''),('            pending: Mutex::new(pending),\n            offscreen: Mutex::new(None),\n',''),
 ('            queue: self.queue,\n            queue_family_index: self.queue_family_index,\n',''),
 ('use super::{PendingState, VulkanGraphicsKernel,','use super::{VulkanGraphicsKernel,'))
E(K+'kernel_construction.rs',('            pending: Mutex::new(pending),\n            offscreen: Mutex::new(None),\n',''),('            queue,\n            queue_family_index,\n',''))
s=rd(K+'mod.rs'); s=s.replace('    queue: vk::Queue,\n    queue_family_index: u32,\n','',1); wr(K+'mod.rs',s)
p=K+'pipeline_creation.rs'; s=rd(p); s=cut(s,'pub(super) fn create_command_pool(','pub(super) fn create_graphics_pipeline_with_cache('); wr(p,s)
wr(K+'tests/offscreen_attachment_entry_layouts.rs', rd(K+'tests/offscreen_attachment_entry_layouts.rs').replace('use vulkanalia::vk;\n\n','').replace('use super::super::offscreen_attachment_entry::layout_the_attachment_enters_from;\n','').replace('vk::ImageLayout::','VulkanLayout::'))
p=K+'tests/offscreen_attachment_entry_layouts.rs'; s=rd(p)
s=re.sub(r'layout_the_attachment_enters_from\(&(OffscreenAttachmentStart.*?)\),\n        Vulkan',r'\1.layout_it_enters_from(),\n        Vulkan',s,flags=re.S); wr(p,s)
# --- the recorder
wr(CR+'command_recorder_offscreen_draw.rs','''// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One offscreen draw recorded on its own, behind barriers that wait on every
//! earlier command, for a caller that tracks no more than its targets' layouts.

use super::*;
use crate::vulkan::rhi::{
    AttachmentStore, BarrierBatch, OffscreenAttachmentStart, OffscreenColorTarget,
    OffscreenDepthTarget, OffscreenDraw, StagedKernelBindings, StagesAndAccesses,
};

/// The descriptor-ring slot a draw recorded on its own goes through.
const SLOT_OF_A_DRAW_ON_ITS_OWN: u32 = 0;

/// Every earlier write, at every stage: a pool slot can be handed back while a
/// reader's submission is still in flight.
const EVERY_EARLIER_COMMAND: StagesAndAccesses =
    StagesAndAccesses::of(VulkanStage::ALL_COMMANDS, VulkanAccess::MEMORY_WRITE);

/// The barrier an attachment starting as `start` enters its pass behind, over
/// the whole of `texture`, so its levels and layers keep one layout.
fn entry_barrier<V>(
    texture: &Texture,
    start: &OffscreenAttachmentStart<V>,
    drawn_at: VulkanStage,
    read_and_written: (VulkanAccess, VulkanAccess),
    drawn_in: VulkanLayout,
) -> Option<crate::vulkan::rhi::ImageBarrierOfABatch> {
    let (read, written) = read_and_written;
    let accesses = match start {
        OffscreenAttachmentStart::Keep { .. } => read | written,
        _ => written,
    };
    one_barrier_over_the_whole_of(
        texture,
        EVERY_EARLIER_COMMAND,
        StagesAndAccesses::of(drawn_at, accesses),
        (start.layout_it_enters_from(), drawn_in),
    )
}

impl RhiCommandRecorder {
    /// Record `draw`, its bindings staged on `draw_bindings`, over `extent` of
    /// `color_targets` and of the depth target the pipeline declares, through
    /// the first slot of its kernel's descriptor ring, which no submission
    /// still running may read. Each target enters behind a barrier on every
    /// earlier command, is stored, and is left, every level of it, in
    /// `COLOR_ATTACHMENT_OPTIMAL` or `DEPTH_STENCIL_ATTACHMENT_OPTIMAL`, which
    /// the caller tracks. A refused draw records nothing and leaves
    /// `draw_bindings` as it was.
    pub fn record_an_offscreen_draw(
        &mut self,
        draw_bindings: &StagedKernelBindings,
        color_targets: &[OffscreenColorTarget<'_>],
        depth_target: Option<OffscreenDepthTarget<'_>>,
        extent: (u32, u32),
        draw: OffscreenDraw,
    ) -> Result<()> {
        let color_barriers = color_targets.iter().filter_map(|target| {
            entry_barrier(
                target.texture,
                &target.start,
                VulkanStage::COLOR_ATTACHMENT_OUTPUT,
                (
                    VulkanAccess::COLOR_ATTACHMENT_READ,
                    VulkanAccess::COLOR_ATTACHMENT_WRITE,
                ),
                VulkanLayout::COLOR_ATTACHMENT_OPTIMAL,
            )
        });
        let depth_barrier = depth_target.as_ref().and_then(|target| {
            // The depth test reads what the pass itself cleared too.
            let tested = VulkanAccess::DEPTH_STENCIL_ATTACHMENT_READ
                | VulkanAccess::DEPTH_STENCIL_ATTACHMENT_WRITE;
            entry_barrier(
                target.texture,
                &target.start,
                VulkanStage::EARLY_FRAGMENT_TESTS | VulkanStage::LATE_FRAGMENT_TESTS,
                (tested, tested),
                VulkanLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL,
            )
        });
        let barriers = BarrierBatch {
            images: color_barriers.chain(depth_barrier).collect(),
            buffers: Vec::new(),
        };
        let stores =
            vec![AttachmentStore::Stored; color_targets.len() + usize::from(depth_target.is_some())];
        let pass = self.check_an_offscreen_graphics_pass(
            draw_bindings,
            SLOT_OF_A_DRAW_ON_ITS_OWN,
            color_targets,
            depth_target,
            extent,
            draw,
        )?;
        self.record_a_rendering_scope(&[pass], &stores, &barriers)
    }
}
''')
E(CR+'mod.rs',('mod command_recorder_mip_chain;\n','mod command_recorder_mip_chain;\nmod command_recorder_offscreen_draw;\n'))
# --- the compositor
p=R+'vulkan/rhi/frame_conversion/vulkan_offscreen_compositor.rs'; s=rd(p)
s=cut(s,'/// The one descriptor-set slot the kernel has','/// Push-constant block of')
i=s.index('        if source_current_layout != VulkanLayout::SHADER_READ_ONLY_OPTIMAL {'); j=s.index('#[cfg(test)]\nmod tests {')
s=s[:i]+'''        let destination_extent = (destination.width(), destination.height());
        let (scale_x, scale_y) = scaling.uv_scale_for_source_in_destination(
            (source.width(), source.height()),
            destination_extent,
        );
        let mut blit = self.kernel.begin_draw();
        blit.set_sampled_texture(0, source)?;
        blit.set_push_constants_value(&OffscreenBlitPushConstants {
            scale: [scale_x, scale_y],
            offset: [0.0, 0.0],
        })?;

        let mut recorder = self.recorder.lock();
        recorder.begin()?;
        if source_current_layout != VulkanLayout::SHADER_READ_ONLY_OPTIMAL {
            recorder.record_image_barrier(
                source,
                source_current_layout,
                VulkanLayout::SHADER_READ_ONLY_OPTIMAL,
                VulkanStage::ALL_COMMANDS,
                VulkanStage::FRAGMENT_SHADER,
                VulkanAccess::MEMORY_WRITE,
                VulkanAccess::SHADER_SAMPLED_READ,
            )?;
        }
        recorder.record_an_offscreen_draw(
            &blit,
            &[OffscreenColorTarget {
                texture: destination,
                mip_level: 0,
                array_layer: 0,
                start: OffscreenAttachmentStart::ClearTo([0.0, 0.0, 0.0, 1.0]),
            }],
            None,
            destination_extent,
            OffscreenDraw::Draw(FULLSCREEN_TRIANGLE_DRAW_CALL),
        )?;
        recorder.submit_and_wait()
    }
}

'''+s[j:]
wr(p,s)

E(p,('    vulkan_device: Arc<HostVulkanDevice>,\n    kernel: VulkanGraphicsKernel,\n','    kernel: VulkanGraphicsKernel,\n    recorder: Mutex<RhiCommandRecorder>,\n'),
 ('            vulkan_device: Arc::clone(vulkan_device),\n            kernel: build_offscreen_blit_kernel(vulkan_device, attachment_format)?,\n','            kernel: build_offscreen_blit_kernel(vulkan_device, attachment_format)?,\n            recorder: Mutex::new(RhiCommandRecorder::new(\n                vulkan_device,\n                "offscreen-compositor",\n            )?),\n'),
 ('use std::sync::Arc;\n\nuse crate::core::rhi','use std::sync::Arc;\n\nuse parking_lot::Mutex;\n\nuse crate::core::rhi'))
E(R+'vulkan/rhi/mod.rs',('    AttachmentStore, OffscreenPassChecked, StagedKernelBindings, VulkanGraphicsKernelInner,','    AttachmentStore, OffscreenPassChecked, VulkanGraphicsKernelInner,'),('OffscreenDraw,\n    VulkanGraphicsKernel,\n','OffscreenDraw,\n    StagedKernelBindings, VulkanGraphicsKernel,\n'))
E(R+'host_rhi.rs',('RhiCommandRecorder, TlasInstanceDesc,','RhiCommandRecorder, StagedKernelBindings, TlasInstanceDesc,'))
E(R+'core/compiler/compiler_ops/subprocess_escalate/surface_bound_kernel_binding.rs',('/// Neither `VulkanGraphicsKernel::offscreen_render` nor\n/// `VulkanRayTracingKernel::trace_rays` barriers a bound input — the draw\n/// path transitions its color targets and nothing else — so a surface','/// `VulkanRayTracingKernel::trace_rays` barriers no bound input, so a surface'))
E(R+'core/compiler/compiler_ops/subprocess_escalate/graphics/tests/graphics_draw_rendering_and_synchronization_tests.rs',('    // `offscreen_render` leaves every color target in\n    // COLOR_ATTACHMENT_OPTIMAL and tells no registration, so an\n','    // the draw leaves its color target in COLOR_ATTACHMENT_OPTIMAL, and an\n'))
# --- tests
T=K+'tests/'
DRAW='''
/// Draw `draw`, staged on `draw_bindings`, into `color_target` alone over
/// `extent`, submitted on its own and waited for.
pub(super) fn draw_and_wait(
    device: &Arc<HostVulkanDevice>,
    draw_bindings: &StagedKernelBindings,
    color_target: OffscreenColorTarget<'_>,
    extent: (u32, u32),
    draw: OffscreenDraw,
) -> Result<()> {
    let mut recorder = crate::vulkan::rhi::RhiCommandRecorder::new(device, "one-test-draw")?;
    recorder.begin()?;
    recorder.record_an_offscreen_draw(draw_bindings, &[color_target], None, extent, draw)?;
    recorder.submit_and_wait()
}
'''
s=rd(T+'mod.rs'); a='            println!("Skipping - no Vulkan device available");\n            None\n        }\n    }\n}\n'; assert s.count(a)==1; wr(T+'mod.rs',s.replace(a,a+DRAW))
def draws(s,stage):
    # kernel.offscreen_render(0, &[target], None, extent, draw) -> draw_and_wait(device, &staged, target, extent, draw)
    def one(m): return 'draw_and_wait('+m[2]
    out='';i=0
    for m in re.finditer(r'(\w+)(\s*)\.offscreen_render\(',s):
        j=m.end(); d=1
        while d: d+={'(':1,')':-1}.get(s[j],0); j+=1
        args=s[m.end():j-1]
        a=re.match(r'\s*0,\s*&\[(OffscreenColorTarget \{.*\})\],\s*None,(.*)$',args,re.S); assert a,args
        out+=s[i:m.start()]+'draw_and_wait('+stage(m[1],s,m.start())+', '+a[1]+','+a[2]+')'; i=j
    return out+s[i:]
dev=lambda s,at: '&device' if s.rfind('try_vulkan_device()',0,at)>s.rfind('device: &Arc<HostVulkanDevice>',0,at) else 'device'
for f in('a_kernel_released_while_another_streams_work_runs','cube_faces_rendered_and_sampled_by_direction','kernel_construction_and_draws','mip_chains_and_level_targets'):
    p=T+f+'.rs'; s=rd(p)
    s=draws(s,lambda k,s,at: dev(s,at)+', &draw')
    def setter(m):
        k,ws,name,args=m[1],m[2],m[3],m[4]
        return f"@{k}@draw{ws}.{name}({args}"
    s=re.sub(r'\b(kernel|fill)(\s*)\.(set_sampled_texture|set_push_constants_value|set_vertex_buffer)\(\d+, (&?)',setter,s) if f!='x' else s
    wr(p,s)
