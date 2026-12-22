"""The load kill.py starts: load A step after step, or `stuck`: kernels of load B's size (about 20 ms) submitted for ever.
At most 40 of them are ever queued, so what a kill leaves behind is under about a second of short kernels."""
import sys, time, pathlib, importlib.util, torch
spec=importlib.util.spec_from_file_location("loads",pathlib.Path.home()/"worktrees/tat-1166-gpu-sharing/packages/tatolab-ai/python/tatolab/ai/tat_1166_loads.py")
loads=importlib.util.module_from_spec(spec); spec.loader.exec_module(loads)
say=lambda w: print(w,time.monotonic_ns(),flush=True)
stuck=sys.argv[1]=="stuck"; load=loads.load_of("B" if stuck else "A")
for c in load.chunks: c()
torch.cuda.synchronize(); say("ready")
if stuck:
    a=time.perf_counter(); load.chunks[0](); torch.cuda.synchronize(); ms=(time.perf_counter()-a)*1e3
    if ms>150: say(f"kernel-too-long-{ms:.0f}ms"); sys.exit(4)
    say("stuck"); pending=[]; i=0
    while True:
        load.chunks[i%len(load.chunks)](); e=torch.cuda.Event(); e.record(); pending.append(e); i+=1
        if len(pending)>=40: pending.pop(0).synchronize()
while True:
    say("step")
    for c in load.chunks: c()
    torch.cuda.synchronize(); say("done")
