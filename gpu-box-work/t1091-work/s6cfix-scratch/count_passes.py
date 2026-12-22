# Counts the passes Scene Render declares in its frame program for the stand-in room.
import sys, tempfile
from pathlib import Path
sys.path.insert(0, "tests")
from scene_render_stand_ins import ValueInput, a_scene_render, the_room
from tatolab.scene import SceneState

def declared_entries(**inputs):
    tmp = Path(tempfile.mkdtemp(dir="~/worktrees/t1091-work/s6cfix-scratch"))
    each_frame, ctx, states, _, _ = a_scene_render(**inputs)
    states.waiting.append(SceneState(str(the_room(tmp))))
    each_frame(ctx); each_frame(ctx)
    declaration = ctx.gpu_limited_access.frame_programs["scene render"].declaration
    kinds = {}
    for kind, kernel, arguments, name, enabled_by in declaration.entries:
        kinds[name or kind] = kinds.get(name or kind, 0) + 1
    return len(declaration.entries), kinds

total, kinds = declared_entries(
    anti_aliasing=ValueInput(True), bloom=ValueInput(True), light_wrap=ValueInput(0.5),
    reflections=ValueInput(True), ambient_occlusion=ValueInput(True),
)
print("all parts on:", total)
for name, n in sorted(kinds.items(), key=lambda x: -x[1]):
    print(f"  {n:3d}  {name}")
