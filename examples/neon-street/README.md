# neon-street

A street at night after rain, built to push Scene Render's light and reflections: people with
umbrellas, cars, flying cars and a motorbike move between neon, lit signs and a tower of advertisements that a wet
road mirrors, and bloom, motion blur, a grade and film grain finish the picture. Nothing leaves the GPU.

## The comp

`comps/main.comp.json`:

| Node | Type | What it does here |
| --- | --- | --- |
| `ad_tower`, `wall_of_screens`, `running_words`, `failing_sign` | shader nodes in `nodes/moving_signs.py` | What the moving signs show. Each is wired into `scene_render.material_pictures`, through the `emissiveColor` of a material of the scene. |
| `*_size` | `SolidColor` (core nodes) | The size of each sign's picture, and a frame every tick to draw it by. |
| `ad_tower_words`, `running_words_picture`, `failing_sign_picture` | `ImageFile` (core nodes) | The words those signs show. |
| `scene` | `Scene` (`tatolab-scene`) | Loads `scenes/neon_street.usda` and plays its people, vehicles and swinging lanterns. |
| `rain`, `manhole_steam_1` to `_3` | `Particles` (`tatolab-scene`) | Add the rain with its splashes, and the steam over three manholes. |
| `scene_render` | `SceneRender` (`tatolab-scene`) | Draws the street at 1920×1080 through `/Street/Shot`. |
| `depth_of_field` | core nodes | Blurs what the camera's lens has out of focus. |
| `motion_blur`, `bloom`, `output_transform`, `color_grade`, `rgb_split`, `film_finish` | core nodes | The finish, in this order. |
| `preview` | Preview | Shows `film_finish`'s result. |

`play_camera_time_samples` on `scene_render` rides the camera behind the motorbike. Turn it off
and the camera stands still at the near end of the street.

`looks/` holds three film looks for `color_grade`'s `look`: `neon_noir`, which the comp starts with,
`tungsten_night` and `future_print`. `looks/film_looks.py` makes them.

## The scene

`scenes/neon_street.usda` is in meters with Y up. `scenes/build_street.py` writes it, its textures and
its props from the assets `CREDITS.md` names, downloaded beside it.

- The puddles are the road's low places: there its roughness falls and its color darkens.
- A rect or sphere light stands at each sign that lights the street.
- The buildings are instances of bays, one window wide and one floor high, from ten walls and seven
  rooms behind the windows; the shops are rooms with goods, machines or a counter in them.
- `scenes/street_shapes_in_blender.py` makes what is soft or crushed, the washing, awnings, plants and
  paper, with Blender's cloth and modifiers, into `scenes/shapes.npz`; `scenes/street_life.py` places it.
- `scenes/street_models_in_blender.py` poses the downloaded people, puts the rider on the motorbike and cuts
  the walkers at their joints; `scenes/street_figures.py` moves them. Nobody's body bends, so every
  shadow stays traced.
- `Shot` is a large-format camera: 40 mm before a 54 mm wide sensor at f/2.4, focused on the motorbike.

## Run it

Open this folder as a project in Tato Studio and watch `preview`. It needs a GPU, on Linux or macOS.
