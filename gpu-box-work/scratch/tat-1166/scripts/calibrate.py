"""Sizes each load on the GPU alone, then times it and profiles its longest kernel. Writes loads.json."""
import json, sys, time, statistics as st, torch, gc
from torch.profiler import profile, ProfilerActivity
from tatolab.ai.tat_1166_loads import Load, SPEC_FILE
def step_ms(load,n,warm=3):
    t=[]
    for i in range(n+warm):
        a=time.perf_counter_ns(); [c() for c in load.chunks]; torch.cuda.synchronize(); t.append((time.perf_counter_ns()-a)/1e6)
    return sorted(t[warm:])
def chunk_ms(load,n):
    t=[]
    for _ in range(n):
        for c in load.chunks: a=time.perf_counter_ns(); c(); torch.cuda.synchronize(); t.append((time.perf_counter_ns()-a)/1e6)
    return sorted(t)
def free(): gc.collect(); torch.cuda.empty_cache(); torch.cuda.reset_peak_memory_stats()
def sized(kind,spec,target):
    for _ in range(4):
        free(); l=Load(kind,spec); m=st.median(step_ms(l,8)); del l
        new=max(1,round(spec["layers"]*target/m)); 
        if new==spec["layers"]: break
        spec={**spec,"layers":new}
    return spec
specs={"A":({"width":1024,"tokens":1024,"batch":1,"layers":40,"layers_per_chunk":1},100),"C":({"width":1024,"tokens":1024,"batch":1,"layers":12,"layers_per_chunk":1},30),
       "D":({"width":512,"tokens":512,"batch":4,"layers":8,"layers_per_chunk":1},50)}
out={}
t0=time.time()
for n in (4096,5120,6144,7168,8192,10240):
    free(); l=Load("B",{"n":n,"layers":1}); m=st.median(step_ms(l,4)); del l; print("matmul",n,round(m,2),"ms",flush=True)
    if m>=22: break
specs["B"]=({"n":n,"layers":max(1,round(100/m))},None)
for k in "ABCD":
    spec,target=specs[k]
    if target: spec=sized(k,spec,target)
    if k in "ACD":  # as many layers a chunk as stay within 4 ms at the 95th percentile
        for per in range(1,20):
            free(); l=Load(k,{**spec,"layers_per_chunk":per}); chunk_ms(l,2); c=chunk_ms(l,6); del l
            if c[int(.95*len(c))]>3.8: break
            spec={**spec,"layers_per_chunk":per}
    free(); l=Load(k,spec); step_ms(l,20); t=step_ms(l,max(30,int(6000/st.median(step_ms(l,5)))))
    with profile(activities=[ProfilerActivity.CUDA]) as p: step_ms(l,20,0)
    f=sys.argv[1]+f"/trace-load-{k}.json"; p.export_chrome_trace(f)
    ev=[e for e in json.load(open(f))["traceEvents"] if e.get("ph")=="X" and e.get("cat")=="kernel"]; d=sorted(e["dur"]/1e3 for e in ev)
    ev.sort(key=lambda e:e["ts"]); q=len(ev)//20; each=sorted(max(e["dur"] for e in ev[i*q:(i+1)*q])/1e3 for i in range(20)) if q else [0]
    iv=sorted((e["ts"],e["ts"]+e["dur"]) for e in ev); busy=0; end=-1
    for a,b in iv:
        if b>end: busy+=b-max(a,end); end=b
    r={"spec":spec,"step_ms_median":round(st.median(t),2),"step_ms_p95":round(t[int(.95*len(t))],2),"steps_per_s_alone":round(1000/st.mean(t),3),"steps_timed":len(t),
       "kernels_per_step":len(ev)/20,"longest_kernel_of_a_step_ms_median":round(each[len(each)//2],3),"longest_kernel_ms_max":round(d[-1],3) if d else None,"kernel_ms_median":round(d[len(d)//2],4) if d else None,"kernel_ms_p99":round(d[int(.99*len(d))],3) if d else None,"kernel_union_ms_per_step":round(busy/1e3/20,2),
       "peak_allocated_mib":round(torch.cuda.max_memory_allocated()/2**20)}
    if True:
        c=chunk_ms(l,20); r.update(chunks=len(l.chunks),chunk_ms_median=round(st.median(c),2),chunk_ms_p95=round(c[int(.95*len(c))],2),chunk_ms_max=round(c[-1],2),steps_per_s_alone_chunked=round(20*1000/sum(c),3))
    out[k]=r; del l; print(k,json.dumps(r),flush=True)
json.dump(out,open(SPEC_FILE,"w"),indent=1); print("took",round(time.time()-t0),"s")
