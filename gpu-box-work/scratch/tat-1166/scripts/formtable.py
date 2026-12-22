import json,glob,os,sys
S=os.path.expanduser("~/worktrees/scratch/tat-1166/jobs/")
for m in sys.argv[1:]:
    for f in sorted(glob.glob(f"{S}{m}-*/out.txt")):
        l=[x for x in open(f).read().splitlines() if x.startswith("{")]; n=f.split("/")[-2]
        if not n.endswith(("-r1","-r2")): print(n,l[-1] if l else "NO RESULT "+open(f).read()[-300:]); continue
        if not l: print(n,"NO RESULT",open(f).read()[-500:]); continue
        r=json.loads(l[-1]); print(n,{k:r.get(k) for k in ("median_ms","p95_ms","p99_ms","max_ms","ready_from_process_start_s","python_torch_cuda_and_input_s","load_s","first_inference_s","next_four_ms","clock_while_running","process_gpu_mib","torch_peak_mib","kernels_each","longest_kernel_ms_median","longest_kernel_ms_max","gpu_busy_ms_each","graph_breaks","compile_cache_before_mib","compile_cache_after_mib") if r.get(k) is not None})
        for i,a in enumerate(r["against_today"]): print("      input",i,{k:(float(f"{v:.3g}") if isinstance(v,float) else v) for k,v in a.items()})
