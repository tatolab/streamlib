"""ready.py <out dir> <eager|default|reduce-overhead|load-engine> [engine file] [tag]: a fresh process, from its start to the first finished inference of the depth model."""
import time; T0=time.perf_counter()
import json,os,sys,subprocess
start_ticks=int(open("/proc/self/stat").read().rsplit(")",1)[1].split()[19]); born=start_ticks/os.sysconf("SC_CLK_TCK"); up=time.clock_gettime(time.CLOCK_BOOTTIME); before=up-born  # exec to here, to 10 ms
out,form=sys.argv[1],sys.argv[2]; r={"form":form,"exec_to_first_line_s":round(before,2)}
import torch
t=time.perf_counter(); r["import_torch_s"]=round(t-T0,2)
x=torch.randn(1,3,518,518,device="cuda",generator=torch.Generator("cuda").manual_seed(7)).half(); torch.cuda.synchronize(); a=time.perf_counter(); r["cuda_start_s"]=round(a-t,2)
if form=="load-engine":
    sys.path.append(os.path.expanduser("~/worktrees/scratch/tat-1166/tensorrt-venv/lib/python3.12/site-packages")); import tensorrt as trt
    blob=open(sys.argv[3],"rb").read(); e=trt.Runtime(trt.Logger(trt.Logger.WARNING)).deserialize_cuda_engine(blob); c=e.create_execution_context(); io={}
    dt={trt.DataType.FLOAT:torch.float32,trt.DataType.HALF:torch.float16}
    for i in range(e.num_io_tensors): n=e.get_tensor_name(i); io[n]=torch.empty(tuple(e.get_tensor_shape(n)),dtype=dt[e.get_tensor_dtype(n)],device="cuda"); c.set_tensor_address(n,io[n].data_ptr())
    s=torch.cuda.current_stream().cuda_stream; r["engine_file_mib"]=round(len(blob)/2**20,1)
    def f(): io["pixel_values"].copy_(x); assert c.execute_async_v3(s)
else:
    import quiet; from tatolab.ai import estimate_depth as dep
    m=dep.loaded_depth_model("small").model; g=m if form=="eager" else torch.compile(m,mode=form)
    def f(): torch.compiler.cudagraph_mark_step_begin(); g(pixel_values=x).predicted_depth
torch.cuda.synchronize(); b=time.perf_counter(); r["load_s"]=round(b-a,2)
with torch.inference_mode():
    q=[]
    for _ in range(60): t=time.perf_counter(); f(); torch.cuda.synchronize(); q.append(time.perf_counter()-t)
r.update(first_inference_s=round(q[0],3),exec_to_first_inference_s=round(before+(b-T0)+q[0],2),second_s=round(q[1],3),third_s=round(q[2],3),fourth_s=round(q[3],3),settled_ms=round(sorted(q[20:])[20]*1e3,2))
print(json.dumps(r)); open(f"{out}/ready.jsonl","a").write(json.dumps(r)+"\n")
