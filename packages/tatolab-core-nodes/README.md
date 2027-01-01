# tatolab-core-nodes

The nodes every Tato Studio project is meant to start with, as a project you open in Tato
Studio: add its nodes to a graph, play its comps, and use its views.

The runtime carries it and links it into every project as the import `imports/core-nodes`.

## Open it

In Tato Studio, open this folder as a project. With the runtime running, from the root of this
repository:

```bash
cd packages/tatolab-core-nodes
tatolab dev
```

## What it holds

`core_nodes/` is one module per group the Add node search lists. The package is not named `nodes`, since one interpreter holds one module per top-level name and every project that uses these nodes may hold a `nodes/` of its own.

| Group | Module | Nodes |
| --- | --- | --- |
| Generators | `solid_color.py`, `generators.py` | Solid Color, Gradient, Radial Gradient, Noise, Checkerboard, Stripes, Circle, Rectangle |
| Sources | `image_file.py` | Image File |
| Color | `color.py`, `color_grade.py`, `color_transform.py`, `output_transform.py` | Invert, Monochrome, Threshold, Duotone, Posterize, Color Grade, Color Transform, Output Transform |
| Filters | `filters.py`, `bloom.py`, `motion_blur.py`, `depth_of_field.py` | Bloom, Blur, Motion Blur, Depth Of Field, Sharpen, Edge Detect, Pixelate, Displace, Rgb Split, Vignette, Chroma Key, Luma Key |
| Transform | `transform.py` | Transform, Crop, Flip, Tile, Mirror, Kaleidoscope |
| Composite | `composite.py` | Mix, Over, Blend Add, Blend Multiply, Blend Screen, Blend Difference, Mask, Wipe |
| Math | `math_nodes.py`, `texture_info.py` | Add, Subtract, Multiply, Divide, Power, Minimum, Maximum, Absolute, Modulo, Lerp, Clamp, Remap, Smoothstep, Step, Random, Perlin Noise, Texture Info |
| Animation | `animation.py` | Lfo, Timer, Lag, Ramp, Pulse, Speed, Envelope |
| Logic | `logic.py`, `every_and_after.py`, `event.py`, `action.py` | Compare, Switch, Select, Gate, Trigger, Counter, Sample And Hold, Hold Frame, Every, After, Event, Action |
| Audio | `oscillator.py` | Oscillator |
| 3D | `depth_to_points.py` | Depth To Points |

Every Color, Filters, Transform and Composite node but Bloom, Motion Blur and Color Grade, and every generator but Solid Color, is a
`@node.shader`: Slang the runtime compiles and runs on the GPU, each setting a number input a
number node can drive.

`comps/` holds two comps:

- `main`: drifting noise folded into a kaleidoscope that cycles through colors, with a tone,
  into the Audio Video Preview.
- `spotlight`: a circle swinging over a gradient.

`views/audio_video_preview/` is the Audio Video Preview, Studio's default output view: a node with a
typed `video` input, drawn letterboxed with its size, frame rate and timecode, and a typed `audio`
input, played on the default output device and drawn as one meter per channel. It is written in
strict TypeScript on the view SDK alone, as an example for a view of your own.

## What a shader node can and cannot do yet

- **A generator takes its size from a picture.** A `@node.shader` takes at least one Image, so
  Gradient, Noise and the rest read the size of what is wired into `size_from` and none of its
  pixels. Wire a Solid Color into it.
- **A shader runs once per picture it is sent.** A number changing does not run it, so the
  picture source sets the frame rate: Solid Color sends its picture once on each tick of the
  project's beat, 60 times a second unless the project names another rate.
- **A shader is not told the picture's size.** Circles, rotations and blur radii assume a 16:9
  frame and stretch on any other shape.
- **A shader is handed its frame's time, not a clock.** `image.time` on any `ImageInput` is the
  seconds of project time from the node's first frame to this one, new on every frame, as Film
  Finish's grain reads it. For steady motion, multiply `image.time` by a number input of your
  own; wire a Timer, Ramp or Speed into an input for a clock you reset or hold.

## Loops

A loop of number nodes closes through Previous Value, a node the runtime ships under Logic. Wire
a number node's output back into a node that feeds it and the runtime adds a Previous Value on
that wire; you can also place one yourself. It hands on the number it was given at the last
evaluation, starting at 0, so Add with 1 on its other input counts up through one.

## Check it

```bash
cd packages/tatolab-core-nodes
uv venv --python 3.12 .venv
VIRTUAL_ENV="$PWD/.venv" uv pip install pytest numpy pillow -e ../../sdk/tatolab-sdk
.venv/bin/python -m pytest tests -v
```

The suite checks each node's group, description and Slang signature, and each comp against
the nodes and ports the project brings. It compiles no Slang and runs no project: that takes a
runtime, and `tests/project-on-runtime/test_core_nodes_project.py` does it, starting each comp
here and one of each shader node on `tatolabd`.
