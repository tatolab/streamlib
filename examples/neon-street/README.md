# neon-street

A street at night after rain, built to push Scene Render's light and reflections: people with
umbrellas, cars, flying cars and a motorbike move between neon, lit signs and a tower of advertisements that a wet
road mirrors, and bloom, motion blur, a grade and film grain finish the picture. Each thing in it sounds from
where it is, as the camera hears it. Nothing leaves the GPU.

## The comp

`comps/main.comp.json`:

| Node | Type | What it does here |
| --- | --- | --- |
| `ad_tower`, `wall_of_screens`, `running_words`, `failing_sign` | shader nodes in `nodes/moving_signs.py` | What the moving signs show. Each is wired into `scene_render.material_pictures`, through the `emissiveColor` of a material of the scene. |
| `*_size` | `SolidColor` (core nodes) | The size of each sign's picture, and a frame every tick to draw it by. |
| `ad_tower_words`, `running_words_picture`, `failing_sign_picture` | `ImageFile` (core nodes) | The words those signs show. |
| `scene` | `Scene` (`tatolab-scene`) | Loads `scenes/neon_street.usda` and plays its people, vehicles and swinging lanterns. |
| `glass_signs` | `Model` (`tatolab-scene`) | Hangs `scenes/props/made/glass_signs.glb`, three pierced discs of cast glass, over the left pavement. |
| `rain`, `manhole_steam_1` to `_4` | `Particles` (`tatolab-scene`) | Add the rain with its splashes, and the steam over four manholes. |
| `scene_render` | `SceneRender` (`tatolab-scene`) | Draws the street at 1920×1080 through `/Street/Shot` and, over the same loaded scene, at 640×360 through `/Street/Watch`, a camera on the footbridge. To see that one, link `more_cameras.0.render` to `preview`. |
| `depth_of_field` | core nodes | Blurs what the camera's lens has out of focus. |
| `motion_blur`, `bloom`, `output_transform`, `color_grade`, `rgb_split`, `film_finish` | core nodes | The finish, in this order. |
| `glitch` | `Action` (core nodes) | How far `rgb_split` tears the colors apart, which a key and an event move. |
| `street_sound` | `SceneSound` (`tatolab-scene`) | Plays the sounds placed in the scene as `/Street/Shot` hears them. |
| `preview` | Audio Video Preview (core nodes) | Shows `film_finish`'s result and plays `street_sound` on the default sound output, as loud as its Monitor slider says. |

`play` on `scene` also moves the camera. Turn it off and all of the street stands
still, seen from its near end.

`looks/` holds three film looks for `color_grade`'s `look`: `neon_noir`, which the comp starts with,
`tungsten_night` and `future_print`. `looks/film_looks.py` makes them.

## Play it with the keyboard

| Key | What it does |
| --- | --- |
| Space | Holds the street still, or plays it again |
| G | Tears the picture's colors apart while it is held |
| Enter | Takes the wheel, or gives it back to the film |
| R | Puts the cars and everything they hit back, and starts the score over |
| W, S, A, D, left Shift | Gas, back, left, right and brake of the first car |
| Up, Down, Left, Right, right Shift | The same of the second car |

G presses the action `glitch`, which the Action node `glitch` gives the comp. Another program presses it too with
the event `glitch`, once to start and once to end, when events from other programs are turned on in Perform's Controls.

## Play it with a controller

Any MIDI controller moves it, and so does any program that sends OSC, such as TouchOSC, once OSC is turned
on in Perform's Controls. Change or remove each there, or right-click an input to learn another.

| MIDI | OSC, 0 to 1 | What it moves |
| --- | --- | --- |
| CC 1, channel 1 | `/street/rain` | How much the rain hides |
| CC 2, channel 1 | `/street/haze` | The haze over the road |
| CC 3, channel 1 | `/street/exposure` | The exposure |
| CC 4, channel 1 | `/street/look` | How strong the film look is |
| Note 36, channel 10 | | Each press holds the street still, or plays it again |

## Drive through it

Press Enter, which turns `driving` of `take_the_wheel` on, and the film gives way to a game: two cars to drive, each
into crates and cones stacked in the other's way, seen from behind the first. Press it again, and the film goes on.

| Node | Type | What it does here |
| --- | --- | --- |
| `take_the_wheel` | `TakeTheWheel` (`nodes/driving.py`) | Starts the World and looks and listens from behind the first car, or stops it and goes back to `/Street/Shot`. While driving, Motion Blur's shutter is open a third as long. |
| `first_gas`, `first_back`, `first_left`, `first_right`, `first_brake`, and five more from `second_gas` on | `Action` | What each player does. Press and let go of one, or move its `move_to` from 0 to 1 to push it part of the way. |
| `world` | `World` (`tatolab-world`) | Moves the cars, the crates and the cones by physics and by `rules/drive.py`, which keeps the score: 10 for each thing sent flying. Its `reset` puts everything back. |
| `first_car`, `second_car` | `Body` (`tatolab-world`) | `/Street/Moving/CarAhead` and `/Street/Moving/CarComing`, on their own wheels, their brake lights lit as their drivers brake, their bodies on their springs and their engines and tires heard as they are driven, not as the film has them. |
| `parked_cars`, `car_farther`, `car_coming_later` | `Body` (`tatolab-world`) | The street's other cars, which stand, their engines off, until they are hit. |
| `crates`, `cartons`, `cones`, `road`, `pavement`, `buildings`, `railings` | `Body` (`tatolab-world`) | What they drive on and into. |
| `chase` | `ChaseCamera` (`tatolab-world`) | The camera behind the first car. |
| `crash` | `BodyMotion` (`tatolab-world`) | The speed of the first car and the force it feels, in g. |

The keys above press the actions by their names, `gas` for the first car and `second_gas` for the second. Map a
controller to the same names in Perform's Controls to drive with it.

## Record a clip of it

Add an `H264Encoder` (`tatolab-h264`) and wire `film_finish`'s `result` into its `video`. Add an `Mp4TakeWriter`
(`tatolab-mp4`) and wire the encoder's `encoded_video` into it. Turn its `write_take` on to start a clip, and off to
end it. The encoder works for as long as it is there, so remove both before you measure the street's speed.

## The scene

`scenes/neon_street.usda` is in meters with Y up. `scenes/build_street.py` writes it, its textures and
its props from the assets `CREDITS.md` names, downloaded beside it.

- The puddles are the road's low places: there its roughness falls and its color darkens.
- What drives, flies or is carried moves as something heavy: `scenes/street_weight.py` steps it through the shot
  as a mass on springs, which the road, its brakes and the hand that holds the camera push.
- A rect or sphere light stands at each sign that lights the street.
- The hole in the road by the left curb, its cones and its barrier are USD's own shapes, such as `Cone` and `Capsule`,
  which hold their sizes and no triangles.
- The buildings are instances of bays, one window wide and one floor high, from ten walls and seven
  rooms behind the windows; the shops are rooms with goods, machines or a counter in them.
- `scenes/glass_signs.py` writes the glass signs as a glTF file: a tiled picture of the glass's thickness casts
  waves that bend what is behind them, its color's alpha cuts the holes and a second set of coordinates lights the rim.
- `scenes/street_shapes_in_blender.py` makes what is soft or crushed, the washing, awnings, plants and
  paper, with Blender's cloth and modifiers, into `scenes/shapes.npz`; `scenes/street_life.py` places it.
- `scenes/street_models_in_blender.py` gives the downloaded people one set of joints and the vehicles
  wheels that turn; `scenes/street_walks.py` fits recorded walks to those joints, so any person takes any
  walk, and `scenes/street_feet.py` holds each foot still and flat on the ground while it stands;
  `scenes/street_ride.py` holds the motorbike's way, the rider's looks around and the camera's shot.
  `scenes/street_figures.py` places them.
- `Shot` is a large-format camera: 40 mm before a 54 mm wide sensor at f/2.4. It swings
  around the motorbike, waits with it while people cross and rises after it, pulling its focus as it goes.
- `scenes/street_sounds.py` makes each track in `scenes/sounds` and places it as a `SpatialAudio` on the
  thing that makes it: the motorbike's engine follows how fast it goes, and each step falls when its foot lands.

## Run it

Open this folder as a project in Tato Studio and watch `preview`, with headphones to hear where things are. It needs a GPU, on Linux or macOS.
