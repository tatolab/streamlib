# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Times one shared encoder (C-RADIOv5-B) against today's two models, each built the way
streamlib builds them (ONNX, then TensorRT at optimization level 1).

timing.py build-onnx <name>   writes onnx/<name>/model.onnx and checks it (no GPU needed)
timing.py reference           finds the person in the picture and keeps the full-precision answers (no GPU needed)
timing.py build <name>        builds engines/<name>.engine (GPU)
timing.py time <name>         times one engine (GPU), one RESULT line
timing.py box                 times the decoder writing one box, in PyTorch (GPU)
timing.py interleave          all engines in turn in one process, so load on the card hits each alike
"""
import glob, json, os, statistics as st, subprocess, sys, time
HERE = os.path.dirname(os.path.abspath(__file__)); os.chdir(HERE)
os.environ.setdefault("HF_HOME", HERE + "/hf"); os.environ.setdefault("TORCH_HOME", HERE + "/torchhome")
STREAMLIB = os.environ.get("STREAMLIB", "/home/user/streamlib")
sys.path[:0] = ["radio_repo", "da3"]
import torch
from torch import nn
NAMES = ["encoder", "encoder_depth", "encoder_depth_cutout", "today_depth", "today_parts"]
H = W = 512

def hub(entry, **k): return torch.hub.load("radio_repo", entry, source="local", version="c-radio_v5-b", **k).eval()
def depth_head():
    from safetensors.torch import load_file
    from huggingface_hub import hf_hub_download
    from depth_anything_3.model.dpt import DPT
    import depth_anything_3.model.dpt as D
    grid = D.create_uv_grid; D.create_uv_grid = lambda *a, **k: grid(*a, **{**k, "dtype": torch.float32})
    add = DPT._add_pos_embed
    DPT._add_pos_embed = lambda self, x, *a, **k: add(self, x.float(), *a, **k).to(x.dtype)  # its embedding is float32
    h = DPT(dim_in=1024, output_dim=1, features=256, out_channels=[256, 512, 1024, 1024])
    w = load_file(hf_hub_download("depth-anything/DA3MONO-LARGE", "model.safetensors"))
    h.load_state_dict({k[len("model.head."):]: v for k, v in w.items() if k.startswith("model.head.")}); return h.eval()

class Shared(nn.Module):
    """One encoder pass, then depth and a cutout from a box, as one graph."""
    def __init__(self, depth, cutout):
        super().__init__()
        cap = hub("radio_captioner", segmentation=True) if cutout else None
        self.radio = hub("radio_model", adaptor_names=["da3"] if depth else None)
        self.head = depth_head() if depth else None
        self.sam_mlp = cap.sam_adaptor.feat_mlp if cutout else None
        self.sam = cap.sam_decoder if cutout else None
    def forward(self, x, box=None):
        r = self.radio(x)
        if self.head is None: return r[1] if not isinstance(r, dict) else r["backbone"].features
        out = []; gh, gw = H // 16, W // 16
        f = r["da3"].features.to(x.dtype)  # RADIO hands adaptor features on in float32
        out.append(self.head([(c.unsqueeze(1),) for c in f.split(1024, -1)], 14 * gh, 14 * gw, patch_start_idx=0)["depth"])
        if self.sam is not None:
            t = r["backbone"].features.to(x.dtype); d = self.sam; pe = d.prompt_encoder
            # The neck squares values of about 500 to normalize them, past what half precision holds.
            e = d.neck(self.sam_mlp(t).transpose(1, 2).reshape(1, -1, gh, gw).float()).to(x.dtype)
            ip = pe.pe_layer((gh, gw)).unsqueeze(0).to(e.dtype)
            dense = pe.no_mask_embed.weight.reshape(1, -1, 1, 1).expand(1, -1, gh, gw)
            c = pe.pe_layer.forward_with_coords(box.reshape(-1, 2, 2) + 0.5, (H, W))
            c = c + torch.stack([pe.point_embeddings[2].weight, pe.point_embeddings[3].weight], 1)
            low, iou = d.mask_decoder(image_embeddings=e, image_pe=ip, sparse_prompt_embeddings=c.to(e.dtype), dense_prompt_embeddings=dense, multimask_output=True)
            out += [low, iou]
        return tuple(out)

def network(name):
    """(module, example inputs), in the precision it would run in."""
    half = torch.float16
    if name.startswith("encoder"):
        m = Shared("depth" in name, "cutout" in name).to(half).eval()
        if m.sam is not None: m.sam.neck.float()
        x = [torch.rand(1, 3, H, W, dtype=half)]
        if "cutout" in name: x.append(torch.tensor([[100., 50., 400., 500.]]))
        return m, tuple(x)
    sys.path.insert(0, STREAMLIB + "/packages/tatolab-ai/python"); sys.path.insert(0, STREAMLIB + "/sdk/tatolab-sdk")
    import importlib.util as u, types
    P = STREAMLIB + "/packages/tatolab-ai/python/tatolab/ai/"
    def mod(n):
        s = u.spec_from_file_location("streamlib_" + n, P + n + ".py"); m = u.module_from_spec(s); sys.modules[s.name] = m; s.loader.exec_module(m); return m
    if name == "today_depth":
        from transformers import AutoModelForDepthEstimation as A
        return mod("depth_anything_network").DepthAnythingNetwork(A.from_pretrained("depth-anything/Depth-Anything-V2-Small-hf", dtype=half)).eval(), (torch.rand(1, 3, 518, 518, dtype=half),)
    f = mod("mediapipe_model_file"); g = mod("tflite_graph_in_torch")
    from pathlib import Path
    p = f.mediapipe_model_file(f.BODY_PARTS_SEGMENTER_MODEL, Path(HERE) / "mediapipe")
    return g.TfliteGraphInTorch(p, torch.device("cpu"), torch.float32).eval(), (torch.rand(1, 256, 256, 3),)

def build_onnx(name):
    a = time.time(); m, x = network(name); d = f"onnx/{name}"; os.makedirs(d, exist_ok=True)
    with torch.no_grad():
        torch.onnx.export(m, x, d + "/model.onnx", input_names=[f"input_{i}" for i in range(len(x))], dynamo=True, external_data=True, verbose=False)
    import onnx; onnx.checker.check_model(d + "/model.onnx")
    g = onnx.load(d + "/model.onnx", load_external_data=False).graph
    print("ONNX", name, [(i.name, [v.dim_value for v in i.type.tensor_type.shape.dim], i.type.tensor_type.elem_type) for i in list(g.input) + list(g.output)], f"{time.time() - a:.0f}s", flush=True)

def reference():
    x = picture(); cap = hub("radio_captioner", segmentation=True)
    with torch.inference_mode():
        r = cap.run(cap.encode([x[0]])[0], "ground", phrase="the person", segment=True); b = [float(v) for v in r.xyxy]; json.dump(b, open("box.json", "w")); del cap
        m = Shared(True, True).eval(); a = m(x, torch.tensor([b])); torch.save([v.float() for v in a], "reference.pt")
        h = network("encoder_depth_cutout")[0](x.half(), torch.tensor([b])); i = int(a[2][0].argmax()); u, v = h[1][0, i] > 0, a[1][0, i] > 0
        print("REFERENCE box", b, "half against full: cutout overlap", round(float((u & v).sum() / (u | v).sum()), 4), "depth off by", round(float(((h[0].float() - a[0]) / a[0]).abs().median()), 4), flush=True)

def sdk():
    import importlib.util as u
    s = u.spec_from_file_location("trtc", STREAMLIB + "/sdk/tatolab-sdk/tatolab/sdk/_tensorrt_model_compiler.py"); m = u.module_from_spec(s); s.loader.exec_module(m); return m
def build(name):
    """The SDK's own builder, handed the graph already exported."""
    from pathlib import Path
    c = sdk(); os.makedirs("engines", exist_ok=True); a = time.time(); real = torch.onnx.export; torch.onnx.export = lambda *k, **w: None
    c.build(nn.Identity(), (0,), Path(f"onnx/{name}"), Path(f"engines/{name}.engine"), lambda s: None); torch.onnx.export = real
    print("BUILT", name, f"{time.time() - a:.0f}s", flush=True)
def picture():
    """A real picture with a person, 512x512."""
    import numpy as np; from PIL import Image
    return torch.from_numpy(np.array(Image.open("picture.jpg").convert("RGB").resize((W, H)))).permute(2, 0, 1)[None].float() / 255
def inputs_of(name):
    x = picture().cuda()
    if name == "today_parts": return (nn.functional.interpolate(x, (256, 256), mode="bilinear").permute(0, 2, 3, 1) * 2 - 1,)
    if name == "today_depth":
        m, s = (torch.tensor(v).cuda().view(1, 3, 1, 1) for v in ((.485, .456, .406), (.229, .224, .225)))
        return (((nn.functional.interpolate(x, (518, 518), mode="bilinear") - m) / s).half(),)
    return (x.half(), torch.tensor([json.load(open("box.json"))], device="cuda")) if "cutout" in name else (x.half(),)
def engine(name):
    from pathlib import Path
    x = inputs_of(name); return sdk().loaded(Path(f"engines/{name}.engine"), [(tuple(i.shape), i.dtype, i.device) for i in x]), x
def card(): return subprocess.run("nvidia-smi --query-gpu=utilization.gpu,memory.used,temperature.gpu,clocks.sm --format=csv,noheader,nounits", shell=True, capture_output=True, text=True).stdout.strip()
def hot(): return int(card().split(",")[2]) >= 79
def summary(name, t, **k):
    t = sorted(t); print("RESULT " + json.dumps(dict(model=name, p50_ms=round(st.median(t), 2), p99_ms=round(t[int(len(t) * .99) - 1], 2), min_ms=round(t[0], 2), runs=len(t), **k)), flush=True)
def interleave(names=NAMES, rounds=300, warm=30):
    before = card(); e = {n: engine(n) for n in names}; t = {n: [] for n in names}; t["today_both"] = []
    for n, (run, x) in e.items():
        o = run(x); torch.cuda.synchronize(); ok = all(bool(torch.isfinite(v.float()).all()) for v in o)
        print("FINITE", n, ok, [tuple(v.shape) for v in o], flush=True)
        if n.startswith("encoder_"):  # against the library's own answer in full precision, kept in reference.pt
            r = torch.load("reference.pt"); g = [v.float().cpu() for v in o]; say = dict(depth_off_by=round(float(((g[0] - r[0]) / r[0]).abs().median()), 4))
            if "cutout" in n: i = int(r[2][0].argmax()); u, v = g[1][0, i] > 0, r[1][0, i] > 0; say["cutout_overlap"] = round(float((u & v).sum() / (u | v).sum()), 4)
            print("MATCHES", n, say, flush=True)
    print("LOAD", card(), flush=True)
    for i in range(rounds + warm):
        if i % 50 == 0 and hot(): print("STOPPED: card at 79 C"); break
        r = {}
        for n, (run, x) in e.items():
            torch.cuda.synchronize(); a = time.perf_counter(); run(x); torch.cuda.synchronize(); r[n] = (time.perf_counter() - a) * 1e3
        if i >= warm:
            for n in names: t[n].append(r[n])
            if "today_parts" in r and "today_depth" in r: t["today_both"].append(r["today_depth"] + r["today_parts"])
    for n, v in t.items():
        if v: summary(n, v, card_before=before, card_after=card())
def box():
    cap = hub("radio_captioner", segmentation=True).cuda()
    x = picture()[0].cuda(); import radio.caption.captioner as C; n = [0]; t = []; w = []; real = C.greedy_decode
    def timed(*a, **k):
        torch.cuda.synchronize(); s = time.perf_counter(); o = real(*a, **k); torch.cuda.synchronize(); w.append((time.perf_counter() - s) * 1e3); n[0] = len(o); return o
    C.greedy_decode = timed
    with torch.inference_mode():
        c = cap.encode([x])[0]
        for task, k in (("ground", dict(phrase="the person")), ("keypoints", {})):
            w.clear(); r = None
            for i in range(25): r = cap.run(c, task, **k)
            summary("decoder " + task, w[5:], tokens=n[0], answer=str(getattr(r, "xyxy", None)))
if __name__ == "__main__":
    a = sys.argv[1:]
    {"build-onnx": build_onnx, "reference": reference, "build": build, "time": lambda n: interleave([n]), "interleave": interleave, "box": box}[a[0]](*a[1:])
