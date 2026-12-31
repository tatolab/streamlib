# neon-alley

A narrow alley at night after rain, built to push Scene Render's light and reflections: neon and lit
signs light brick, plaster and a wet road whose puddles mirror them, four of the signs move, and
bloom, motion blur, a grade and film grain finish the picture. Nothing leaves the GPU.

## The comp

`comps/main.comp.json`:

| Node | Type | What it does here |
| --- | --- | --- |
| `great_screen`, `wall_of_screens`, `running_words`, `failing_sign` | shader nodes in `nodes/moving_signs.py` | What the moving signs show. Each is wired into `scene_render.material_pictures`, through the `emissiveColor` of a material of the scene. |
| `*_size` | `SolidColor` (core nodes) | The size of each sign's picture, and a frame every tick to draw it by. |
| `great_screen_words`, `running_words_picture`, `failing_sign_picture` | `ImageFile` (core nodes) | The words those signs show. |
| `scene` | `Scene` (`tatolab-scene`) | Loads `scenes/neon_alley.usda` and plays its turning cube. |
| `scene_render` | `SceneRender` (`tatolab-scene`) | Draws the alley at 1920×1080 through `/Alley/Shot`. |
| `motion_blur`, `bloom`, `output_transform`, `color_grade`, `rgb_split`, `film_finish` | core nodes | The finish, in this order. |
| `preview` | Preview | Shows `film_finish`'s result. |

`play_camera_time_samples` on `scene_render` walks the camera down the alley and back. Turn it off
and the camera stands still at the alley's mouth.

## The scene

`scenes/neon_alley.usda` is in meters with Y up. `scenes/build_alley.py` writes it, its textures and
its props from the Poly Haven assets `CREDITS.md` names, downloaded beside it.

- The puddles are the road's low places: there its roughness falls and its color darkens.
- A rect or sphere light stands at each sign that lights the alley.
- Two signs hang behind the camera, so only their light and reflections show them.

## Run it

Open this folder as a project in Tato Studio and watch `preview`. It needs a GPU, on Linux or macOS.
