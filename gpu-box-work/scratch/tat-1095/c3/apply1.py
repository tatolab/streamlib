import re,os
G='core/context/gpu_context/'
def R(p,*pairs):
    s=open(p).read()
    for a,b in pairs:
        assert s.count(a)>=1,(p,a[:80])
        s=s.replace(a,b)
    open(p,'w').write(s)
def cut(p,start,end,new=''):
    s=open(p).read(); i=s.index(start); j=s.index(end,i) if end else len(s)
    open(p,'w').write(s[:i]+new+s[j:])
RG=G+'render_graph_compile/'
# shared kind table; the list converter moves to the tests
s=open(RG+'from_a_pass_list.rs').read()
i=s.index('/// Every pass of `list` as passes'); j=s.index('/// The kind of access `access`')
fn=s[i:j].rstrip()+'\n'
os.remove(RG+'from_a_pass_list.rs')
fn=re.sub(r'let kind = match pass\.kind \{.*?\n            \};','let kind = GraphPassKind::of_the_declared(&pass.kind);',fn,flags=re.S)
fn=fn.replace('pub(crate) fn passes_of_a_list','fn passes_of_a_list').replace('/// Every pass of `list` as passes of the graph, each access naming the resource `resource_of` places it at among the graph\'s.','/// Every pass of `list` as passes of the graph, each access naming the\n/// resource `resource_of` places it at among the graph\'s.')
p=RG+'tests/scene_render_graph_tests.rs'
R(p,('#[test]\nfn scene_render_compiles',fn+'\n#[test]\nfn scene_render_compiles'))
R(RG+'mod.rs',('mod from_a_pass_list;\n','mod kind_of_a_declared_access;\n'),('mod pass_order;\n','#[cfg(test)]\nmod pass_order;\n'),
 ('pub(crate) use from_a_pass_list::passes_of_a_list;\npub(crate) use pass_order','pub(crate) use kind_of_a_declared_access::{kind_of_the_access, shader_stages_of};\n#[cfg(test)]\npub(crate) use pass_order'),
 ('''use scope_of_an_access::{
    AccessScope, scope_of, where_a_later_reader_reads_a_buffer,
    where_a_later_reader_reads_an_image_in,
};
pub(crate) use scope_of_an_access::{GraphAccessKind, TargetLoad};''','''use scope_of_an_access::scope_of;
pub(crate) use scope_of_an_access::{
    AccessScope, GraphAccessKind, TargetLoad, where_a_later_reader_reads_a_buffer,
    where_a_later_reader_reads_an_image_in,
};'''),
 ('use subresource_states::BarrierNeeded;\npub(crate) use subresource_states::{LastWrite, SubresourceState};','pub(crate) use subresource_states::{BarrierNeeded, SubresourceState};'),
 ('''/// Why the graph refused a pass.''','''impl CompiledRenderGraph {
    /// Whether a recording of this is, command for command, one of `other`:
    /// the passes in one order, behind the same barriers, with their targets
    /// started alike.
    pub(crate) fn records_what(&self, other: &Self) -> bool {
        self.order == other.order
            && self.barriers_before == other.barriers_before
            && self.closing_barriers == other.closing_barriers
            && self.attachment_starts == other.attachment_starts
    }
}

/// Why the graph refused a pass.'''))
R(RG+'scope_of_an_access.rs',('''/// What one access needs of each subresource it names.''','''impl GraphAccessKind {
    /// Whether the access writes what it names.
    pub(crate) fn writes(self) -> bool {
        match self {
            Self::SampledRead | Self::VertexBuffer | Self::IndexBuffer | Self::TransferSource => {
                false
            }
            Self::StorageImage { writes, .. } | Self::StorageBuffer { writes, .. } => writes,
            Self::ColorTarget { .. }
            | Self::DepthTarget { .. }
            | Self::TransferDestination { .. } => true,
        }
    }
}

/// What one access needs of each subresource it names.'''))
R(RG+'subresource_states.rs',('''    /// Whether nothing has written the subresource.''','''    /// A subresource in `layout` that may have been written by another device
    /// or the host, in no command of this queue: nothing here can be waited
    /// on, and the first access takes a barrier making the write visible.
    pub(crate) const fn written_outside_every_queue(layout: VulkanLayout) -> Self {
        Self::written_in(layout, StagesAndAccesses::NOTHING)
    }

    /// Whether nothing has written the subresource.'''))
R(G+'mod.rs',('''#[cfg_attr(
    not(test),
    expect(
        dead_code,
        unused_imports,
        reason = "only the module's own tests compile a render graph until pass lists record from one"
    )
)]
mod render_graph_compile;''','''pub(crate) mod render_graph_compile;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod render_graph_of_the_lowered_passes;'''))
# lowering
L=G+'pass_lowering/mod.rs'
R(L,('mod exports_left_for_their_readers;','mod accesses_of_a_lowered_pass;\nmod exports_left_for_their_readers;'),
 ('use exports_left_for_their_readers::the_exports','pub(crate) use accesses_of_a_lowered_pass::LoweredAccess;\nuse accesses_of_a_lowered_pass::the_accesses_of;\nuse exports_left_for_their_readers::the_exports'),
 ('''    /// This resource as a surface copy takes one;''','''    /// The registration of the texture this names; `None` for a buffer.
    pub(crate) fn texture_registration(&self) -> Option<&TextureRegistration> {
        match self {
            Self::Texture(registration) => Some(registration),
            Self::StorageBuffer(_) | Self::GeometryBuffer(_) | Self::PixelBuffer(_) => None,
        }
    }

    /// The Vulkan buffer this names; `None` for a texture.
    pub(crate) fn vulkan_buffer(&self) -> Option<vulkanalia::vk::Buffer> {
        use crate::vulkan::rhi::VulkanBufferLike as _;
        match self {
            Self::Texture(_) => None,
            Self::StorageBuffer(buffer) | Self::GeometryBuffer(buffer) => Some(buffer.vk_buffer()),
            Self::PixelBuffer(pixel_buffer) => Some(pixel_buffer.vk_buffer()),
        }
    }

    /// This resource as a surface copy takes one;'''),
 ('[`super::pass_recording::PassRecorder`]','[`super::pass_recording::RecordedPassList`]'),
 ('''    pub(crate) name: String,
    pub(crate) pass: LoweredPass,
}''','''    pub(crate) name: String,
    pub(crate) pass: LoweredPass,
    /// Every access the pass makes, which its barriers are planned from: a
    /// raster pass's targets last, the color ones in the order it draws them.
    pub(crate) accesses: Vec<LoweredAccess>,
}'''),
 ('''                self.lower_one_pass(bound, pass)
                    .map(|lowered| LoweredPassNamed {
                        name: pass.name.clone(),
                        pass: lowered,
                    })
''','''                self.lower_one_pass(bound, pass)
                    .and_then(|lowered| {
                        Ok(LoweredPassNamed {
                            name: pass.name.clone(),
                            pass: lowered,
                            accesses: the_accesses_of(bound, pass)?,
                        })
                    })
'''))
R(G+'pass_lowering/exports_left_for_their_readers.rs',('''            registrations,
        }),
    })''','''            registrations,
        }),
        accesses: Vec::new(),
    })'''))
R(G+'pass_lowering/what_a_lowered_pass_touches.rs',('''impl LoweredPass {
''','''impl LoweredPass {
    /// What this pass is to the render graph; `None` for the exports a list
    /// leaves for its readers, which close the graph and are no pass of it.
    pub(crate) fn kind_to_the_graph(&self) -> Option<GraphPassKind> {
        match self {
            Self::Raster(_) => Some(GraphPassKind::Raster),
            Self::Compute(_) => Some(GraphPassKind::Compute),
            Self::Copy(_) => Some(GraphPassKind::Copy),
            Self::MipChainFill(_) => Some(GraphPassKind::MipChainFill),
            Self::Clear(_) => Some(GraphPassKind::Clear),
            Self::ExportsLeftForTheirReaders(_) => None,
        }
    }

'''),('use super::*;\n','use super::*;\n\nuse super::super::render_graph_compile::GraphPassKind;\n'))
# submission
P=G+'pass_list_submission.rs'
R(P,('use super::pass_recording::PassRecorder;','use super::pass_recording::RecordedPassList;'),
 ('let recorded = PassRecorder::record(recorder, passes, &slots)?;','let recorded =\n                    RecordedPassList::record(recorder, passes, &slots, &HashMap::new())?;'),
 ('''        // has already left. Per registration, so every layout cell naming one
        // image learns where it landed.
        completions_being_submitted.note_they_were_submitted_once(|| {
            publish_the_layouts_the_passes_leave(passes, &recorded)
        });''','''        // has already left. Per registration, so every one naming one image
        // learns where it landed.
        completions_being_submitted
            .note_they_were_submitted_once(|| recorded.publish_the_states_it_leaves());'''))
cut(P,'/// Publish, on each texture registration `passes` touch','/// What a test holds a pass list back behind')
T=G+'pass_lists_submitted_together.rs'
R(T,('PassListSubmitted, SlotsOfTheRingsLookedOver, publish_the_layouts_the_passes_leave,\n    the_timelines_signaled,','PassListSubmitted, SlotsOfTheRingsLookedOver, the_timelines_signaled,'),
 ('use super::pass_recording::PassRecorder;\n','use super::pass_recording::RecordedPassList;\nuse super::render_graph_of_the_lowered_passes::StatesTheListsBeforeLeave;\n'),
 ('recorded: PassRecorder,','recorded: RecordedPassList,'),('Result<PassRecorder>','Result<RecordedPassList>'),
 ('PassRecorder::record_after_the_lists_before_it(\n        recorder,\n        passes,\n        slots,\n        layouts_the_lists_before_it_leave,\n    )','RecordedPassList::record(recorder, passes, slots, states_the_lists_before_leave)'),
 ('layouts_the_lists_before_it_leave: &HashMap<vulkanalia::vk::Image, VulkanLayout>','states_the_lists_before_leave: &StatesTheListsBeforeLeave'),
 ('in the layout `layouts_the_lists_before_it_leave` names for it where it\n/// names one','in the state `states_the_lists_before_leave` holds for it where it\n/// holds one'),
 ('publish_the_layouts_the_passes_leave(&list.passes, &recorded.recorded);','recorded.recorded.publish_the_states_it_leaves();'),
 ('let mut layouts_the_lists_before_leave: HashMap<vulkanalia::vk::Image, VulkanLayout> =\n            HashMap::new();','let mut states_the_lists_before_leave: StatesTheListsBeforeLeave = HashMap::new();'),
 ('.found_each_image_as_it_is_now(&layouts_the_lists_before_leave)','.still_holds_after(&states_the_lists_before_leave)'),
 ('&layouts_the_lists_before_leave,','&states_the_lists_before_leave,'),
 ('''            layouts_the_lists_before_leave.extend(
                recorded
                    .recorded
                    .layout_each_image_landed_in
                    .iter()
                    .map(|(image, layout)| (*image, *layout)),
            );''','''            recorded
                .recorded
                .note_the_states_it_leaves(&mut states_the_lists_before_leave);'''),
 ('A list that found an image in a layout a list before it, or a\n//! submission since, moved it out of is recorded again first, under the lock.','A list whose recorded barriers no longer hold,\n//! once a list before it or a submission since has touched an image it\n//! found, is recorded again first, under the lock.'),
 ('''    /// list that found an image in another layout than the lists before it in
    /// the submission, or a submission since, leave it in is then recorded
    /// again.''','''    /// list whose barriers no longer hold once the lists before it in the
    /// submission, or a submission since, have touched an image it found is
    /// then recorded again.'''),
 ('''    /// Record again, under the lock every pass list submits under, each
    /// recorded list of `lists` that found an image in a layout it is no
    /// longer in once the lists before it are submitted, found after them;
    /// one refused then is refused.''','''    /// Record again, under the lock every pass list submits under, each
    /// recorded list of `lists` whose barriers no longer hold from the state
    /// the lists before it leave its images in; one refused then is refused.'''))
print("ok")
