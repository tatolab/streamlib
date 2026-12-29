# tatolab-virtualcamera

A virtual camera for Tatolab projects, built the way a third party builds a node:
an extension wheel that depends on `tatolab-sdk` and on no engine crate, its
native half reaching the engine's camera backends through the module host table.

- `VirtualCameraSink` presents each frame on `video` as the picture of a
  camera other applications can select. On Linux each instance is one
  camera, created at setup and removed at teardown, like a USB camera plugged in
  and pulled out. On macOS it is Tato Studio Camera, or a camera of the
  instance's name; on Windows it is Tato Studio Camera alone, listed in programs
  that take DirectShow cameras once `tatolab enable-virtual-camera` has run.
  - Config: `name`, the camera's name in every picker, at most 31 bytes;
    absent on Linux, `StreamLib Camera` plus four characters stable across runs
    of the same project and node, and on macOS and Windows, Tato Studio Camera.
    Windows refuses any name. `backend`: `v4l2loopback`, a `/dev/video*` camera every
    application sees; `pipewire`, a PipeWire camera portal-based applications
    select, with no kernel module and no grant; `auto` (the default), the
    loopback camera where it is permitted and PipeWire otherwise. macOS's one
    backend is `coremediaio`, Windows's `directshow`.
  - The engine converts each RGBA frame into YUYV on the GPU; the camera's
    format follows the first frame's extent and color, and an extent change
    re-negotiates it. A frame of odd width drops every later frame.
  - Without write access to `/dev/v4l2loopback` the loopback backend refuses,
    naming `tatolab enable-virtual-camera`, the one-time command that loads the
    module and grants it behind your desktop's password prompt. Without a
    PipeWire daemon the PipeWire backend refuses naming why.

```python
from tatolab.virtualcamera import VirtualCameraSink

camera = comp_builder.add(VirtualCameraSink)
```

## Check it

```bash
uv venv --python 3.12 .venv && VIRTUAL_ENV=.venv uv pip install ../../sdk/tatolab-sdk pytest mypy
VIRTUAL_ENV=.venv uvx maturin@1.9.6 develop
.venv/bin/python -m mypy.stubtest tatolab.virtualcamera._virtualcamera_native
.venv/bin/pytest tests && uvx pyright@1.1.411
```

The camera tests run on a runtime with the module loaded, in the integration
suite's `test_virtual_camera_sink.py`.
