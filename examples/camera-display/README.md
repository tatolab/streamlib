# camera-display

The camera, seen in Tato Studio's viewer. The minimal, canonical Tatolab camera
project.

## The model this example teaches

**A Tatolab comp is a graph asset in a project.** The project is this folder:
`tatolab-project.json` names it, `pyproject.toml` holds its Python
dependencies, and `comps/main.comp.json` is its one comp, `main`. The
graph document is the comp's source of truth — nodes by UUID, their config,
and the links between their ports — and the runtime is its one writer:

```json
{
  "nodes": [
    {"id": "…", "name": "camerasource", "type": "tatolab.camera.camera_source:CameraSource", "config": {}}
  ],
  "links": []
}
```

- `tatolab dev` queues a load of the project: the runtime reads every graph
  document under `comps/` and loads the project with each placed in it.
- `CameraSource` comes from the **`tatolab-camera` module**, a dependency in
  `pyproject.toml`. It runs in its own child process, and its per-frame path is
  the module's Rust, never Python. Its settings are the fields of
  `CameraSource` in `tatolab.camera`.
- **The runtime opens no windows.** Any port of a running project is seen in
  Tato Studio's viewer; a project that sends its picture off the machine adds
  gateway nodes.
- This project declares no node of its own. One that did would live in its own
  module under `nodes/`, because every Python node runs in its own child
  interpreter that imports the class by name. `tatolab new` scaffolds that
  shape; see `examples/camera-python-effects` for nodes in anger.

## Run it

With this machine's runtime running (`tatolabd`, which Tato Studio starts):

```bash
tatolab dev
```

The first load makes the project's `.venv` from `pyproject.toml`, which builds
`tatolab-camera` from this checkout as an editable path dependency
(`[tool.uv.sources]`); the module is a maturin project, so the build needs a
Rust toolchain. `tatolab dev` follows the project's log and loads the project
again on every saved edit; `tatolab open` queues the open and returns, and `tatolab reload` re-reads a project that already runs.

Then watch `camerasource`'s `video` in Tato Studio's viewer.

## Observing it

From another terminal, in this folder:

```bash
tatolab projects                 # the projects this machine's runtime holds, this one among them
tatolab graph --project <project> # nodes, ports, links and counters, as JSON
tatolab logs -f                  # the project's records, Rust and Python alike
```

The camera's `video` port is an `Image` port, and a frame on it names its
picture rather than carrying it: `surface_id`, `width`, `height`, `format`,
`color` and `timestamp_ns`. The pixels
stay in engine-owned GPU memory that the surface id names.

## Knobs

Each knob is a node's config in `comps/main.comp.json`. Change it in Tato
Studio's inspector or with the runtime's `set_node_input_value` MCP tool, which
records the edit in the project's history and applies it to the running project.

| Knob | Node | Effect |
| --- | --- | --- |
| `device_id` | `camerasource` | Capture device — a V4L2 path (`/dev/video2`) on Linux, an AVFoundation unique ID on macOS. Absent picks the first device found. |
| `max_width` / `max_height` | `camerasource` | Resolution cap; the negotiated format is clamped to fit. Default 1920×1080. |
