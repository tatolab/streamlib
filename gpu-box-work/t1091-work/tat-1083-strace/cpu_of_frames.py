# cpu_of_frames.py TATOLABD_LOG N : median/p99 of whole_frame_ms, gpu_wait_ms and their difference
# (the frame's CPU time off the GPU wait) over the last N Scene Render frame records.
import re, sys, statistics
recs = []
for l in open(sys.argv[1], errors='replace'):
    if 'Scene Render drew a frame' not in l: continue
    w = re.search(r'whole_frame_ms=([\d.]+)', l); g = re.search(r'gpu_wait_ms=([\d.]+)', l)
    if w and g: recs.append((float(w.group(1)), float(g.group(1))))
recs = recs[-int(sys.argv[2]):]
def q(xs, p): xs = sorted(xs); return xs[min(len(xs)-1, int(p*len(xs)))]
for name, xs in (('whole_frame_ms', [w for w, g in recs]), ('gpu_wait_ms', [g for w, g in recs]), ('cpu_ms (whole - gpu wait)', [w-g for w, g in recs])):
    print(f'{name:28s} n={len(xs)} median={statistics.median(xs):.2f} p99={q(xs,0.99):.2f}')
