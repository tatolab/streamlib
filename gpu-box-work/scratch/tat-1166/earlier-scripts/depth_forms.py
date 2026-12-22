"""depth_forms.py <out dir> <eager|default|reduce-overhead>: the depth model alone, one form a process; the output is kept to compare."""
import json, sys, time, statistics as st, torch
from torch.profiler import profile, ProfilerActivity
import quiet
from tatolab.ai import estimate_depth as dep
out,form=sys.argv[1],sys.argv[2]; dev="cuda"; model=dep.loaded_depth_model("small").model
g=torch.Generator(dev).manual_seed(7); x=torch.randn(1,3,518,518,device=dev,generator=g)
x=torch.nn.functional.interpolate(torch.nn.functional.interpolate(x,size=(24,24)),size=(518,518),mode="bilinear").half()
r={"form":form,"torch":torch.__version__}
def call(f):
    torch.compiler.cudagraph_mark_step_begin(); return f(pixel_values=x).predicted_depth
with torch.inference_mode():
    f=model
    if form!="eager":
        e=torch._dynamo.explain(model)(pixel_values=x); r["graph_breaks"]=e.graph_break_count; r["graphs"]=e.graph_count; r["break_reasons"]=[str(b.reason)[:200] for b in e.break_reasons][:6]
        torch._dynamo.reset(); f=torch.compile(model,mode=form)
    a=time.perf_counter(); call(f); torch.cuda.synchronize(); r["first_call_s"]=round(time.perf_counter()-a,2)
    for i in range(60):
        a=time.perf_counter(); y=call(f); torch.cuda.synchronize()
        if i<4: r[f"call_{i+2}_ms"]=round((time.perf_counter()-a)*1e3,1)
    y=y.clone(); torch.save(y.cpu(),f"{out}/depth-{form}.pt"); t=[]
    for _ in range(400): a=time.perf_counter_ns(); call(f); torch.cuda.synchronize(); t.append((time.perf_counter_ns()-a)/1e6)
    t.sort(); r.update(n=len(t),median_ms=round(st.median(t),3),p95_ms=round(t[int(.95*len(t))],3),max_ms=round(t[-1],3))
    with profile(activities=[ProfilerActivity.CUDA]) as p:
        w=time.perf_counter()
        for _ in range(100): call(f); torch.cuda.synchronize()
        w=(time.perf_counter()-w)*1e3
tr=f"{out}/trace-depth-{form}.json"; p.export_chrome_trace(tr)
ev=[e for e in json.load(open(tr))["traceEvents"] if e.get("ph")=="X" and e.get("cat") in ("kernel","gpu_memcpy","gpu_memset")]; k=[e["dur"]/1e3 for e in ev if e["cat"]=="kernel"]; busy=0; end=-1
for a,b in sorted((e["ts"],e["ts"]+e["dur"]) for e in ev):
    if b>end: busy+=b-max(a,end); end=b
r.update(kernels_each=len(k)/100,longest_kernel_ms=round(max(k),3) if k else None,busy_ms_each=round(busy/1e5,3),busy_share_while_profiled=round(busy/1e3/w,3),busy_over_unprofiled_median=round(busy/1e5/r["median_ms"],3),peak_mib=torch.cuda.max_memory_allocated()>>20)
if form!="eager":
    e=torch.load(f"{out}/../../forms/depth-eager.pt").float(); d=(torch.load(f"{out}/depth-{form}.pt").float()-e).abs(); r.update(largest_difference=d.max().item(),mean_difference=d.mean().item(),eager_range=[e.min().item(),e.max().item()])
import subprocess,os; q=subprocess.run(["nvidia-smi","--query-compute-apps=pid,used_memory","--format=csv,noheader,nounits"],capture_output=True,text=True).stdout; r["process_mib"]=next((int(l.split(",")[1]) for l in q.splitlines() if int(l.split(",")[0])==os.getpid()),None)
print(json.dumps(r)); json.dump(r,open(f"{out}/depth-{form}.json","w"),indent=1)
