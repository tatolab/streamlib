# virtual-set

Your webcam standing you inside a 3D broadcast set. Segment body parts cuts
you out of your room, Estimate depth gives you relief, and a camera card in the
scene sits you behind the anchor desk, in front of the screen, lit by the
set's lights and casting a shadow. Nothing leaves the GPU.

## The comp

`comps/main.comp.json` wires eight nodes:

| Node | Type | What it does here |
| --- | --- | --- |
| `camera` | `CameraSource` (`tatolab-camera`) | Your webcam, capped at 1280×720. |
| `segment_body_parts` | `SegmentBodyParts` (`tatolab-ai`) | A mask of you (`person`). It cuts out small patches apart from you (`smallest_region_kept_share` 0.2), and takes back pixels that show the background it has seen there (`background_color_tolerance` 0.06). |
| `estimate_depth` | `EstimateDepth` (`tatolab-ai`) | How far each pixel is (`depth`), from the small model at 518. |
| `scene` | `Scene` (`tatolab-scene`) | Loads `scenes/virtual_set.usda`. |
| `scene_render` | `SceneRender` (`tatolab-scene`) | Draws the set at 1280×720, with you on the card at `/Set/Presenter`. |
| `bloom` | `Bloom` (core nodes) | Lets light brighter than 3 glow, so the light strips glow and what they light does not, nor does your video. |
| `output_transform` | `OutputTransform` (core nodes) | Takes the render's light to the screen through the project's OCIO config: `sRGB - Display` through `ACES 2.0 - SDR 100 nits (Rec.709)`, the view the Blender references are rendered through. |
| `color_grade` | `ColorGrade` (core nodes) | Gives the picture its look: `looks/evening_news.cube`. |
| `preview` | Preview (core nodes' audio and video preview view) | Shows `color_grade`'s `graded`. |

The links:

- `camera.video` goes to `segment_body_parts.video`, `estimate_depth.video`, `scene_render.cards.0.video`
  and `scene_render.material_pictures.0.picture`: the screen behind you shows your webcam live, through
  the `emissiveColor` of `/Set/Looks/Screen`.
- `segment_body_parts.person` goes to `scene_render.cards.0.mask`: only you show on the card.
- `estimate_depth.depth` goes to `scene_render.cards.0.depth`: the card takes your relief.
- `scene.stage` goes to `scene_render.scene`, `scene_render.scene_linear` to
  `bloom.picture`, `scene_render.video_mask` to `bloom.mask`, `bloom.bloomed` to
  `output_transform.picture`, `output_transform.displayed` to `color_grade.video`, and
  `color_grade.graded` to `preview.video`.

## The scene

`scenes/virtual_set.usda` is in meters with Y up.

- `/Set/Shot` is the camera the set is drawn through.
- `/Set/Presenter` is a `CameraCard` 0.72 m tall, sized for a webcam's
  head-to-waist framing, with a `relief` of 0.12 m. It stands at
  (0, 0.8, -0.3), about 0.37 m behind the desk top's back edge, with its foot
  below the desk top at 0.9 m (a seated anchor desk on the 0.14 m riser), so
  you sit behind the desk and it hides where the picture is cut off, even
  where the relief pushes you out. The depth wired into it pushes you out by
  up to its relief, so the key light gives you a shadow and shading.
- The walls, slats, riser, screen, light strips, desk, plinth and truss are
  simple meshes with materials under `/Set/Looks`; the chairs, table, vase,
  plants and bust are Poly Haven models under `scenes/props/`. `CREDITS.md`
  names every asset, its author and its source.
- The lights are a broadcast studio's: a soft `Key` from above the camera on
  the left and a dimmer `Fill` on the right light you and the desk, the middle
  can on the truss (`Can2`) lights you from behind, the other cans light the
  riser, four `Wash` spots light the back wall from above the frame, and the
  dome light shows `studio_small_09` dimly all around. `Key` is the first
  light, so your shadow falls from it. Each LED strip and the screen has a
  rect light just in front of it, with the strip's own glow, so they light
  the slats, the floor and the desk around them.

## The looks

`looks/` holds four looks for `color_grade`'s `look`, each a 33-point `.cube` table:
`evening_news` (golden and warm), `cool_broadcast` (cold blue with hard contrast),
`teal_and_orange` (blue-green darks against warm highlights) and `bleach_bypass` (most of the
color drained, crushed blacks). `bake_looks.py` bakes them with OpenColorIO from its grading
transforms. Set `look_strength` below 1 to show less of a look, or clear `look` for the set as it
is rendered.

## Run it

Open this folder as a project in Tato Studio and watch `preview`.

From a terminal, with this machine's runtime running (`tatolabd`, which Tato
Studio starts), run this in this folder:

```bash
tatolab dev
```

On its first load the runtime makes the project's `.venv`. It installs
`tatolab-sdk`, `tatolab-camera`, `tatolab-ai` and `tatolab-scene` from
Tatolab's package index, the modules of the runtime's own release.
`tatolab dev` follows the project's log and loads the project again whenever
you save an edit. Ctrl-C ends it and leaves the project running, and
`tatolab close` stops the project.

It needs a camera and a GPU, on Linux or macOS. Both models download the first
time they run. A still camera works best: the background Segment body parts
remembers is what lets it take back a wall it mistook for you.

## Editing it

- **Move yourself.** Select `/Set/Presenter` in Studio's Scene view and move,
  turn or scale it. Studio saves the edit to the `scene` node's `overrides`,
  its override layer.
- **Resize, flatten or deepen yourself.** Change the card's `height` (0.72) or
  `relief` (0.12) in `scenes/virtual_set.usda`. At a relief of 0 you're a flat
  cut-out.
- **Match yourself to the set.** Change the card's `exposure` (0, in stops),
  `whiteBalance` (6504, the color temperature your camera's picture was shot
  under in kelvin; lower cools you, higher warms you) and `tint` (white). The
  set's light spills onto your outline by `scene_render`'s `light_wrap` (0.5);
  0 turns it off.
- **Keep more of the mask.** Lower `smallest_region_kept_share` to keep small
  patches apart from you, such as a raised hand that the segmenter sees apart
  from your body. At 0 it cuts nothing.

## Observing it

From another terminal, in this folder:

```bash
tatolab projects                 # the projects this machine's runtime holds, this one among them
tatolab graph --project <project> # nodes, ports, links and counters, as JSON
tatolab logs -f                  # the project's records, Rust and Python alike
```

The nodes are `camera`, `segment_body_parts`, `estimate_depth`, `scene`,
`scene_render`, `bloom`, `output_transform`, `color_grade` and `preview`.

## Knobs

Each knob is an input of its node, stored in `comps/main.comp.json`. Change it in Tato
Studio's inspector, which records the edit in the project's history and applies it to the
running project.

| Knob | Node | Effect |
| --- | --- | --- |
| `device_id` | `camera` | The capture device. Left out, it takes the first one found. |
| `max_width` / `max_height` | `camera` | The capture size cap. |
| `smallest_region_kept_share` | `segment_body_parts` | A patch of the mask smaller than this share of the largest, and apart from it, is cut out. |
| `background_color_tolerance` | `segment_body_parts` | How close to the remembered background a pixel's color must be to be taken back. 0 turns it off. |
| `size` / `model_input_size` | `estimate_depth` | Which depth model runs, and at what size. |
| `width` / `height` | `scene_render` | The size of the picture it draws. |
