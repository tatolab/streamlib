// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A `Mesh` prim, or one of USD's own shapes, as triangles: each polygon fanned from its first corner, every corner given its
//! position, its normal and its texture coordinates, however the mesh interpolates them.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::hash::Hash;
use std::sync::Arc;

use openusd::{gf, sdf, tf, usd};

use super::built_in_shapes::BuiltInShape;
use super::mesh_parts::MeshParts;
use super::{
    BoundGeometry, CornersReadFor, DrawnMesh, MeshTriangles, ancestors_and_self, array_of,
    authored_tangents, blend_shapes, bool_of, generated_tangents, meshes_in_instances, skinning,
    world_transform,
};
use crate::scene_refusal::SceneRefusal;

/// How a primvar's values are spread over a mesh: one for the whole mesh, one per face, one per
/// point, or one per corner of each face.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Interpolation {
    Constant,
    Uniform,
    Vertex,
    FaceVarying,
}

impl Interpolation {
    fn of(attribute: &usd::Attribute, default: Self) -> Result<Self, SceneRefusal> {
        let token: Option<tf::Token> = attribute
            .metadata("interpolation")
            .map_err(SceneRefusal::stage)?;
        Ok(match token.as_ref().map(tf::Token::as_str) {
            Some("constant") => Self::Constant,
            Some("uniform") => Self::Uniform,
            Some("vertex") | Some("varying") => Self::Vertex,
            Some("faceVarying") => Self::FaceVarying,
            _ => default,
        })
    }

    /// Which of `values` the corner `corner` of face `face`, at point `point`, takes.
    fn index(self, face: usize, point: usize, corner: usize) -> usize {
        match self {
            Self::Constant => 0,
            Self::Uniform => face,
            Self::Vertex => point,
            Self::FaceVarying => corner,
        }
    }
}

/// A primvar's values, its interpolation and the indices that pick among them, if it has any.
struct Primvar<T> {
    values: Vec<T>,
    indices: Option<Vec<i32>>,
    interpolation: Interpolation,
}

impl<T: Copy> Primvar<T> {
    fn at(&self, face: usize, point: usize, corner: usize) -> Option<T> {
        let mut index = self.interpolation.index(face, point, corner);
        if let Some(indices) = &self.indices {
            index = usize::try_from(*indices.get(index)?).ok()?;
        }
        self.values.get(index).copied()
    }
}

fn primvar<T>(
    prim: &usd::Prim,
    name: &str,
    default: Interpolation,
) -> Result<Option<Primvar<T>>, SceneRefusal>
where
    Vec<T>: openusd::vt::FromValue,
    <Vec<T> as TryFrom<openusd::vt::Value>>::Error: Into<openusd::Error>,
{
    let attribute = prim.attribute(name);
    let Some(values) = attribute.get::<Vec<T>>().ok().flatten() else {
        return Ok(None);
    };
    if values.is_empty() {
        return Ok(None);
    }
    let indices: Option<Vec<i32>> = prim
        .attribute(format!("{name}:indices").as_str())
        .get()
        .ok()
        .flatten()
        .filter(|indices: &Vec<i32>| !indices.is_empty());
    Ok(Some(Primvar {
        values,
        indices,
        interpolation: Interpolation::of(&attribute, default)?,
    }))
}

/// The attribute that hides a prim and every prim under it.
pub(crate) const VISIBILITY: &str = "visibility";

/// What it says of a prim it hides.
pub(crate) const INVISIBLE: &str = "invisible";

/// Whether the prim at `path`, or any of its ancestors, is made invisible.
pub fn is_invisible(stage: &usd::Stage, path: &sdf::Path) -> Result<bool, SceneRefusal> {
    for at in ancestors_and_self(path) {
        let prim = stage.prim(at).map_err(SceneRefusal::stage)?;
        let visibility: Option<tf::Token> = prim.attribute(VISIBILITY).get().ok().flatten();
        if visibility.as_ref().map(tf::Token::as_str) == Some(INVISIBLE) {
            return Ok(true);
        }
        let purpose: Option<tf::Token> = prim.attribute("purpose").get().ok().flatten();
        if matches!(
            purpose.as_ref().map(tf::Token::as_str),
            Some("guide") | Some("proxy")
        ) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The triangles of the part `part` of the mesh `prim`, whose parts are `parts`, with what its
/// corners take from its material as `read_for` says, or `None` for one with no faces. Its
/// triangles and its blend shapes' and skin's geometry are taken from `bound`, read into it where
/// it holds none for the mesh, or for one its instances share, so a drawing of the same geometry
/// only places, weighs and poses them.
pub fn drawn_mesh(
    stage: &usd::Stage,
    prim: &usd::Prim,
    parts: &MeshParts,
    part: usize,
    read_for: CornersReadFor,
    bound: &mut BoundGeometry,
) -> Result<Option<DrawnMesh>, SceneRefusal> {
    let path = prim.path().to_string();
    let key = (meshes_in_instances::shared_path(prim)?, read_for);
    if key.1.turns_with_the_normal_map() {
        bound.read_under_placed_normal_maps.insert(key.clone());
    }
    let read_for = key.1.clone();
    let triangles = held_or_read(&mut bound.triangles, key, || {
        mesh_triangles(prim, parts, &read_for)
    })?;
    let Some(triangles) = triangles.get(part).cloned().flatten() else {
        return Ok(None);
    };
    let mut mesh = DrawnMesh {
        world: world_transform(stage, prim.path())?,
        positions: triangles.positions,
        normals: triangles.normals,
        texture_coordinates: triangles.texture_coordinates,
        second_texture_coordinates: triangles.second_texture_coordinates,
        tangents: triangles.tangents,
        material: None,
        display_color: triangles.display_color,
        double_sided: triangles.double_sided,
        corner_points: triangles.corner_points,
        blend_shapes: None,
        skin: None,
        path,
        part,
    };
    let (blend_shapes, skin) = held_or_read(&mut bound.meshes, mesh.path.clone(), || {
        Ok((
            blend_shapes::bound_blend_shapes(stage, prim, triangles.point_count)?,
            skinning::bound_skin(prim, triangles.point_count)?,
        ))
    })?
    .clone();
    if let Some(mut shapes) = blend_shapes {
        blend_shapes::weigh_blend_shapes(stage, prim, &mut shapes)?;
        mesh.blend_shapes = Some(shapes);
    }
    if let Some(mut skin) = skin {
        mesh.world = skinning::pose_skin(stage, prim, &mut skin)?;
        mesh.skin = Some(skin);
    }
    Ok(Some(mesh))
}

/// What `held` holds under `key`, or what `read` reads, held under it from then on.
fn held_or_read<K: Eq + Hash, V>(
    held: &mut HashMap<K, V>,
    key: K,
    read: impl FnOnce() -> Result<V, SceneRefusal>,
) -> Result<&V, SceneRefusal> {
    Ok(match held.entry(key) {
        Entry::Occupied(entry) => entry.into_mut(),
        Entry::Vacant(entry) => entry.insert(read()?),
    })
}

/// The faces of a mesh, and what each corner of them takes.
struct MeshFaces {
    points: Vec<gf::Vec3f>,
    /// How many corners each face has.
    counts: Vec<i32>,
    /// The point each corner stands at, face after face.
    indices: Vec<i32>,
    normals: Option<Primvar<gf::Vec3f>>,
    texture_coordinates: Option<Primvar<gf::Vec2f>>,
    second_texture_coordinates: Option<Primvar<gf::Vec2f>>,
    tangents: Option<Primvar<gf::Vec4f>>,
    left_handed: bool,
    /// Whether a mesh that does not say is drawn from both sides.
    double_sided_by_default: bool,
}

impl MeshFaces {
    /// Those the `Mesh` `prim` authors, with its texture coordinates from the primvars
    /// `read_for` names.
    fn authored(prim: &usd::Prim, read_for: &CornersReadFor) -> Result<Self, SceneRefusal> {
        // `primvars:normals` wins over `normals` where both are authored, as in USD.
        let normals = match primvar::<gf::Vec3f>(prim, "primvars:normals", Interpolation::Vertex)? {
            Some(normals) => Some(normals),
            None => primvar::<gf::Vec3f>(prim, "normals", Interpolation::Vertex)?,
        };
        let coordinates_named = |name: &str| {
            primvar::<gf::Vec2f>(
                prim,
                &format!("primvars:{name}"),
                Interpolation::FaceVarying,
            )
        };
        Ok(Self {
            points: prim
                .attribute("points")
                .get()
                .map_err(SceneRefusal::stage)?
                .unwrap_or_default(),
            counts: prim
                .attribute("faceVertexCounts")
                .get()
                .map_err(SceneRefusal::stage)?
                .unwrap_or_default(),
            indices: prim
                .attribute("faceVertexIndices")
                .get()
                .map_err(SceneRefusal::stage)?
                .unwrap_or_default(),
            normals,
            texture_coordinates: coordinates_named(&read_for.primvar)?,
            second_texture_coordinates: match &read_for.second_primvar {
                Some(name) => coordinates_named(name)?,
                None => None,
            },
            // USD names no tangent primvar; a glTF scene's tangents are read into
            // `primvars:tangents`.
            tangents: primvar::<gf::Vec4f>(prim, "primvars:tangents", Interpolation::Vertex)?,
            left_handed: prim
                .attribute("orientation")
                .get::<tf::Token>()
                .ok()
                .flatten()
                .is_some_and(|orientation| orientation.as_str() == "leftHanded"),
            double_sided_by_default: false,
        })
    }

    /// Those of `shape`, which has texture coordinates whatever primvar its material reads them
    /// from.
    fn of_a_shape(shape: &BuiltInShape) -> Self {
        fn of_each_corner<T>(values: Vec<T>) -> Option<Primvar<T>> {
            Some(Primvar {
                values,
                indices: None,
                interpolation: Interpolation::FaceVarying,
            })
        }
        let faces = shape.faces();
        Self {
            counts: faces.corner_counts,
            indices: (0..).take(faces.points.len()).collect(),
            points: faces.points,
            normals: of_each_corner(faces.normals),
            second_texture_coordinates: of_each_corner(faces.texture_coordinates.clone()),
            texture_coordinates: of_each_corner(faces.texture_coordinates),
            tangents: None,
            left_handed: false,
            double_sided_by_default: shape.is_double_sided_by_default(),
        }
    }
}

/// The points of `prim`, a mesh or one of USD's own shapes, in its own space.
pub fn points_of_the_mesh(prim: &usd::Prim) -> Result<Vec<gf::Vec3f>, SceneRefusal> {
    Ok(match BuiltInShape::of(prim)? {
        Some(shape) => shape.faces().points,
        None => array_of(prim, "points"),
    })
}

/// The corners of the triangles the polygons of `prim`, a mesh or one of USD's own shapes, fan
/// into from their first corners, in its own space. A polygon naming a point it has not is left
/// out.
pub fn triangles_of_the_mesh(prim: &usd::Prim) -> Result<Vec<[gf::Vec3f; 3]>, SceneRefusal> {
    let (points, counts, indices) = match BuiltInShape::of(prim)? {
        Some(shape) => {
            let faces = shape.faces();
            let indices = (0..).take(faces.points.len()).collect();
            (faces.points, faces.corner_counts, indices)
        }
        None => (
            array_of(prim, "points"),
            array_of::<i32>(prim, "faceVertexCounts"),
            array_of::<i32>(prim, "faceVertexIndices"),
        ),
    };
    let point_at = |index: &i32| points.get(usize::try_from(*index).ok()?).copied();
    let mut triangles = Vec::new();
    let mut not_yet_fanned = indices.as_slice();
    for corners in counts {
        let corners = usize::try_from(corners).unwrap_or_default();
        let Some((polygon, others)) = not_yet_fanned.split_at_checked(corners) else {
            break;
        };
        not_yet_fanned = others;
        let Some(polygon) = polygon.iter().map(point_at).collect::<Option<Vec<_>>>() else {
            continue;
        };
        if let Some((first, rest)) = polygon.split_first() {
            triangles.extend(rest.windows(2).map(|side| [*first, side[0], side[1]]));
        }
    }
    Ok(triangles)
}

/// How many triangles the polygons of `prim`, a mesh or one of USD's own shapes, fan into, without
/// reading a mesh's points.
pub(super) fn triangles_of_the_faces(prim: &usd::Prim) -> Result<usize, SceneRefusal> {
    let counts = match BuiltInShape::of(prim)? {
        Some(shape) => shape.faces().corner_counts,
        None => array_of::<i32>(prim, "faceVertexCounts"),
    };
    Ok(counts
        .into_iter()
        .map(|corners| {
            usize::try_from(corners)
                .unwrap_or_default()
                .saturating_sub(2)
        })
        .sum())
}

/// The triangles of each of `parts`, the parts of `prim`, a mesh or one of USD's own shapes, each
/// polygon fanned from its first corner, with what they take from their material as `read_for`
/// says, or `None` for a part with no faces.
fn mesh_triangles(
    prim: &usd::Prim,
    parts: &MeshParts,
    read_for: &CornersReadFor,
) -> Result<Vec<Option<MeshTriangles>>, SceneRefusal> {
    let MeshFaces {
        points,
        counts,
        indices,
        normals,
        texture_coordinates,
        second_texture_coordinates,
        tangents,
        left_handed,
        double_sided_by_default,
    } = match BuiltInShape::of(prim)? {
        Some(shape) => MeshFaces::of_a_shape(&shape),
        None => MeshFaces::authored(prim, read_for)?,
    };
    if points.is_empty() || counts.is_empty() {
        return Ok(Vec::new());
    }
    let display_color =
        primvar::<gf::Vec3f>(prim, "primvars:displayColor", Interpolation::Constant)?
            .and_then(|colors| colors.values.first().copied())
            .map_or([1.0; 3], |color| [color.x, color.y, color.z]);
    let double_sided = bool_of(&prim.attribute("doubleSided")).unwrap_or(double_sided_by_default);

    let point_at = |index: i32| -> Option<[f32; 3]> {
        let point = points.get(usize::try_from(index).ok()?)?;
        Some([point.x, point.y, point.z])
    };
    let mut positions = Vec::new();
    let mut corner_normals = Vec::new();
    let mut corner_coordinates = Vec::new();
    let mut corner_second_coordinates = read_for.second_primvar.as_ref().map(|_| Vec::new());
    // Each corner's authored tangent, where the mesh authors any.
    let mut corner_tangents = tangents.as_ref().map(|_| Vec::new());
    let mut corner_points = Vec::new();
    // The corners of each part's triangles, by their index in the mesh's.
    let mut corners_of_each_part: Vec<Vec<usize>> = vec![Vec::new(); parts.count()];
    let mut first_corner = 0usize;
    for (face, &count) in counts.iter().enumerate() {
        let Ok(count) = usize::try_from(count) else {
            break;
        };
        let Some(face_indices) = indices.get(first_corner..first_corner + count) else {
            break;
        };
        for fan in 1..count.saturating_sub(1) {
            let mut corners = [0, fan, fan + 1];
            if left_handed {
                corners.swap(1, 2);
            }
            let [Some(a), Some(b), Some(c)] = corners.map(|within| point_at(face_indices[within]))
            else {
                continue;
            };
            let triangle = [a, b, c];
            let face_normal = triangle_normal(triangle);
            corners_of_each_part[parts.part_of(face)]
                .extend(positions.len()..positions.len() + corners.len());
            for (&within, position) in corners.iter().zip(&triangle) {
                let point = usize::try_from(face_indices[within]).unwrap_or_default();
                let corner = first_corner + within;
                let normal = normals
                    .as_ref()
                    .and_then(|normals| normals.at(face, point, corner))
                    .map_or(face_normal, |normal| [normal.x, normal.y, normal.z]);
                let coordinates_in = |set: &Option<Primvar<gf::Vec2f>>| {
                    set.as_ref()
                        .and_then(|set| set.at(face, point, corner))
                        .map_or([0.0; 2], |coordinates| [coordinates.x, coordinates.y])
                };
                if let (Some(tangents), Some(corner_tangents)) = (&tangents, &mut corner_tangents) {
                    corner_tangents.push(
                        tangents
                            .at(face, point, corner)
                            .map(|tangent| [tangent.x, tangent.y, tangent.z, tangent.w]),
                    );
                }
                positions.push(*position);
                corner_points.push(u32::try_from(point).unwrap_or_default());
                corner_normals.push(normal);
                corner_coordinates.push(coordinates_in(&texture_coordinates));
                if let Some(corner_second_coordinates) = &mut corner_second_coordinates {
                    corner_second_coordinates.push(coordinates_in(&second_texture_coordinates));
                }
            }
        }
        first_corner += count;
    }
    // A mesh's own tangents are taken only where every corner has one that runs along the surface;
    // otherwise all are generated, so no surface mixes two ways of finding them.
    let tangents = match corner_tangents
        .and_then(|tangents| tangents.into_iter().collect::<Option<Vec<_>>>())
        .and_then(|authored| authored_tangents(&authored, &corner_normals))
    {
        Some(authored) => authored,
        None => {
            let second = corner_second_coordinates.as_deref();
            let read_at = read_for.read_by_the_normal_map(&corner_coordinates, second);
            generated_tangents(&positions, &corner_normals, &read_at)
        }
    };
    let whole = MeshTriangles {
        positions: positions.into(),
        normals: corner_normals.into(),
        texture_coordinates: corner_coordinates.into(),
        second_texture_coordinates: corner_second_coordinates.map(Into::into),
        tangents,
        corner_points: corner_points.into(),
        display_color,
        double_sided,
        point_count: points.len(),
    };
    if parts.count() == 1 {
        return Ok(vec![(!whole.positions.is_empty()).then_some(whole)]);
    }
    Ok(corners_of_each_part
        .iter()
        .map(|corners| (!corners.is_empty()).then(|| whole.at_corners(corners)))
        .collect())
}

impl MeshTriangles {
    /// These triangles' corners at `corners` alone.
    fn at_corners(&self, corners: &[usize]) -> Self {
        fn picked<T: Copy>(of_each_corner: &[T], corners: &[usize]) -> Arc<[T]> {
            corners.iter().map(|&at| of_each_corner[at]).collect()
        }
        Self {
            positions: picked(&self.positions, corners),
            normals: picked(&self.normals, corners),
            texture_coordinates: picked(&self.texture_coordinates, corners),
            second_texture_coordinates: self
                .second_texture_coordinates
                .as_ref()
                .map(|second| picked(second, corners)),
            tangents: picked(&self.tangents, corners),
            corner_points: picked(&self.corner_points, corners),
            ..self.clone()
        }
    }
}

/// The unit normal of a counter-clockwise triangle, or +Z for one with no area.
fn triangle_normal([a, b, c]: [[f32; 3]; 3]) -> [f32; 3] {
    let ab = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let ac = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
    let cross = [
        ab[1] * ac[2] - ab[2] * ac[1],
        ab[2] * ac[0] - ab[0] * ac[2],
        ab[0] * ac[1] - ab[1] * ac[0],
    ];
    let length = (cross[0] * cross[0] + cross[1] * cross[1] + cross[2] * cross[2]).sqrt();
    if length < f32::EPSILON {
        return [0.0, 0.0, 1.0];
    }
    cross.map(|component| component / length)
}
