import os
R=os.path.expanduser('~/worktrees/tat-1095/runtime/streamlib-engine/src/')
G='core/context/gpu_context/'; RG=G+'render_graph_compile/'
def sub(f,*pairs):
    s=open(R+f).read()
    for a,b in pairs:
        assert s.count(a)==1,(f,s.count(a),a[:80]); s=s.replace(a,b)
    open(R+f,'w').write(s)
# --- compiles_as, records_what, the scopes, closing
sub(RG+'mod.rs',
("""        self.is_an_image() == other.is_an_image()
            && self.mip_levels == other.mip_levels
            && self.array_layers == other.array_layers
            && self.aspect == other.aspect
            && self.entry == other.entry
            && self.rests_in == other.rests_in
            && self.after_the_graph == other.after_the_graph
""","""        // Named without `..`, so a field added is compared or left out here
        // by name.
        let Self {
            key: _,
            #[cfg(test)]
                name: _,
            mip_levels,
            array_layers,
            aspect,
            entry,
            rests_in,
            after_the_graph,
        } = self;
        self.is_an_image() == other.is_an_image()
            && *mip_levels == other.mip_levels
            && *array_layers == other.array_layers
            && *aspect == other.aspect
            && *entry == other.entry
            && *rests_in == other.rests_in
            && *after_the_graph == other.after_the_graph
"""),
("""#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PassOfTheGraph {""","""#[derive(Clone, Debug)]
pub(crate) struct PassOfTheGraph {"""),
("""    pub(crate) accesses: Vec<GraphAccess>,
}

/// Every resource and pass""","""    pub(crate) accesses: Vec<GraphAccess>,
}

impl PassOfTheGraph {
    /// Whether it runs the same accesses `other` does, whatever either is
    /// called.
    fn compiles_as(&self, other: &Self) -> bool {
        let Self {
            #[cfg(test)]
                name: _,
            kind,
            accesses,
        } = self;
        *kind == other.kind && *accesses == other.accesses
    }
}

/// Every resource and pass"""),
("""        self.passes == other.passes
            && self.resources.len() == other.resources.len()
            && self
                .resources
                .iter()
                .zip(&other.resources)
                .all(|(resource, other)| resource.compiles_as(other))
""","""        let Self { resources, passes } = self;
        // The resources first: ticks of one program differ in the states
        // theirs enter in far more often than in their passes.
        resources.len() == other.resources.len()
            && passes.len() == other.passes.len()
            && resources
                .iter()
                .zip(&other.resources)
                .all(|(resource, other)| resource.compiles_as(other))
            && passes
                .iter()
                .zip(&other.passes)
                .all(|(pass, other)| pass.compiles_as(other))
"""),
("""        self.order == other.order
            && self.barriers_before == other.barriers_before
            && self.closing_barriers == other.closing_barriers
            && self.attachment_starts == other.attachment_starts
            && self.rendering_scopes == other.rendering_scopes
""","""        let Self {
            order,
            barriers_before,
            closing_barriers,
            attachment_starts,
            rendering_scopes,
            states_left: _,
        } = self;
        *order == other.order
            && *barriers_before == other.barriers_before
            && *closing_barriers == other.closing_barriers
            && *attachment_starts == other.attachment_starts
            && *rendering_scopes == other.rendering_scopes
"""),
("""    attachment_starts: Vec<Vec<AttachmentStart>>,
    rendering_scopes: Vec<RenderingScope>,
}

impl<'graph>""","""    attachment_starts: Vec<Vec<AttachmentStart>>,
    /// The passes of each rendering scope, by their places in `order`.
    rendering_scopes: Vec<Range<usize>>,
}

impl<'graph>"""),
("            scope.passes.end = self.order.len();","            scope.end = self.order.len();"),
("""            self.rendering_scopes.push(RenderingScope {
                passes: self.order.len() - 1..self.order.len(),
                stores: Vec::new(),
            });
""","""            self.rendering_scopes
                .push(self.order.len() - 1..self.order.len());
"""),
("""        store_what_is_read_after(
            self.graph,
            self.needs_of_each_pass,
            &self.order,
            &mut self.rendering_scopes,
        );
""","""        let rendering_scopes = storing_what_is_read_after(
            self.graph,
            self.needs_of_each_pass,
            &self.order,
            self.rendering_scopes,
        );
"""),
("""            attachment_starts: self.attachment_starts,
            rendering_scopes: self.rendering_scopes,
""","""            attachment_starts: self.attachment_starts,
            rendering_scopes,
"""),
("""/// one.
fn close_the_graph(""","""/// one. An image or buffer that holds nothing and that no pass that ran
/// touched is left as it entered: a barrier over it would have later work
/// take it for written.
fn close_the_graph("""),
("""    // One only a culled pass names is left as its readers find it too.
    let mut named_by_a_pass = vec![false; graph.resources.len()];
    for access in graph.passes.iter().flat_map(|pass| &pass.accesses) {
        named_by_a_pass[access.resource] = true;
    }
""",""),
("""        if !named_by_a_pass[index] {
            continue;
        }
        let state = &mut states[index];
""","""        let state = &mut states[index];
        if state.is_as_never_touched() {
            continue;
        }
"""),
)
s=open(R+RG+'mod.rs').read(); s=s.replace('store_what_is_read_after','storing_what_is_read_after'); open(R+RG+'mod.rs','w').write(s)
sub(RG+'state_of_each_resource.rs',("""    pub(super) fn is_in_more_than_one_layout""","""    /// Whether it entered as nothing had written it, and nothing has touched
    /// it since.
    pub(super) fn is_as_never_touched(&self) -> bool {
        self.0
            .each()
            .iter()
            .all(|kept| kept.state == SubresourceState::never_written())
    }

    pub(super) fn is_in_more_than_one_layout"""))
sub(RG+'rendering_scopes.rs',
("""/// Set what each of `scopes` stores of its targets, `graph`'s passes run in
/// `order`: what a known reader reads after it, whatever its last pass
/// declared, and what later work perhaps reads, unless that pass declared
/// nothing would.
pub(super) fn store_what_is_read_after(""","""/// Each of `scopes`, the places in `order` its passes run at, with what it
/// stores of its targets, `graph`'s passes run in `order`: what a known reader
/// reads after it, whatever its last pass declared, and what later work
/// perhaps reads, unless that pass declared nothing would.
pub(super) fn storing_what_is_read_after("""),
("""    scopes: &mut [RenderingScope],
) {
""","""    scopes: Vec<Range<usize>>,
) -> Vec<RenderingScope> {
"""),
("""    let mut scopes_left = scopes.iter_mut().rev().peekable();
""","""    let mut storing_last_first = Vec::with_capacity(scopes.len());
    let mut scopes_left = scopes.into_iter().rev().peekable();
"""),
("""        if let Some(scope) = scopes_left.next_if(|scope| scope.passes.end == place + 1) {
            scope.stores = targets_of(""","""        if let Some(passes) = scopes_left.next_if(|passes| passes.end == place + 1) {
            let stores = targets_of("""),
("""                .collect();
        }
        read_after.step_back_over(&needs_of_each_pass[pass_index]);
    }
""","""                .collect();
            storing_last_first.push(RenderingScope { passes, stores });
        }
        read_after.step_back_over(&needs_of_each_pass[pass_index]);
    }
    storing_last_first.reverse();
    storing_last_first
"""))
# --- the marks, and the compiles kept
sub(G+'pass_list_planned.rs',
("""    pub(super) compiled: Arc<CompiledRenderGraph>,
    /// The compiles its program keeps; `None` for a list run once.
    compiles_kept: Option<RenderGraphCompilesKept>,
}""","""    pub(super) compiled: Arc<CompiledRenderGraph>,
}"""),
("""        Ok(PlannedPassList {
            graph,
            compiled,
            compiles_kept: compiles_kept.cloned(),
        })
""","""        Ok(PlannedPassList { graph, compiled })
"""),
("""    /// where it holds one, else as its registration reads, answering
    /// whether a recording""","""    /// where it holds one, else as its registration reads, through
    /// `compiles_kept` as [`Self::plan_the_passes`] does, answering whether a
    /// recording"""),
("""        passes: &[LoweredPassNamed],
        states_the_lists_before_leave: &StatesTheListsBeforeLeave,
    ) -> Result<bool> {""","""        passes: &[LoweredPassNamed],
        compiles_kept: Option<&RenderGraphCompilesKept>,
        states_the_lists_before_leave: &StatesTheListsBeforeLeave,
    ) -> Result<bool> {"""),
("""        let compiled =
            self.compile_of_the_graph(&planned.graph, passes, planned.compiles_kept.as_ref())?;
""","""        let compiled = self.compile_of_the_graph(&planned.graph, passes, compiles_kept)?;
"""))
s=open(R+G+'pass_list_planned.rs').read()
i=s.index("    /// The place among those of `passes`, the list planned, timed on their"); j=s.index("    /// Note in `states_left` the state")
s=s[:i]+s[j:]; open(R+G+'pass_list_planned.rs','w').write(s)
sub(G+'pass_recording/mod.rs',
("""    /// Whatever a pass refuses is refused by its name.
    pub(super) fn record(""","""    /// Whatever a pass refuses is refused by its name.
    ///
    /// Answers the place among the passes timed on their own of the one each
    /// GPU timestamp mark follows, in the order the marks are recorded.
    pub(super) fn record("""),
("""        slots: &[Option<u32>],
    ) -> Result<()> {
        // The exports""","""        slots: &[Option<u32>],
    ) -> Result<Vec<usize>> {
        let mut timed_before = 0;
        // The exports"""),
("""            .map(|(named, slot)| PassToRecord { named, slot: *slot })
            .collect();
""","""            .map(|(named, slot)| {
                let place_among_the_timed = timed_before;
                timed_before += usize::from(named.pass.is_timed_on_its_own());
                PassToRecord {
                    named,
                    slot: *slot,
                    place_among_the_timed,
                }
            })
            .collect();
        let mut timed_in_the_order_marked = Vec::with_capacity(timed_before);
"""),
("""                    let passes: Vec<PassToRecord<'_>> = compiled.order[scope.passes.clone()]
                        .iter()
                        .map(|pass| passes_of_the_graph[*pass])
                        .collect();
""","""                    let passes = compiled.order[scope.passes.clone()]
                        .iter()
                        .map(|pass| passes_of_the_graph[*pass]);
"""),
("""                        &passes,
                        starts,
                        &scope.stores,
                        &barriers,
                    )?;
""","""                        passes.clone().zip(starts),
                        &scope.stores,
                        &barriers,
                    )?;
                    timed_in_the_order_marked.extend(passes.map(|pass| pass.place_among_the_timed));
"""),
("""                        recorder.record_a_gpu_timestamp_mark();
""","""                        recorder.record_a_gpu_timestamp_mark();
                        timed_in_the_order_marked.push(pass.place_among_the_timed);
"""),
("""        recorder.host_inner_mut().record_barrier_batch(&barriers)
    }
}

/// A lowered pass to record, and the slot of its kernel's descriptor ring it
/// records through where it runs one.
""","""        recorder.host_inner_mut().record_barrier_batch(&barriers)?;
        Ok(timed_in_the_order_marked)
    }
}

/// A lowered pass to record.
"""),
("""    named: &'list LoweredPassNamed,
    slot: Option<u32>,
""","""    named: &'list LoweredPassNamed,
    /// The slot of its kernel's descriptor ring it records through, where it
    /// runs one.
    slot: Option<u32>,
    /// How many passes the list holds before it that are timed on their own:
    /// its own place among them, where it is.
    place_among_the_timed: usize,
"""),
("""/// Record `passes`, each a draw into the same targets, in one rendering scope
/// behind `barriers`, the targets starting as `starts` says of the first and
/// stored as `stores` says. Every pass is checked before the scope opens, a
/// refusal naming the one it came from.
fn record_one_rendering_scope(
    recorder: &mut RhiCommandRecorder,
    passes: &[PassToRecord<'_>],
    starts: &[Vec<AttachmentStart>],
    stores""","""/// Record `passes`, each a draw into the same targets with how it starts
/// them, in one rendering scope behind `barriers`, the targets starting as the
/// first draw starts them and stored as `stores` says. Every pass is checked
/// before the scope opens, a refusal naming the one it came from.
fn record_one_rendering_scope<'list>(
    recorder: &mut RhiCommandRecorder,
    passes: impl Iterator<Item = (PassToRecord<'list>, &'list Vec<AttachmentStart>)>,
    stores"""),
("""    let checked = passes
        .iter()
        .zip(starts)
        .map(|(pass, starts)| {
            check_one_draw(recorder, *pass, starts)
""","""    let checked = passes
        .map(|(pass, starts)| {
            check_one_draw(recorder, pass, starts)
"""))
sub(G+'pass_list_submission.rs',
("""        let (mut latest_submissions, slots, planned) = self
""","""        let (mut latest_submissions, slots, planned, timed_passes_in_the_order_marked) = self
"""),
("""                        self.bring_the_plan_up_to_date(&mut planned, passes, &HashMap::new())?;
""","""                        self.bring_the_plan_up_to_date(
                            &mut planned,
                            passes,
                            compiles_kept,
                            &HashMap::new(),
                        )?;
"""),
("""                planned.record(recorder, passes, &slots)?;
                Ok((locked, slots, planned))
""","""                let timed_in_the_order_marked = planned.record(recorder, passes, &slots)?;
                Ok((locked, slots, planned, timed_in_the_order_marked))
"""),
("""            timed_passes_in_the_order_marked: planned.timed_passes_in_the_order_marked(passes),
""","""            timed_passes_in_the_order_marked,
"""))
sub(G+'pass_lists_submitted_together.rs',
("""    planned: PlannedPassList,
    /// The value its batch""","""    planned: PlannedPassList,
    /// The place among the list's timed passes of the pass each GPU timestamp
    /// mark of the recording follows.
    timed_passes_in_the_order_marked: Vec<usize>,
    /// The value its batch"""),
("""/// The list once recorded, where it is, with its passes.""" if False else """    /// The list once recorded, where it is, with its passes.
    fn passes_and""","""    /// The list once recorded, where it is, with its passes.
    fn passes_and"""),
("""                    reserved,
                    planned,
                    writes,
                    ..
                } = *recorded;""","""                    reserved,
                    timed_passes_in_the_order_marked,
                    writes,
                    ..
                } = *recorded;"""),
("""                                timed_passes_in_the_order_marked: planned
                                    .timed_passes_in_the_order_marked(&passes),
""","""                                timed_passes_in_the_order_marked,
"""),
("""/// recording to submit with others; a refused recording is abandoned.
""","""/// recording to submit with others; a refused recording is abandoned. Answers
/// the place among the timed passes of the one each GPU timestamp mark follows.
"""),
("""    planned: &PlannedPassList,
) -> Result<()> {
    recorder.begin()?;
    planned
        .record(recorder, passes, slots)
        .and_then(|()| recorder.end_to_submit_with_others())
""","""    planned: &PlannedPassList,
) -> Result<Vec<usize>> {
    recorder.begin()?;
    planned
        .record(recorder, passes, slots)
        .and_then(|timed_in_the_order_marked| {
            recorder.end_to_submit_with_others()?;
            Ok(timed_in_the_order_marked)
        })
"""),
("""                Ok(()) => Ok(PassListRecorded {
""","""                Ok(timed_passes_in_the_order_marked) => Ok(PassListRecorded {
"""),
("""                    planned,
                    writes: None,
""","""                    planned,
                    timed_passes_in_the_order_marked,
                    writes: None,
"""),
("""        for list in lists.iter_mut() {
            let Some((passes, recorded)) = list.passes_and_the_list_recorded() else {
                continue;
            };
            let settled = self
""","""        for list in lists.iter_mut() {
            let compiles_kept = list.compiles_kept.clone();
            let Some((passes, recorded)) = list.passes_and_the_list_recorded() else {
                continue;
            };
            let settled = self
"""),
("""                    passes,
                    &states_the_lists_before_leave,
""","""                    passes,
                    compiles_kept.as_ref(),
                    &states_the_lists_before_leave,
"""),
("""                    record_to_submit_with_others(
                        &mut recorded.recorder,
                        passes,
                        &recorded.slots,
                        &recorded.planned,
                    )
                });""","""                    recorded.timed_passes_in_the_order_marked = record_to_submit_with_others(
                        &mut recorded.recorder,
                        passes,
                        &recorded.slots,
                        &recorded.planned,
                    )?;
                    Ok(())
                });"""))
sub(G+'pass_recording/an_image_moved_since_it_was_planned_for_tests.rs',
("""            gpu.bring_the_plan_up_to_date(&mut list, clear.lowered(), &HashMap::new())
                .expect("the list is planned again");
""","""            gpu.bring_the_plan_up_to_date(
                &mut list,
                clear.lowered(),
                compiles_kept.as_ref(),
                &HashMap::new(),
            )
            .expect("the list is planned again");
"""))
sub(G+'counters_and_diagnostics.rs',("""    /// compiles not.
    ///
    /// What an assertion that a program's ticks share a compile counts:
    /// elapsed time cannot stand in for it on a loaded machine.
""","""    /// compiles not.
"""))
# --- doc rewraps
sub('vulkan/rhi/command_recording_and_sync/barrier_batch.rs',("""//! image or buffer, by its raw Vulkan handle where it is recorded, and the stages and accesses on
//! each side, so what plans them never holds a command buffer.""","""//! image or buffer, by its raw Vulkan handle where it is recorded, and the
//! stages and accesses on each side, so what plans them never holds a command
//! buffer."""))
sub(G+'pass_lists_in_flight/gpu_times_of_a_pass_list.rs',("""    /// finishing, or the recording starting, to this one finishing, so a pass's barriers,
    /// and a clear recorded ahead of it, count as its own.
    /// `None` when""","""    /// finishing, or the recording starting, to this one finishing, so a
    /// pass's barriers, and a clear recorded ahead of it, count as its own.
    /// `None` when"""))
sub(RG+'what_a_pass_needs.rs',("""/// `subresource` of the resource at `place`; refused where they need it in two layouts.""","""/// `subresource` of the resource at `place`; refused where they need it in two
/// layouts."""))
# --- offscreen
K='vulkan/rhi/kernels/vulkan_graphics_kernel/'
sub(K+'offscreen_drawing.rs',
("""        self.resolve_the_color_targets(color_targets, extent)?;
        self.depth_attachment_of(depth_target.as_ref(), extent)?;
        let scaffold""","""        let attachments = self.resolve_the_targets(color_targets, depth_target, extent)?;
        let scaffold"""),
("""        let pass = self.check_an_offscreen_pass(
            frame_index,
            staged,
            color_targets,
            depth_target,
            extent,
            draw,
        )?;
        self.record_a_pass""","""        let pass =
            self.check_a_draw_into_the_attachments(frame_index, staged, attachments, extent, draw)?;
        self.record_a_pass"""),
("""        let color_attachments = self.resolve_the_color_targets(color_targets, extent)?;
        let depth_attachment = self.depth_attachment_of(depth_target.as_ref(), extent)?;
        let draw =""","""        let attachments = self.resolve_the_targets(color_targets, depth_target, extent)?;
        self.check_a_draw_into_the_attachments(frame_index, staged, attachments, extent, draw)
    }

    /// The color targets and the depth target of one pass over `extent`,
    /// resolved; a target the pipeline cannot draw into is refused.
    fn resolve_the_targets(
        &self,
        color_targets: &[OffscreenColorTarget<'_>],
        depth_target: Option<OffscreenDepthTarget<'_>>,
        extent: (u32, u32),
    ) -> Result<ResolvedAttachments> {
        Ok(ResolvedAttachments {
            color: self.resolve_the_color_targets(color_targets, extent)?,
            depth: self.depth_attachment_of(depth_target.as_ref(), extent)?,
        })
    }

    /// [`Self::check_an_offscreen_pass`] of a pass whose targets are already
    /// resolved to `attachments`.
    fn check_a_draw_into_the_attachments(
        &self,
        frame_index: u32,
        staged: PendingState,
        attachments: ResolvedAttachments,
        extent: (u32, u32),
        draw: OffscreenDraw,
    ) -> Result<OffscreenPassChecked> {
        let draw ="""),
("""            staged,
            color_attachments,
            depth_attachment,
            extent,
            draw,
        })""","""            staged,
            color_attachments: attachments.color,
            depth_attachment: attachments.depth,
            extent,
            draw,
        })"""),
("""/// One offscreen pass of a kernel, checked by
""","""/// The targets of one pass, resolved before recording.
struct ResolvedAttachments {
    color: Vec<ResolvedColorAttachment>,
    depth: Option<ResolvedDepthAttachment>,
}

/// One offscreen pass of a kernel, checked by
"""),
("""        let store_op_of = |attachment: usize| match stores.get(attachment) {
            Some(AttachmentStore::NotStored) => vk::AttachmentStoreOp::DONT_CARE,
            Some(AttachmentStore::Stored) | None => vk::AttachmentStoreOp::STORE,
        };
""","""        #[cfg(test)]
        self.rendering_scopes_begun
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let store_op_of =
            |attachment: usize| store_op_of(stores.get(attachment).copied().unwrap_or_default());
"""),
("""                    let mut attachment = vk::RenderingAttachmentInfo::builder()
                        .image_view(t.view)
                        .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                        .store_op(store_op_of(index));
                    attachment = match t.start {
                        OffscreenAttachmentStart::ClearTo(c)
                        | OffscreenAttachmentStart::ClearLevelTo { value: c, .. } => attachment
                            .load_op(vk::AttachmentLoadOp::CLEAR)
                            .clear_value(vk::ClearValue {
                                color: vk::ClearColorValue { float32: c },
                            }),
                        OffscreenAttachmentStart::Keep { .. } => {
                            attachment.load_op(vk::AttachmentLoadOp::LOAD)
                        }
                        OffscreenAttachmentStart::DontCare { .. } => {
                            attachment.load_op(vk::AttachmentLoadOp::DONT_CARE)
                        }
                    };
                    attachment.build()
""","""                    let (load_op, cleared_to) = load_op_and_clear_value_of(&t.start);
                    vk::RenderingAttachmentInfo::builder()
                        .image_view(t.view)
                        .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                        .load_op(load_op)
                        .clear_value(vk::ClearValue {
                            color: vk::ClearColorValue {
                                float32: cleared_to.unwrap_or_default(),
                            },
                        })
                        .store_op(store_op_of(index))
                        .build()
"""),
("""                let attachment = vk::RenderingAttachmentInfo::builder()
                    .image_view(depth.view)
                    .image_layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL)
                    .store_op(store_op_of(pass.color_attachments.len()));
                match depth.start {
                    OffscreenAttachmentStart::ClearTo(clear_depth)
                    | OffscreenAttachmentStart::ClearLevelTo {
                        value: clear_depth, ..
                    } => attachment.load_op(vk::AttachmentLoadOp::CLEAR).clear_value(
                        vk::ClearValue {
                            depth_stencil: vk::ClearDepthStencilValue {
                                depth: clear_depth,
                                stencil: 0,
                            },
                        },
                    ),
                    OffscreenAttachmentStart::Keep { .. } => {
                        attachment.load_op(vk::AttachmentLoadOp::LOAD)
                    }
                    OffscreenAttachmentStart::DontCare { .. } => {
                        attachment.load_op(vk::AttachmentLoadOp::DONT_CARE)
                    }
                }
                .build()
""","""                let (load_op, cleared_to) = load_op_and_clear_value_of(&depth.start);
                vk::RenderingAttachmentInfo::builder()
                    .image_view(depth.view)
                    .image_layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL)
                    .load_op(load_op)
                    .clear_value(vk::ClearValue {
                        depth_stencil: vk::ClearDepthStencilValue {
                            depth: cleared_to.unwrap_or_default(),
                            stencil: 0,
                        },
                    })
                    .store_op(store_op_of(pass.color_attachments.len()))
                    .build()
"""))
sub(K+'offscreen_attachment_entry.rs',
("""/// The barrier that takes an attachment from `old_layout`""","""/// The load op an attachment starting as `start` says is begun with, and the
/// value it clears to where it clears.
pub(super) fn load_op_and_clear_value_of<V: Copy>(
    start: &OffscreenAttachmentStart<V>,
) -> (vk::AttachmentLoadOp, Option<V>) {
    match *start {
        OffscreenAttachmentStart::ClearTo(value)
        | OffscreenAttachmentStart::ClearLevelTo { value, .. } => {
            (vk::AttachmentLoadOp::CLEAR, Some(value))
        }
        OffscreenAttachmentStart::Keep { .. } => (vk::AttachmentLoadOp::LOAD, None),
        OffscreenAttachmentStart::DontCare { .. } => (vk::AttachmentLoadOp::DONT_CARE, None),
    }
}

/// The store op an attachment left as `store` says is ended with.
pub(super) fn store_op_of(store: AttachmentStore) -> vk::AttachmentStoreOp {
    match store {
        AttachmentStore::Stored => vk::AttachmentStoreOp::STORE,
        AttachmentStore::NotStored => vk::AttachmentStoreOp::DONT_CARE,
    }
}

/// The barrier that takes an attachment from `old_layout`"""),
("""use super::{
    OffscreenAttachmentStart, OffscreenColorTarget""","""use super::{
    AttachmentStore, OffscreenAttachmentStart, OffscreenColorTarget"""))
s=open(R+K+'offscreen_attachment_entry.rs').read()
s+="""
#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::rhi::VulkanLayout;

    /// Fail-without-fix: begin a target nothing cares for with a load or a
    /// clear, or store one nothing reads, and its op is another than named.
    #[test]
    fn each_start_and_store_of_an_attachment_is_the_op_it_names() {
        let layout_now = VulkanLayout::COLOR_ATTACHMENT_OPTIMAL;
        let starts = [
            OffscreenAttachmentStart::ClearTo(0.5),
            OffscreenAttachmentStart::ClearLevelTo {
                value: 0.25,
                layout_now,
            },
            OffscreenAttachmentStart::Keep { layout_now },
            OffscreenAttachmentStart::DontCare { layout_now },
        ];
        assert_eq!(
            starts.map(|start| load_op_and_clear_value_of(&start)),
            [
                (vk::AttachmentLoadOp::CLEAR, Some(0.5)),
                (vk::AttachmentLoadOp::CLEAR, Some(0.25)),
                (vk::AttachmentLoadOp::LOAD, None),
                (vk::AttachmentLoadOp::DONT_CARE, None),
            ]
        );
        assert_eq!(
            [AttachmentStore::Stored, AttachmentStore::NotStored].map(store_op_of),
            [
                vk::AttachmentStoreOp::STORE,
                vk::AttachmentStoreOp::DONT_CARE
            ]
        );
    }
}
"""
open(R+K+'offscreen_attachment_entry.rs','w').write(s)
sub(K+'mod.rs',
("""#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AttachmentStore {
    Stored,""","""#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum AttachmentStore {
    #[default]
    Stored,"""),
("""    submissions_using_it: HostVulkanQueueSubmissionsUsingAResource,
}
""","""    submissions_using_it: HostVulkanQueueSubmissionsUsingAResource,
    /// How many rendering scopes were begun with a pass of this kernel first.
    #[cfg(test)]
    pub(crate) rendering_scopes_begun: std::sync::atomic::AtomicU64,
}
"""))
for f in ('kernel_construction.rs','descriptor_ring_of_its_own.rs'):
    sub(K+f,("""            submissions_using_it: Default::default(),
""","""            submissions_using_it: Default::default(),
            #[cfg(test)]
            rendering_scopes_begun: Default::default(),
"""))
# --- a clear reaches the whole texture
sub(G+'pass_lowering/accesses_of_a_lowered_pass.rs',
("""/// The levels and array layers of `resource`'s image that `access` reaches,
/// whatever level a copy names. A copy between two textures reaches every
/// level and face the two share; one with a buffer on a side reaches level 0
/// of layer 0 alone, all the pixels a buffer holds. A volume's slices are
/// drawn as layers though its image has one.
""","""/// The levels and array layers of `resource`'s image that `access` reaches,
/// whatever level a copy or a clear names. A clear, and a copy between two
/// textures, reach every level and face; a copy with a buffer on a side
/// reaches level 0 of layer 0 alone, all the pixels a buffer holds. A volume's
/// slices are drawn as layers though its image has one.
"""),
("""    if pass_kind == GraphPassKind::Copy {
        return if copies_between_two_textures {
            (every_level, every_layer)
        } else {
            (0..1, 0..1)
        };
    }
""","""    match pass_kind {
        GraphPassKind::Clear => return (every_level, every_layer),
        GraphPassKind::Copy if copies_between_two_textures => return (every_level, every_layer),
        GraphPassKind::Copy => return (0..1, 0..1),
        GraphPassKind::Raster { .. } | GraphPassKind::Compute | GraphPassKind::MipChainFill => {}
    }
"""))
