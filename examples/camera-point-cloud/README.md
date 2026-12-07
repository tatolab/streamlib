# camera-point-cloud

Your webcam turned into a glowing 3D point cloud of you. Estimate depth says
how far each pixel is, Segment body parts keeps only you, and Depth to points
lifts each pixel to its depth, in its colour, and shows the cloud from a
virtual camera turned 31 degrees to the side and tipped 8 degrees, over black.
A blur added back on top makes it glow. Nothing leaves the GPU.

## The stream

`streams/main.graph.json` wires nine nodes:

| Node | Type | What it does here |
| --- | --- | --- |
| `camera` | `CameraSource` (`tatolab-camera`) | Your webcam. |
| `estimate_depth` | `EstimateDepth` (`tatolab-ai`) | How far each pixel is (`depth`), from the small model at 518. |
| `segment_body_parts` | `SegmentBodyParts` (`tatolab-ai`) | A mask of you (`person`). |
| `depth_to_points` | `DepthToPoints` (core nodes) | Draws a point for each pixel inside the mask, at its depth and in the camera's colour (`points`), up to 400,000 points a frame: a 1080p picture gets one point for every 3×3 pixels. It leaves out points on a sharp depth edge (`edge_cut` 0.05), and looks at the cloud from a virtual camera turned by `orbit` and `tilt`. |
| `black_backdrop` | `Level` (core nodes) | The camera at contrast 0 and brightness -0.5: a black frame the size of the camera's. |
| `points_on_black` | `Over` (core nodes) | The points over the black frame. |
| `blur` | `Blur` (core nodes) | Blurs that by `radius` 0.03. |
| `glow` | `BlendAdd` (core nodes) | Adds the blur back over the points, at `amount` 1.0. |
| `preview` | Preview (core nodes' audio and video preview view) | Shows `glow`'s `result`. |

The links:

- `camera.video` goes to `estimate_depth.video`, `segment_body_parts.video`, `depth_to_points.colour` and `black_backdrop.image`.
- `estimate_depth.depth` goes to `depth_to_points.depth`, and `segment_body_parts.person` to `depth_to_points.mask`.
- `depth_to_points.points` goes to `points_on_black.foreground` and `glow.a`, and `black_backdrop.result` to `points_on_black.background`.
- `points_on_black.result` goes to `blur.image`, `blur.result` to `glow.b`, and `glow.result` to `preview.video`.

## Run it

Open this folder as a project in Tato Studio and watch `preview`.

From a terminal, with this machine's runtime running (`tatolabd`, which Tato
Studio starts), run this in this folder:

```bash
tatolab dev
```

On its first load the runtime makes the project's `.venv`. It installs
`tatolab-stream`, `tatolab-camera` and `tatolab-ai` from Tatolab's package
index, the modules of the runtime's own release. The core nodes come from the
`core-nodes` import. `tatolab dev` follows the project's log and loads the
project again whenever you save an edit. Ctrl-C ends it and leaves the stream
running, and `tatolab close` stops the stream.

It needs a camera and a GPU, on Linux or macOS. Both models download the first
time they run.

## Observing it

From another terminal, in this folder:

```bash
tatolab streams                  # the streams this machine's runtime holds, `main` among them
tatolab graph --stream <stream>  # nodes, ports, links and counters, as JSON
tatolab logs -f                  # the project's records, Rust and Python alike
```

The nodes are `camera`, `estimate_depth`, `segment_body_parts`, `depth_to_points`,
`black_backdrop`, `points_on_black`, `blur`, `glow` and `preview`.

## Knobs

Each knob is an input of its node, stored in `streams/main.graph.json`. Change it in Tato
Studio's inspector, which records the edit in the project's history and applies it to the
running stream.

| Knob | Node | Effect |
| --- | --- | --- |
| `device_id` | `camera` | The capture device. Left out, it takes the first one found. |
| `size` / `model_input_size` | `estimate_depth` | Which depth model runs, and at what size. |
| `orbit` / `tilt` | `depth_to_points` | How far the virtual camera turns around the cloud and tips over it, in degrees (-31 and 8). |
| `point_size` | `depth_to_points` | How big each point is drawn (4.2). |
| `near` / `far` | `depth_to_points` | The depth range, in metres, the points are placed across (0.5 to 3.0). |
| `edge_cut` | `depth_to_points` | How steep a depth jump has to be for its points to be left out (0.05). |
| `radius` | `blur` | How far the glow spreads. |
| `amount` | `glow` | How bright the glow is added back. |
