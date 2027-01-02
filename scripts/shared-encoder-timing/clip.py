# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Runs the shared encoder's depth and cutout, and today's two models, on a clip's frames (CPU), and keeps the answers."""
import sys, time, glob, numpy as np, torch, json
import timing as T
from PIL import Image
which, threads, frames = sys.argv[1], int(sys.argv[2]), sorted(glob.glob("clip/f/*.png"))[:int(sys.argv[3])]
torch.set_num_threads(threads); R = torch.nn.functional.interpolate
ims = [torch.from_numpy(np.array(Image.open(f).convert("RGB"))).permute(2, 0, 1)[None].float() / 255 for f in frames]
small = lambda d: R(d.reshape(1, 1, *d.shape[-2:]).float(), (256, 256), mode="bilinear")[0, 0].numpy()
dep, mask, boxes, t0 = [], [], [], time.time()
with torch.inference_mode():
    if which == "shared":
        cap = T.hub("radio_captioner", segmentation=True); r = cap.run(cap.encode([ims[0][0]])[0], "ground", phrase="the man on the left"); box = [float(v) for v in r.xyxy]; print("first box", box); del cap
        m = T.Shared(True, True).eval()
        for x in ims:
            d, low, iou = m(x, torch.tensor([box])); k = R(low[:, int(iou[0].argmax())][None], (512, 512), mode="bilinear")[0, 0] > 0
            dep.append(small(1 / d.clamp_min(1e-3))); mask.append(k.numpy()); boxes.append(box)
            y, q = torch.where(k)
            if len(y) > 500:  # the next frame's box follows this frame's mask, a little wider
                w, h = float(q.max() - q.min()), float(y.max() - y.min()); box = [max(0., float(q.min()) - .03 * w), max(0., float(y.min()) - .03 * h), min(511., float(q.max()) + .03 * w), min(511., float(y.max()) + .03 * h)]
    else:
        d, _ = T.network("today_depth"); d = d.float(); p, _ = T.network("today_parts")
        mean, std = torch.tensor((.485, .456, .406)).view(1, 3, 1, 1), torch.tensor((.229, .224, .225)).view(1, 3, 1, 1)
        for x in ims:
            dep.append(small(d((R(x, (518, 518), mode="bilinear") - mean) / std)))
            o = p(R(x, (256, 256), mode="bilinear").permute(0, 2, 3, 1) * 2 - 1); o = (o[0] if isinstance(o, tuple) else o).softmax(-1)
            mask.append(R((1 - o[..., 0])[None], (512, 512), mode="bilinear")[0, 0].numpy() > .5)
print(which, len(ims), f"{(time.time() - t0) / len(ims):.2f} s a frame"); np.savez_compressed(f"clip/{which}.npz", depth=np.stack(dep), mask=np.stack(mask), boxes=np.array(boxes))
