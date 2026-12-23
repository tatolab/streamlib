# tatolab-compositor

Video compositing nodes, built the way a third party builds one: an ordinary
Python package that depends on `tatolab-sdk` and on no engine crate. Its GPU
work is compute kernels built through `create_compute_kernel` and run through
`frame_program`, the surface every node is handed.

- `AlphaOverCompositor` layers `layer_0` to `layer_7` back to front onto
  transparent black, in premultiplied alpha, and publishes the composite on
  `video`. It emits once per `layer_0` frame, carrying that frame's timestamp.
  Every other layer contributes its newest frame, held until a newer one
  arrives; a layer that has never sent a frame is left out.
  - Config: `width` and `height` of the canvas, and `layers`, where entry N
    places `layer_N` with `x`, `y` and `opacity`. A layer with no entry sits at
    0,0 at full opacity. Layers are drawn at their own size, never scaled.
  - Each layer's frame is sampled as its producer wrote it, so a layer holds one
    of its producer's frames until a newer one arrives. A frame of a node on
    another rate that the GPU still writes is not waited for: the composite reads
    the layer's frame before it. Input frames must be 8-bit RGBA from a pooled
    output.

- `PictureSwitcher` shows one of its `pictures` at a time, the one `live` names, counting from 0.
  Setting `live` changes the picture while the project plays, by a cut or, with `fade_seconds`,
  a fade. Each picture is scaled to `width` by `height`, filling it or, with `fit` set to `fit`,
  with black beside it, so an encoder after the switcher runs on through a change. A still image
  can go live, and a camera that stops leaves its last picture showing, sent again thirty times
  a second.

A lower third over a camera is three nodes:

```python
from tatolab.compositor import AlphaOverCompositor

compositor = comp_builder.add(
    AlphaOverCompositor,
    config={"width": 1920, "height": 1080, "layers": [{}, {"x": 80, "y": 860}]},
)
comp_builder.connect(camera.output("video"), compositor.input("layer_0"))
comp_builder.connect(lower_third.output("video"), compositor.input("layer_1"))
```

## Run it

`examples/camera-with-two-overlays` is a camera with two test-pattern overlays,
seen in a viewer, with the camera wheel's latency probe after the compositor
reporting the composite's frame rate. With this machine's runtime running and a
camera attached:

```bash
cd examples/camera-with-two-overlays
tatolab dev
```

## Check it

```bash
uv venv --python 3.12 .venv && VIRTUAL_ENV=.venv uv pip install ../../sdk/tatolab-sdk -e . pytest
.venv/bin/pytest tests && uvx pyright@1.1.411
```

The pixel tests run on a runtime, in the integration suite's
`test_alpha_over_compositor.py` and `test_picture_switcher.py`.
