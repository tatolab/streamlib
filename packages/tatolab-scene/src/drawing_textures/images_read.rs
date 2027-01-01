// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Which images the records name, so a draw of a few materials binds only the ones it reads.

use super::MOST_IMAGES;
use super::material_records::cut_away_glass;
use crate::scene_drawing::{MaterialInput, SceneDrawing, TextureRead};

/// The images each of a drawing's materials' records names, by the material's index, and those its
/// lights' records name, each once in order, of the ones the shaders read.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ImagesRead {
    pub by_material: Vec<Vec<usize>>,
    pub by_lights: Vec<usize>,
    /// Those saying what shape the surfaces are: the images of their opacity and of their heights,
    /// all that a draw casting their shadows reads.
    pub by_shapes: Vec<usize>,
}

impl ImagesRead {
    /// The materials' images, then the lights'.
    pub fn indices(&self) -> (Vec<Vec<usize>>, Vec<usize>) {
        (self.by_material.clone(), self.by_lights.clone())
    }

    pub(super) fn by(drawing: &SceneDrawing) -> Self {
        fn read<T>(input: &MaterialInput<T>) -> Option<&TextureRead> {
            match input {
                MaterialInput::Value(_) => None,
                MaterialInput::Texture(read) => Some(read),
            }
        }
        let by_material = drawing.materials.iter().map(|material| {
            let inputs = [
                read(&material.base_color),
                read(&material.opacity),
                read(&material.metallic),
                read(&material.roughness),
                read(&material.emissive),
                material.normal.as_ref(),
                material.occlusion.as_ref(),
                cut_away_glass(material).and_then(|glass| read(&glass.alpha)),
            ];
            let heights = material.heights().map(|heights| heights.texture);
            let inputs = inputs.into_iter().flatten().map(|read| read.texture);
            those_the_shaders_read(inputs.chain(heights))
        });
        let by_shapes = drawing.materials.iter().flat_map(|material| {
            let cuts = [
                read(&material.opacity),
                cut_away_glass(material).and_then(|glass| read(&glass.alpha)),
            ];
            let heights = material.heights().map(|heights| heights.texture);
            cuts.into_iter()
                .flatten()
                .map(|read| read.texture)
                .chain(heights)
        });
        Self {
            by_shapes: those_the_shaders_read(by_shapes),
            by_material: by_material.collect(),
            by_lights: those_the_shaders_read(
                drawing.lights.iter().filter_map(|light| light.texture),
            ),
        }
    }
}

fn those_the_shaders_read(images: impl Iterator<Item = usize>) -> Vec<usize> {
    let read: std::collections::BTreeSet<_> = images.filter(|&image| image < MOST_IMAGES).collect();
    read.into_iter().collect()
}
