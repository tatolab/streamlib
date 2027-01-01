// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The material a mesh is bound to, read as a Preview Surface: each input a value or a texture
//! the input is connected to, and each texture decoded to RGBA pixels, from a file or from
//! inside a `.usdz`.

use std::collections::HashMap;

use openusd::{gf, sdf, tf, usd};

use super::texture_coordinates::coordinates_feeding;
use super::{
    DEFAULT_TEXTURE_COORDINATES_PRIMVAR, DecodedTextures, DrawnMaterial, DrawnTexture,
    GltfPbrInputs, GltfTransmission, MaterialInput, MaterialShading, OpacityMode, SpecularInputs,
    TextureChannel, TextureCoordinatesRead, TextureRead, TextureWrap, UnreadableTexture,
    ancestors_and_self, number_of, triple_of,
};
use crate::scene_refusal::SceneRefusal;

/// The relationships that bind a prim, and every prim under it, to the material it is drawn
/// with, the one read first given first: the material meant for a preview, which is the one a
/// real-time renderer draws, then the one meant for every purpose.
const MATERIAL_BINDINGS: [&str; 2] = ["material:binding:preview", "material:binding"];

/// The shader id of a Preview Surface.
const PREVIEW_SURFACE_ID: &str = "UsdPreviewSurface";

/// The shader id of a texture read.
const UV_TEXTURE_ID: &str = "UsdUVTexture";

/// How many connections one after another are followed, to stop at a loop.
pub(super) const MOST_CONNECTION_HOPS: usize = 8;

/// The attribute on a Preview Surface of its input `name`, such as `inputs:diffuseColor`.
fn input_attribute(name: &str) -> String {
    format!("inputs:{name}")
}

/// A color input of a Preview Surface, and the color the surface takes where it has none.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColorInput {
    pub name: &'static str,
    pub default: [f32; 3],
}

impl ColorInput {
    /// The color the input of `shader` composes to, or its default.
    pub fn value_on(self, shader: &usd::Prim) -> [f32; 3] {
        triple_of(&shader.attribute(input_attribute(self.name))).map_or(self.default, |color| {
            color.map(|component| component as f32)
        })
    }
}

/// A number input of a Preview Surface, and the number the surface takes where it has none.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NumberInput {
    pub name: &'static str,
    pub default: f32,
}

impl NumberInput {
    /// The number the input of `shader` composes to, or its default.
    pub fn value_on(self, shader: &usd::Prim) -> f32 {
        number_of(&shader.attribute(input_attribute(self.name)))
            .map_or(self.default, |value| value as f32)
    }
}

/// A Preview Surface input a person sees and edits on a prim bound to the material.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EditableInput {
    Color(ColorInput),
    Number(NumberInput),
}

impl EditableInput {
    /// The input's name on the surface, such as `diffuseColor`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Color(ColorInput { name, .. }) | Self::Number(NumberInput { name, .. }) => name,
        }
    }

    /// The input's attribute on the surface, such as `inputs:diffuseColor`.
    pub fn attribute(self) -> String {
        input_attribute(self.name())
    }

    /// How many numbers the input's value is.
    pub fn arity(self) -> usize {
        match self {
            Self::Color(_) => 3,
            Self::Number(_) => 1,
        }
    }

    /// What the input's value is, in words.
    pub fn shape(self) -> &'static str {
        match self {
            Self::Color(_) => "three numbers",
            Self::Number(_) => "one number",
        }
    }
}

pub const DIFFUSE_COLOR: ColorInput = ColorInput {
    name: "diffuseColor",
    default: [0.18; 3],
};
pub const ROUGHNESS: NumberInput = NumberInput {
    name: "roughness",
    default: 0.5,
};
pub const METALLIC: NumberInput = NumberInput {
    name: "metallic",
    default: 0.0,
};
pub const OPACITY: NumberInput = NumberInput {
    name: "opacity",
    default: 1.0,
};
pub const EMISSIVE_COLOR: ColorInput = ColorInput {
    name: "emissiveColor",
    default: [0.0; 3],
};
pub const SPECULAR_COLOR: ColorInput = ColorInput {
    name: "specularColor",
    default: [0.0; 3],
};
pub const CLEARCOAT: NumberInput = NumberInput {
    name: "clearcoat",
    default: 0.0,
};
pub const CLEARCOAT_ROUGHNESS: NumberInput = NumberInput {
    name: "clearcoatRoughness",
    default: 0.01,
};
pub const IOR: NumberInput = NumberInput {
    name: "ior",
    default: 1.5,
};

/// A Preview Surface's tangent-space normal input, read only from a texture.
pub const NORMAL: ColorInput = ColorInput {
    name: "normal",
    default: [0.0, 0.0, 1.0],
};

/// A Preview Surface's ambient occlusion input, read only from a texture.
pub const OCCLUSION: NumberInput = NumberInput {
    name: "occlusion",
    default: 1.0,
};

/// How opaque a glTF surface that also transmits light is: its base color's alpha, which its
/// opacity holds otherwise.
pub const GLTF_ALPHA: NumberInput = NumberInput {
    name: "alpha",
    default: 1.0,
};

/// The alpha below which a glTF surface that also transmits light is cut away, or 0 to blend it.
pub const GLTF_ALPHA_CUTOFF: NumberInput = NumberInput {
    name: "alphaCutoff",
    default: 0.0,
};

/// How strongly a glTF dielectric reflects, of `KHR_materials_specular`.
pub const GLTF_SPECULAR: NumberInput = NumberInput {
    name: "specularFactor",
    default: 1.0,
};

/// The color a glTF dielectric reflects seen head on, of `KHR_materials_specular`.
pub const GLTF_SPECULAR_COLOR: ColorInput = ColorInput {
    name: "specularColorFactor",
    default: [1.0; 3],
};

/// The color of the sheen over a glTF cloth, of `KHR_materials_sheen`, black where it has none.
pub const GLTF_SHEEN_COLOR: ColorInput = ColorInput {
    name: "sheenColor",
    default: [0.0; 3],
};

/// How rough the sheen over a glTF cloth is, of `KHR_materials_sheen`.
pub const GLTF_SHEEN_ROUGHNESS: NumberInput = NumberInput {
    name: "sheenRoughness",
    default: 0.0,
};

/// The tangent-space normal of a glTF clearcoat, read only from a texture.
pub const GLTF_CLEARCOAT_NORMAL: ColorInput = ColorInput {
    name: "clearcoatNormal",
    default: [0.0, 0.0, 1.0],
};

/// How thick the volume a glTF surface that transmits light bounds is, of `KHR_materials_volume`,
/// or 0 for a thin sheet. Authored on every surface that transmits light, and on no other.
pub const GLTF_THICKNESS: NumberInput = NumberInput {
    name: "thickness",
    default: 0.0,
};

/// The attribute the layer a glTF file is read into marks each of its materials with, naming
/// where the material was translated from.
pub const TRANSLATED_FROM: &str = "tatolab:translatedFrom";

/// What `TRANSLATED_FROM` names for a material translated from a glTF file.
pub const TRANSLATED_FROM_GLTF: &str = "gltf";

/// The Preview Surface inputs a person sees and edits on a prim bound to the material.
pub const EDITABLE_INPUTS: [EditableInput; 5] = [
    EditableInput::Color(DIFFUSE_COLOR),
    EditableInput::Number(ROUGHNESS),
    EditableInput::Number(METALLIC),
    EditableInput::Number(OPACITY),
    EditableInput::Color(EMISSIVE_COLOR),
];

/// The path of the material the prim at `path` is drawn with, its own binding or its nearest
/// ancestor's, or the outermost ancestor's that says it is stronger than those below it. A
/// binding meant for a preview is read before one meant for every purpose, even where it is an
/// ancestor's, as OpenUSD resolves them.
pub fn bound_material_path(
    stage: &usd::Stage,
    path: &sdf::Path,
) -> Result<Option<String>, SceneRefusal> {
    for binding in MATERIAL_BINDINGS {
        let mut bound = None;
        for at in ancestors_and_self(path) {
            let prim = stage.prim(at).map_err(SceneRefusal::stage)?;
            let relationship = prim.relationship(binding);
            if let Ok(targets) = relationship.targets()
                && let Some(target) = targets.first()
                && (bound.is_none() || is_stronger_than_descendants(&relationship))
            {
                bound = Some(target.to_string());
            }
        }
        if bound.is_some() {
            return Ok(bound);
        }
    }
    Ok(None)
}

/// Whether the material binding `relationship` holds over the bindings of prims below its own.
fn is_stronger_than_descendants(relationship: &usd::Relationship) -> bool {
    relationship
        .metadata::<tf::Token>("bindMaterialAs")
        .ok()
        .flatten()
        .is_some_and(|strength| strength.as_str() == "strongerThanDescendants")
}

/// The prim the first connection of `attribute` comes from, and the output it names.
pub(super) fn connection_source(attribute: &usd::Attribute) -> Option<(sdf::Path, String)> {
    let source = attribute.connections().ok()?.into_iter().next()?;
    // A property path ends `.<property>`, such as `.outputs:rgb`.
    let output = source
        .as_str()
        .rsplit_once('.')
        .map_or("", |(_, property)| property)
        .to_owned();
    Some((source.prim_path(), output))
}

/// The shader id of the shader prim at `path`.
pub(super) fn shader_id(stage: &usd::Stage, path: &sdf::Path) -> Option<String> {
    let prim = stage.prim(path.clone()).ok()?;
    let id: tf::Token = prim.attribute("info:id").get().ok().flatten()?;
    Some(id.as_str().to_owned())
}

/// A texture read of a file, and the output of it that feeds an input.
struct FeedingTexture {
    prim: usd::Prim,
    output: String,
    file: sdf::AssetPath,
}

/// The texture read that feeds `attribute`, or `None` where it is not connected to a texture
/// read naming a file, which the input then draws with its own value.
fn feeding_texture(
    stage: &usd::Stage,
    attribute: &usd::Attribute,
) -> Result<Option<FeedingTexture>, SceneRefusal> {
    let Some((source, output)) = connection_source(attribute) else {
        return Ok(None);
    };
    if shader_id(stage, &source).as_deref() != Some(UV_TEXTURE_ID) {
        return Ok(None);
    }
    let prim = stage.prim(source).map_err(SceneRefusal::stage)?;
    let file: Option<sdf::AssetPath> = prim
        .attribute("inputs:file")
        .get()
        .map_err(SceneRefusal::stage)?;
    Ok(file
        .filter(|file| !file.asset_path().is_empty())
        .map(|file| FeedingTexture { prim, output, file }))
}

/// The material prim at `material_path`, or `None` for a path that is none.
fn material_prim(
    stage: &usd::Stage,
    material_path: &str,
) -> Result<Option<usd::Prim>, SceneRefusal> {
    let Ok(path) = sdf::Path::new(material_path) else {
        return Ok(None);
    };
    Ok(Some(stage.prim(path).map_err(SceneRefusal::stage)?))
}

/// The Preview Surface shader the material at `material_path` draws with, or `None` for a
/// material without one.
fn preview_surface(
    stage: &usd::Stage,
    material_path: &str,
) -> Result<Option<usd::Prim>, SceneRefusal> {
    match material_prim(stage, material_path)? {
        Some(material) => preview_surface_of(stage, &material),
        None => Ok(None),
    }
}

/// The Preview Surface shader `material` draws with, or `None` for a material without one.
fn preview_surface_of(
    stage: &usd::Stage,
    material: &usd::Prim,
) -> Result<Option<usd::Prim>, SceneRefusal> {
    let Some((surface, _)) = connection_source(&material.attribute("outputs:surface")) else {
        return Ok(None);
    };
    if shader_id(stage, &surface).as_deref() != Some(PREVIEW_SURFACE_ID) {
        return Ok(None);
    }
    Ok(Some(stage.prim(surface).map_err(SceneRefusal::stage)?))
}

/// The input of a Preview Surface that gives its heights.
const DISPLACEMENT: &str = "displacement";

/// The Preview Surface shader of the material the prim at `path` is bound to, or `None` for a
/// prim bound to none, or to a material without one.
pub fn bound_preview_surface(
    stage: &usd::Stage,
    path: &sdf::Path,
) -> Result<Option<usd::Prim>, SceneRefusal> {
    match bound_material_path(stage, path)? {
        Some(material_path) => preview_surface(stage, &material_path),
        None => Ok(None),
    }
}

/// The file of the texture read that feeds `input` of `shader`, as the layer names it, or
/// `None` where none feeds it.
pub fn texture_feeding(
    stage: &usd::Stage,
    shader: &usd::Prim,
    input: EditableInput,
) -> Result<Option<String>, SceneRefusal> {
    Ok(
        feeding_texture(stage, &shader.attribute(input.attribute()))?
            .map(|texture| texture.file.asset_path().to_owned()),
    )
}

/// The Preview Surface the material at `material_path` draws with, or `None` for a material
/// without one, which a mesh is drawn in its display color for.
pub fn drawn_material(
    stage: &usd::Stage,
    material_path: &str,
    textures: &mut Vec<DrawnTexture>,
    textures_by_path: &mut HashMap<String, usize>,
    decoded: &mut DecodedTextures,
    unreadable_textures: &mut Vec<UnreadableTexture>,
) -> Result<Option<DrawnMaterial>, SceneRefusal> {
    let materialx = super::materialx_source::drawn_materialx(
        stage,
        material_path,
        textures,
        textures_by_path,
        decoded,
        unreadable_textures,
    )?;
    let material = material_prim(stage, material_path)?;
    let shader = match &material {
        Some(material) => preview_surface_of(stage, material)?,
        None => None,
    };
    let Some(shader) = shader else {
        // A material MaterialX alone draws is drawn, where its document's shader cannot be
        // made, as a Preview Surface of its defaults.
        return Ok(materialx.map(|materialx| {
            let defaults = DrawnMaterial::of_preview_surface_defaults(material_path);
            DrawnMaterial {
                roughness: materialx
                    .reflected_roughness
                    .clone()
                    .unwrap_or(defaults.roughness.clone()),
                shading: MaterialShading::MaterialXDocument(Box::new(materialx)),
                ..defaults
            }
        }));
    };
    // The document draws the material, so its roughness is the one the reflections go by.
    let roughness_of_the_document = materialx
        .as_ref()
        .and_then(|materialx| materialx.reflected_roughness.clone());
    let mut reader = InputReader {
        stage,
        shader: &shader,
        textures,
        textures_by_path,
        decoded,
        unreadable_textures,
        texture_coordinates_primvars: Vec::new(),
    };
    if materialx.is_none() {
        // The height map moves the mesh's corners, and the tangents run along the normal map's
        // coordinates, so theirs are the first.
        reader.take_the_coordinates_of_the_first_fed(&[DISPLACEMENT, NORMAL.name])?;
    }
    let base_color = reader.color(DIFFUSE_COLOR)?;
    let shading = match materialx {
        Some(materialx) => MaterialShading::MaterialXDocument(Box::new(materialx)),
        None if material.as_ref().is_some_and(translated_from_gltf) => {
            MaterialShading::GltfPbrInMaterialX(Box::new(reader.gltf_pbr()?))
        }
        None => MaterialShading::PreviewSurfaceInMaterialX,
    };
    let specular = SpecularInputs {
        use_specular_workflow: reader.uses_specular_workflow(),
        specular_color: reader.color(SPECULAR_COLOR)?,
        clearcoat: reader.number(CLEARCOAT)?,
        clearcoat_roughness: reader.number(CLEARCOAT_ROUGHNESS)?,
        ior: reader.number(IOR)?,
    };
    let opacity = reader.opacity()?;
    let opacity_mode = reader.opacity_mode(&opacity);
    Ok(Some(DrawnMaterial {
        path: material_path.to_owned(),
        base_color,
        opacity,
        opacity_threshold: reader
            .value_number("inputs:opacityThreshold")
            .unwrap_or(0.0),
        opacity_mode,
        metallic: reader.number(METALLIC)?,
        roughness: {
            // Read either way: its texture may be the one that names the coordinates to read at.
            let roughness = reader.number(ROUGHNESS)?;
            roughness_of_the_document.unwrap_or(roughness)
        },
        emissive: reader.color(EMISSIVE_COLOR)?,
        normal: reader.texture_read(&input_attribute(NORMAL.name), false)?,
        occlusion: reader.texture_read(&input_attribute(OCCLUSION.name), false)?,
        displacement: reader.heights()?,
        second_texture_coordinates_primvar: reader.second_coordinates_primvar(),
        texture_coordinates_primvar: reader.coordinates_primvar(),
        specular,
        shading,
    }))
}

/// Whether `material` is one the layer a glTF file is read into writes.
fn translated_from_gltf(material: &usd::Prim) -> bool {
    material
        .attribute(TRANSLATED_FROM)
        .get::<tf::Token>()
        .ok()
        .flatten()
        .is_some_and(|from| from.as_str() == TRANSLATED_FROM_GLTF)
}

impl DrawnMaterial {
    /// A Preview Surface of every input's fallback, as its specification gives them.
    fn of_preview_surface_defaults(material_path: &str) -> Self {
        Self {
            path: material_path.to_owned(),
            base_color: MaterialInput::Value(DIFFUSE_COLOR.default),
            opacity: MaterialInput::Value(OPACITY.default),
            opacity_threshold: 0.0,
            opacity_mode: OpacityMode::default(),
            metallic: MaterialInput::Value(METALLIC.default),
            roughness: MaterialInput::Value(ROUGHNESS.default),
            emissive: MaterialInput::Value(EMISSIVE_COLOR.default),
            normal: None,
            occlusion: None,
            displacement: None,
            texture_coordinates_primvar: DEFAULT_TEXTURE_COORDINATES_PRIMVAR.to_owned(),
            second_texture_coordinates_primvar: None,
            specular: SpecularInputs::default(),
            shading: MaterialShading::PreviewSurfaceInMaterialX,
        }
    }

    /// What a mesh bound to no material draws as: a Preview Surface of every input's fallback,
    /// white, which the mesh's display color colors.
    pub fn of_a_mesh_bound_to_none() -> Self {
        Self {
            base_color: MaterialInput::Value([1.0; 3]),
            ..Self::of_preview_surface_defaults("")
        }
    }
}

impl Default for SpecularInputs {
    /// Each input's fallback, as the Preview Surface's specification gives it.
    fn default() -> Self {
        Self {
            use_specular_workflow: false,
            specular_color: MaterialInput::Value(SPECULAR_COLOR.default),
            clearcoat: MaterialInput::Value(CLEARCOAT.default),
            clearcoat_roughness: MaterialInput::Value(CLEARCOAT_ROUGHNESS.default),
            ior: MaterialInput::Value(IOR.default),
        }
    }
}

/// The most sets of texture coordinates one material reads.
const MOST_COORDINATE_SETS: usize = 2;

/// Reads one Preview Surface's inputs, decoding each texture once across the stage.
struct InputReader<'reading> {
    stage: &'reading usd::Stage,
    shader: &'reading usd::Prim,
    textures: &'reading mut Vec<DrawnTexture>,
    textures_by_path: &'reading mut HashMap<String, usize>,
    decoded: &'reading mut DecodedTextures,
    unreadable_textures: &'reading mut Vec<UnreadableTexture>,
    /// The primvars the textures read so far take their coordinates from, `MOST_COORDINATE_SETS` at
    /// most.
    texture_coordinates_primvars: Vec<String>,
}

impl InputReader<'_> {
    fn value_number(&self, input: &str) -> Option<f32> {
        number_of(&self.shader.attribute(input)).map(|value| value as f32)
    }

    /// What a glTF file's own material holds past its Preview Surface.
    fn gltf_pbr(&mut self) -> Result<GltfPbrInputs, SceneRefusal> {
        let thickness = self.shader.attribute(input_attribute(GLTF_THICKNESS.name));
        let transmits = number_of(&thickness).is_some() || connection_source(&thickness).is_some();
        let transmitting = if transmits {
            Some(GltfTransmission {
                alpha: self.number(GLTF_ALPHA)?,
                alpha_cutoff: GLTF_ALPHA_CUTOFF.value_on(self.shader),
                thickness: self.number(GLTF_THICKNESS)?,
            })
        } else {
            None
        };
        Ok(GltfPbrInputs {
            transmitting,
            specular: self.number(GLTF_SPECULAR)?,
            specular_color: self.color(GLTF_SPECULAR_COLOR)?,
            sheen_color: self.color(GLTF_SHEEN_COLOR)?,
            sheen_roughness: self.number(GLTF_SHEEN_ROUGHNESS)?,
            clearcoat_normal: self
                .texture_read(&input_attribute(GLTF_CLEARCOAT_NORMAL.name), false)?,
        })
    }

    /// Have the textures read first at the coordinates of the first of `inputs` a texture feeds.
    fn take_the_coordinates_of_the_first_fed(
        &mut self,
        inputs: &[&str],
    ) -> Result<(), SceneRefusal> {
        for input in inputs {
            let attribute = self.shader.attribute(input_attribute(input));
            if let Some(texture) = feeding_texture(self.stage, &attribute)?
                && let (Some(primvar), _) = coordinates_feeding(self.stage, &texture.prim)
            {
                self.texture_coordinates_primvars.push(primvar);
                break;
            }
        }
        Ok(())
    }

    /// The primvar the textures take their coordinates from.
    fn coordinates_primvar(&self) -> String {
        self.texture_coordinates_primvars
            .first()
            .map_or(DEFAULT_TEXTURE_COORDINATES_PRIMVAR, String::as_str)
            .to_owned()
    }

    /// The primvar those of the textures that read another take theirs from.
    fn second_coordinates_primvar(&self) -> Option<String> {
        self.texture_coordinates_primvars.get(1).cloned()
    }

    /// Where the texture read `texture_prim` is read, or `None` where the material's other
    /// textures read as many other sets of coordinates as one may. A read naming none takes the
    /// first set's.
    fn coordinates_read(&mut self, texture_prim: &usd::Prim) -> Option<TextureCoordinatesRead> {
        let (primvar, placement) = coordinates_feeding(self.stage, texture_prim);
        let primvars = &mut self.texture_coordinates_primvars;
        let set = match primvar {
            None => 0,
            Some(name) => match primvars.iter().position(|held| *held == name) {
                Some(set) => set,
                None if primvars.len() < MOST_COORDINATE_SETS => {
                    primvars.push(name);
                    primvars.len() - 1
                }
                None => return None,
            },
        };
        Some(TextureCoordinatesRead {
            of_the_second_set: set > 0,
            placement,
        })
    }

    /// The surface's height map, whose coordinates may be scaled and moved and not turned.
    fn heights(&mut self) -> Result<Option<TextureRead>, SceneRefusal> {
        let read = self.texture_read(&input_attribute(DISPLACEMENT), false)?;
        Ok(read.filter(|read| {
            let turned = read
                .coordinates
                .placement
                .is_some_and(|placement| placement.across[1] != 0.0 || placement.up[0] != 0.0);
            if turned {
                note_unreadable(
                    self.unreadable_textures,
                    &self.textures[read.texture].path,
                    "a height map's coordinates may be scaled and moved, and its are turned"
                        .to_owned(),
                );
            }
            !turned
        }))
    }

    /// Whether the surface's `inputs:useSpecularWorkflow`, an integer, is authored other than 0.
    fn uses_specular_workflow(&self) -> bool {
        let attribute = self.shader.attribute("inputs:useSpecularWorkflow");
        match attribute.get::<i32>() {
            Ok(Some(workflow)) => workflow != 0,
            _ => number_of(&attribute).is_some_and(|workflow| workflow != 0.0),
        }
    }

    /// What the surface's `opacity` fades: `presence` fades all of its light, and anything else
    /// is the fallback, `transparent`. Where the material names neither, an opacity read from an
    /// image is taken as the shape of what it is a picture of, such as a leaf on its card, which
    /// reflects nothing where it is not.
    fn opacity_mode(&self, opacity: &MaterialInput<f32>) -> OpacityMode {
        let mode: Option<tf::Token> = self
            .shader
            .attribute("inputs:opacityMode")
            .get()
            .ok()
            .flatten();
        match mode.as_ref().map(tf::Token::as_str) {
            Some("presence") => OpacityMode::Presence,
            None if matches!(opacity, MaterialInput::Texture(_)) => OpacityMode::Presence,
            _ => OpacityMode::Transparent,
        }
    }

    /// A color input, whose texture is read as sRGB unless it says its colors are raw.
    fn color(&mut self, input: ColorInput) -> Result<MaterialInput<[f32; 3]>, SceneRefusal> {
        if let Some(read) = self.texture_read(&input_attribute(input.name), true)? {
            return Ok(MaterialInput::Texture(read));
        }
        Ok(MaterialInput::Value(input.value_on(self.shader)))
    }

    fn number(&mut self, input: NumberInput) -> Result<MaterialInput<f32>, SceneRefusal> {
        if let Some(read) = self.texture_read(&input_attribute(input.name), false)? {
            return Ok(MaterialInput::Texture(read));
        }
        Ok(MaterialInput::Value(input.value_on(self.shader)))
    }

    /// The surface's opacity. One read from the alpha of an image whose every texel is opaque is
    /// 1, so a surface whose color image merely carries an alpha channel is drawn as the solid
    /// surface it is. One the texture's scale and bias leave partly transparent stays a texture's.
    fn opacity(&mut self) -> Result<MaterialInput<f32>, SceneRefusal> {
        let opacity = self.number(OPACITY)?;
        Ok(match &opacity {
            MaterialInput::Texture(read) if self.reads_as_opaque_everywhere(read) => {
                MaterialInput::Value(1.0)
            }
            _ => opacity,
        })
    }

    /// Whether `read` comes to an opacity of 1 wherever on the surface it falls. Past the edges of
    /// a texture that reads as black there, its alpha is 0.
    fn reads_as_opaque_everywhere(&self, read: &TextureRead) -> bool {
        read.channel == TextureChannel::A
            && !read.wrap.contains(&TextureWrap::Black)
            && read.scale[3] + read.bias[3] >= 1.0
            && self.textures[read.texture].is_opaque
    }

    /// The texture read `input` is connected to, or `None` for an input with a value or a
    /// texture that cannot be read. The texture is read as sRGB where `srgb_by_default` holds,
    /// unless it names its color space.
    fn texture_read(
        &mut self,
        input: &str,
        srgb_by_default: bool,
    ) -> Result<Option<TextureRead>, SceneRefusal> {
        let Some(FeedingTexture {
            prim: texture_prim,
            output,
            file,
        }) = feeding_texture(self.stage, &self.shader.attribute(input))?
        else {
            return Ok(None);
        };
        let resolved = resolved_asset_path(&file);
        let Some(texture) = texture_index(
            &resolved,
            self.textures,
            self.textures_by_path,
            self.decoded,
            self.unreadable_textures,
        ) else {
            return Ok(None);
        };
        let Some(coordinates) = self.coordinates_read(&texture_prim) else {
            note_unreadable(
                self.unreadable_textures,
                &resolved,
                format!(
                    "its material reads more than {MOST_COORDINATE_SETS} sets of texture coordinates"
                ),
            );
            return Ok(None);
        };
        let float4 = |name: &str, default: [f32; 4]| {
            texture_prim
                .attribute(name)
                .get::<gf::Vec4f>()
                .ok()
                .flatten()
                .map_or(default, |value| [value.x, value.y, value.z, value.w])
        };
        let token =
            |name: &str| -> Option<tf::Token> { texture_prim.attribute(name).get().ok().flatten() };
        let srgb = match token("inputs:sourceColorSpace")
            .as_ref()
            .map(tf::Token::as_str)
        {
            Some("sRGB") => true,
            Some("raw") => false,
            // `auto`, the fallback, goes by the file: a float image is linear.
            _ => srgb_by_default && !self.textures[texture].texels.is_float(),
        };
        let wrap = |name: &str| match token(name).as_ref().map(tf::Token::as_str) {
            Some("clamp") => TextureWrap::Clamp,
            Some("mirror") => TextureWrap::Mirror,
            Some("repeat") => TextureWrap::Repeat,
            // `useMetadata`, the fallback: the images read here carry no wrap metadata, so the
            // Preview Surface's rule for that case, black, holds.
            _ => TextureWrap::Black,
        };
        let channel = match output.trim_start_matches("outputs:") {
            "r" => TextureChannel::R,
            "g" => TextureChannel::G,
            "b" => TextureChannel::B,
            "a" => TextureChannel::A,
            _ => TextureChannel::Rgb,
        };
        Ok(Some(TextureRead {
            texture,
            channel,
            scale: float4("inputs:scale", [1.0; 4]),
            bias: float4("inputs:bias", [0.0; 4]),
            srgb,
            wrap: [wrap("inputs:wrapS"), wrap("inputs:wrapT")],
            coordinates,
        }))
    }
}

/// The index in `textures` of the texture at `resolved`, decoding it the first time the stage
/// reads it, or `None` for one that cannot be read or decoded, which is recorded in
/// `unreadable_textures` with why.
pub fn texture_index(
    resolved: &str,
    textures: &mut Vec<DrawnTexture>,
    textures_by_path: &mut HashMap<String, usize>,
    decoded: &mut DecodedTextures,
    unreadable_textures: &mut Vec<UnreadableTexture>,
) -> Option<usize> {
    if let Some(&index) = textures_by_path.get(resolved) {
        return Some(index);
    }
    let decoded = decoded
        .by_path
        .entry(resolved.to_owned())
        .or_insert_with(|| super::decoded_textures::decoded_texture(resolved));
    let texture = match decoded {
        Ok(texture) => texture.clone(),
        Err(reason) => {
            note_unreadable(unreadable_textures, resolved, reason.clone());
            return None;
        }
    };
    textures.push(texture);
    let index = textures.len() - 1;
    textures_by_path.insert(resolved.to_owned(), index);
    Some(index)
}

/// The attribute holding the value of `input`: the one its connections lead to, such as an
/// interface input of its material, or `input` itself where it has none.
pub(super) fn holding_the_value_of(
    stage: &usd::Stage,
    mut input: usd::Attribute,
) -> Option<usd::Attribute> {
    for _ in 0..MOST_CONNECTION_HOPS {
        let Some((source, property)) = connection_source(&input) else {
            break;
        };
        input = stage.prim(source).ok()?.attribute(property.as_str());
    }
    Some(input)
}

/// The name of the primvar the primvar reader at `reader` reads, whose `inputs:varname` may itself
/// be connected to an input of its material, such as `inputs:frame:stPrimvarName`.
pub(super) fn primvar_named_by(stage: &usd::Stage, reader: sdf::Path) -> Option<String> {
    let varname =
        holding_the_value_of(stage, stage.prim(reader).ok()?.attribute("inputs:varname"))?;
    let name = varname.get::<String>().ok().flatten().or_else(|| {
        varname
            .get::<tf::Token>()
            .ok()
            .flatten()
            .map(|token| token.as_str().to_owned())
    })?;
    (!name.is_empty()).then_some(name)
}

/// The file `file` names: the path the stage resolved it to, or as written where it resolved none.
pub(crate) fn resolved_asset_path(file: &sdf::AssetPath) -> String {
    file.resolved_path()
        .filter(|resolved| !resolved.is_empty())
        .unwrap_or_else(|| file.asset_path())
        .to_owned()
}

/// Record that the texture at `path` cannot be read, and why, once however many times it is met.
pub(super) fn note_unreadable(
    unreadable_textures: &mut Vec<UnreadableTexture>,
    path: &str,
    reason: String,
) {
    if !unreadable_textures
        .iter()
        .any(|unreadable| unreadable.path == path)
    {
        unreadable_textures.push(UnreadableTexture {
            path: path.to_owned(),
            reason,
        });
    }
}
