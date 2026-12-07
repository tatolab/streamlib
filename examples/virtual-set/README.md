# virtual-set

Your webcam standing you inside a 3D broadcast set. Segment body parts cuts
you out of your room, Estimate depth gives you relief, and a camera card in the
scene stands you on a riser in front of a screen and a desk, lit by the set's
lights and casting a shadow. Nothing leaves the GPU.

## The stream

`streams/main.graph.json` wires six nodes:

| Node | Type | What it does here |
| --- | --- | --- |
| `camera` | `CameraSource` (`tatolab-camera`) | Your webcam, capped at 1280×720. |
| `segment_body_parts` | `SegmentBodyParts` (`tatolab-ai`) | A mask of you (`person`). It cuts out small patches apart from you (`smallest_region_kept_share` 0.2), and takes back pixels that show the background it has seen there (`background_colour_tolerance` 0.06). |
| `estimate_depth` | `EstimateDepth` (`tatolab-ai`) | How far each pixel is (`depth`), from the small model at 518. |
| `scene` | `Scene` (`tatolab-scene`) | Loads `scenes/virtual_set.usda`. |
| `scene_render` | `SceneRender` (`tatolab-scene`) | Draws the set at 1280×720, with you on the card at `/Set/Presenter`. |
| `preview` | Preview | Shows `scene_render`'s `render`. |

The links:

- `camera.video` goes to `segment_body_parts.video`, `estimate_depth.video` and `scene_render.cards.0.video`.
- `segment_body_parts.person` goes to `scene_render.cards.0.mask`: only you show on the card.
- `estimate_depth.depth` goes to `scene_render.cards.0.depth`: the card takes your relief.
- `scene.stage` goes to `scene_render.scene`, and `scene_render.render` to `preview.video`.

## The scene

`scenes/virtual_set.usda` is in metres with Y up.

- `/Set/Shot` is the camera the set is drawn through.
- `/Set/Presenter` is a `CameraCard` 0.72 m tall with a `relief` of 0.12 m. It
  stands on the riser, and the depth wired into it pushes you out by up to that
  much, so the key light gives you a shadow and shading.
- The cyclorama, riser, screen, light strips, desk, plinths and globe are plain
  meshes with materials under `/Set/Looks`.
- Two distant lights and a dome light light the set.

## Run it

Open this folder as a project in Tato Studio and watch `preview`.

From a terminal, with this machine's runtime running (`tatolabd`, which Tato
Studio starts), run this in this folder:

```bash
tatolab dev
```

On its first load the runtime makes the project's `.venv`. It installs
`tatolab-stream`, `tatolab-camera`, `tatolab-ai` and `tatolab-scene` from
Tatolab's package index, the modules of the runtime's own release.
`tatolab dev` follows the project's log and loads the project again whenever
you save an edit. Ctrl-C ends it and leaves the stream running, and
`tatolab close` stops the stream.

It needs a camera and a GPU, on Linux or macOS. Both models download the first
time they run. A still camera works best: the background Segment body parts
remembers is what lets it take back a wall it mistook for you.

## Editing it

- **Move or resize yourself.** Select `/Set/Presenter` in Studio's Scene view
  and move it, or change its `height`. Studio saves the edit to the project's
  override layer.
- **Flatten or deepen yourself.** Change the card's `relief`. At 0 you're a flat
  cut-out.
- **Keep more of the mask.** Lower `smallest_region_kept_share` to keep small
  patches apart from you, such as a raised hand that the segmenter sees apart
  from your body. At 0 it cuts nothing.

## Knobs

| Knob | Node | Effect |
| --- | --- | --- |
| `device_id` | `camera` | The capture device. Left out, it takes the first one found. |
| `max_width` / `max_height` | `camera` | The capture size cap. |
| `smallest_region_kept_share` | `segment_body_parts` | A patch of the mask smaller than this share of the largest, and apart from it, is cut out. |
| `background_colour_tolerance` | `segment_body_parts` | How close to the remembered background a pixel's colour must be to be taken back. 0 turns it off. |
| `size` / `model_input_size` | `estimate_depth` | Which depth model runs, and at what size. |
| `width` / `height` | `scene_render` | The size of the picture it draws. |
