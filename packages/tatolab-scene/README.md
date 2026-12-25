# tatolab-scene

A Scene node for [Tatolab](https://tatolab.com) projects, as an extension wheel: a USD stage in
Rust inside, one ordinary `@node` as the binding.

> **New to Tatolab? Install the Tatolab app first.** This package adds a node to a Tatolab
> project; the Tatolab runtime, which comes with the app, is what runs it. See
> [Install Tatolab](https://tatolab.com/docs/install) and the
> [Quickstart](https://tatolab.com/docs/quickstart).

In a Tatolab project:

```bash
uv add tatolab-scene
```

```python
from tatolab.scene import Scene
```

`Scene` opens the scene file its `scene` input names, a `.usd`, `.usda`, `.usdc`, `.usdz`,
`.gltf` or `.glb` imported into the project, as one USD stage. A glTF or GLB file's nodes become
`Xform` prims under `/Scene`, and each triangle primitive a `Mesh` with its material's base
color.

Edits live in the stage's override layer, held as USDA text in the `overrides` input, so they
are saved with the project and the scene file is never rewritten. `prims` hands on each prim of
the composed stage as its path and type, and each opening logs them. A file that is missing or
does not parse leaves the node not ready, saying why.

## Finished scene

`comps/finished_scene.comp.json` is a ready-made comp: Scene Render with its effects wired after
it, Bloom, Output Transform, Color Grade and Film Finish. Import this module into a project and
place the comp as one node, link a Scene node to its `scene`, and `picture` is the finished
picture. `card_prim`, `card_video`, `card_mask` and `card_depth` stand a person on a camera card of
the scene. To change, reorder, remove or replace a step, open the import's folder, `imports/scene/`,
as a project of its own. `picture` takes one link, so removing Film Finish, the last step, means
linking Color Grade to it in the same change. Its picture is Scene Render's `scene_linear` through
the ACES view Output Transform starts at, not the `render` output's own tone map.
