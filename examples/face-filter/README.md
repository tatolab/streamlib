# face-filter

Your webcam with a pair of glasses on your face. The glasses turn with your
head and the lenses tint rose when you smile. The parts of the glasses your
head would hide, such as the far arm when you turn, stay hidden. Nothing leaves
the GPU.

## The stream

`streams/main.graph.json` wires eight nodes:

| Node | Type | What it does here |
| --- | --- | --- |
| `camera` | `CameraSource` (`tatolab-camera`) | Your webcam, capped at 1280×720. |
| `face_landmarks` | `FaceLandmarks` (`tatolab-ai`) | Finds the face. Hands on where the head is (`head_transform`), how much each expression shows (`blendshapes`) and the face's 478 points (`face_points`). |
| `smile` | `BreakBundle` (`tatolab-stream`) | Splits `blendshapes` into one pin per expression. |
| `lens_tint` | `Remap` (core nodes) | Turns `mouth_smile_left`, 0 to 1, into a lens opacity of 0 to 0.45. |
| `scene` | `Scene` (`tatolab-scene`) | Loads `scenes/face_filter.usda`. Its wired prim input sets the lens material's `inputs:opacity`. |
| `glasses` | `Model` (`tatolab-scene`) | Its `part` is `/World/Face`, the face anchor, so its `place_at` moves everything under it to the head. |
| `scene_render` | `SceneRender` (`tatolab-scene`) | Draws the scene at 1280×720 over the camera, which `/World/Video` shows as the background. |
| `preview` | Preview (core nodes' audio and video preview view) | Shows `scene_render`'s `render`. |

The links:

- `camera.video` goes to `face_landmarks.video`, and to `scene_render.cards.0.video` as the background.
- `face_landmarks.head_transform` goes to `glasses.place_at`.
- `face_landmarks.blendshapes` goes to `smile.bundle`, `smile`'s `mouth_smile_left` member to `lens_tint.x`, and `lens_tint.result` to `scene.prim_inputs.0.value`.
- `face_landmarks.face_points` goes to `scene_render.face_points`.
- `scene.stage` goes to `glasses.scene`, `glasses.stage` to `scene_render.scene`, and `scene_render.render` to `preview.video`.

## The scene

`scenes/face_filter.usda` is in centimetres with Y up.

- `/World/Shot` is the camera the scene is drawn through. Its 63-degree vertical field of view is the one Face landmarks sees through, so the glasses land on the face in the camera picture.
- `/World/Video` is a `CameraBackground`: the camera feed fills the frame behind everything.
- `/World/Face` is a `FaceAnchor` attached at the nose bridge. Its `headTransform`, driven by `glasses`, puts everything under it on your face.
- `/World/Face/Glasses` holds the `Frame` and `Lenses` meshes. They're bound to the `Frame` and `Lens` materials under `/World/Looks`.
- `/World/Face/Head` is a `HeadOccluder`. Scene Render draws it into depth only, so the head hides what is behind it. With `face_points` wired, the live face's own surface does that job across the face, and the occluder covers the rest of the head.
- `/World/Room` is a dome light that shows `scenes/textures/lebombo_1k.hdr`, a living room with bright windows, all around. The glasses are lit by it and reflect it, so their highlights move as your head turns. `Key`, a distant light, adds a highlight from above. `CREDITS.md` lists where the picture comes from and its licence.
- The `Frame` material is a smooth grey metal. The `Lens` material is clear glass: at opacity 0 it lets the face through and still reflects the room, as its `opacityMode` of `transparent` says, and the smile's tint adds rose on top.

## Run it

Open this folder as a project in Tato Studio and watch `preview`.

From a terminal, with this machine's runtime running (`tatolabd`, which Tato
Studio starts), run this in this folder:

```bash
tatolab dev
```

On its first load the runtime makes the project's `.venv`. It installs
`tatolab-stream`, `tatolab-camera`, `tatolab-ai` and `tatolab-scene` from
Tatolab's package index, the modules of the runtime's own release. The core
nodes come from the `core-nodes` import. `tatolab dev` follows the project's
log and loads the project again whenever you save an edit. Ctrl-C ends it and
leaves the stream running, and `tatolab close` stops the stream.

It needs a camera and a GPU, on Linux or macOS. Face landmarks downloads its
model the first time it runs.

## Editing it

- **Tint more or less.** Change `lens_tint`'s `to_high` from 0.45. At 1.0 a
  full smile makes the lenses opaque.
- **Drive the tint with another expression.** Link a different `smile` member
  to `lens_tint.x`, such as `jaw_open` or `brow_inner_up`.
- **Change the glasses.** Edit or replace the meshes under `/World/Face/Glasses`
  in `scenes/face_filter.usda`, or select them in Studio's Scene view to move,
  turn or scale them, or change their material's colour, roughness, metallic,
  opacity or emission. Studio saves those edits to the `scene` node's
  `overrides`, its override layer, not to the scene file.

## Observing it

From another terminal, in this folder:

```bash
tatolab streams                  # the streams this machine's runtime holds, `main` among them
tatolab graph --stream <stream>  # nodes, ports, links and counters, as JSON
tatolab logs -f                  # the project's records, Rust and Python alike
```

The nodes are `camera`, `face_landmarks`, `smile`, `lens_tint`, `scene`,
`scene_render` and `preview`.

## Knobs

Each knob is an input of its node, stored in `streams/main.graph.json`. Change it in Tato
Studio's inspector, which records the edit in the project's history and applies it to the
running stream.

| Knob | Node | Effect |
| --- | --- | --- |
| `device_id` | `camera` | The capture device. Left out, it takes the first one found. |
| `max_width` / `max_height` | `camera` | The capture size cap. |
| `from_low` / `from_high` / `to_low` / `to_high` | `lens_tint` | How the smile maps to lens opacity. |
| `width` / `height` | `scene_render` | The size of the picture it draws. |
