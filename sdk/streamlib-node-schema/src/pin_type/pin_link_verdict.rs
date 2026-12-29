// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::fmt;

use super::pin_type_in_words::with_its_article;
use super::{
    BundleMember, NodeInputMode, PinConversion, PinConversionOutputPicked, PinFlow, PinType,
    an_input_takes_a_wire,
};
use crate::output_port_annotations::{CodecDirection, EncodedMedia, codec_nodes_placed_between};
use crate::stated_lists::{the_ones_not_held, the_ones_not_taken};

/// One end of a link: the port, or one member of a bundle port, with its resolved type.
#[derive(Debug, Clone, Copy)]
pub struct PinLinkEnd<'end> {
    /// The node's name.
    pub node_name: &'end str,
    /// The port's name.
    pub port_name: &'end str,
    /// The member of a bundle port the link names; `None` for the whole port.
    pub member_name: Option<&'end str>,
    /// The type the end carries, resolved.
    pub pin_type: &'end PinType,
    /// What its value stands for, as its pin states it.
    pub meaning: Option<&'end str>,
    /// How its messages are read, as its pin states it; `None` where it states none.
    pub flow: Option<PinFlow>,
}

/// The input end of a link, with whether the input takes a wire.
#[derive(Debug, Clone, Copy)]
pub struct PinLinkInputEnd<'end> {
    /// The end.
    pub end: PinLinkEnd<'end>,
    /// The type of the input's node.
    pub node_type: &'end crate::NodeClassImportPath,
    /// Whether the input takes a wire, a stored value, or both; `None` for one that takes a wire.
    pub input_mode: Option<NodeInputMode>,
}

/// What [`pin_link_verdict`] answers of a link: its outcome, and warnings that never block it.
#[derive(Debug, Clone, PartialEq)]
pub struct PinLinkVerdict {
    /// Whether and how the link connects.
    pub outcome: PinLinkOutcome,
    /// What the link does that a person may not expect.
    pub warnings: Vec<PinLinkWarning>,
}

/// Whether and how a link between two typed pins connects.
#[derive(Debug, Clone, PartialEq)]
pub enum PinLinkOutcome {
    /// The input takes what the output carries as it is.
    Connects,
    /// The input takes what the output carries as its own type, at no cost.
    ConnectsWithFreeConversion(FreePinConversion),
    /// The two ends connect through a node of one built-in conversion placed between them.
    ConnectsThroughConvertNode(Box<ConvertNodeToInsert>),
    /// The two ends do not connect.
    Refused(Box<PinLinkRefusal>),
}

/// Two differing types the verdict lets connect, each variant stating what the input reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FreePinConversion {
    /// Boolean, Integer and Float among themselves; a Float read as an Integer truncates toward
    /// zero.
    BetweenNumbers,
    /// A Vector into one of another size, its components to be dropped or padded with 0.
    BetweenVectors,
    /// A Vector into a Color, x, y, z and w to be red, green, blue and alpha, alpha padded with 1.
    VectorIntoColor,
    /// One number into a Vector, to be every component.
    NumberSpreadOverVector,
    /// One number into a Color, to be red, green and blue, with an alpha of 1.
    NumberSpreadOverColor,
    /// A Menu into a String, its option name to be the text.
    MenuOptionNameAsString,
}

/// The convert node a link needs, the settings it holds, and the refusal of the link made
/// without it.
#[derive(Debug, Clone, PartialEq)]
pub struct ConvertNodeToInsert {
    /// The built-in conversion that bridges the two ends.
    pub conversion: PinConversion,
    /// The settings the conversion picks for the input it feeds, each by its input's name, which
    /// the node holds as its input values; empty when its output follows no setting.
    pub input_values: serde_json::Map<String, serde_json::Value>,
    /// The type the node's output gives under those settings.
    pub output_pin_type: PinType,
    /// The refusal of the link made straight from one end to the other.
    pub refusal_without_it: PinLinkRefusal,
}

/// Why a link is refused; its words are the sentence a client shows, naming both ends.
#[derive(Debug, Clone, PartialEq)]
pub enum PinLinkRefusal {
    /// The input is a setting that takes no wire: one read each run, one of a type no message
    /// carries, or one of a `GraphInput`.
    InputTakesNoWire {
        /// The node of the input.
        node_name: String,
        /// The input.
        input_name: String,
    },
    /// A Project or a Trigger output enters a setting, which takes a Value wire only, since the
    /// engine reads each value its wire carries and hands it to the node.
    ProjectIntoAValueOnlyInput {
        /// The output end.
        output: PinLinkEndNamed,
        /// How the output's messages are read.
        output_flow: PinFlow,
        /// The node of the setting.
        node_name: String,
        /// The setting.
        input_name: String,
    },
    /// No rule connects the output's type to the input's.
    PinTypesDoNotConnect {
        /// The output end.
        output: PinLinkEndNamed,
        /// The input end.
        input: PinLinkEndNamed,
        /// Each conversion that bridges the two ends, none of which `connect` places.
        conversions_that_bridge: Vec<PinConversion>,
    },
    /// The input takes the output's type, and the two state different meanings that a node type
    /// states it converts between, so the values made as they are would be read as something
    /// they are not.
    MeaningsNeedAConversion {
        /// The output end.
        output: PinLinkEndNamed,
        /// The input end.
        input: PinLinkEndNamed,
        /// Each conversion of the output's meaning into the input's.
        conversions_that_bridge: Vec<PinConversion>,
    },
    /// The output carries a bundle or a List holding a Texture, Audio or an encoded unit, which
    /// travels as one Bundle frame, and the input states no pin type, so it reads each message
    /// as it arrives and cannot take the frame apart.
    BundleFrameIntoAnUntypedInput {
        /// The output end.
        output: PinLinkEndNamed,
        /// The node of the input.
        input_node_name: String,
        /// The input.
        input_name: String,
    },
}

impl PinLinkRefusal {
    /// The refusal of a link into input `input_name` of node `node_name`, a setting.
    pub fn input_takes_no_wire(node_name: &str, input_name: &str) -> Self {
        Self::InputTakesNoWire {
            node_name: node_name.to_owned(),
            input_name: input_name.to_owned(),
        }
    }
}

/// One end of a link as a refusal names it.
#[derive(Debug, Clone, PartialEq)]
pub struct PinLinkEndNamed {
    /// The node's name.
    pub node_name: String,
    /// The port's name.
    pub port_name: String,
    /// The member of a bundle port the link names.
    pub member_name: Option<String>,
    /// The type it carries.
    pub pin_type: PinType,
    /// What it states its value stands for.
    pub meaning: Option<String>,
}

impl PinLinkEndNamed {
    /// Its node and port, and the member it names, as `node.port.member`.
    fn its_place(&self) -> String {
        let member = self
            .member_name
            .as_deref()
            .map(|member_name| format!(".{member_name}"))
            .unwrap_or_default();
        format!("{}.{}{member}", self.node_name, self.port_name)
    }
}

impl From<PinLinkEnd<'_>> for PinLinkEndNamed {
    fn from(end: PinLinkEnd<'_>) -> Self {
        Self {
            node_name: end.node_name.to_owned(),
            port_name: end.port_name.to_owned(),
            member_name: end.member_name.map(str::to_owned),
            pin_type: end.pin_type.clone(),
            meaning: end.meaning.map(str::to_owned),
        }
    }
}

impl fmt::Display for PinLinkEndNamed {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "`{}` ({})", self.its_place(), self.pin_type)
    }
}

/// Each of `names` in backticks, joined by commas.
fn in_backticks<Name: fmt::Display>(names: impl IntoIterator<Item = Name>) -> String {
    names
        .into_iter()
        .map(|name| format!("`{name}`"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// `phrases`, each of which may hold a comma, as a sentence lists them: `a`, `a; and b`,
/// `a; b; and c`.
fn in_words_listed(phrases: &[String]) -> String {
    match phrases {
        [] => String::new(),
        [only] => only.clone(),
        [listed @ .., last] => format!("{}; and {last}", listed.join("; ")),
    }
}

/// What `output` gives and what `input` needs, as two sentences a person reads: each by the
/// meaning it states, or else by its type in a few words, or in full when the few words would
/// name both ends alike.
fn what_each_end_carries_in_words(output: &PinLinkEndNamed, input: &PinLinkEndNamed) -> String {
    let carried = |end: &PinLinkEndNamed, in_full: bool| match &end.meaning {
        Some(meaning) => meaning.clone(),
        None if in_full => with_its_article(&end.pin_type.to_string()),
        None => end.pin_type.in_a_few_words(),
    };
    let (mut given, mut needed) = (carried(output, false), carried(input, false));
    if given == needed {
        (given, needed) = (carried(output, true), carried(input, true));
    }
    format!(
        "`{}` gives {given}. `{}` needs {needed}",
        output.its_place(),
        input.its_place()
    )
}

/// What a person does to have one of `conversions` bridge the two ends of a refused link.
fn placing_one_of(conversions: &[PinConversion]) -> String {
    let node_in_words = |conversion: &PinConversion| {
        let node_type = conversion.node_type.as_str();
        let class_name = node_type.rsplit([':', '.']).next().unwrap_or(node_type);
        with_its_article(&format!("{class_name} node (`{node_type}`)"))
    };
    let linked_through = |conversion: &PinConversion| {
        if !conversion.names_its_pins {
            return String::new();
        }
        format!(
            ", linked through its `{}` and `{}`",
            conversion.input_port_name, conversion.output_port_name
        )
    };
    match conversions {
        [only] => format!(
            "To fix: place {} between them{}",
            node_in_words(only),
            linked_through(only)
        ),
        several => {
            let nodes: Vec<String> = several
                .iter()
                .map(|conversion| {
                    format!(
                        "{}{}",
                        node_in_words(conversion),
                        linked_through(conversion)
                    )
                })
                .collect();
            format!(
                "To fix: place one of these between them: {}",
                in_words_listed(&nodes)
            )
        }
    }
}

impl fmt::Display for PinLinkRefusal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InputTakesNoWire {
                node_name,
                input_name,
            } => write!(
                formatter,
                "a link enters input `{input_name}` of `{node_name}`, which takes no wire. To fix: \
                 set its value with `set_node_input_value`"
            ),
            Self::ProjectIntoAValueOnlyInput {
                output,
                output_flow,
                node_name,
                input_name,
            } => {
                let flow = output_flow.name();
                write!(
                    formatter,
                    "cannot link {output} to input `{input_name}` of `{node_name}`: the output \
                     flows as `{flow}`, and the input takes a `value` wire only, since the engine \
                     hands its node each value the wire carries. To fix: place a node that \
                     samples the {flow} into a value between them, or set the input's value \
                     with `set_node_input_value`"
                )
            }
            Self::PinTypesDoNotConnect {
                output,
                input,
                conversions_that_bridge,
            } if conversions_that_bridge.is_empty() => {
                write!(
                    formatter,
                    "cannot link {output} to {input}: a {} output does not connect to a {} \
                     input",
                    output.pin_type, input.pin_type
                )?;
                let members_not_held =
                    members_the_output_does_not_hold(&output.pin_type, &input.pin_type, "");
                if !members_not_held.is_empty() {
                    write!(
                        formatter,
                        ": the input asks for {}",
                        in_words_listed(&members_not_held)
                    )?;
                }
                if !members_not_held.is_empty() {
                    return Ok(());
                }
                match node_placed_between(&output.pin_type, &input.pin_type) {
                    Some(placement) => write!(formatter, "; {placement}"),
                    None => formatter.write_str("; no node type converts between them"),
                }
            }
            Self::PinTypesDoNotConnect {
                output,
                input,
                conversions_that_bridge,
            }
            | Self::MeaningsNeedAConversion {
                output,
                input,
                conversions_that_bridge,
            } => write!(
                formatter,
                "{}. {}",
                what_each_end_carries_in_words(output, input),
                placing_one_of(conversions_that_bridge)
            ),
            Self::BundleFrameIntoAnUntypedInput {
                output,
                input_node_name,
                input_name,
            } => write!(
                formatter,
                "cannot link {output} to `{input_node_name}.{input_name}`, which states no pin \
                 type and reads each message as it arrives: {}, so the output's messages travel \
                 as Bundle frames, which only an input typed as the bundle takes apart. To fix: \
                 link it to an input of a bundle type, or send each heavy member on a port of \
                 its own",
                output
                    .pin_type
                    .its_heavy_members_in_words()
                    .unwrap_or_else(|| "it holds a heavy member".to_owned())
            ),
        }
    }
}

/// The encoder or decoder a person places between `output` and `input`: only of a codec the
/// encoded end states, or of any when it states none.
fn node_placed_between(output: &PinType, input: &PinType) -> Option<String> {
    use CodecDirection::{Decode, Encode};
    use EncodedMedia::{Audio, Video};
    match (output, input) {
        (PinType::EncodedVideo { codecs }, PinType::Texture { .. }) => {
            codec_nodes_placed_between(Video, Decode, codecs)
        }
        (PinType::Texture { .. }, PinType::EncodedVideo { codecs }) => {
            codec_nodes_placed_between(Video, Encode, codecs)
        }
        (PinType::EncodedAudio { codecs }, PinType::Audio {}) => {
            codec_nodes_placed_between(Audio, Decode, codecs)
        }
        (PinType::Audio {}, PinType::EncodedAudio { codecs }) => {
            codec_nodes_placed_between(Audio, Encode, codecs)
        }
        _ => None,
    }
}

impl std::error::Error for PinLinkRefusal {}

/// What a link does that a person may not expect. It never blocks the link.
#[derive(Debug, Clone, PartialEq)]
pub enum PinLinkWarning {
    /// The two ends state different meanings for what they carry, and no node type states that it
    /// converts one into the other.
    MeaningsDiffer {
        /// The output's meaning.
        output_meaning: String,
        /// The input's meaning.
        input_meaning: String,
    },
    /// A member of two bundles states a different meaning at each end.
    MemberMeaningsDiffer {
        /// The member.
        member_name: String,
        /// The output member's meaning.
        output_meaning: String,
        /// The input member's meaning.
        input_meaning: String,
    },
    /// A Vector is read as a Color, its components as color channels.
    VectorReadAsAColor,
    /// The output may send Menu options the input does not list.
    MenuOptionsTheInputDoesNotList {
        /// Each such option, as the output names it.
        option_names: Vec<String>,
    },
    /// The output states no pixel format, and the input takes only some.
    TextureOutputStatesNoFormat,
    /// A node type's port finds its type from a link into its node or from an input, so it is
    /// judged as taking the other end's type before a node of the type is placed.
    TypeFoundOnlyOncePlaced,
}

impl fmt::Display for PinLinkWarning {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MeaningsDiffer {
                output_meaning,
                input_meaning,
            } => write!(
                formatter,
                "the output carries `{output_meaning}` and the input takes `{input_meaning}`"
            ),
            Self::MemberMeaningsDiffer {
                member_name,
                output_meaning,
                input_meaning,
            } => write!(
                formatter,
                "member `{member_name}` of the output carries `{output_meaning}` and of the \
                 input takes `{input_meaning}`"
            ),
            Self::VectorReadAsAColor => formatter.write_str(
                "a Vector is read as a Color: x, y, z and w become red, green, blue and alpha",
            ),
            Self::MenuOptionsTheInputDoesNotList { option_names } => write!(
                formatter,
                "the output may send {}, which the input does not list",
                in_backticks(option_names)
            ),
            Self::TextureOutputStatesNoFormat => formatter.write_str(
                "the output states no pixel format, so it may send one the input cannot take",
            ),
            Self::TypeFoundOnlyOncePlaced => formatter.write_str(
                "the node type's port finds its type from a link into its node or from an input, \
                 so it is judged as taking the other end's type until a node of the type is \
                 placed",
            ),
        }
    }
}

impl PinLinkVerdict {
    /// The refusal a link made straight from one end to the other gets; `None` when it connects.
    pub fn refusal_of_the_link_made_as_it_is(&self) -> Option<&PinLinkRefusal> {
        match &self.outcome {
            PinLinkOutcome::Connects | PinLinkOutcome::ConnectsWithFreeConversion(_) => None,
            PinLinkOutcome::ConnectsThroughConvertNode(convert_node) => {
                Some(&convert_node.refusal_without_it)
            }
            PinLinkOutcome::Refused(refusal) => Some(refusal),
        }
    }
}

/// How a link from `output` to `input` connects, by their types and the stated `conversions`.
pub fn pin_link_verdict(
    output: PinLinkEnd<'_>,
    input: PinLinkInputEnd<'_>,
    conversions: &[PinConversion],
) -> PinLinkVerdict {
    if !an_input_takes_a_wire(input.node_type, input.input_mode, Some(input.end.pin_type)) {
        return PinLinkVerdict {
            outcome: PinLinkOutcome::Refused(Box::new(PinLinkRefusal::input_takes_no_wire(
                input.end.node_name,
                input.end.port_name,
            ))),
            warnings: Vec::new(),
        };
    }
    if let Some(output_flow @ (PinFlow::Stream | PinFlow::Trigger)) = output.flow
        && input
            .input_mode
            .is_some_and(NodeInputMode::is_handed_to_its_node)
    {
        return PinLinkVerdict {
            outcome: PinLinkOutcome::Refused(Box::new(
                PinLinkRefusal::ProjectIntoAValueOnlyInput {
                    output: output.into(),
                    output_flow,
                    node_name: input.end.node_name.to_owned(),
                    input_name: input.end.port_name.to_owned(),
                },
            )),
            warnings: Vec::new(),
        };
    }
    let input = input.end;
    let meanings_differ =
        differing_meanings(output.meaning, input.meaning).map(|(output_meaning, input_meaning)| {
            PinLinkWarning::MeaningsDiffer {
                output_meaning,
                input_meaning,
            }
        });
    if let Some(direct) = direct_link_between(output.pin_type, input.pin_type) {
        if let (Some(output_meaning), Some(input_meaning)) = (output.meaning, input.meaning)
            && output_meaning != input_meaning
        {
            let conversions_that_bridge: Vec<PinConversion> = conversions
                .iter()
                .filter(|conversion| {
                    conversion.converts_one_meaning_into_the_other(output_meaning, input_meaning)
                        && direct_link_between(output.pin_type, &conversion.input_pin_type)
                            .is_some()
                        && direct_link_between(&conversion.output_pin_type, input.pin_type)
                            .is_some()
                })
                .cloned()
                .collect();
            if !conversions_that_bridge.is_empty() {
                return PinLinkVerdict {
                    outcome: PinLinkOutcome::Refused(Box::new(
                        PinLinkRefusal::MeaningsNeedAConversion {
                            output: output.into(),
                            input: input.into(),
                            conversions_that_bridge,
                        },
                    )),
                    warnings: Vec::new(),
                };
            }
        }
        let mut warnings = direct.warnings;
        warnings.extend(meanings_differ);
        return PinLinkVerdict {
            outcome: match direct.free_conversion {
                None => PinLinkOutcome::Connects,
                Some(free_conversion) => {
                    PinLinkOutcome::ConnectsWithFreeConversion(free_conversion)
                }
            },
            warnings,
        };
    }
    let bridging: Vec<BridgingConversion<'_>> = conversions
        .iter()
        .filter(|conversion| conversion.converts_between_meanings(output.meaning, input.meaning))
        .filter_map(|conversion| {
            let picked = conversion.output_picked_for(input.pin_type)?;
            Some(BridgingConversion {
                conversion,
                into_it: direct_link_between(output.pin_type, &conversion.input_pin_type)?,
                out_of_it: direct_link_between(&picked.output_pin_type, input.pin_type)?,
                picked,
            })
        })
        .collect();
    let refusal = PinLinkRefusal::PinTypesDoNotConnect {
        output: output.into(),
        input: input.into(),
        conversions_that_bridge: bridging
            .iter()
            .map(|bridging| bridging.conversion.clone())
            .collect(),
    };
    let mut insertable = bridging
        .into_iter()
        .filter(|bridging| bridging.conversion.may_be_inserted());
    match (insertable.next(), insertable.next()) {
        (Some(only_one), None) => {
            let mut warnings = only_one.into_it.warnings;
            warnings.extend(only_one.out_of_it.warnings);
            warnings.extend(meanings_differ);
            PinLinkVerdict {
                outcome: PinLinkOutcome::ConnectsThroughConvertNode(Box::new(
                    ConvertNodeToInsert {
                        conversion: only_one.conversion.clone(),
                        input_values: only_one.picked.input_values,
                        output_pin_type: only_one.picked.output_pin_type,
                        refusal_without_it: refusal,
                    },
                )),
                warnings,
            }
        }
        _ => PinLinkVerdict {
            outcome: PinLinkOutcome::Refused(Box::new(refusal)),
            warnings: Vec::new(),
        },
    }
}

/// A conversion that bridges two ends, with the direct link into it and out of it, and what it
/// picks to feed the input.
struct BridgingConversion<'conversion> {
    conversion: &'conversion PinConversion,
    into_it: DirectPinLink,
    out_of_it: DirectPinLink,
    picked: PinConversionOutputPicked,
}

/// A link a direct rule makes: as it is, or through a free conversion, with what it warns of.
struct DirectPinLink {
    free_conversion: Option<FreePinConversion>,
    warnings: Vec<PinLinkWarning>,
}

impl DirectPinLink {
    fn as_it_is() -> Self {
        Self {
            free_conversion: None,
            warnings: Vec::new(),
        }
    }

    fn warning(warning: PinLinkWarning) -> Self {
        Self {
            free_conversion: None,
            warnings: vec![warning],
        }
    }

    fn converting(free_conversion: FreePinConversion) -> Self {
        Self {
            free_conversion: Some(free_conversion),
            warnings: Vec::new(),
        }
    }
}

/// Whether a value of `output` is a value of `input` with nothing converted: a link between them
/// connects as it is, or both are numbers of one type, whatever size each states.
pub(super) fn takes_as_it_is(output: &PinType, input: &PinType) -> bool {
    (output.is_a_number() && output.built_in_name() == input.built_in_name())
        || direct_link_between(output, input).is_some_and(|direct| direct.free_conversion.is_none())
}

/// How an output of `output` connects to an input of `input` with nothing between them.
fn direct_link_between(output: &PinType, input: &PinType) -> Option<DirectPinLink> {
    use FreePinConversion::{
        BetweenNumbers, BetweenVectors, MenuOptionNameAsString, NumberSpreadOverColor,
        NumberSpreadOverVector, VectorIntoColor,
    };
    if !output.takes_a_wire() || !input.takes_a_wire() {
        return None;
    }
    match (output, input) {
        (
            PinType::Texture {
                pixel_formats: output_formats,
            },
            PinType::Texture {
                pixel_formats: input_formats,
            },
        ) => {
            if output_formats.is_empty() && !input_formats.is_empty() {
                Some(DirectPinLink::warning(
                    PinLinkWarning::TextureOutputStatesNoFormat,
                ))
            } else if every_one_is_taken(output_formats, input_formats) {
                Some(DirectPinLink::as_it_is())
            } else {
                None
            }
        }
        (
            PinType::EncodedVideo {
                codecs: output_codecs,
            },
            PinType::EncodedVideo {
                codecs: input_codecs,
            },
        )
        | (
            PinType::EncodedAudio {
                codecs: output_codecs,
            },
            PinType::EncodedAudio {
                codecs: input_codecs,
            },
        ) => states_only_what_the_input_takes(output_codecs, input_codecs),
        (
            PinType::Asset {
                media: output_media,
            },
            PinType::Asset { media: input_media },
        ) => states_only_what_the_input_takes(output_media, input_media),
        (
            PinType::Menu {
                option_names: output_options,
            },
            PinType::Menu {
                option_names: input_options,
            },
        ) => {
            let not_listed: Vec<String> = the_ones_not_held(output_options, input_options)
                .cloned()
                .collect();
            if not_listed.is_empty() {
                Some(DirectPinLink::as_it_is())
            } else {
                Some(DirectPinLink::warning(
                    PinLinkWarning::MenuOptionsTheInputDoesNotList {
                        option_names: not_listed,
                    },
                ))
            }
        }
        _ if holds_what_the_input_asks_for(output, input) => {
            let mut warnings = Vec::new();
            warn_of_member_meanings_that_differ(output, input, "", &mut warnings);
            Some(DirectPinLink {
                free_conversion: None,
                warnings,
            })
        }
        (output_number, input_number)
            if output_number.is_a_number() && input_number.is_a_number() =>
        {
            Some(DirectPinLink::converting(BetweenNumbers))
        }
        (PinType::Vector { .. }, PinType::Vector { .. }) => {
            Some(DirectPinLink::converting(BetweenVectors))
        }
        (PinType::Vector { .. }, PinType::Color {}) => Some(DirectPinLink {
            free_conversion: Some(VectorIntoColor),
            warnings: vec![PinLinkWarning::VectorReadAsAColor],
        }),
        (number, PinType::Vector { .. }) if number.is_a_number() => {
            Some(DirectPinLink::converting(NumberSpreadOverVector))
        }
        (number, PinType::Color {}) if number.is_a_number() => {
            Some(DirectPinLink::converting(NumberSpreadOverColor))
        }
        (PinType::Menu { .. }, PinType::String {}) => {
            Some(DirectPinLink::converting(MenuOptionNameAsString))
        }
        _ => None,
    }
}

/// The two meanings, when both ends state one and they differ.
fn differing_meanings(output: Option<&str>, input: Option<&str>) -> Option<(String, String)> {
    match (output, input) {
        (Some(output), Some(input)) if output != input => {
            Some((output.to_owned(), input.to_owned()))
        }
        _ => None,
    }
}

/// Push a warning for each bundle member, at any depth, whose two meanings differ.
fn warn_of_member_meanings_that_differ(
    output: &PinType,
    input: &PinType,
    path: &str,
    warnings: &mut Vec<PinLinkWarning>,
) {
    match (output, input) {
        (
            PinType::Bundle {
                members: output, ..
            },
            PinType::Bundle { members: input, .. },
        ) => {
            for (output_member, input_member) in members_the_input_asks_for_paired(output, input)
                .into_iter()
                .flatten()
            {
                let member_name = format!("{path}{}", output_member.name);
                if let Some((output_meaning, input_meaning)) = differing_meanings(
                    output_member.meaning.as_deref(),
                    input_member.meaning.as_deref(),
                ) {
                    warnings.push(PinLinkWarning::MemberMeaningsDiffer {
                        member_name: member_name.clone(),
                        output_meaning,
                        input_meaning,
                    });
                }
                warn_of_member_meanings_that_differ(
                    &output_member.member_type,
                    &input_member.member_type,
                    &format!("{member_name}."),
                    warnings,
                );
            }
        }
        (
            PinType::ListOf {
                element_type: output,
            },
            PinType::ListOf {
                element_type: input,
            },
        ) => {
            warn_of_member_meanings_that_differ(output, input, path, warnings);
        }
        _ => {}
    }
}

/// Each member `input` asks for beside the member of `output` of its name, in `input`'s order;
/// `None` unless each name `input` asks for is named once by `input` and once by `output`.
fn members_the_input_asks_for_paired<'members>(
    output: &'members [BundleMember],
    input: &'members [BundleMember],
) -> Option<Vec<(&'members BundleMember, &'members BundleMember)>> {
    input
        .iter()
        .map(|input_member| {
            let named_once_by = |members: &'members [BundleMember]| {
                let mut named = members
                    .iter()
                    .filter(|member| member.name == input_member.name);
                match (named.next(), named.next()) {
                    (Some(member), None) => Some(member),
                    _ => None,
                }
            };
            named_once_by(input)?;
            Some((named_once_by(output)?, input_member))
        })
        .collect()
}

/// Whether an output of `output` holds what an input of `input` asks for, at any depth, as it
/// is: the same type, but that a bundle output may hold members the input does not ask for, and
/// that a member's meaning is not compared. Each member the input asks for is matched by name
/// and compared by type.
fn holds_what_the_input_asks_for(output: &PinType, input: &PinType) -> bool {
    match (output, input) {
        (
            PinType::Bundle {
                members: output, ..
            },
            PinType::Bundle { members: input, .. },
        ) => members_the_input_asks_for_paired(output, input).is_some_and(|pairs| {
            pairs.into_iter().all(|(output, input)| {
                holds_what_the_input_asks_for(&output.member_type, &input.member_type)
            })
        }),
        (
            PinType::ListOf {
                element_type: output,
            },
            PinType::ListOf {
                element_type: input,
            },
        ) => holds_what_the_input_asks_for(output, input),
        (
            PinType::Connection {
                connection_type: output,
                ..
            },
            PinType::Connection {
                connection_type: input,
                ..
            },
        ) => output == input,
        _ => output == input,
    }
}

/// Why a bundle output of `output` does not hold what a bundle input of `input` asks for, member
/// by member: each member the input asks for that the output does not hold, or holds under
/// another type. Empty for two types that are no bundles, nor Lists of them.
fn members_the_output_does_not_hold(output: &PinType, input: &PinType, path: &str) -> Vec<String> {
    match (output, input) {
        (
            PinType::Bundle {
                members: output, ..
            },
            PinType::Bundle { members: input, .. },
        ) => input
            .iter()
            .enumerate()
            .flat_map(|(place, input_member)| {
                let member_name = format!("{path}{}", input_member.name);
                let named_earlier = input[..place]
                    .iter()
                    .any(|member| member.name == input_member.name);
                let named_later = input[place + 1..]
                    .iter()
                    .any(|member| member.name == input_member.name);
                let mut output_named = output
                    .iter()
                    .filter(|member| member.name == input_member.name);
                match (output_named.next(), output_named.next()) {
                    _ if named_earlier => Vec::new(),
                    _ if named_later => vec![format!(
                        "member `{member_name}`, which the input names more than once"
                    )],
                    (None, _) => vec![format!(
                        "member `{member_name}`, which the output does not hold"
                    )],
                    (Some(_), Some(_)) => vec![format!(
                        "member `{member_name}`, which the output names more than once"
                    )],
                    (Some(output_member), None) => {
                        let inner = members_the_output_does_not_hold(
                            &output_member.member_type,
                            &input_member.member_type,
                            &format!("{member_name}."),
                        );
                        if !inner.is_empty() {
                            inner
                        } else if holds_what_the_input_asks_for(
                            &output_member.member_type,
                            &input_member.member_type,
                        ) {
                            Vec::new()
                        } else {
                            vec![format!(
                                "member `{member_name}` as {}, which the output holds as {}",
                                input_member.member_type, output_member.member_type
                            )]
                        }
                    }
                }
            })
            .collect(),
        (
            PinType::ListOf {
                element_type: output,
            },
            PinType::ListOf {
                element_type: input,
            },
        ) => members_the_output_does_not_hold(output, input, path),
        _ => Vec::new(),
    }
}

/// Whether every one `output` states is one `input` takes, or `input` takes any by stating none.
fn every_one_is_taken<T: PartialEq>(output: &[T], input: &[T]) -> bool {
    the_ones_not_taken(output, input).next().is_none()
}

/// A direct link when the input takes any, or the output states some and each is one it takes.
fn states_only_what_the_input_takes<T: PartialEq>(
    output: &[T],
    input: &[T],
) -> Option<DirectPinLink> {
    (input.is_empty() || (!output.is_empty() && every_one_is_taken(output, input)))
        .then(DirectPinLink::as_it_is)
}
