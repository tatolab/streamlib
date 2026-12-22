import subprocess,sys,os,re
R=os.path.expanduser('~/worktrees/tat-1095/runtime/streamlib-engine/src/')
G='core/context/gpu_context/'; S='core/context/surfaces_and_their_stores/'; P='core/compiler/compiler_ops/subprocess_escalate/'
NW='TextureAccessLeft::never_written()'
C='surface_color_conversion/'
RG=G+'render_graph_compile/'; V='vulkan/rhi/'; GR='test(render_graph)'; ALL='test(render_graph) | test(draws_sharing) | test(pass_lists_in_flight)'
T="test(a_retained_program_s_render_graph)"
L={
# load, store, scopes
'moveup':(RG+'what_a_pass_needs.rs','|| !(scope.writes_anything() || scope_too.writes_anything())','|| true || !(scope.writes_anything() || scope_too.writes_anything())',GR),
'overlaps':(RG+'kept_for_each_subresource.rs','self == other || self == Self::TheWhole || other == Self::TheWhole','self == other',GR),
'nosplit':(RG+'kept_for_each_subresource.rs','&& resource.subresource_count() > 1','&& resource.subresource_count() > usize::MAX - 1',GR),
'collapse':(RG+'kept_for_each_subresource.rs','rest.iter().all(|kept| kept == first)','rest.iter().all(|_| true)',GR),
'partaswhole':(RG+'mod.rs','            || (self.levels == (0..resource.mip_levels)\n                && self.layers == (0..resource.array_layers))','            || self.levels.start < resource.mip_levels',GR),
'scopestate':(RG+'state_of_each_resource.rs','kept.state.after(scope, None);','',GR),
'scopebarrier':(RG+'mod.rs','                scope.is_a_target()\n                    || ','                true || scope.is_a_target()\n                    || ',GR),
'scopeextent':(RG+'rendering_scopes.rs','extent == drawn && any','(true || extent == drawn) && any',GR),
'neverjoin':(RG+'mod.rs','compiled.place_of_the_pass_joining_the_open_scope(&to_run, may_move_up)','compiled.place_of_the_pass_joining_the_open_scope(&to_run, may_move_up).filter(|_| false)',ALL),
'storeall':(RG+'rendering_scopes.rs','| (ReadAfter::ByNothing, _) => AttachmentStore::NotStored','| (ReadAfter::ByNothing, _) => AttachmentStore::Stored',GR),
'storedeclared':(RG+'rendering_scopes.rs','(ReadAfter::ByAKnownReader, _)\n','(ReadAfter::ByAKnownReader, TargetStore::Keep)\n',GR),
'dontcare':(RG+'mod.rs','TargetLoad::DontCare => AttachmentStart::NotCaredFor','TargetLoad::DontCare => AttachmentStart::ClearedToItsValue',GR+' | test(pass_lowering)'),
'transiententry':(RG+'mod.rs','self.after_the_graph != AfterTheGraph::HeldForThePassesAlone\n            && !self.entry','!self.entry',GR),
'gputimeplace':(G+'pass_recording/mod.rs','                    timed_in_the_order_marked.extend(passes.map(|pass| pass.place_among_the_timed));','                    let next = timed_in_the_order_marked.len(); timed_in_the_order_marked.extend(passes.enumerate().map(|(place, _)| next + place));',T+' | test(draws_sharing)'),
'scopeeach':(V+'command_recording_and_sync/vulkan_command_recorder/command_recorder_dispatch_and_submission.rs','            self.record_a_gpu_timestamp_mark();\n        }\n        first.kernel','            self.record_a_gpu_timestamp_mark();\n            first.kernel.end_the_rendering_scope(self.command_buffer);\n            first.kernel.begin_the_rendering_scope_of(self.command_buffer, &pass.checked, stores);\n        }\n        first.kernel','test(draws_sharing)'),
'opstore':(V+'kernels/vulkan_graphics_kernel/offscreen_attachment_entry.rs','AttachmentStore::NotStored => vk::AttachmentStoreOp::DONT_CARE','AttachmentStore::NotStored => vk::AttachmentStoreOp::STORE','test(attachment_load_and_store_ops)'),
'opload':(V+'kernels/vulkan_graphics_kernel/offscreen_attachment_entry.rs','DontCare { .. } => (vk::AttachmentLoadOp::DONT_CARE, None)','DontCare { .. } => (vk::AttachmentLoadOp::LOAD, None)','test(attachment_load_and_store_ops)'),
# culling
'cullread':(RG+'what_is_read_after.rs','if !scope.reads.is_nothing() {','if false && !scope.reads.is_nothing() {',GR),
'cullnone':(RG+'what_is_read_after.rs','if !read_after.nothing_reads_what_it_writes(needs) {','if true || !read_after.nothing_reads_what_it_writes(needs) {',GR+' | '+T),
'cullkept':(RG+'what_is_read_after.rs','written.after_the_graph == AfterTheGraph::HeldForThePassesAlone\n','(true || written.after_the_graph == AfterTheGraph::HeldForThePassesAlone)\n',GR),
'cullclose':(RG+'mod.rs','if state.is_as_never_touched() {','if state.standing_for_every_subresource() == resource.entry {',GR),
'cullnever':(RG+'mod.rs','if state.is_as_never_touched() {','if false && state.is_as_never_touched() {',GR+' | '+T),
# a copy with a buffer
'clearpart':(G+'pass_lowering/accesses_of_a_lowered_pass.rs','        GraphPassKind::Clear => return (every_level, every_layer),\n','        GraphPassKind::Clear => {}\n','test(what_a_copy_or_a_clear_reaches)'),
'copywhole':(G+'pass_lowering/accesses_of_a_lowered_pass.rs','GraphPassKind::Copy if copies_between_two_textures =>','GraphPassKind::Copy if true || copies_between_two_textures =>','test(what_a_copy_or_a_clear_reaches)'),
'copyrefused':(RG+'mod.rs','if !any_it_reads_is_written {','if !any_it_reads_is_written && !resource.every_subresource().any(|one| states[access.resource].was_written_at(resource, one)) {','test(what_a_copy_or_a_clear_reaches) | '+GR),
# compiles kept
'keptentry':(RG+'mod.rs','            && *entry == other.entry\n','',GR+' | '+T),
'keptlevels':(RG+'mod.rs','            && *mip_levels == other.mip_levels\n','',GR),
'keptlayers':(RG+'mod.rs','            && *array_layers == other.array_layers\n','',GR),
'keptaspect':(RG+'mod.rs','            && *aspect == other.aspect\n','',GR),
'keptrestsin':(RG+'mod.rs','            && *rests_in == other.rests_in\n','',GR),
'keptafter':(RG+'mod.rs','            && *after_the_graph == other.after_the_graph\n','',GR),
'keptpasses':(RG+'mod.rs','.all(|(pass, other)| pass.compiles_as(other))','.all(|_| true)',GR),
'keptcount':(RG+'mod.rs','        resources.len() == other.resources.len()\n            && passes','        passes',GR),
'keptname':(RG+'mod.rs','*kind == other.kind && *accesses == other.accesses','self.name == other.name && *kind == other.kind && *accesses == other.accesses',GR),
'refusedlevel':(G+'pass_lowering/accesses_of_a_lowered_pass.rs','        refuse_subresources_the_bound_texture_does_not_hold(surface_id, access, resource)?;\n','        let _ = (surface_id, refuse_subresources_the_bound_texture_does_not_hold);\n',T+' | test(pass_lowering)'),
'kepthandle':(RG+'mod.rs','            && *entry == other.entry\n','            && *entry == other.entry\n            && self.key == other.key\n',GR),
'keptnone':(P+'pass_lists/frame_program_resolved.rs','program.is_some().then(RenderGraphCompilesKept::default)','program.as_ref().filter(|_| false).map(|_| RenderGraphCompilesKept::default())',T),
'keptlatest':(RG+'compiles_kept.rs','            kept[place..].rotate_left(1);\n            let compiled = Arc::clone(&kept[kept.len() - 1].compiled);','            let compiled = Arc::clone(&kept[place].compiled);',GR),
'recheck':(G+'pass_list_submission.rs','self.bring_the_plan_up_to_date(\n                            &mut planned,\n                            passes,\n                            compiles_kept,\n                            &HashMap::new(),\n                        )?;','let _ = &mut planned;',T),
'replan':(G+'pass_list_submission.rs','Err(_) => self.plan_the_passes(passes, compiles_kept)?,','Err(refused) => return Err(refused),',T),
'enteredin':(RG+'mod.rs','            (AfterTheGraph::LeftInTheLayoutItEnteredIn, entered_in) => entered_in,\n','            (AfterTheGraph::LeftInTheLayoutItEnteredIn, _) => self.rests_in,\n',GR+' | test(copy)'),
'togetherrecord':(G+'pass_lists_submitted_together.rs','                    if still_holds {','                    if true || still_holds {','test(subprocess_escalate::graphics) | test(pass_list)'),
}
names=sys.argv[1:] or list(L)
for n in names:  # every pattern must match exactly once before anything runs
    f,o,_,_=L[n]; c=open(R+f).read().count(o); assert c==1,(n,c)
sc=os.path.expanduser('~/worktrees/scratch/tat-1095/')
if os.environ.get('CHECK'): print(len(names),'patterns match'); sys.exit()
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
