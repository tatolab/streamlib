"""trt_forms.py <out dir> <depth|segmentation>: ONNX export, TensorRT build, and the same timing as depth_forms.py.
Runs in the project's own Python (its torch and transformers) with only TensorRT and ONNX added from tensorrt-venv."""
import json, os, sys, time, statistics as st, threading, subprocess
sys.path.append(os.path.expanduser("~/worktrees/scratch/tat-1166/tensorrt-venv/lib/python3.12/site-packages"))
import torch, onnx, tensorrt as trt
from torch.profiler import profile, ProfilerActivity
out,which=sys.argv[1],sys.argv[2]; dev="cuda"; r={"form":"tensorrt","model":which,"torch":torch.__version__,"tensorrt":trt.__version__,"onnx":onnx.__version__}
def save(): json.dump(r,open(f"{out}/trt-{which}.json","w"),indent=1)
g=torch.Generator(dev).manual_seed(7)
if which=="depth":
    import quiet; from tatolab.ai import estimate_depth as dep
    model=dep.loaded_depth_model("small").model
    class M(torch.nn.Module):
        def __init__(s): super().__init__(); s.m=model
        def forward(s,pixel_values): return s.m(pixel_values=pixel_values).predicted_depth
    m=M().eval(); x=torch.randn(1,3,518,518,device=dev,generator=g)
    x=torch.nn.functional.interpolate(torch.nn.functional.interpolate(x,size=(24,24)),size=(518,518),mode="bilinear").half()
else:
    import quiet; from tatolab.ai import segment_body_parts as seg
    s=seg.loaded_body_parts_segmenter()
    class M(torch.nn.Module):
        def __init__(self): super().__init__(); self.s=s if isinstance(s,torch.nn.Module) else None
        def forward(self,pixel_values): return s(pixel_values)
    m=M().eval(); n=seg.BODY_PARTS_MODEL_INPUT_SIDE; x=torch.rand(1,n,n,3,device=dev,generator=g)*2-1
def trace(p,name,calls,wall):
    f=f"{out}/trace-{which}-{name}.json"; p.export_chrome_trace(f)
    ev=[e for e in json.load(open(f))["traceEvents"] if e.get("ph")=="X" and e.get("cat") in ("kernel","gpu_memcpy","gpu_memset")]; k=[e for e in ev if e["cat"]=="kernel"]; busy=0; end=-1
    for a,b in sorted((e["ts"],e["ts"]+e["dur"]) for e in ev):
        if b>end: busy+=b-max(a,end); end=b
    top=max(k,key=lambda e:e["dur"]) if k else None
    return {"kernels_each":len(k)/calls,"longest_kernel_ms":top and round(top["dur"]/1e3,3),"longest_kernel_name":top and top["name"][:120],"busy_ms_each":round(busy/1e3/calls,3),"busy_share_while_profiled":round(busy/1e3/wall,3)}
def timed(f,n):
    t=[]
    for _ in range(n): a=time.perf_counter_ns(); f(); torch.cuda.synchronize(); t.append((time.perf_counter_ns()-a)/1e6)
    t.sort(); return {"n":n,"median_ms":round(st.median(t),3),"p95_ms":round(t[int(.95*n)],3),"max_ms":round(t[-1],3)}
def mem(): 
    q=subprocess.run(["nvidia-smi","--query-compute-apps=pid,used_memory","--format=csv,noheader,nounits"],capture_output=True,text=True).stdout
    return next((int(l.split(",")[1]) for l in q.splitlines() if int(l.split(",")[0])==os.getpid()),None)
with torch.inference_mode():
    for _ in range(60): y=m(x)
    torch.cuda.synchronize(); eager=y.clone(); r["eager_same_process"]=timed(lambda:m(x),400); r["process_mib_with_eager"]=mem()
if which=="depth":
    f=os.path.join(out,"..","..","forms","depth-eager.pt"); r["same_eager_output_as_the_forms_run"]=torch.equal(torch.load(f),eager.cpu()) if os.path.exists(f) else "no file"
save(); print(json.dumps(r),flush=True)
a=time.perf_counter(); path=f"{out}/{which}.onnx"
with torch.no_grad(): torch.onnx.export(m,(x,),path,input_names=["pixel_values"],output_names=["out"],dynamo=True,external_data=False)
r["export_s"]=round(time.perf_counter()-a,1); save(); print("exported",r["export_s"],flush=True)
# how the desktop answers while the engine builds: one gnome-shell call every 100 ms
stop=False; pings=[]
def ping():
    while not stop:
        a=time.perf_counter(); ok=subprocess.run(["gdbus","call","--session","-d","org.gnome.Mutter.IdleMonitor","-o","/org/gnome/Mutter/IdleMonitor/Core","-m","org.gnome.Mutter.IdleMonitor.GetIdletime"],capture_output=True).returncode; pings.append(((time.perf_counter()-a)*1e3,ok)); time.sleep(.1)
def build(level):
    logger=trt.Logger(trt.Logger.WARNING); b=trt.Builder(logger); net=b.create_network(); parser=trt.OnnxParser(net,logger)
    if not parser.parse(open(path,"rb").read()): raise SystemExit("parse failed: "+"; ".join(str(parser.get_error(i)) for i in range(parser.num_errors)))
    c=b.create_builder_config()
    if level is not None: c.builder_optimization_level=level
    a=time.perf_counter(); blob=b.build_serialized_network(net,c); return blob,time.perf_counter()-a
level=int(sys.argv[3]) if len(sys.argv)>3 else None; th=threading.Thread(target=ping); th.start()
try:
    with profile(activities=[ProfilerActivity.CUDA]) as p: a=time.perf_counter(); blob,took=build(level); wall=(time.perf_counter()-a)*1e3
finally: stop=True; th.join()
if blob is None: raise SystemExit("the build gave no engine")
open(f"{out}/{which}.engine","wb").write(blob); v=sorted(q for q,_ in pings)
r.update(build_s=round(took,1),optimization_level=level if level is not None else "default",desktop_call_ms_median_max=[round(st.median(v),1),round(v[-1],1)],desktop_calls_failed=sum(k!=0 for _,k in pings),build_kernels=trace(p,"build",1,wall)); save(); print("built",r["build_s"],r["build_kernels"],flush=True)
before=mem(); e=trt.Runtime(trt.Logger(trt.Logger.WARNING)).deserialize_cuda_engine(blob); c=e.create_execution_context()
dt={trt.DataType.FLOAT:torch.float32,trt.DataType.HALF:torch.float16}; io={}
for i in range(e.num_io_tensors):
    n=e.get_tensor_name(i); io[n]=torch.empty(tuple(e.get_tensor_shape(n)),dtype=dt[e.get_tensor_dtype(n)],device=dev); c.set_tensor_address(n,io[n].data_ptr())
r["engine_io"]={n:[list(t.shape),str(t.dtype)] for n,t in io.items()}; stream=torch.cuda.current_stream().cuda_stream
def run():
    io["pixel_values"].copy_(x)
    if not c.execute_async_v3(stream): raise SystemExit("execute failed")
for _ in range(60): run()
torch.cuda.synchronize(); y=next(t for n,t in io.items() if n!="pixel_values").clone(); r["tensorrt_timing"]=timed(run,400)
with profile(activities=[ProfilerActivity.CUDA]) as p:
    a=time.perf_counter()
    for _ in range(100): run(); torch.cuda.synchronize()
    wall=(time.perf_counter()-a)*1e3
r["tensorrt_kernels"]=trace(p,"tensorrt",100,wall)
class Layers(trt.IProfiler):  # TensorRT's own per-layer times, as a second source
    def __init__(s): super().__init__(); s.t={}
    def report_layer_time(s,name,ms): s.t.setdefault(name,[]).append(ms); return True
try:
    c.profiler=q=Layers(); [ (run(),torch.cuda.synchronize()) for _ in range(20)]; k={n:st.median(v) for n,v in q.t.items()}; big=max(k,key=k.get); r["tensorrt_layers"]={"layers":len(k),"longest_ms":round(k[big],3),"longest":big[:120],"sum_ms":round(sum(k.values()),3)}
except Exception as error: r["tensorrt_layers"]=repr(error)
d=(y.float().reshape(eager.shape)-eager.float()).abs(); r.update(largest_difference=d.max().item(),mean_difference=d.mean().item(),eager_range=[eager.min().item(),eager.max().item()],process_mib_before_engine=before,process_mib_with_engine=mem())
save(); print(json.dumps(r))
