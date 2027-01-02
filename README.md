<div align="center">

# Tatolab

**Turn anything into a live stream.**<br>
Wire cameras, models and your own code into a project. Send an output to a MoQ relay, and apps, agents and your other machines read it there.

[![website](https://img.shields.io/badge/tatolab.com-0ea5e9?label=website)](https://tatolab.com)
[![python](https://img.shields.io/badge/python-3.12%20%E2%80%93%203.13-0ea5e9)](#install)
[![platform](https://img.shields.io/badge/platform-linux%20x86__64%20%7C%20macOS%20apple%20silicon-64748b)](#what-ships-today)
[![gpu](https://img.shields.io/badge/GPU-Vulkan-64748b)](#gpu-without-the-vendor-lock)

[Install](#install) · [Quickstart](#quickstart) · [Writing a comp](#writing-a-comp) · [The `tatolab` CLI](#the-tatolab-cli) · [Inspect a running project](#inspect-a-running-project) · [How it works](#how-it-works) · [What ships today](#what-ships-today) · [Troubleshooting](#troubleshooting)

</div>

---

- **A project runs, and its comps are graph documents.** `comps/<name>.comp.json` wires nodes together, and a Python
  node is a function or a class marked `@node`, each pin typed, in a module of its own. There is no registration file and no build step
  between an edit and a run.
- **Every Python node runs in its own process**, with its own interpreter started from your project's
  venv. A node that hangs or crashes is one node, named in the log; it cannot stall the others.
- **Frames stay on the GPU.** Capture lands in device memory and reaches torch through DLPack with no
  CPU copy, and a pixel effect is one Slang kernel. Reading pixels on the CPU is an explicit
  `frame.cpu()`.
- **Media nodes are modules, built the way you would build one.** The camera, microphone,
  speaker, H.264 / H.265 and Opus codecs, the test pattern and the Linux virtual camera are
  packages on PyPI; the ones with deadlines move their frames and samples on native threads.
- **Agents work on a running project.** The runtime serves MCP, so an agent can read the live graph,
  sample what a link carries, look at a frame, read the logs, and add, connect or remove nodes while
  the project runs — the same operations the `tatolab` CLI uses.
- **A fast edit loop.** `tatolab dev` reloads the project on every saved edit; an edit that fails
  to load records the project failed, with why in the log, until the next save.

> **Alpha.** APIs will change. On Linux one command installs the runtime; on macOS you build it
> from a checkout of this repository for now. One runtime per machine runs every project on it. See
> [what ships today](#what-ships-today).

## Built for

Tatolab turns anything into a live stream: cameras, models and your own code, wired together in
Python and shared with people and agents. Today a project runs on one machine, and you and your
agents work on it there.

- **Live video and audio with a model in the loop** — a camera into torch on the GPU, the result on
  a virtual camera that other applications can pick.
- **Agents that watch and change a running project** — over MCP, on the machine itself, or from
  another machine over ssh.
- **Tailscale users, first.** Reaching a project on another machine of your tailnet is
  `ssh <machine> tatolab mcp`; Tatolab builds nothing Tailscale already does.

## What it doesn't replace

| You keep | Tatolab's part |
|---|---|
| **Your model runtime** — torch, ONNX Runtime, TensorRT, MLX | Hands it the frame as device memory and gets out of the way. No inference stack ships, and none is planned. |
| **Your Python packages** | A node imports whatever your project's venv holds; `uv add` is how a dependency arrives. |
| **Your network** — Tailscale, ssh | Control is reachable only on the machine the runtime runs on. Reaching another machine is ssh's job, across your tailnet or not. |
| **Your robotics stack** — ROS, Zenoh | Out of scope. Tatolab never replaces it. |

**The honest limit:** composing today means *on the same machine, through Python*. No bridges ship;
where you need one, it is a node you write against the library or binding you already have.

## Install

```bash
curl -fsSL https://get.tatolab.com/install.sh | sh
```

On Linux x86_64 that installs **the runtime** — `tatolabd`, the native program that hosts this
machine's projects, and `tatolab`, the CLI that loads, manages and inspects them — into a folder
of its own per build under `~/.local/share/tatolab/`, and links both into `~/.local/bin`. It
starts nothing: run `tatolabd` in a terminal of its own, and every `tatolab` verb talks to it.
Re-run it to upgrade: it keeps the build before, and a runtime already running keeps its build
until you restart it. `sh -s -- --uninstall` in place of `sh` removes it and leaves your projects'
records and logs. On a desktop, Tato Studio carries the runtime and runs it while the app is open.

### Keep the runtime running as a service

To keep the runtime up on a machine nobody sits at, run it under a service manager of your own.
As a systemd user service, save this as `~/.config/systemd/user/tatolabd.service`:

```ini
[Unit]
Description=Tatolab runtime
After=graphical-session.target

[Service]
ExecStart=%h/.local/share/tatolab/current/bin/tatolabd
Restart=on-failure
# tatolabd stops its own Python processes on SIGTERM; the rest is killed only if it outlives it.
KillMode=mixed

[Install]
WantedBy=default.target
```

then `systemctl --user enable --now tatolabd`, and `loginctl enable-linger $USER` to keep it
running while you are logged out. After an upgrade, `systemctl --user restart tatolabd` runs the
new build.

**Your project** is an ordinary Python project. Its venv holds `tatolab-sdk` — the Python API,
`import tatolab.sdk` — and whatever your nodes import, and never the runtime. `tatolab-sdk` is
on PyPI:

```bash
uv add tatolab-sdk
```

A new project's `pyproject.toml` depends on `tatolab-sdk`, at least as new as the runtime that
created it, and names Tatolab's own package index, `https://get.tatolab.com/simple/`, which serves
the first-party modules the runtime does not carry. A project created before 0.68.33 names no
index, so uv keeps resolving those modules to their last PyPI copies, 0.68.32. Before its next
`uv lock --upgrade`, add the index to its `pyproject.toml` by hand:

```toml
[[tool.uv.index]]
name = "tatolab"
url = "https://get.tatolab.com/simple/"
```

The runtime carries a wheel of `tatolab-sdk`
and of its core modules — `tatolab-testpattern` and `tatolab-compositor` — built at
its own commit, and each time it makes a project's `.venv` it links them into
`.tatolab/first-party-imports/` and has uv install the version it carries, so they always match
the runtime and a project never waits on PyPI for them. The first time it opens a project it adds
them to the `pyproject.toml` as requirements, with that folder as a uv find-links source. Those
lines name no version, so opening the project again, with this runtime or a newer one, leaves the
file as it is.
The runtime carries its own uv and makes a project's `.venv` with it whenever `.venv/bin/python`
does not run, so there is no setup step. It also carries the wheels its core modules need (numba,
llvmlite, numpy and pillow) and the CPython 3.12 build the scaffold's `.python-version` names, so
a new project syncs with no network: the runtime installs that Python when the machine has none,
syncs offline first, and reaches an index only for what it does not carry. To move what it carries,
run `cargo xtask pin-runtime-unit-carried-packages`.

### Building the runtime from source

On macOS, until the app ships, and for working on the runtime itself, build it from a checkout of
this repository:

```bash
cargo xtask build-runtime --release              # omit --release for a debug build
export PATH="$PWD/target/tatolab-runtime/bin:$PATH"
```

That lays out `target/tatolab-runtime/` as an install prefix: `bin/tatolabd`, `bin/tatolab` and
`lib/tatolab/lend/`, the runtime's own Python half (`tatolab.runtime`) that each Python node's
interpreter borrows. Keep `bin/tatolabd` beside `lib/`: `tatolabd` finds the lend relative to its
own executable.

The build needs a Rust toolchain and [uv](https://docs.astral.sh/uv/) on `PATH` (it runs the
pinned maturin through `uvx`), plus a native toolchain. On Debian or Ubuntu that is:

```bash
sudo apt install pkg-config protobuf-compiler libclang-dev libvulkan-dev python3-dev cmake ninja-build
```

On Linux the build first stages a Vulkan loader, Mesa's lavapipe and the Slang shader compiler into
the lend, built inside the release's pinned manylinux image, so it also needs Docker. On macOS it is
CMake and Ninja, and the build first stages a Vulkan loader, MoltenVK and the Slang shader compiler
into the lend, so the Mac that runs the result needs no Vulkan SDK. A `cargo build` or `cargo test`
of the engine on its own compiles the engine's shaders through the Slang compiler
`bash scripts/stage_slang_compiler_libraries.sh` stages under `target/slang_compiler/`; run it once
first.

Start a runtime built from source with `tatolabd` in a terminal of its own.

## Quickstart

The installer already started this machine's runtime. Built from source, start it first:

```bash
tatolabd                    # in a terminal of its own: this machine's runtime
```

```bash
tatolab new my-project      # the runtime writes a project holding one test pattern source, and runs it
cd my-project
tatolab dev                 # watch `testpatternsource`'s `video` in Tato Studio's viewer
```

`tatolab new` asks the runtime to create the project: it writes the files, makes the `.venv` and
runs the project under the folder's name, and `new` prints the action doing it and returns. With
no directory, the runtime creates the project in a new folder under `~/tatolab-projects` named
`<adjective>-<noun>`.

`tatolabd` is the one runtime on this machine, and every project runs inside it; no `tatolab` verb
starts one. `dev` opens the project in the working directory, which runs it, and follows the project's
log: the runtime syncs the project's `.venv` with the uv it carries, reads every comp's graph document
in the project, loads the project as one unit with each comp placed in it, and starts it, and `dev` prints every
record in your terminal. Save an edit and `dev` queues a reload, and the runtime brings the
project's comps to the edit in place. A comp whose document no longer reads is left out, with the reason
in the log `dev` prints, while the project's other comps run on, and the next save loads it again. An edit that leaves
`tatolab-project.json` unreadable fails the load itself and leaves the running project as it
was. Ctrl-C ends `dev`
and leaves the project running. A project is open or closed, and an open project runs: it
runs until it fails or closes, and `tatolab close` is how a project stops.
Every project the runtime loads is recorded, the project stays open until `tatolab close` or
`tatolab rm`, and the runtime opens it again, running, each time it starts. `tatolab open` queues
the open once, without watching for edits, prints the action's id and returns at once;
`tatolab logs -f` follows the actions and the project's records. `tatolab cancel <action>` takes an
action back: a queued one is dropped, and a running load stops at the step it is on, its uv sync
killed, leaving a project it had not reached as it was. A close or `rm` that has
begun runs to the end.

## Writing a comp

A comp is a graph document, `comps/<name>.comp.json`: its nodes and the links between
them. A comp organizes a project and never runs apart from it: the open project runs every comp
it holds, on the one clock its `tatolab-project.json` names. `tatolab new` writes `comps/main.comp.json`:

```json
{
  "asset": "6f1c2e9a-3b4d-4c5e-8f60-71a2b3c4d5e6",
  "links": [],
  "nodes": [
    {"id": "0b7c1d2e-5a3f-4b6c-9d8e-1f2a3b4c5d6e", "name": "testpatternsource", "type": "tatolab.testpattern:TestPatternSource"}
  ]
}
```

`asset` is the comp's UUID and each node's `id` is its own, which the runtime generates when it
places the node and never reuses; a link end names its node by that UUID. A node may also hold
`input_values`, the value of each input no link feeds, and `studio`, how Tato Studio draws it. Reading the
document runs no code, but a load imports each node's module in the project's interpreter to
describe its ports, so a module's import-time code runs at every load.

The one source is the starting point: open its `video` in Tato Studio's viewer, then add nodes
and link them. Swap `tatolab.testpattern:TestPatternSource` for `tatolab.camera:CameraSource`
(`uv add tatolab-camera` in the project), which publishes on the same `video` port, to start from
your camera. `examples/test-pattern-halftone-lens` is a project of this shape grown by two nodes of
its own: a Slang compute kernel that keeps the pixels on the GPU, and a meter that reads each frame
back on the CPU.

Every converted example ships in the runtime unit as a sample project at the runtime's own
version. `tatolab new --sample test-pattern-halftone-lens` creates a project from one, and the
local API's `list_samples` lists each by name, title and summary.

Every first-party module the runtime does not carry is published as a **module project**: a
`.zip` at `https://get.tatolab.com/modules/<module>-<version>.zip`, listed with its SHA-256,
the nodes and comps it brings and the lowest runtime it runs on in
`https://get.tatolab.com/catalog/v1.json`. Tato Studio's
Marketplace imports one; elsewhere, download the `.zip` and import it with the local API's
`add_dependency`, which copies it whole into `imports/<folder>/`. The project then syncs with no
index serving the module and no Rust toolchain, since the module's own wheels ride inside it.

A native module of your own ships the same way. Give it a `tatolab-project.json`, build a wheel
for each platform it runs on (`maturin build --release`, abi3, one per platform), put them under
its `wheels/`, and give the module project a `pyproject.toml` that requires the wheel's
distribution and names each wheel as a uv path source under its platform's marker:

```toml
[project]
name = "acme-lidar-module-project"
version = "1.0.0"
requires-python = ">=3.12"
dependencies = ["acme-lidar==1.0.0; (sys_platform == 'linux' and platform_machine == 'x86_64') or (sys_platform == 'darwin' and platform_machine == 'arm64')"]

[tool.uv.sources]
acme-lidar = [
  { path = "wheels/acme_lidar-1.0.0-cp312-abi3-manylinux_2_28_x86_64.whl", marker = "sys_platform == 'linux' and platform_machine == 'x86_64'" },
  { path = "wheels/acme_lidar-1.0.0-cp312-abi3-macosx_26_0_arm64.whl", marker = "sys_platform == 'darwin' and platform_machine == 'arm64'" },
]
```

The module project's own name is never the wheel's, since it requires that wheel. Its nodes are
found through the wheel's `tatolab.nodes` entry points. A project imports the folder, or a `.zip`
of it, with `add_dependency`.

To send an output off the project, encode it and add the `tatolab.moq` gateway nodes
(`uv add tatolab-moq`): a `MoqGateway` dials a relay and publishes one broadcast, a `MoqTrack`
declares a track of it, and a `MoqTrackSend` writes a port's messages to that track. Another
project, on this machine or another, reads the track through a `MoqTrackReceive` node naming a
gateway on the same relay; a link's two ends are always in one comp.

What a node declares:

- **Pins**, each with its pin type. A node is one function under `@node(execution=…)`, and each
  keyword-only parameter annotated `InputPin[...]` or `OutputPin[...]` is a pin, named by the
  parameter; on a pure function under bare `@node` a parameter is an input and the return
  annotation the output. A pin type is a picture (`Texture`), sound (`Audio`), a `Tensor`,
  encoded media, a number, a string, a bool or a bundle of named members, and a read returns
  that type. An input pin names its [delivery](#how-it-works), `StreamDelivery("newest")` or
  `StreamDelivery("ordered")`, inside its `Annotated[...]`.
- **Its value inputs**: a parameter annotated `Input[...]` with an `Input(default)` is an input
  whose value the graph document's `input_values` holds, read with `.get()` each frame.
  `NumberRange`, `NumberStep` and `Description` in its `Annotated[...]` say what it takes.
- **When it runs**, with `@node(execution=…)`: `reactive`, `manual` (driven by a callback it
  owns), or `continuous` with `interval_ms`. `scheduling` asks for `realtime`, `high` or
  `normal` priority. Its body runs once when the node starts and returns `each_frame`, the
  function each frame calls, or `None` for a manual node; an object with a `close()` that a
  `computed(lambda: ...)` builds is closed when the node stops.
- **What describes it**, with `@node.meta(category=…, description=…)` above `@node`: the
  group an editor files it under, or a path into a group inside one such as `Effects/Stylize`,
  and its description. A node that declares no category has none.

```python
@node.meta(description="Counts the pictures it sees")
@node(execution="reactive")
def FrameTally(
    *,
    report_every_frames: Input[Annotated[int, NumberRange(minimum=1)]] = Input(30),
    picture: InputPin[Annotated[Texture, StreamDelivery("newest")]],
    tally: OutputPin[Tally],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    def each_frame(runtime_context: RuntimeContextLimitedAccess) -> None:
        ...

    return each_frame
```

`examples/every-pin-kind` declares one node of each kind of pin.

A node lives in a module of its own, which the graph document names as `module:FunctionName`:
its process imports the node by that name.

A project may hold several comps, and a load of the project places each top-level one in the
project that runs; a comp whose document is gone is unloaded and forgotten, and one whose document
does not read is left out, with why, while the others run. `--dir DIR` names another project
directory than the working one. A comp shows under the `display_name` its graph document
writes, or the document's name while it writes none; the one `tatolab new` creates writes the
project folder's name, and the local API's `set_comp_display_name` writes another, recorded on
the project's history like any edit. An open project is keyed and addressed
by its **project id**, `<project name>-project-<hash>`, the hash over the project's UUID in
`tatolab-project.json`, and a comp by its asset's UUID, which `list_comps` answers. Running a
project again replaces it under the same id. A
second copy of a project, the same project UUID in another directory, is refused while the first
is open.

## Inspect a running project

Run these on the machine the project runs on. They reach the runtime through its local socket — a
Unix socket only your user can open — so control is reachable only on that machine.

```console
$ tatolab graph | jq -r .machine
desk
```

`graph` shows every node's state and counters, so it says whether data is moving; `logs` reads
what every node logged, Rust and Python alike. To watch a node's output, open it in Tato Studio's
viewer, which reads the port on this machine with no copy. To read what a port carries from
anywhere else, send it to a relay with the `tatolab.moq` gateway nodes: encode it, link the
encoder into a `MoqTrackSend`, and the track is `<track>` of the broadcast `<broadcast>.hang` that
the project's `MoqGateway` publishes. Any MoQ client reads it there — this repository's
`tatolab-read-track` writes a track's objects to files:

```console
$ cargo run -p tatolab-read-track -- http://127.0.0.1:4443 desk.hang camera --count 30 --out frames/
```

An `H264Encoder`'s track files, concatenated, are an H.264 stream any decoder plays; an
`H265Encoder`'s are an HEVC one. A raw frame's port carries a GPU surface's id, which means nothing
outside the runtime, so to send a mid-graph frame, connect an encoder to it and send the encoder's
output.

<details>
<summary><b>The same operations speak MCP, so an agent can do this itself</b></summary>

<br>

```console
$ claude mcp add tatolab -- tatolab mcp
```

The host launches `tatolab mcp`, which sends one upgrade request on the runtime's local socket and
then copies bytes between its own stdin and stdout and the runtime's MCP server, reading none of
them. To reach a runtime on another machine, launch it over ssh instead, with `tatolab` on that
machine's `PATH`: `claude mcp add tatolab -- ssh <machine> tatolab mcp`. The server belongs to the
runtime and comes and goes with it. A project the host runs is recorded by the runtime and outlives
the host's connection: an agent's next session finds it in `list_open_projects`.

The tools are `graph`, `logs` and `describe_runtime` — the runtime's version, build id, uptime
and the folder of its own log — to observe; `add_node`, `connect`, `disconnect` and
`remove_node` to change a graph; `open_project`, which queues the open of a project, which
runs it, and `reload_project`, which queues a soft re-read from disk of an open one,
each answering at once with an action `describe_project_action` follows and `cancel_project_action` ends
early, `create_project`, which creates a project as `tatolab new` does and queues its run the
same way, and `list_assets`, `describe_asset`, `import_asset`, `relocate_asset`, `replace_asset`,
`set_asset_settings` and `delete_asset` over the project's assets, and `create_comp`, `delete_comp` and
`set_comp_display_name` over its comps, and `list_project_files`, `read_project_file` and
`write_project_file` over its other files, and `create_node_file`, which writes a new node
file from the runtime's node template; `close_project`, which stops a project and unloads it, `remove_project`, `set_project_clock_scale` and
`list_open_projects` and `list_comps` to manage the projects the runtime holds and find their comps; and `open_viewer` and `close_viewer` to hold a node's output port open for a viewer on this
machine, naming the node by the `id` `graph` lists; `set_node_input_value` sets the value of any
input, and set live on a node of one of the project's Tato Studio views it is a value the view
publishes on its output of that name. Every tool about one open project names it with `project_id`, every graph edit names its comp with
`comp`, and `connect` links two ports of that one comp. Beside them the runtime serves the live graph and
the project actions under way as resources, and four prompts whose every step is a tool call. An agent can write a
node into a module of the project, or `uv add` a package that ships one, then add it by
its `module:FunctionName` path and connect it into the running project. The runtime never imports it:
the node runs in its own process, started from the project's venv, like every other Python node.

**Control is reachable only on its machine.** A runtime opens no network port for it. Whoever can
open its local socket — only processes running as your user — can observe and rewire it.

</details>

## How it works

<details>
<summary><b><code>tatolab</code>, <code>tatolabd</code> and your venv</b> — what runs where</summary>

<br>

`tatolabd` is the machine's runtime, started in a terminal and never by a verb. It takes the
machine's lock, so a second `tatolabd` is refused naming the first one's user, pid and executable,
and serves its local socket at a fixed path. It keeps its state in
`$XDG_STATE_HOME/tatolab/` (else `~/.local/state/tatolab/`), or `~/Library/Application
Support/Tatolab/` on macOS: a record of each project it runs — its directory and UUID,
interpreter, and whether it is closed — and its own log. At each start it loads and runs every
recorded project that is neither closed nor failed.

`tatolab open` queues the open of a project. The runtime syncs the project's `.venv`, reads
`tatolab-project.json` and each graph document in the project, then loads the project with each comp placed in it, starts it
and records it, writing every step to the project's log. Each returns as soon as its action is
queued, and `tatolab reload` queues a soft reload of an open project, which keeps it running.

`tatolabd` is native: the engine, the built-in nodes, and the local socket the CLI and MCP hosts
talk to. No Python runs in its process, and it never imports your code — it learns a Python node's
ports by asking your venv's interpreter to describe the class. Each Python node runs in an
interpreter started from your venv, with the runtime's own Python half, `tatolab.runtime` in
`lib/tatolab/lend/`, put first on its `PYTHONPATH`; it checks that what it borrowed is the exact
build that started it. So nothing of the runtime enters your venv or your `pyproject.toml`, and
nothing in a project names a runtime version.

</details>

<details>
<summary><b>Node isolation</b> — why a wedged model can't stall the project</summary>

<br>

Every Python node runs in its own OS process with its own interpreter, at a scheduling priority you
declare. A model that deadlocks on a malformed frame, a C extension that segfaults, a vendor library
that leaks — each takes down one node and is reported under that node's name, instead of a
whole-project slowdown with no address. The boundary is enforced by the kernel, not by convention.
No mode runs a Python node inside the runtime's process: not a default, not a fallback, not
something that kicks in under load.

**It costs you** a process boundary on every link crossing into Python, and one authoring rule: a
node's class lives in an importable module of its own.

</details>

<details>
<summary><b>Any source, not just cameras</b> — the extension model</summary>

<br>

Nothing in the runtime is specific to video. A source is a node that produces without consuming —
running `continuous` at an interval, or `manual` when driven by a callback it owns. A sensor, a
socket, a file, an SDK with a Python binding: if you can read it from Python, it is a source you
write, with the same isolation, the same clock and the same observability as everything that ships.

Native code comes in the same door. A third-party driver — closed-source included — ships as an
ordinary Python package that exposes handles (file descriptors, exportable allocations, buffers)
and is wrapped by a node you write. It never links the runtime, and the CPython ABI is the only
binary boundary. First-party optional capabilities take that same door: `tatolab-webrtc`
(`uv add tatolab-webrtc`) is an ordinary package with Rust inside and two nodes for WHIP publish and
WHEP play, `WhipPublisher` and `WhepPlayer`, whose native code runs in those nodes' own processes;
`tatolab-opus` (`uv add tatolab-opus`) carries libopus the same way, as `OpusEncoder` and
`OpusDecoder`.
No package extends the runtime — there is no plugin ABI, no manifest and no lockfile of ours, only
an ordinary `pyproject.toml`.

**It costs you** no media node in the runtime: its built-ins only reshape data between pin types
(`TextureToTensor`, `AudioToTensor` and the like). Every media node is a package, the MoQ gateway
nodes (`tatolab-moq`) among them, and anything else is a package or a node you write.

</details>

<details>
<summary><b>Device memory, not a copy</b> — handing frames to torch</summary>

<br>

```python
frame = self.video_from_upstream.read()
if frame is not None:
    pixels = torch.from_dlpack(frame)   # H×W×4 uint8, on the device the frame already lives on
```

On Linux, with a CUDA runtime present, that is a CUDA tensor; on macOS it is a Metal tensor over the
frame's own IOSurface, which torch 2.10 or newer imports as `mps` and MLX 0.32 or newer as an array.
Without a device side it is the host mapping.
The tensor is valid while the frame object lives, and the runtime keeps the frame's memory from being
reused until then. `frame.writable()` is the GPU write door — a scope whose DLPack view a GPU package
edits in place, ordered ahead of the runtime's next read — and `frame.cpu()` the host door, a numpy
array whose name is the warning.

For the allocation itself, `ctx.gpu_full_access.export_dma_buf(surface)` hands native code a
DMA-BUF fd and `ctx.gpu_full_access.export_opaque_fd(surface)` the OPAQUE_FD flavor, with the
metadata a foreign Vulkan or CUDA import needs — both on Linux. On macOS
`ctx.gpu_full_access.export_iosurface(surface)` hands over a Mach send right to the surface's
IOSurface instead, and each flavor refuses by name on the other platform. A raw handle names the
allocation, never the frame: take it once at setup on a surface you own, and keep per-frame reach on
frames and the tensor doors above.

Stated honestly, this is zero-**CPU**-copy, not copy-free: on Linux a tiled texture reaches a linear
tensor through one GPU blit into an exportable staging buffer, because DLPack expresses strided
linear memory only.

No inference stack ships and none is planned. torch, ONNX Runtime, TensorRT, MLX — whatever you
already use is an ordinary dependency in your project's venv, upgraded on your schedule.

</details>

<details>
<summary><b>The read policy is decided at the consumer</b> — delivery profiles and payloads</summary>

<br>

A logger that wants its bags in the order they were sent and a display that should always show the
newest frame want opposite things. Each input says which it is, and saying so is required — there
is no default to inherit by accident:

```python
video: InputPin[Annotated[Texture, StreamDelivery("newest")]]  # drains to the most recent bag, older ones passed over
events: InputPin[Annotated[Cue, StreamDelivery("ordered")]]    # bags in publication order, may fall behind
```

A profile names a read policy and nothing more. Neither promises delivery: both drop under
sustained pressure, no link ever blocks a producer, and a dropped bag is counted on its link in
`graph`. One output can feed a `newest` and an `ordered` reader at once.

What crosses a link is a message of one pin type. `connect` refuses a link whose output's pin
type the input does not take, naming both ends and both types. Past that there is no schema
registry, no negotiation, no versions and no code-generation step. A Texture, Tensor or Audio
read is a fixed layout the runtime describes; an encoded read is the unit's bytes; a bundle is
written and read as the class that declares its members. An input pin's `read_message_as_sent()`
hands you a message with the raw bytes it was sent as.

</details>

<details id="gpu-without-the-vendor-lock">
<summary><b>GPU without the vendor lock</b> — and what that costs</summary>

<br>

Every GPU operation in the runtime goes through Vulkan. CUDA appears only at the edge, as the tensor
a frame hands to torch. On Linux, `libcuda` and the Vulkan loader are opened at run time, never
linked, so one build runs on any system that has them; the runtime also carries its
own Vulkan loader and Mesa's lavapipe, a CPU Vulkan driver, for a machine with no GPU driver. On
macOS the runtime carries its own Vulkan loader and MoltenVK and links only the system. It also carries the Slang shader
compiler, so writing a pixel effect or a kernel needs no shader toolchain.

**It costs you** any CUDA-specific fast path inside the runtime, permanently — a vendor trick that
would help is expressed through Vulkan interop or not at all. And portability in the design is not
portability in practice: NVIDIA on Linux x86_64 and Apple Silicon are what the project tests on.
Other vendors are untested rather than validated.

</details>

## What ships today

A project on one machine — sources in, GPU work, your model, display or recording out — plus
observation and live changes from the CLI or an agent. The runtime ships no media nodes; each is a
module, served from Tatolab's package index, and the core ones ride the runtime itself:

| Module | |
|---|---|
| `tatolab-testpattern` | `TestPatternSource`: the sample animation, for a machine with no camera. |
| Core Nodes | A project, not a module: number nodes (`Lfo`, `Remap`, `Clamp`, `Gate`, …) compiled to native code and run inside the node that reads them, shader nodes, and the Program view. The runtime links it into every project as the import `imports/core-nodes`. |
| `tatolab-networkvideo` | `NdiVideoSink`: a stream as an NDI® source that OBS, vMix and TouchDesigner receive on any machine of the local network. Needs the NDI runtime from [ndi.video](https://ndi.video). NDI® is a registered trademark of Vizrt NDI AB. |
| `tatolab-virtualcamera` | `VirtualCameraSink`: a camera other applications can select, v4l2loopback or PipeWire on Linux, Tato Studio Camera on macOS and Windows. |

The microphone and speaker are modules: `pip install tatolab-microphone tatolab-speaker`, then
`from tatolab.microphone import MicrophoneSource` and `from tatolab.speaker import SpeakerSink`.
Each runs in its own helper process and moves its samples on a native thread over the
engine's audio backend, so no interpreter sits in the sample path either. The camera is one too:
`pip install tatolab-camera`, then `from tatolab.camera import CameraSource` — V4L2 on Linux and
AVFoundation on macOS, each frame imported to the GPU with no CPU copy. So are the hardware
video codecs: `pip install tatolab-h264 tatolab-h265`, then `from tatolab.h264 import H264Encoder,
H264Decoder` and `from tatolab.h265 import H265Encoder, H265Decoder` — Vulkan Video on a device
the helper owns on Linux, VideoToolbox on macOS.

Opus is a package: `uv add tatolab-opus` gives `tatolab.opus.OpusEncoder` and `OpusDecoder`,
libopus linked statically into the wheel.

To keep a show as a file, `uv add tatolab-mp4` gives `tatolab.mp4.Mp4TakeWriter`, which writes what an
`H264Encoder` or `H265Encoder` sends to an MP4 while the project plays. A crash loses about its last second.

From Python you also get compute, graphics and ray-tracing kernels written in Slang, a
model-input tensor kernel, and the project clock every node reads as `ctx.time`.

**Platforms.** Two floors, the same API on both:

- **Linux x86_64** with a Vulkan GPU and driver; NVIDIA is what the project tests on.
- **Apple Silicon, macOS 26 or newer**, on the Vulkan driver the runtime carries; CI runs a
  scaffolded project there. Ray-tracing kernels and the fd-shaped raw handles
  refuse by name on macOS.

A project's venv runs CPython 3.12 to 3.13, GIL-enabled builds; the scaffold pins 3.12.

Not built yet: the macOS app and Windows.

## Troubleshooting

- **`error: no runtime is running on this machine: nothing answers at …`** — open Tato Studio,
  or start `tatolabd` in a terminal of its own. When another user's `tatolabd` holds the machine,
  the refusal names it: it serves that user's socket, not yours.
- **`another runtime holds this machine: …`** — `tatolabd` is already running; the refusal names
  its user, pid and executable.
- **`No display surface available: … neither WAYLAND_DISPLAY nor WAYLAND_SOCKET nor DISPLAY is
  set`** — the runtime started with no desktop session to give it a display, and its log said so at
  the start. Restart it from a terminal inside the session.
- **`<id> failed: … uv sync did not make …/.venv`** — the runtime makes a project's `.venv` with
  its own uv whenever `.venv/bin/python` does not run, and uv could not: the reason quotes uv's
  own words, usually a dependency that does not resolve. Fix `pyproject.toml` and run or save
  again. **`… the runtime unit carries no uv`** — the runtime was built without it; rebuild with
  `cargo xtask build-runtime`.
- **``… cannot import `tatolab.sdk`: add `tatolab-sdk` to the project's dependencies``** —
  the project does not depend on `tatolab-sdk` yet: `uv add tatolab-sdk`.
- **``the project `<id>` failed: <traceback>``** in the project's log, shown by `dev` and
  `tatolab logs` — a comp's graph document does not load, a node raised, or its load was
  refused; the runtime lists it `failed` with that reason. Fix it and save again;
  `tatolab reload` retries it. A folder with no `tatolab-project.json` is no project: its
  load fails saying so.
- **`tatolab dev: <refusal>; save again to queue another load`** — the runtime refused to queue
  the load at all; its refusal names why.
- **`No usable Vulkan driver (ICD) was found` or `No Vulkan loader library could be opened`**
  (Linux) — install your GPU vendor's Vulkan driver (the proprietary NVIDIA driver, or
  `mesa-vulkan-drivers` for AMD and Intel) and the loader (`libvulkan1`), then check that
  `vulkaninfo` runs.
- **No camera, or the wrong one** — the comp `tatolab new` writes starts from
  `TestPatternSource` and needs none. `tatolab.camera.CameraSource` takes the first capture device unless its `device_id` setting names one (a
  V4L2 path such as `/dev/video2` on Linux, a camera's unique ID on macOS); a named device that
  cannot be opened is refused by name.
- **No picture on macOS** — the first run asks for camera access without waiting: the project starts,
  and frames begin once you allow it. macOS asks on behalf of the application that started the
  runtime — your terminal — so a refusal names that application and the Camera setting to change.
- **`tatolab logs` shows nothing** — the runtime writes a project's log under that project's
  directory; run `tatolab logs` there, or name it with `--dir`.
- **A `VirtualCameraSink` cannot open its camera** — on Linux and Windows, run
  `tatolab enable-virtual-camera` once. On Linux it needs the `v4l2loopback` module for your kernel (`v4l2loopback-dkms` on Debian and
  Ubuntu). On Windows the same command installs Tato Studio Camera and asks for no administrator;
  run it again after an update. Until then the sink refuses, naming the command. On macOS, allow
  Tato Studio Camera in System Settings.

## Contributing

Contributors sign the [Tatolab Contributor License Agreement](https://github.com/tatolab/tatolab-cla/blob/main/CLA.md) once, when the CLA Assistant bot asks on their first pull request.

---

<div align="center">

[tatolab.com](https://tatolab.com) · [hello@tatolab.com](mailto:hello@tatolab.com)

</div>
