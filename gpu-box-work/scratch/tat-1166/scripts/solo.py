"""One inference of each model alone, no render: start to torch.cuda.synchronize(), and the GPU's busy share from the profiler."""
import json, sys, time, statistics as st, torch
from torch.profiler import profile, ProfilerActivity
import torch.nn.functional as F
import quiet
from tatolab.ai import segment_body_parts as seg, estimate_depth as dep
from tatolab.ai.person_regions import body_part_masks_kept_at
from tatolab.ai.depth_estimation_values import nearness_of
N=300; W,H=1280,720; dev=torch.device("cuda"); out={}
segmenter=seg.loaded_body_parts_segmenter(); depth=dep.loaded_depth_model("small")
mask_out=[torch.empty((H,W),dtype=torch.uint8,device=dev) for _ in range(4)]; depth_out=torch.empty((H,W),device=dev)
def bars(c,h,w):  # colour bars with a moving disc, like the test pattern
    x=torch.arange(w,device=dev).expand(h,w); b=(x*7//w); return torch.stack([((b>>k)&1).float()*.75 for k in range(c)])
side=seg.BODY_PARTS_MODEL_INPUT_SIDE; pic=bars(3,side,side).permute(1,2,0)[None]
seg_in={"bars":pic*2-1,"noise":torch.rand(1,side,side,3,device=dev)*2-1,"black":-torch.ones(1,side,side,3,device=dev)}
dep_in={"bars":bars(3,518,518)[None].half(),"noise":torch.randn(1,3,518,518,device=dev).half(),"black":torch.full((1,3,518,518),-2.0,device=dev).half()}
def run_seg(x):
    m=body_part_masks_kept_at(torch.softmax(segmenter(x),dim=-1),0.0,H,W,None)
    for o,v in zip(mask_out,(m.person,m.hair,m.skin,m.clothes)): o.copy_((v.clamp(0,1)*255).round().to(torch.uint8).reshape(o.shape))
def run_dep(x):
    d=depth.model(pixel_values=x).predicted_depth[0][113:405]
    depth_out.copy_(nearness_of(F.interpolate(d[None,None].float(),size=(H,W),mode="bilinear",align_corners=False)[0,0]))
def timed(f,x,n,gap=0.0):
    t=[]
    for _ in range(n):
        if gap: time.sleep(gap)
        a=time.perf_counter_ns(); f(x); torch.cuda.synchronize(); t.append((time.perf_counter_ns()-a)/1e6)
    t.sort(); return {"n":n,"median_ms":round(st.median(t),3),"p95_ms":round(t[int(.95*n)],3),"max_ms":round(t[-1],3)}
with torch.inference_mode():
    for name,f,xs in (("segment body parts",run_seg,seg_in),("estimate depth",run_dep,dep_in)):
        timed(f,xs["bars"],200); r={}
        for k,x in xs.items(): r["back to back, "+k]=timed(f,x,N)
        r["one every 33 ms, bars"]=timed(f,xs["bars"],150,0.025)
        spans=[]; walls=[]
        with profile(activities=[ProfilerActivity.CUDA,ProfilerActivity.CPU]) as p:
            for _ in range(100):
                a=time.perf_counter_ns(); f(xs["bars"]); torch.cuda.synchronize(); walls.append(time.perf_counter_ns()-a)
        path=sys.argv[1]+"/trace-"+name.replace(" ","-")+".json"; p.export_chrome_trace(path)
        ev=[e for e in json.load(open(path))["traceEvents"] if e.get("ph")=="X" and e.get("cat") in("kernel","gpu_memcpy","gpu_memset")]
        iv=sorted((e["ts"],e["ts"]+e["dur"]) for e in ev); busy=0; end=-1
        for a,b in iv:
            if b>end: busy+=b-max(a,end); end=b
        wall=sum(walls)/1e3; r["profiled 100"]={"gpu_events":len(iv),"kernel_union_ms_each":round(busy/1e3/100,3),"wall_ms_each_while_profiled":round(wall/1e3/100,3),"busy_share_while_profiled":round(busy/wall,3) if wall else None}
        ks=sorted((e for e in ev if e["cat"]=="kernel"),key=lambda e:e["ts"]); q=len(ks)//100; each=sorted(max(e["dur"] for e in ks[i*q:(i+1)*q])/1e3 for i in range(100)) if q else [0]
        r["profiled 100"].update(kernels_each=len(ks)/100,longest_kernel_ms_median=round(each[50],3),longest_kernel_ms_max=round(each[-1],3))
        r["profiled 100"]["busy_ms_over_unprofiled_median"]=round(busy/1e3/100/r["back to back, bars"]["median_ms"],3)
        out[name]=r
out["torch"]=torch.__version__; out["gpu"]=torch.cuda.get_device_name()
print(json.dumps(out,indent=1)); json.dump(out,open(sys.argv[1]+"/solo.json","w"),indent=1)
