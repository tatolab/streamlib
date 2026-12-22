"""The two models, their inputs and how far an answer is from today's: shared by export.py and forms.py."""
import os, sys
import quiet, torch, numpy as np
S=os.path.expanduser("~/worktrees/scratch/tat-1166"); TODAY={"depth":"float16","segmentation":"float32"}
def trt_module():
    sys.path.append(S+"/tensorrt-venv/lib/python3.12/site-packages"); import tensorrt; return tensorrt
class Depth(torch.nn.Module):
    def __init__(s,dtype,dev):
        super().__init__(); from tatolab.ai import estimate_depth as dep
        if dev=="cuda": s.m=dep.loaded_depth_model("small").model.to(getattr(torch,dtype))
        else:
            from transformers import AutoModelForDepthEstimation; c=dep.DEPTH_MODEL_BY_SIZE["small"]; s.m=AutoModelForDepthEstimation.from_pretrained(c.repository,revision=c.revision,dtype=getattr(torch,dtype)).to(dev).eval()
    def forward(s,pixel_values): return s.m(pixel_values=pixel_values).predicted_depth
class Segmentation(torch.nn.Module):
    def __init__(s,dtype,dev):
        super().__init__(); from tatolab.ai import segment_body_parts as g
        s.g=g.TfliteGraphInTorch(g.mediapipe_model_file(g.BODY_PARTS_SEGMENTER_MODEL),torch.device(dev),getattr(torch,dtype))
        if os.environ.get("TAT1166_PLAIN_CONSTANTS"):  # the graph's shapes and axes as Python ints, which torch.compile can read, in place of numpy arrays
            import types; from tatolab.ai import tflite_graph_in_torch as t
            s.g._constant_by_graph_index={k:([int(i) for i in np.atleast_1d(v)] if v.dtype==np.int32 else None) for k,v in s.g._constant_by_graph_index.items()}
            t.numpy=types.SimpleNamespace(atleast_1d=lambda v: v)
    def forward(s,pixel_values): return s.g(pixel_values)
def model(name,dtype,dev="cuda"): return {"depth":Depth,"segmentation":Segmentation}[name](dtype,dev).eval()
def inputs(name,dtype,dev="cuda"):
    """The first is the one timed: our own rendered studio, then crops of it; for segmentation the bust on its plinth, which it takes for a person, the pattern's mascot, and the whole. No person's picture."""
    a=torch.from_numpy(np.load(S+"/runs/one-r1/tat1166-1-no-ai/bench/tat1166-1-no-ai/picture.npy")[...,:3].copy()).float().permute(2,0,1)[None]/255
    crops=[a,a[:,:,360:760,1430:1830],a[:,:,430:730,830:1130],a[:,:,300:1080,300:1080]] if name=="depth" else [a[:,:,350:550,1475:1675],a[:,:,380:490,1520:1630],a[:,:,570:650,985:1065],a]; out=[]
    for c in crops:
        if name=="depth":
            h,w=c.shape[2:]; k=518/max(h,w); q=torch.nn.functional.interpolate(c,size=(round(h*k),round(w*k)),mode="bilinear",antialias=True); f=torch.zeros(1,3,518,518); y,x=(518-q.shape[2])//2,(518-q.shape[3])//2; f[:,:,y:y+q.shape[2],x:x+q.shape[3]]=q
            m=torch.tensor([.485,.456,.406])[None,:,None,None]; d=torch.tensor([.229,.224,.225])[None,:,None,None]; out.append((f-m)/d)
        else: out.append(torch.nn.functional.interpolate(c,size=(256,256),mode="bilinear",antialias=True).permute(0,2,3,1)*2-1)
    return [o.contiguous().to(dev,getattr(torch,dtype)) for o in out]
def far(name,got,ref):
    r=[]
    for g,e in zip(got,ref):
        g,e=g.float().cpu(),e.float().cpu(); d=(g-e).abs()
        if name=="depth":
            rel=(d/e.abs().clamp_min(1e-3)).flatten().sort().values; n=lambda t:(t-t.min())/(t.max()-t.min()); q=(n(g)-n(e)).abs()
            r.append({"relative_median":rel[len(rel)//2].item(),"relative_p99":rel[int(.99*len(rel))].item(),"relative_max":rel[-1].item(),"handed_on_0_to_1_mean":q.mean().item(),"handed_on_0_to_1_max":q.max().item(),"raw_max":d.max().item(),"finite":bool(torch.isfinite(g).all())})
        else:
            p,o=torch.softmax(g,-1),torch.softmax(e,-1); a,b=1-p[...,0],1-o[...,0]
            r.append({"person_share_today":(b>=.5).float().mean().item(),"person_pixels_changed_share":((a>=.5)!=(b>=.5)).float().mean().item(),"person_largest_difference":(a-b).abs().max().item(),"person_mean_difference":(a-b).abs().mean().item(),"class_changed_share":(p.argmax(-1)!=o.argmax(-1)).float().mean().item(),"finite":bool(torch.isfinite(g).all())})
    return r
