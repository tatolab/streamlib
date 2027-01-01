# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Where each texture a Scene Render color pass reads past its images is bound."""

from __future__ import annotations

from .scene_render_card_slots import CARD_IMAGE_SLOTS

#: The binding of the deformations texture: after the records, the images and every image slot's.
DEFORMATIONS_BINDING = 2 + 3 * CARD_IMAGE_SLOTS
#: The binding of the face points the vertex stage lays each live face's grid over.
FACE_POINTS_BINDING = DEFORMATIONS_BINDING + 1
#: The bindings of the cubes and table the surfaces light a dome light's image with.
ENVIRONMENT_FIRST_BINDING = FACE_POINTS_BINDING + 1
#: The bindings of the shadow views and the shadow atlas, after the environment's three.
SHADOW_VIEWS_BINDING_NUMBER = ENVIRONMENT_FIRST_BINDING + 3
SHADOW_ATLAS_BINDING_NUMBER = SHADOW_VIEWS_BINDING_NUMBER + 1
#: The binding of the ambient occlusion the surfaces dim the dome's light by.
AMBIENT_OCCLUSION_BINDING_NUMBER = SHADOW_ATLAS_BINDING_NUMBER + 1
#: The binding of the table the surfaces light a rect or disk light's face with.
AREA_LIGHT_TABLE_BINDING_NUMBER = AMBIENT_OCCLUSION_BINDING_NUMBER + 1
#: The binding of the atlas of the shadows camera cards cast, drawn again each frame.
CARD_SHADOW_ATLAS_BINDING_NUMBER = AREA_LIGHT_TABLE_BINDING_NUMBER + 1
#: The binding of the images again, read through a sampler that clamps at their edges.
CLAMPED_IMAGES_BINDING_NUMBER = CARD_SHADOW_ATLAS_BINDING_NUMBER + 1
#: The bindings of the scene's reflections the surfaces read in place of the dome's and the
#: nearness they were traced for, past the one a MaterialX pass binds its own values at.
SCENE_REFLECTIONS_BINDING_NUMBER = CLAMPED_IMAGES_BINDING_NUMBER + 2
SCENE_REFLECTIONS_NEARNESS_BINDING_NUMBER = SCENE_REFLECTIONS_BINDING_NUMBER + 1
#: The first of the two bindings of the dome's suns' light, past the three of clear glass.
SUNS_SPECULAR_BINDING_NUMBER = SCENE_REFLECTIONS_NEARNESS_BINDING_NUMBER + 4
#: The bindings of the light the scene's surfaces bounce onto each other and the nearness it was
#: found for, ahead of the two of the far sides of clear glass.
BOUNCED_LIGHT_BINDING_NUMBER = SCENE_REFLECTIONS_NEARNESS_BINDING_NUMBER + 6
#: The binding of the glowing objects' light the surfaces reflect, past the lights at hand.
GLOW_SHINE_BINDING_NUMBER = BOUNCED_LIGHT_BINDING_NUMBER + 5
#: The first of the two bindings of how much of the rect and disk lights' light, scattered and then
#: mirrored, the rays traced to them find to arrive.
TRACED_SHADOWS_BINDING_NUMBER = GLOW_SHINE_BINDING_NUMBER + 1
#: The binding of which rect and disk lights matter to each tile of the picture, past those two.
LIGHTS_BY_TILE_BINDING_NUMBER = TRACED_SHADOWS_BINDING_NUMBER + 2
