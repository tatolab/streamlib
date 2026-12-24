# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Throwaway measurement for TAT-1191: the two AI nodes' models on a Mac, PyTorch on MPS against
Core ML. `--convert-only` converts and stops (works without a Mac). Run with PYTHONPATH naming
the checkout's packages/tatolab-ai/python and sdk/tatolab-sdk."""
import argparse, json, statistics, subprocess, sys, time
from pathlib import Path
import numpy as np, torch


def nearest_for_nearest_exact():
    """coremltools has no nearest-exact; for a whole-number enlargement both pick the same pixel."""
    import torch.nn.functional as F
    resize = F.interpolate
    def interpolate(x, size=None, scale_factor=None, mode="nearest", **k):
        if mode == "nearest-exact":
            assert size is not None and all(int(b) % int(a) == 0 for a, b in zip(x.shape[-2:], size)), (x.shape, size)
            mode = "nearest"
        return resize(x, size=size, scale_factor=scale_factor, mode=mode, **k)
    F.interpolate = interpolate; torch.nn.functional.interpolate = interpolate


def busy_gpu():
    """Another program's rendering: about 6 ms of GPU work 60 times a second."""
    a = torch.rand(1536, 1536, device="mps"); n = 1
    def work():
        b = a
        for _ in range(n): b = torch.tanh(b @ a)
        torch.mps.synchronize()
    for _ in range(20): work()
    while True:
        s = time.perf_counter(); work(); took = time.perf_counter() - s
        if took >= .006 or n >= 64: break
        n = min(64, max(n + 1, int(n * min(2, .006 / took))))
    print(f"busy: {n} products, {took*1e3:.1f} ms", flush=True)
    end = time.perf_counter() + 600; due = time.perf_counter()
    while time.perf_counter() < end:
        work(); due = max(due + 1/60, time.perf_counter()); time.sleep(max(0, due - time.perf_counter()))


def nets(device):
    from tatolab.ai import mediapipe_model_file as mm
    from tatolab.ai.depth_anything_network import DepthAnythingNetwork
    from tatolab.ai.depth_estimation_values import DEPTH_MODEL_BY_SIZE
    from tatolab.ai.tflite_graph_in_torch import TfliteGraphInTorch
    from transformers import AutoModelForDepthEstimation
    c = DEPTH_MODEL_BY_SIZE["small"]
    def depth(dev, dtype):
        m = AutoModelForDepthEstimation.from_pretrained(c.repository, revision=c.revision, dtype=dtype)
        return DepthAnythingNetwork(m).to(dev).eval()
    def seg(dev, dtype):
        return TfliteGraphInTorch(mm.mediapipe_model_file(mm.BODY_PARTS_SEGMENTER_MODEL), dev, dtype).eval()
    return {"depth": (depth, (1, 3, 518, 518), torch.float16), "segmentation": (seg, (1, 256, 256, 3), torch.float32)}


def without_aliases(program):
    """Takes out `alias` steps, which hand on their input unchanged and coremltools can't read."""
    graph = program.graph
    for node in list(graph.nodes):
        if node.op == "call_function" and "alias" in str(node.target):
            node.replace_all_uses_with(node.args[0]); graph.erase_node(node)
    print("steps:", len(graph.nodes), flush=True)


def converted(name, make, shape, out: Path):
    import coremltools as ct
    package = out / f"{name}.mlpackage"
    if package.exists(): return package
    model = make("cpu", torch.float32); example = torch.zeros(shape)
    s = time.perf_counter()
    with torch.no_grad(): program = torch.export.export(model, (example,)).run_decompositions({})
    without_aliases(program)
    m = ct.convert(program, inputs=[ct.TensorType(name="input_0", shape=shape, dtype=np.float16)],
                   outputs=[ct.TensorType(name="output_0", dtype=np.float16)], convert_to="mlprogram",
                   compute_precision=ct.precision.FLOAT16, minimum_deployment_target=ct.target.macOS15)
    m.save(str(package)); print(f"{name}: converted in {time.perf_counter()-s:.1f} s", flush=True)
    return package


def timed(run, seconds, period):
    for _ in range(15): run()
    took = []; end = time.perf_counter() + seconds; due = time.perf_counter()
    while time.perf_counter() < end:
        s = time.perf_counter(); run(); took.append((time.perf_counter() - s) * 1e3)
        if period: due = max(due + period, time.perf_counter()); time.sleep(max(0, due - time.perf_counter()))
    took.sort(); return {"median": round(statistics.median(took), 2), "p99": round(took[int(len(took)*.99)], 2), "n": len(took)}


def main():
    a = argparse.ArgumentParser(); a.add_argument("--convert-only", action="store_true"); a.add_argument("--busy-child", action="store_true")
    a.add_argument("--out", type=Path, default=Path(__file__).parent); a.add_argument("--seconds", type=float, default=4); o = a.parse_args()
    if o.busy_child: return busy_gpu()
    nearest_for_nearest_exact()
    models = nets("cpu"); packages = {n: converted(n, mk, sh, o.out) for n, (mk, sh, _) in models.items()}
    if o.convert_only: return
    import coremltools as ct
    results = {}; runs = {}
    for name, (make, shape, dtype) in models.items():
        x = torch.rand(shape, dtype=dtype, device="mps") * 2 - 1; net = make("mps", dtype)
        def torch_run(net=net, x=x):
            with torch.inference_mode(): y = net(x)
            torch.mps.synchronize(); return y
        runs[name, "PyTorch MPS"] = torch_run
        want = torch_run().float().cpu()
        for unit in ("ALL", "CPU_AND_GPU", "CPU_AND_NE"):
            s = time.perf_counter(); m = ct.models.MLModel(str(packages[name]), compute_units=getattr(ct.ComputeUnit, unit)); load = time.perf_counter() - s
            def ml_run(m=m, x=x):
                y = m.predict({"input_0": x.to(torch.float16).cpu().numpy()})["output_0"]
                y = torch.from_numpy(y).to("mps"); torch.mps.synchronize(); return y
            got = ml_run().float().cpu().reshape(want.shape); runs[name, f"Core ML {unit}"] = ml_run
            results[f"{name} | Core ML {unit} | load s, mean abs difference over spread"] = [round(load, 2), float((got-want).abs().mean() / (want.max()-want.min()))]
        def copies(x=x, y=want.to(torch.float16).numpy()):
            x.to(torch.float16).cpu().numpy(); torch.from_numpy(y).to("mps"); torch.mps.synchronize()
        runs[name, "the two copies alone"] = copies
    def all_runs(label, period):
        for (name, how), run in runs.items():
            results[f"{name} | {how} | {label}"] = r = timed(run, o.seconds, period); print(name, how, label, r, flush=True)
    all_runs("back to back", 0); all_runs("30 a second", 1/30)
    child = subprocess.Popen([sys.executable, __file__, "--busy-child"])
    try:
        time.sleep(5); assert child.poll() is None; all_runs("30 a second, GPU rendering 60 fps", 1/30)
    finally: child.terminate(); child.wait()
    (o.out / "results.json").write_text(json.dumps(results, indent=1)); print(json.dumps(results, indent=1))


if __name__ == "__main__": main()
