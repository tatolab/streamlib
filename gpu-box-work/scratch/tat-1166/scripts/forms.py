"""forms.py <out dir> <depth|segmentation> <dtype> <eager|default|reduce-overhead|tensorrt|tensorrt-level0>: one form in a fresh process.
From exec to the first finished inference, then 5 s of warm-up, 500 timed inferences, a profile, and the answers against today's."""
import time; T0=time.perf_counter()
import os; born=int(open("/proc/self/stat").read().rsplit(")",1)[1].split()[19])/os.sysconf("SC_CLK_TCK"); before=time.clock_gettime(time.CLOCK_BOOTTIME)-born
import json,sys,subprocess,statistics as st,models,torch
from torch.profiler import profile, ProfilerActivity
S=models.S; out,name,dtype,form=sys.argv[1:5]; r={"model":name,"dtype":dtype,"form":form,"torch":torch.__version__}; cache=os.environ.get("TORCHINDUCTOR_CACHE_DIR","")
r["compile_cache_before_mib"]=round(sum(os.path.getsize(os.path.join(d,f)) for d,_,fs in os.walk(cache) for f in fs)/2**20,1)
xs=models.inputs(name,dtype); torch.cuda.synchronize(); a=time.perf_counter(); r["python_torch_cuda_and_input_s"]=round(before+a-T0,2)
if form.startswith("tensorrt"):
    trt=models.trt_module(); blob=open(f"{S}/engines/{name}-{dtype}{form[8:]}.engine","rb").read(); e=trt.Runtime(trt.Logger(trt.Logger.WARNING)).deserialize_cuda_engine(blob); assert e; c=e.create_execution_context(); io={}
    dt={trt.DataType.FLOAT:torch.float32,trt.DataType.HALF:torch.float16}
    for i in range(e.num_io_tensors): n=e.get_tensor_name(i); io[n]=torch.empty(tuple(e.get_tensor_shape(n)),dtype=dt[e.get_tensor_dtype(n)],device="cuda"); c.set_tensor_address(n,io[n].data_ptr())
    r["io"]={n:[list(t.shape),str(t.dtype)] for n,t in io.items()}; given=io.pop("pixel_values"); (answer,)=io.values(); s=torch.cuda.current_stream().cuda_stream
    def f(x):
        given.copy_(x)
        if not c.execute_async_v3(s): raise SystemExit("execute failed")
        return answer
else:
    m=models.model(name,dtype); g=m if form=="eager" else torch.compile(m,mode=form)
    def f(x): torch.compiler.cudagraph_mark_step_begin(); return g(x)
torch.cuda.synchronize(); b=time.perf_counter(); r["load_s"]=round(b-a,2); x=xs[0]
def once(): t=time.perf_counter_ns(); f(x); torch.cuda.synchronize(); return (time.perf_counter_ns()-t)/1e6
def clock(): return subprocess.run(["nvidia-smi","--query-gpu=clocks.sm,pstate,temperature.gpu","--format=csv,noheader"],capture_output=True,text=True).stdout.strip()
with torch.inference_mode():
    q=[once() for _ in range(5)]; r.update(first_inference_s=round(q[0]/1e3,2),next_four_ms=[round(v,1) for v in q[1:]],ready_from_process_start_s=round(before+b-T0+q[0]/1e3,2))
    t=time.perf_counter()
    while time.perf_counter()-t<5: once()
    v=sorted(once() for _ in range(500))
    p2=subprocess.Popen(["nvidia-smi","--query-gpu=clocks.sm,pstate,temperature.gpu","--format=csv,noheader"],stdout=subprocess.PIPE,text=True)
    while p2.poll() is None: once()
    r["clock_while_running"]=p2.stdout.read().strip()
    r.update(n=len(v),median_ms=round(st.median(v),3),p95_ms=round(v[475],3),p99_ms=round(v[495],3),max_ms=round(v[-1],3))
    torch.cuda.synchronize(); free,total=torch.cuda.mem_get_info(); u=subprocess.run(["nvidia-smi","--query-compute-apps=pid,used_memory","--format=csv,noheader,nounits"],capture_output=True,text=True).stdout
    r["process_gpu_mib"]=next((int(l.split(",")[1]) for l in u.splitlines() if int(l.split(",")[0])==os.getpid()),None); r["torch_peak_mib"]=torch.cuda.max_memory_allocated()>>20
    answers=[f(k).clone() for k in xs]; torch.cuda.synchronize()
    with profile(activities=[ProfilerActivity.CUDA]) as p:
        w=time.perf_counter()
        for _ in range(100): once()
        w=(time.perf_counter()-w)*1e3
    tr=f"{out}/trace.json"; p.export_chrome_trace(tr); ev=[e for e in json.load(open(tr))["traceEvents"] if e.get("ph")=="X" and e.get("cat") in ("kernel","gpu_memcpy","gpu_memset")]; os.remove(tr); k=sorted((e for e in ev if e["cat"]=="kernel"),key=lambda e:e["ts"]); busy=0; end=-1
    for i,j in sorted((e["ts"],e["ts"]+e["dur"]) for e in ev):
        if j>end: busy+=j-max(i,end); end=j
    h=len(k)//100; each=sorted(max(e["dur"] for e in k[i*h:(i+1)*h])/1e3 for i in range(100)) if h else [0]
    r.update(kernels_each=len(k)/100,longest_kernel_ms_median=round(each[len(each)//2],3),longest_kernel_ms_max=round(each[-1],3),longest_kernel=max(k,key=lambda e:e["dur"])["name"][:90] if k else None,gpu_busy_ms_each=round(busy/1e5,3),gpu_busy_share_of_median=round(busy/1e5/r["median_ms"],3))
    ref=f"{S}/engines/{name}-today.pt"
    if form=="eager" and dtype==models.TODAY[name] and not os.path.exists(ref): torch.save([o.cpu() for o in answers],ref)
    r["against_today"]=models.far(name,answers,torch.load(ref))
    if form=="default":
        try: torch._dynamo.reset(); e=torch._dynamo.explain(m)(x); r["graph_breaks"]=e.graph_break_count; r["break_reasons"]=[str(z.reason)[:160] for z in e.break_reasons][:4]
        except Exception as z: r["graph_breaks"]=repr(z)[:300]
r["compile_cache_after_mib"]=round(sum(os.path.getsize(os.path.join(d,f_)) for d,_,fs in os.walk(cache) for f_ in fs)/2**20,1)
print(json.dumps(r)); json.dump(r,open(out+"/form.json","w"),indent=1)
