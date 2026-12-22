"""export.py <out dir> <depth|segmentation> <dtype> [device]: ONNX export in a fresh process."""
import time; t0=time.perf_counter()
import json,sys,models,torch
out,name,dtype=sys.argv[1:4]; dev=sys.argv[4] if len(sys.argv)>4 else "cuda"
m=models.model(name,dtype,dev); x=models.inputs(name,dtype,dev)[0]; t1=time.perf_counter(); f=f"{out}/{name}-{dtype}.onnx"
with torch.no_grad():
    sys.path.append(models.S+"/tensorrt-venv/lib/python3.12/site-packages")
    torch.onnx.export(m,(x,),f,input_names=["pixel_values"],output_names=["answer"],dynamo=True,external_data=False)
t2=time.perf_counter(); import os; r={"model":name,"dtype":dtype,"load_s":round(t1-t0,1),"export_s":round(t2-t1,1),"onnx_mib":round(os.path.getsize(f)/2**20,1)}
print(json.dumps(r)); json.dump(r,open(f"{out}/export.json","w"))
