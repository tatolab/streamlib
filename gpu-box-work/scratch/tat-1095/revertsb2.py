import subprocess,sys,os,re
R=os.path.expanduser('~/worktrees/tat-1095/runtime/streamlib-engine/src/')
G='core/context/gpu_context/'; S='core/context/surfaces_and_their_stores/'; P='core/compiler/compiler_ops/subprocess_escalate/'
NW='TextureAccessLeft::never_written()'
C='surface_color_conversion/'
RG=G+'render_graph_compile/'; V='vulkan/rhi/'; GR='test(render_graph)'; ALL='test(render_graph) | test(draws_sharing) | test(pass_lists_in_flight)'
T="test(a_retained_program_s_render_graph)"
L={
'storedeclared2':(RG+'rendering_scopes.rs',"""                        (ReadAfter::ByAKnownReader, _)
                        | (ReadAfter::PerhapsOnceTheGraphIsDone, TargetStore::Keep) => {
                            AttachmentStore::Stored
                        }
                        (ReadAfter::PerhapsOnceTheGraphIsDone, TargetStore::Discard)
                        | (ReadAfter::ByNothing, _) => AttachmentStore::NotStored,
""","""                        (
                            ReadAfter::ByAKnownReader | ReadAfter::PerhapsOnceTheGraphIsDone,
                            TargetStore::Keep,
                        ) => AttachmentStore::Stored,
                        (
                            ReadAfter::ByAKnownReader | ReadAfter::PerhapsOnceTheGraphIsDone,
                            TargetStore::Discard,
                        )
                        | (ReadAfter::ByNothing, _) => AttachmentStore::NotStored,
""",GR),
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
