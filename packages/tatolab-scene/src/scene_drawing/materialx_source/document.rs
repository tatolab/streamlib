// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A MaterialX document as its elements, and what the drawing reads out of them itself: the
//! image files it names, and the roughness its material's surface reflects by. Everything else of
//! the document is MaterialX's own to read, when it writes the material's shader.

use std::path::Path;

use quick_xml::events::Event;

use super::GivenMaterialXValue;
use crate::scene_drawing::{TextureChannel, TextureWrap};

/// How many connections a roughness is followed through, to stop at a loop.
const CONNECTION_HOPS: usize = 32;

/// The inputs of two numbers that place an image, read whether a document writes them or not. Every
/// other input read where a document does not write it takes one number.
const INPUTS_THAT_PLACE_AN_IMAGE: [&str; 4] = [
    "uvtiling",
    "uvoffset",
    "realworldimagesize",
    "realworldtilesize",
];

/// How deep elements sit inside one another before a document is refused: a node graph's input is
/// four deep, and what walks the elements goes one call deeper with each.
const DEEPEST_ELEMENT: usize = 64;

/// Each surface shader of MaterialX's standard libraries with one roughness its main reflection
/// is drawn with, that input's name, and its value where the document gives it none.
const SURFACES_THAT_REFLECT: [(&str, &str, f32); 5] = [
    ("standard_surface", "specular_roughness", 0.2),
    ("open_pbr_surface", "specular_roughness", 0.3),
    ("gltf_pbr", "roughness", 1.0),
    ("disney_principled", "roughness", 0.5),
    ("UsdPreviewSurface", "roughness", 0.5),
];

/// The roughness a material's surface reflects by, as its document gives it.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum DocumentRoughness {
    Value(f32),
    Image(DocumentImageRead),
}

/// One channel of an image a document reads.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct DocumentImageRead {
    /// The file as MaterialX reads it: the `fileprefix` in force, then the input's value.
    pub(super) file: String,
    pub(super) channel: TextureChannel,
    /// Whether the document reads the image's colors as sRGB, to be made linear.
    pub(super) srgb: bool,
    pub(super) wrap: [TextureWrap; 2],
    /// Whether the image is read at the surface's own texture coordinates, or at others, such as
    /// ones scaled to tile it.
    pub(super) at_the_surfaces_own_coordinates: bool,
}

/// The heights a material's `displacement` reads from an image, as `SurfaceHeights` puts them.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct DocumentHeights {
    /// The file as MaterialX reads it: the `fileprefix` in force, then the input's value.
    pub(super) file: String,
    pub(super) scale: f32,
    pub(super) tiling: [f32; 2],
    pub(super) offset: [f32; 2],
}

/// One element of a document and what is inside it.
#[derive(Debug, Default)]
struct Element {
    /// Its tag: a node's category, such as `image`.
    category: String,
    attributes: Vec<(String, String)>,
    /// The `fileprefix` in force inside it.
    file_prefix: String,
    /// The `colorspace` in force inside it.
    color_space: String,
    children: Vec<Element>,
}

impl Element {
    fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(held, _)| held == name)
            .map(|(_, value)| value.as_str())
            .filter(|value| !value.is_empty())
    }

    fn child_named(&self, name: &str) -> Option<&Element> {
        self.children
            .iter()
            .find(|child| child.attribute("name") == Some(name))
    }

    fn input(&self, name: &str) -> Option<&Element> {
        self.children
            .iter()
            .find(|child| child.category == "input" && child.attribute("name") == Some(name))
    }

    /// The numbers the element's `value` lists.
    fn numbers(&self) -> Option<Vec<f32>> {
        self.attribute("value")?
            .split(',')
            .map(|number| number.trim().parse().ok())
            .collect()
    }

    /// The file the `filename` input `self` names, after the `fileprefix` in force.
    fn file_named(&self) -> Option<String> {
        if self.category != "input" || self.attribute("type") != Some("filename") {
            return None;
        }
        Some(format!("{}{}", self.file_prefix, self.attribute("value")?))
    }

    fn note_the_image_files(&self, files: &mut Vec<String>) {
        if let Some(file) = self.file_named()
            && !files.contains(&file)
        {
            files.push(file);
        }
        for child in &self.children {
            child.note_the_image_files(files);
        }
    }
}

/// The node something in a document is connected to.
struct FeedingNode<'document> {
    node: &'document Element,
    /// What the node is in: the document, or one of its node graphs.
    within: &'document Element,
    /// The output of the node that is taken, for a node with several.
    output: Option<&'document str>,
}

/// A MaterialX document, read.
#[derive(Debug)]
pub(super) struct MaterialXDocument {
    root: Element,
}

impl MaterialXDocument {
    /// The document at `path`, or why it does not read.
    pub(super) fn read(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|failure| failure.to_string())?;
        let mut reader = quick_xml::Reader::from_str(&text);
        // The elements not yet closed, each inside the one before, under one that holds them all.
        let mut open = vec![Element::default()];
        loop {
            let event = reader.read_event().map_err(|failure| failure.to_string())?;
            let (tag, opens) = match &event {
                Event::Start(tag) => (tag, true),
                Event::Empty(tag) => (tag, false),
                Event::End(_) => {
                    if open.len() > 1
                        && let Some(closed) = open.pop()
                        && let Some(around) = open.last_mut()
                    {
                        around.children.push(closed);
                    }
                    continue;
                }
                Event::Eof => break,
                _ => continue,
            };
            let attributes: Vec<(String, String)> = tag
                .attributes()
                .flatten()
                .filter_map(|attribute| {
                    let name = String::from_utf8_lossy(attribute.key.as_ref()).into_owned();
                    Some((name, attribute.unescape_value().ok()?.into_owned()))
                })
                .collect();
            let in_force = |name: &str, around: fn(&Element) -> &String| {
                attributes
                    .iter()
                    .find(|(held, _)| held == name)
                    .map(|(_, value)| value)
                    .or_else(|| open.last().map(around))
                    .cloned()
                    .unwrap_or_default()
            };
            let file_prefix = in_force("fileprefix", |around| &around.file_prefix);
            let color_space = in_force("colorspace", |around| &around.color_space);
            let element = Element {
                category: String::from_utf8_lossy(tag.name().as_ref()).into_owned(),
                attributes,
                file_prefix,
                color_space,
                children: Vec::new(),
            };
            if opens {
                if open.len() > DEEPEST_ELEMENT {
                    return Err(format!(
                        "its elements sit more than {DEEPEST_ELEMENT} deep in one another"
                    ));
                }
                open.push(element);
            } else if let Some(around) = open.last_mut() {
                around.children.push(element);
            }
        }
        let [holds_all] = open.as_mut_slice() else {
            return Err("it ends inside an element".to_owned());
        };
        Ok(Self {
            root: holds_all.children.pop().unwrap_or_default(),
        })
    }

    /// Take `given` as the value of the input it names, where the document has its node and
    /// computes no other value for it, and where a shader can hold it there.
    pub(super) fn give(&mut self, given: &GivenMaterialXValue) {
        let mut names: Vec<&str> = given.input.split(':').collect();
        let Some(input) = names.pop() else {
            return;
        };
        let mut node = &mut self.root;
        for name in names {
            let Some(inside) = node
                .children
                .iter_mut()
                .find(|child| child.attribute("name") == Some(name))
            else {
                return;
            };
            node = inside;
        }
        let held = node
            .children
            .iter_mut()
            .find(|child| child.category == "input" && child.attribute("name") == Some(input));
        let holds_words = held
            .as_ref()
            .is_some_and(|held| matches!(held.attribute("type"), Some("filename" | "string")));
        if holds_words || !given.numbers.iter().all(|&n| (n as f32).is_finite()) {
            return;
        }
        // The shader leaves out a value of as many numbers as its input does not take, bar one,
        // which goes to every component.
        let taken = match &held {
            Some(held) => held.attribute("type").and_then(components_of),
            None if INPUTS_THAT_PLACE_AN_IMAGE.contains(&input) => Some(2),
            None => Some(1),
        };
        if given.numbers.len() != 1 && taken.is_some_and(|count| count != given.numbers.len()) {
            return;
        }
        let value = given
            .numbers
            .iter()
            .map(f64::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        match held {
            Some(held) => {
                held.attributes.retain(|(name, _)| name != "value");
                held.attributes.push(("value".to_owned(), value));
            }
            None => node.children.push(Element {
                category: "input".to_owned(),
                attributes: vec![
                    ("name".to_owned(), input.to_owned()),
                    ("value".to_owned(), value),
                ],
                ..Element::default()
            }),
        }
    }

    /// Every file a `filename` input of the document names, each after the `fileprefix` in force
    /// where it is, in the order the document names them, each once.
    pub(super) fn image_files(&self) -> Vec<String> {
        let mut files = Vec::new();
        self.root.note_the_image_files(&mut files);
        files
    }

    /// The roughness the surface of the document's material `material`, or of its first, reflects
    /// by: a number, or an image's channel. `None` where its surface is of none of
    /// `SURFACES_THAT_REFLECT`, or the document computes its roughness some other way.
    pub(super) fn reflected_roughness(&self, material: Option<&str>) -> Option<DocumentRoughness> {
        let FeedingNode {
            node: surface,
            within,
            ..
        } = self.node_feeding(self.material(material)?.input("surfaceshader")?, &self.root)?;
        let &(_, input, default) = SURFACES_THAT_REFLECT
            .iter()
            .find(|(category, ..)| *category == surface.category)?;
        let Some(input) = surface.input(input) else {
            return Some(DocumentRoughness::Value(default));
        };
        self.number_of(input, within, TextureChannel::R)
    }

    /// The document's material `named`, or its first.
    fn material(&self, named: Option<&str>) -> Option<&Element> {
        self.root.children.iter().find(|child| {
            child.category == "surfacematerial"
                && named.is_none_or(|name| child.attribute("name") == Some(name))
        })
    }

    /// The heights the document's material `material`, or its first, is displaced by: an `image`
    /// or a `tiledimage` of one float, read at the surface's own coordinates. `None` for a
    /// material with no `displacement`, or with one made some other way.
    pub(super) fn heights(&self, material: Option<&str>) -> Option<DocumentHeights> {
        let displacement = self.node_feeding(
            self.material(material)?.input("displacementshader")?,
            &self.root,
        )?;
        if displacement.node.category != "displacement" {
            return None;
        }
        let scale = self.numbers_given(displacement.node, displacement.within, "scale", [1.0])?[0];
        let FeedingNode { node, within, .. } = self.node_feeding(
            displacement.node.input("displacement")?,
            displacement.within,
        )?;
        if node.attribute("type") != Some("float") || !self.reads_the_surfaces_own(node, within) {
            return None;
        }
        let (tiling, offset) = match node.category.as_str() {
            "image" => ([1.0; 2], [0.0; 2]),
            "tiledimage" => {
                let pair = |name, default| self.numbers_given(node, within, name, [default; 2]);
                let (tiling, offset) = (pair("uvtiling", 1.0)?, pair("uvoffset", 0.0)?);
                let (image, tile) = (
                    pair("realworldimagesize", 1.0)?,
                    pair("realworldtilesize", 1.0)?,
                );
                // The coordinates times the tiling, less the offset, over the image's size and
                // times the tile's.
                let placed = |axis: usize, value: f32| value / image[axis] * tile[axis];
                (
                    std::array::from_fn(|axis| placed(axis, tiling[axis])),
                    std::array::from_fn(|axis| placed(axis, offset[axis])),
                )
            }
            _ => return None,
        };
        let mut file = node.input("file")?;
        if let Some(name) = file.attribute("interfacename") {
            file = within.input(name)?;
        }
        Some(DocumentHeights {
            file: file.file_named()?,
            scale,
            tiling,
            offset,
        })
    }

    /// The numbers `node`, in `within`, is given for its input `name`, `default` where it is given
    /// none, and `None` where they are computed or are not numbers.
    fn numbers_given<const N: usize>(
        &self,
        node: &Element,
        within: &Element,
        name: &str,
        default: [f32; N],
    ) -> Option<[f32; N]> {
        let Some(given) = self.given_value(node, within, name)? else {
            return Some(default);
        };
        let numbers: Vec<f32> = given
            .split(',')
            .map(|number| number.trim().parse().ok())
            .collect::<Option<_>>()?;
        // One number goes to every component.
        if let [every] = numbers[..] {
            return Some([every; N]);
        }
        numbers.try_into().ok()
    }

    /// Whether `node`, an image in `within`, is read at the surface's own first coordinates.
    fn reads_the_surfaces_own(&self, node: &Element, within: &Element) -> bool {
        node.input("texcoord").is_none_or(|coordinates| {
            self.node_feeding(coordinates, within).is_some_and(
                |FeedingNode { node, within, .. }| {
                    node.category == "texcoord"
                        && self
                            .given_value(node, within, "index")
                            .is_some_and(|index| index.is_none_or(|index| index.trim() == "0"))
                },
            )
        })
    }

    /// The node `connection`, an input or output of something in `within`, is connected to.
    fn node_feeding<'document>(
        &'document self,
        connection: &'document Element,
        within: &'document Element,
    ) -> Option<FeedingNode<'document>> {
        let (mut connection, mut within) = (connection, within);
        for _ in 0..CONNECTION_HOPS {
            if let Some(node) = connection.attribute("nodename") {
                return Some(FeedingNode {
                    node: within.child_named(node)?,
                    within,
                    output: connection.attribute("output"),
                });
            }
            if let Some(graph) = connection.attribute("nodegraph") {
                let graph = self.root.child_named(graph)?;
                let mut outputs = graph
                    .children
                    .iter()
                    .filter(|child| child.category == "output");
                connection = match connection.attribute("output") {
                    Some(name) => outputs.find(|output| output.attribute("name") == Some(name))?,
                    None => outputs.next()?,
                };
                within = graph;
                continue;
            }
            // An input of a node in a graph that takes what the graph's own input does.
            connection = within.input(connection.attribute("interfacename")?)?;
            within = &self.root;
        }
        None
    }

    /// The value `node`, in `within`, is given for its input `name`, through its graph's own input
    /// where it takes that one's: `Some(None)` where it is given none, and `None` where the value
    /// is computed or its graph has no such input.
    fn given_value<'document>(
        &'document self,
        node: &'document Element,
        within: &'document Element,
        name: &str,
    ) -> Option<Option<&'document str>> {
        let Some(mut input) = node.input(name) else {
            return Some(None);
        };
        if let Some(of_the_graph) = input.attribute("interfacename") {
            input = within.input(of_the_graph)?;
        }
        let is_connected = ["nodename", "nodegraph", "interfacename"]
            .iter()
            .any(|connection| input.attribute(connection).is_some());
        (!is_connected).then(|| input.attribute("value"))
    }

    /// The number `input` of something in `within` takes, its `channel` where it is given
    /// several: its value, or the image's channel that reaches it unchanged.
    fn number_of(
        &self,
        input: &Element,
        within: &Element,
        channel: TextureChannel,
    ) -> Option<DocumentRoughness> {
        let (mut input, mut within, mut channel) = (input, within, channel);
        for _ in 0..CONNECTION_HOPS {
            if let Some(name) = input.attribute("interfacename") {
                input = within.input(name)?;
                within = &self.root;
                continue;
            }
            if input.attribute("nodename").is_none() && input.attribute("nodegraph").is_none() {
                let numbers = input.numbers()?;
                let number = numbers.get(channel.index()).or(numbers.first())?;
                return Some(DocumentRoughness::Value(*number));
            }
            let feeding = self.node_feeding(input, within)?;
            let node = feeding.node;
            within = feeding.within;
            match node.category.as_str() {
                "image" | "tiledimage" => {
                    return self
                        .image_read(node, within, channel)
                        .map(DocumentRoughness::Image);
                }
                "constant" => input = node.input("value")?,
                "dot" => input = node.input("in")?,
                "convert" => {
                    input = node.input("in")?;
                    match channels_of(input.attribute("type")?)? {
                        // One number goes to every channel of what it is made into.
                        1 => channel = TextureChannel::R,
                        held if channel.index() < held => {}
                        _ => return None,
                    }
                }
                "extract" => {
                    let index = self.given_value(node, within, "index")?.unwrap_or("0");
                    // An index given over the document's own is written as a decimal number.
                    let index: f64 = index.trim().parse().ok()?;
                    let index = index.round_ties_even();
                    if !(0.0..=3.0).contains(&index) {
                        return None;
                    }
                    channel = channel_at(index as usize)?;
                    input = node.input("in")?;
                }
                "separate2" | "separate3" | "separate4" => {
                    channel = match feeding.output? {
                        "outr" | "outx" => TextureChannel::R,
                        "outg" | "outy" => TextureChannel::G,
                        "outb" | "outz" => TextureChannel::B,
                        "outa" | "outw" => TextureChannel::A,
                        _ => return None,
                    };
                    input = node.input("in")?;
                }
                _ => return None,
            }
        }
        None
    }

    /// `node`, an image in `within`, read for its `channel`.
    fn image_read(
        &self,
        node: &Element,
        within: &Element,
        channel: TextureChannel,
    ) -> Option<DocumentImageRead> {
        let mut file = node.input("file")?;
        if let Some(name) = file.attribute("interfacename") {
            file = within.input(name)?;
        }
        let srgb = match (node.attribute("type")?, file.color_space.as_str()) {
            // Only an image of colors has a color space, and its alpha has none.
            ("color3" | "color4", _) if channel == TextureChannel::A => false,
            ("color3" | "color4", "srgb_texture") => true,
            ("color3" | "color4", "" | "none" | "lin_rec709") => false,
            ("color3" | "color4", _) => return None,
            _ => false,
        };
        let wrap = |input: &str| {
            Some(match self.given_value(node, within, input)? {
                Some("clamp") => TextureWrap::Clamp,
                Some("mirror") => TextureWrap::Mirror,
                Some("constant") => TextureWrap::Black,
                _ => TextureWrap::Repeat,
            })
        };
        let is_all = |input: &str, number: f32| {
            self.given_value(node, within, input).is_some_and(|given| {
                given.is_none_or(|numbers| {
                    numbers
                        .split(',')
                        .all(|held| held.trim().parse() == Ok(number))
                })
            })
        };
        Some(DocumentImageRead {
            file: file.file_named()?,
            channel,
            srgb,
            wrap: [wrap("uaddressmode")?, wrap("vaddressmode")?],
            at_the_surfaces_own_coordinates: self.reads_the_surfaces_own(node, within)
                && is_all("uvtiling", 1.0)
                && is_all("uvoffset", 0.0)
                && node.input("realworldimagesize").is_none()
                && node.input("realworldtilesize").is_none(),
        })
    }
}

/// How many channels a value of MaterialX's `type_name` has, for the types an image can hold.
/// How many numbers a value of the type `type_name` is, or `None` for one that is no number.
fn components_of(type_name: &str) -> Option<usize> {
    match type_name {
        "integer" | "boolean" => Some(1),
        _ => channels_of(type_name),
    }
}

fn channels_of(type_name: &str) -> Option<usize> {
    match type_name {
        "float" => Some(1),
        "vector2" => Some(2),
        "color3" | "vector3" => Some(3),
        "color4" | "vector4" => Some(4),
        _ => None,
    }
}

fn channel_at(index: usize) -> Option<TextureChannel> {
    [
        TextureChannel::R,
        TextureChannel::G,
        TextureChannel::B,
        TextureChannel::A,
    ]
    .get(index)
    .copied()
}
