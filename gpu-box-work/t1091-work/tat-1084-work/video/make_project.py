# make_project.py TREE OUT_DIR RELAY_URL TEMPLATE_PROJECT : the orbit comp of TREE with an
# H264Encoder off Scene Render's `render` into a MoqTrackSend, staged as a project at OUT_DIR.
import json, shutil, sys
from pathlib import Path
tree, out, relay, template = sys.argv[1], Path(sys.argv[2]), sys.argv[3], Path(sys.argv[4])
repo = Path("~/worktrees/streamlib") / tree
wheels = Path("~/worktrees/t1091-work/tat-1084-work/video") / f"wheels-{tree}"
out.mkdir(parents=True)
shutil.copytree(template / "scenes", out / "scenes")
shutil.copy(template / "tatolab-project.json", out / "tatolab-project.json")
(out / ".python-version").write_text("3.12\n")
comp = json.loads((repo / "tests/project-on-runtime/stress-projects/virtual-set-50-materials-orbit.comp.json").read_text())
render = next(n for n in comp["nodes"] if n["type"].endswith(":SceneRender"))
def node(id_, type_, name, values, x):
    return {"id": id_, "input_values": values, "name": name, "studio": {"contract": 1, "position": [x, 0]}, "type": type_}
comp["nodes"] += [
    node("e0c0dd01-0000-4000-8000-000000000001", "tatolab.h264.nodes:H264Encoder", "encoder",
         {"width": 1920, "height": 1080, "fps": 60, "bitrate_bps": 20000000, "keyframe_interval_seconds": 1}, 1000),
    node("e0c0dd01-0000-4000-8000-000000000002", "tatolab.moq:MoqGateway", "gateway",
         {"kind": "moq-relay", "relay_url": relay, "broadcast": f"tat1084-{tree}"}, 1500),
    node("e0c0dd01-0000-4000-8000-000000000003", "tatolab.moq:MoqTrack", "track", {"track": "render"}, 1500),
    node("e0c0dd01-0000-4000-8000-000000000004", "tatolab.moq:MoqTrackSend", "send", {}, 2000),
]
link = lambda a, ap, b, bp: {"source": {"node": a, "port": ap}, "target": {"node": b, "port": bp}}
comp["links"] += [
    link(render["id"], "render", "e0c0dd01-0000-4000-8000-000000000001", "video"),
    link("e0c0dd01-0000-4000-8000-000000000002", "connection", "e0c0dd01-0000-4000-8000-000000000003", "gateway"),
    link("e0c0dd01-0000-4000-8000-000000000003", "connection", "e0c0dd01-0000-4000-8000-000000000004", "track"),
    link("e0c0dd01-0000-4000-8000-000000000001", "encoded_video", "e0c0dd01-0000-4000-8000-000000000004", "content"),
]
(out / "comps").mkdir()
(out / "comps/main.comp.json").write_text(json.dumps(comp, indent=1) + "\n")
wheel = lambda name: str(next(wheels.glob(f"{name}-*.whl")))
(out / "pyproject.toml").write_text(f'''[project]
name = "tat1084-video-{tree}"
version = "0.1.0"
requires-python = ">=3.12"
dependencies = ["tatolab-sdk", "tatolab-scene", "tatolab-h264", "tatolab-moq"]

[tool.uv]
reinstall-package = ["tatolab-sdk", "tatolab-scene", "tatolab-h264", "tatolab-moq"]

[tool.uv.sources]
tatolab-sdk = {{ path = "{repo}/sdk/tatolab-sdk", editable = true }}
tatolab-scene = {{ path = "{wheel('tatolab_scene')}" }}
tatolab-h264 = {{ path = "{wheel('tatolab_h264')}" }}
tatolab-moq = {{ path = "{wheel('tatolab_moq')}" }}
''')
print("staged", out)
