import subprocess,sys,os,re
R=os.path.expanduser('~/worktrees/tat-1095-c/runtime/streamlib-engine/src/')
G='core/context/gpu_context/'; S='core/context/surfaces_and_their_stores/'; P='core/compiler/compiler_ops/subprocess_escalate/'
NW='TextureAccessLeft::never_written()'
C='surface_color_conversion/'
RG=G+'render_graph_compile/'; V='vulkan/rhi/'; GR='test(render_graph)'; ALL='test(render_graph) | test(draws_sharing) | test(pass_lists_in_flight)'
T="test(a_retained_program_s_render_graph)"
TG='test(pass_list) | test(one_compile)'
J=G+'pass_lists_submitted_together.rs'; W=V+'command_recording_and_sync/vulkan_command_recorder/command_recorder_submission_with_others.rs'; D=V+'command_recording_and_sync/vulkan_command_recorder/command_recorder_offscreen_draw.rs'
AC=G+'pass_lowering/accesses_of_a_lowered_pass.rs'; OL=RG+'order_of_the_lists.rs'
L={
'c-givenorder':(OL,'                    runs_after[list][*writer] = Some(RunsAfter::ToReadWhatItWrites);','                    let _ = (list, writer);',GR+' | '+TG),
'c-writerorder':(OL,'                runs_after[later][earlier] = Some(RunsAfter::ToWriteOverIt);','                let _ = (later, earlier);',GR),
'c-writergives':(OL,'                runs_after[later][earlier] = Some(RunsAfter::ToWriteOverIt);','                if runs_after[earlier][later].is_none() { runs_after[later][earlier] = Some(RunsAfter::ToWriteOverIt); }',GR),
'c-writtenread':(OL,'        only_read.retain(|named| written.binary_search(named).is_err());','',GR),
'c-ring':(OL,'            })?;\n            order.push','            }).or(Some(0))?;\n            order.push',GR),
'c-ringreads':(OL,'                && self.runs_after_at_any_remove(writer, list)\n','',GR),
'c-answerorder':(J,'        answered.sort_unstable_by_key(|(place, _)| *place);\n','',TG),
'c-recheck':(J,'                    if still_holds {','                    if true || still_holds {',TG),
'c-refusesall':(J,'                    recorded.planned.publish_the_states_it_leaves();','                    let _ = recorded;',TG),
'c-batcheach':(W,'.chunk_by(|one, next| !one && !next)','.chunk_by(|_, _| false)','test(vulkan_command_recorder)'),
'c-batchwaits':(W,'.chunk_by(|one, next| !one && !next)','.chunk_by(|_, _| true)','test(vulkan_command_recorder) | '+TG),
'c-signalall':(W,'|one, other| one.semaphore() == other.semaphore()','|_, _| false',TG+' | test(two_lists_writing_one_surface)'),
'c-secondslot':(D,'        self.host_inner()\n            .refuse_a_graphics_kernel_already_recorded(draw_bindings.kernel())?;\n','','test(vulkan_graphics_kernel)'),
'c-exportkept':(AC,'(Some(DeclaredResource::Exported(_)), _)','(Some(DeclaredResource::Exported(_)), BoundResource::StorageBuffer(_))','test(an_export_left) | '+TG+' | '+GR),
'c-bufferkept':(AC,'            BoundResource::StorageBuffer(_)\n            | BoundResource::GeometryBuffer(_)\n            | BoundResource::PixelBuffer(_),','            BoundResource::GeometryBuffer(_),',TG+' | test(storage_buffer) | test(pixel_buffer)'),
'c-exportcopied':(G+'render_graph_of_the_lowered_passes.rs','resource.after_the_graph == AfterTheGraph::KeptAsLeft','resource.after_the_graph != AfterTheGraph::HeldForThePassesAlone','test(an_export_left) | '+TG+' | test(copy)'),
'c-composerefused':(V+'frame_conversion/vulkan_offscreen_compositor.rs','.inspect_err(|_| recorder.abort_recording())','','test(vulkan_offscreen_compositor)'),
'c-drawbarrier':(D,'            images: color_barriers.chain(depth_barrier).collect(),','            images: color_barriers.chain(depth_barrier).take(0).collect(),','test(vulkan_graphics_kernel) | test(vulkan_offscreen_compositor)'),
'c-heuristicoff':(V+'device/vulkan_validation_messenger.rs','SYNCVAL_SHADER_ACCESSES_HEURISTIC_ENABLED_VALUE: [vk::Bool32; 1] = [vk::TRUE];','SYNCVAL_SHADER_ACCESSES_HEURISTIC_ENABLED_VALUE: [vk::Bool32; 1] = [vk::FALSE];','test(vulkan_validation_messenger)'), # never with ABORT=1: its tests skip there
'c-depthbarrier':(D,'color_barriers.chain(depth_barrier).collect()','color_barriers.chain(depth_barrier.filter(|_| false)).collect()','test(depth_tested)'),
}
names=sys.argv[1:] or list(L)
for n in names:  # every pattern must match exactly once before anything runs
    f,o,_,_=L[n]; c=open(R+f).read().count(o); assert c==1,(n,c)
sc=os.path.expanduser('~/worktrees/scratch/tat-1095/')
if os.environ.get('CHECK'): print(len(names),'patterns match'); sys.exit()
for n in names:
    f,o,w,flt=L[n]
    env=dict(os.environ,ENVV='STREAMLIB_VULKAN_SYNC_VALIDATION=1'+(' STREAMLIB_VULKAN_VALIDATION_ABORT_ON_ERROR=1' if os.environ.get('ABORT') else ''),FEAT='--features=streamlib-engine/hardware-tests')
    subprocess.run([sc+'revertc.sh',n,f,o,w,flt],env=env,stdout=subprocess.DEVNULL)
    log=open(os.path.expanduser(f'~/worktrees/logs/tat-1095-revert-{n}.log')).read()
    print('#',n,(re.findall(r'Summary.*',log) or re.findall(r'^error.*(?:\n.*){6}',log,re.M)[:3] or ['no summary'])[-1])
    print('   ',' | '.join(sorted({x.split('::')[-1] for x in re.findall(r'^\s+(?:FAIL|SIGABRT|TIMEOUT) .*',log,re.M)}))[:700])
    for m in sorted({x[:330] for x in re.findall(r"panicked at .*\n(.*(?:\n.*)?)",log)})[:3]: print('      >',m.replace('\n',' '))
    for m in sorted({x[:900] for x in re.findall(r'ABORT_ON_ERROR is set — (.*)',log)})[:3]: print('      *',m)
    for m in sorted(set(re.findall(r'SYNC-HAZARD-[A-Z-]+|VUID-[A-Za-z0-9-]+',log)))[:4]: print('      !',m)
    sys.stdout.flush()
