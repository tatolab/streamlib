# tatolab-networkvideo

Live video from a Tatolab project to other machines on the local network, built the way a
third party builds a node: an ordinary Python package that depends on `tatolab-sdk` and on no
engine crate.

- `NdiVideoSink` sends each frame on `video` as one named NDI® source, which OBS, vMix,
  TouchDesigner and NDI Tools list on any machine of the network.
  - Config: `name`, the source's name, listed after this machine's. Unset, it is `Tato Studio`,
    the project's folder and the node's name.
  - The GPU converts each 8-bit RGBA frame to UYVY by BT.709, and labels primaries NDI has no name
    for, such as P3, BT.709. Alpha is not sent, and a high-dynamic-range picture is refused. NDI's manual
    names BT.601 for standard definition and BT.2020 above 1920×1080, but its library reads every
    size by BT.709; a receiver that converts by the manual's table shows those sizes with shifted hues.
  - While nobody receives the source, no frame is converted.

## The NDI runtime

NDI's library is proprietary, so this package neither contains nor downloads it. Install the NDI
runtime from [ndi.video](https://ndi.video), under NDI's own license. Until then the
node shows its device as missing, and it starts by itself once the library is there. It looks in
the directory `NDI_RUNTIME_DIR_V6` or `NDI_RUNTIME_DIR_V5` names, then in `/usr/local/lib` on macOS,
then where the system finds libraries. On Linux, NDI announces the source
through `avahi-daemon`, which has to be running.

NDI® is a registered trademark of Vizrt NDI AB. Tatolab is not affiliated with Vizrt NDI AB.

```python
from tatolab.networkvideo import NdiVideoSink

ndi = comp_builder.add(NdiVideoSink, input_values={"name": "Program"})
```

## Check it

```bash
uv venv --python 3.12 .venv && VIRTUAL_ENV=.venv uv pip install ../../sdk/tatolab-sdk -e . pytest
.venv/bin/pytest tests && uvx pyright@1.1.411
```

The pictures themselves are checked on a runtime, in the integration suite's `test_ndi_video_sink.py`.
