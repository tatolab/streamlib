# revertsa.py [names]: the speed commit's reverts, each run on lavapipe in ../tat-1095-a (under the lock)
import sys,os,subprocess,re
H=os.path.expanduser('~'); T=H+'/worktrees/tat-1095-a'; G=T+'/runtime/streamlib-engine/src/core/context/gpu_context/'; C='render_graph_compile/'; L='pass_lowering/accesses_of_a_lowered_pass.rs'
R={
'nosplit':(C+'state_of_each_resource.rs','&& resource.subresource_count() > 1','&& resource.subresource_count() > usize::MAX - 1'),
'partaswhole':(C+'mod.rs','            || (self.levels == (0..resource.mip_levels)\n                && self.layers == (0..resource.array_layers))','            || self.levels.start < resource.mip_levels'),
'collapse':(C+'state_of_each_resource.rs','rest.iter().all(|state| state == first)','rest.iter().all(|state| state.state.layout == first.state.layout)'),
'wholeforgotten':(C+'what_a_pass_needs.rs','            .map(|subresource| (subresource, *whole))\n','            .map(|subresource| (subresource, *whole))\n            .take(0)\n'),
'togetherlost':(C+'what_a_pass_needs.rs','*earlier = both_in_one_layout(resource, (0, 0), earlier, scope)?;','both_in_one_layout(resource, (0, 0), earlier, scope)?;'),
'mergebyresource':(L,'            && first.history == access.history\n            && first.subresources == access.subresources\n',''),
'mergestages':(L,'lowered[*place].shader_stages |= shader_stages_of(access.stages);','let _ = place;'),
'mergewrites':(L,'matches!(access.usage, AccessUsage::SampledRead { .. })','matches!(access.usage, AccessUsage::SampledRead { .. } | AccessUsage::StorageImage { .. })'),
'layoutconflict':(C+'what_a_pass_needs.rs','if earlier.layout != scope.layout {','if earlier.layout != scope.layout && resource.name.is_empty() {'),
'entrycheck':('pass_recording/mod.rs','            return true;\n        }\n        // A graph refused','            return true;\n        }\n        if self.compiled.order.len() < usize::MAX {\n            return true;\n        }\n        // A graph refused'),
'entrywriter':('render_graph_of_the_lowered_passes.rs','any_moved |= resource.entry != entry;','any_moved |= SubresourceState { last_write: if std::mem::discriminant(&resource.entry.last_write) == std::mem::discriminant(&entry.last_write) { entry.last_write } else { resource.entry.last_write }, ..resource.entry } != entry;'),
'entrywritten':('render_graph_of_the_lowered_passes.rs','any_moved |= resource.entry != entry;','let nothing = SubresourceState::never_written().last_write; any_moved |= SubresourceState { last_write: if resource.entry.last_write == nothing || entry.last_write == nothing { entry.last_write } else { resource.entry.last_write }, ..resource.entry } != entry;'),
'entryvisible':('render_graph_of_the_lowered_passes.rs','any_moved |= resource.entry != entry;','any_moved |= SubresourceState { visible_to: entry.visible_to, ..resource.entry } != entry;'),
'entryreads':('render_graph_of_the_lowered_passes.rs','any_moved |= resource.entry != entry;','any_moved |= SubresourceState { reads: entry.reads, ..resource.entry } != entry;'),
'entrylayoutonly':('render_graph_of_the_lowered_passes.rs','any_moved |= resource.entry != entry;','any_moved |= resource.entry.layout != entry.layout;'),
}
names=sys.argv[1:] or list(R)
env=dict(os.environ,VK_DRIVER_FILES=H+'/worktrees/scratch/tat-1154/lvp/lvp_icd.x86_64.json',LD_LIBRARY_PATH=H+'/worktrees/scratch/tat-1154/lvp',STREAMLIB_VULKAN_SYNC_VALIDATION='1')
for n in names:
    f,a,b=R[n]; p=G+f; s=open(p).read(); assert s.count(a)==1,(n,s.count(a))
    try:
        open(p,'w').write(s.replace(a,b))
        o=subprocess.run(['cargo','nextest','run','--locked','--profile','ci-synchronization-validation','-p','streamlib-engine','--lib','--no-fail-fast','-E','test(render_graph) + test(pass_lowering) + test(pass_list) + test(pass_recording)'],cwd=T,env=env,capture_output=True,text=True)
    finally:
        open(p,'w').write(s); os.utime(p)
    t=o.stdout+o.stderr
    print('### REVERT',n,'rc',o.returncode)
    for l in dict.fromkeys(re.findall(r'^.*(?:Summary|^error|\bFAIL\b|SIGABRT|panicked at|unsound|SYNC-HAZARD|VUID).*$',t,re.M)): print('   ',l.strip()[:230])
    sys.stdout.flush()
