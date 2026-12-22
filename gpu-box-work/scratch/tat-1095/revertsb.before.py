import subprocess,sys,os,re
R=os.path.expanduser('~/worktrees/tat-1095/runtime/streamlib-engine/src/')
G='core/context/gpu_context/'; S='core/context/surfaces_and_their_stores/'; P='core/compiler/compiler_ops/subprocess_escalate/'
NW='TextureAccessLeft::never_written()'
C='surface_color_conversion/'
RG=G+'render_graph_compile/'; GR='test(render_graph)'; ALL='test(render_graph) | test(draws_sharing) | test(pass_lists_in_flight)'
T="test(a_retained_program_s_render_graph)"
L={
# load, store, scopes
'moveup':(RG+'rendering_scopes.rs','needs_of_one.writes_anything() || needs_of_other.writes_anything()','false && (needs_of_one.writes_anything() || needs_of_other.writes_anything())',GR),
'scopebarrier':(RG+'mod.rs','                scope.is_a_target()\n                    || ','                true || scope.is_a_target()\n                    || ',GR),
'scopeextent':(RG+'rendering_scopes.rs','extent == drawn && any','(true || extent == drawn) && any',GR),
'neverjoin':(RG+'mod.rs','compiled.place_of_the_pass_joining_the_open_scope(&to_run, may_move_up)','compiled.place_of_the_pass_joining_the_open_scope(&to_run, may_move_up).filter(|_| false)',ALL),
'storeall':(RG+'rendering_scopes.rs','| (ReadAfter::ByNothing, _) => AttachmentStore::NotStored','| (ReadAfter::ByNothing, _) => AttachmentStore::Stored',GR),
'storedeclared':(RG+'rendering_scopes.rs','(ReadAfter::ByAKnownReader, _)\n','(ReadAfter::ByAKnownReader, TargetStore::Keep)\n',GR),
'dontcare':(RG+'mod.rs','TargetLoad::DontCare => AttachmentStart::NotCaredFor','TargetLoad::DontCare => AttachmentStart::ClearedToItsValue',GR+' | test(pass_lowering)'),
'transiententry':(RG+'mod.rs','self.after_the_graph != AfterTheGraph::HeldForThePassesAlone\n            && !self.entry','!self.entry',GR),
'gputimeplace':(G+'pass_list_planned.rs','.filter_map(|pass| place_of_each[*pass])\n            .collect()','.filter_map(|pass| place_of_each[*pass])\n            .enumerate().map(|(place, _)| place).collect()',T+' | test(draws_sharing)'),
# culling
'cullread':(RG+'what_is_read_after.rs','if !scope.reads.is_nothing() {','if false && !scope.reads.is_nothing() {',GR),
'cullnone':(RG+'what_is_read_after.rs','if !read_after.nothing_reads_what_it_writes(needs) {','if true || !read_after.nothing_reads_what_it_writes(needs) {',GR+' | '+T),
'cullkept':(RG+'what_is_read_after.rs','written.after_the_graph == AfterTheGraph::HeldForThePassesAlone\n','(true || written.after_the_graph == AfterTheGraph::HeldForThePassesAlone)\n',GR),
'cullclose':(RG+'mod.rs','if !named_by_a_pass[index] {','if !named_by_a_pass[index] || states[index].iter().all(|state| *state == resource.entry) {',GR),
# a copy with a buffer
'copywhole':(G+'pass_lowering/accesses_of_a_lowered_pass.rs','return if copies_between_two_textures {','return if true || copies_between_two_textures {','test(buffer_copy)'),
'copyrefused':(RG+'mod.rs','if !any_it_reads_is_written {','if !any_it_reads_is_written && !written[access.resource].contains(&true) {','test(buffer_copy) | '+GR),
# compiles kept
'keptentry':(RG+'mod.rs','            && self.entry == other.entry\n','',GR+' | '+T),
'kepthandle':(RG+'mod.rs','            && self.entry == other.entry\n','            && self.entry == other.entry\n            && self.key == other.key\n',GR),
'keptnone':(P+'pass_lists/frame_program_resolved.rs','program.is_some().then(RenderGraphCompilesKept::default)','program.as_ref().filter(|_| false).map(|_| RenderGraphCompilesKept::default())',T),
'keptlatest':(RG+'compiles_kept.rs','            kept[place..].rotate_left(1);\n            let compiled = Arc::clone(&kept[kept.len() - 1].compiled);','            let compiled = Arc::clone(&kept[place].compiled);',GR),
'recheck':(G+'pass_list_submission.rs','self.bring_the_plan_up_to_date(&mut planned, passes, &HashMap::new())?;','let _ = &mut planned;',T),
'replan':(G+'pass_list_submission.rs','Err(_) => self.plan_the_passes(passes, compiles_kept)?,','Err(refused) => return Err(refused),',T),
'enteredin':(RG+'mod.rs','            (AfterTheGraph::LeftInTheLayoutItEnteredIn, entered_in) => entered_in,\n','            (AfterTheGraph::LeftInTheLayoutItEnteredIn, _) => self.rests_in,\n',GR+' | test(copy)'),
'togetherrecord':(G+'pass_lists_submitted_together.rs','                    if still_holds {','                    if true || still_holds {','test(subprocess_escalate::graphics) | test(pass_list)'),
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
