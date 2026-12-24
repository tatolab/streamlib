// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A MaterialX document as its elements, and what the drawing reads out of them itself: the
//! image files it names, and the roughness its material's surface reflects by. Everything else of
//! the document is MaterialX's own to read, when it writes the material's shader.

use std::path::Path;

use quick_xml::events::Event;

use crate::scene_drawing::{TextureChannel, TextureWrap};

/// How many connections a roughness is followed through, to stop at a loop.
const CONNECTION_HOPS: usize = 32;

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
    pub(super) wrap: [TextureWrap; 2],
    /// Whether the image is read at the surface's own texture coordinates, or at others, such as
    /// ones scaled to tile it.
    pub(super) at_the_surfaces_own_coordinates: bool,
}

/// One element of a document and what is inside it.
#[derive(Debug, Default)]
struct Element {
    /// Its tag: a node's category, such as `image`.
    category: String,
    attributes: Vec<(String, String)>,
    /// The `fileprefix` in force inside it.
    file_prefix: String,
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
            let file_prefix = attributes
                .iter()
                .find(|(name, _)| name == "fileprefix")
                .map(|(_, prefix)| prefix.clone())
                .or_else(|| open.last().map(|around| around.file_prefix.clone()))
                .unwrap_or_default();
            let element = Element {
                category: String::from_utf8_lossy(tag.name().as_ref()).into_owned(),
                attributes,
                file_prefix,
                children: Vec::new(),
            };
            if opens {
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
        let material = self.root.children.iter().find(|child| {
            child.category == "surfacematerial"
                && material.is_none_or(|name| child.attribute("name") == Some(name))
        })?;
        let FeedingNode {
            node: surface,
            within,
            ..
        } = self.node_feeding(material.input("surfaceshader")?, &self.root)?;
        let &(_, input, default) = SURFACES_THAT_REFLECT
            .iter()
            .find(|(category, ..)| *category == surface.category)?;
        let Some(input) = surface.input(input) else {
            return Some(DocumentRoughness::Value(default));
        };
        self.number_of(input, within, TextureChannel::R)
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
                let number = numbers.get(index_of(channel)).or(numbers.first())?;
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
                "dot" | "convert" => input = node.input("in")?,
                "extract" => {
                    let index = node
                        .input("index")
                        .and_then(|index| index.numbers())
                        .and_then(|numbers| numbers.first().copied())
                        .unwrap_or(0.0);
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
        let wrap = |input: &str| match node.input(input).and_then(|mode| mode.attribute("value")) {
            Some("clamp") => TextureWrap::Clamp,
            Some("mirror") => TextureWrap::Mirror,
            Some("constant") => TextureWrap::Black,
            _ => TextureWrap::Repeat,
        };
        let is_all = |input: &str, number: f32| {
            node.input(input).is_none_or(|given| {
                given
                    .numbers()
                    .is_some_and(|numbers| numbers.iter().all(|held| *held == number))
            })
        };
        let own_coordinates = node.input("texcoord").is_none_or(|coordinates| {
            self.node_feeding(coordinates, within)
                .is_some_and(|FeedingNode { node, .. }| {
                    node.category == "texcoord"
                        && node
                            .input("index")
                            .and_then(Element::numbers)
                            .is_none_or(|index| index == [0.0])
                })
        });
        Some(DocumentImageRead {
            file: file.file_named()?,
            channel,
            wrap: [wrap("uaddressmode"), wrap("vaddressmode")],
            at_the_surfaces_own_coordinates: own_coordinates
                && is_all("uvtiling", 1.0)
                && is_all("uvoffset", 0.0)
                && node.input("realworldimagesize").is_none()
                && node.input("realworldtilesize").is_none(),
        })
    }
}

fn index_of(channel: TextureChannel) -> usize {
    match channel {
        TextureChannel::Rgb | TextureChannel::R => 0,
        TextureChannel::G => 1,
        TextureChannel::B => 2,
        TextureChannel::A => 3,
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
