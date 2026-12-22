
## What changed and why

Part of TAT-1095. This is the second of three parts; the first (the render graph compile) is merged. The third orders lists across nodes and closes the issue.

- **How a target starts and ends comes from the graph.** A target nothing reads afterwards is not stored, and a declared `DontCare` start loads nothing. An export is always stored, even when its pass declares a discard.
- **Draws into the same targets share one rendering scope**, when no barrier falls between them and the later draw loads what is there. A draw may move up past passes it does not depend on to join the scope before it. Otherwise the declared order stands.
- **A pass whose writes nobody reads is culled.** Only writes to transients can be culled.
- **A retained program keeps its compiles**, up to 16. A kept compile is used again only when the passes, the shape of every resource, and the state each resource enters in are all the same. Uniforms, transforms and which pool slot is bound are not part of that. The list is planned before the submit lock is taken and checked again under it.
- **A copy with a buffer touches only the one level it copies.** It used to be planned as reaching every level and layer. A copy between two textures still reaches the full range, because it does copy every level.
- **A clear reaches every level and layer**, whichever level the pass names, because that is what the recorded command does. Nothing in the tree names a partial clear today, so this changes no picture.
- **Lowered passes and raster lowering moved to files of their own.** That commit only moves code.

### Found and fixed while building this

- **A culled copy left its source marked as written.** A copy from a texture nothing wrote is refused. When such a copy was culled, closing the graph still marked its source as written, so the next tick's copy from it ran and read undefined memory. The source now stays as nothing wrote it, and a two-tick test holds that.

## Tests

@@TESTS

### Revert proof

@@REVERTS

## Speed

@@SPEED

## Gates

@@GATES

## Notes for the owner

- **Merging helps scenes with many materials, and culling does nothing for Scene Render today.** With 50 materials, 32 MaterialX draws over the same color and depth targets now share one scope (see Speed). A scene without MaterialX materials, like the one the stepped picture test draws, merged nothing in 304 recorded graphs. No recorded Scene Render graph had a culled pass.
- **One limit remains across lists.** A registration holds one state for a whole texture, so a level nothing wrote counts as written once a list has written another level. Within one list the levels are told apart. The same limit lets a list that only samples a never-written texture make the next list accept a copy from it. This is TAT-1188.
- **A culled pass reports no GPU time**, and an error that only its own compile or recording would have raised no longer shows. Missing levels and layers, wrong kinds and wrong formats are still refused, because lowering checks every pass on every tick.
- A refusal from the compile answers `RunRefused` and names the pass in its message, but not in the `refused_by` field.
@@NOTES

🤖 Generated with [Claude Code](https://claude.com/claude-code)
