# face-filter

Your webcam with a pair of glasses on your face. The glasses turn with your
head and the lenses tint rose when you smile. The parts of the glasses your
head would hide, such as the far arm when you turn, stay hidden. Nothing leaves
the GPU.

## The stream

`streams/main.graph.json` wires seven nodes:

| Node | Type | What it does here |
| --- | --- | --- |
| `camera` | `CameraSource` (`tatolab-camera`) | Your webcam, capped at 1280×720. |
| `face_landmarks` | `FaceLandmarks` (`tatolab-ai`) | Finds the face. Hands on where the head is (`head_transform`), how much each expression shows (`blendshapes`) and the face's 478 points (`face_points`). |
| `smile` | `BreakBundle` | Splits `blendshapes` into one pin per expression. |
| `lens_tint` | `Remap` (core nodes) | Turns the smile, 0 to 1, into a lens opacity of 0 to 0.45. |
| `scene` | `Scene` (`tatolab-scene`) | Loads `scenes/face_filter.usda`. Its two wired prim inputs move `/World/Face` to the head and set the lens material's `inputs:opacity`. |
| `scene_render` | `SceneRender` (`tatolab-scene`) | Draws the scene at 1280×720 over the camera, which `/World/Video` shows as the background. |
| `preview` | Preview | Shows `scene_render`'s `render`. |

The links:

- `camera.video` goes to `face_landmarks.video`, and to `scene_render.cards.0.video` as the background.
- `face_landmarks.head_transform` goes to `scene.prim_inputs.0.transform`.
- `face_landmarks.blendshapes` goes through `smile` and `lens_tint` to `scene.prim_inputs.1.value`.
- `face_landmarks.face_points` goes to `scene_render.face_points`.
- `scene.stage` goes to `scene_render.scene`, and `scene_render.render` to `preview.video`.

## The scene

`scenes/face_filter.usda` is in centimetres with Y up.

- `/World/Shot` is the camera the scene is drawn through. Its lens matches a typical webcam's.
- `/World/Video` is a `CameraBackground`: the camera feed fills the frame behind everything.
- `/World/Face` is a `FaceAnchor` attached at the nose bridge. Its `headTransform`, driven by the wire, puts everything under it on your face.
- `/World/Face/Glasses` holds the `Frame` and `Lenses` meshes. They're bound to the `Frame` and `Lens` materials under `/World/Looks`.
- `/World/Face/Head` is a `HeadOccluder`. Scene Render draws it into depth only, so the head hides what is behind it. With `face_points` wired, the live face's own surface does that job across the face, and the occluder covers the rest of the head.
- A dome light and a key light shade the glasses.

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

It needs a camera and a GPU, on Linux or macOS. Face landmarks downloads its
model the first time it runs.

## Editing it

- **Tint more or less.** Change `lens_tint`'s `to_high` from 0.45. At 1.0 a
  full smile makes the lenses opaque.
- **Drive the tint with another expression.** Link a different `smile` member
  to `lens_tint.x`, such as `jaw_open` or `brow_inner_up`.
- **Change the glasses.** Edit or replace the meshes under `/World/Face/Glasses`
  in `scenes/face_filter.usda`, or select them in Studio's Scene view and edit
  them there. Studio saves those edits to the project's override layer, not to
  the scene file.

## Knobs

| Knob | Node | Effect |
| --- | --- | --- |
| `device_id` | `camera` | The capture device. Left out, it takes the first one found. |
| `max_width` / `max_height` | `camera` | The capture size cap. |
| `from_low` / `from_high` / `to_low` / `to_high` | `lens_tint` | How the smile maps to lens opacity. |
| `width` / `height` | `scene_render` | The size of the picture it draws. |
