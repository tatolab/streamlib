"""build_engine.py <out dir or engine file> <onnx> [optimization level]: one TensorRT build in a fresh process, with only TensorRT loaded."""
import time; t0=time.perf_counter()
import sys,json,os; sys.path.append(os.path.expanduser("~/worktrees/scratch/tat-1166/tensorrt-venv/lib/python3.12/site-packages")); import tensorrt as trt
t1=time.perf_counter(); out=sys.argv[1]; onnx=sys.argv[2]; level=int(sys.argv[3]) if len(sys.argv)>3 else None
log=trt.Logger(trt.Logger.WARNING); b=trt.Builder(log); net=b.create_network(); p=trt.OnnxParser(net,log); data=open(onnx,"rb").read()
assert p.parse(data),[str(p.get_error(i)) for i in range(p.num_errors)]
c=b.create_builder_config()
if level is not None: c.builder_optimization_level=level
t2=time.perf_counter(); blob=b.build_serialized_network(net,c); t3=time.perf_counter(); assert blob is not None
data=bytes(blob); f=out if out.endswith(".engine") else f"{out}/{os.path.basename(onnx)[:-5]}{'' if level is None else f'-level{level}'}.engine"; open(f,"wb").write(data); r={"engine":f,"level":c.builder_optimization_level,"import_and_start_s":round(t1-t0,2),"parse_s":round(t2-t1,2),"build_s":round(t3-t2,2),"engine_mib":round(len(data)/2**20,1),"trt":trt.__version__}
print(json.dumps(r),flush=True)
