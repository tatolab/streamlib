"""build_engine.py <onnx> <engine> [optimization level]: one TensorRT build in its own process."""
import sys,time,json
t0=time.perf_counter(); import tensorrt as trt; t1=time.perf_counter()
log=trt.Logger(trt.Logger.WARNING); b=trt.Builder(log); net=b.create_network(); p=trt.OnnxParser(net,log); data=open(sys.argv[1],"rb").read()
assert p.parse(data),[str(p.get_error(i)) for i in range(p.num_errors)]
c=b.create_builder_config()
if len(sys.argv)>3: c.builder_optimization_level=int(sys.argv[3])
t2=time.perf_counter(); blob=b.build_serialized_network(net,c); t3=time.perf_counter(); assert blob is not None
data=bytes(blob); open(sys.argv[2],"wb").write(data)
print(json.dumps({"level":c.builder_optimization_level,"import_s":round(t1-t0,2),"parse_s":round(t2-t1,2),"build_s":round(t3-t2,2),"write_s":round(time.perf_counter()-t3,3),"engine_mib":round(len(data)/2**20,1),"trt":trt.__version__}),flush=True)
