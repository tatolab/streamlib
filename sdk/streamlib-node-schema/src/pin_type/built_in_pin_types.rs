// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use serde::{Deserialize, Serialize};

use super::{PinFlow, PinType};

/// Declares [`BuiltInPinTypeName`] and its [`BuiltInPinTypeName::EVERY_NAME`] from one list, so
/// a name cannot be declared without being listed.
macro_rules! built_in_pin_type_names {
    ($($name:ident),+ $(,)?) => {
        /// The name of each built-in pin type: the `type` tag of its [`PinType`].
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum BuiltInPinTypeName {
            $($name),+
        }

        impl BuiltInPinTypeName {
            /// Every name, in the order the contract lists the rows.
            pub const EVERY_NAME: [Self; [$(Self::$name),+].len()] = [$(Self::$name),+];
        }
    };
}

built_in_pin_type_names![
    Boolean,
    Integer,
    Float,
    String,
    Menu,
    Color,
    Vector,
    Rectangle,
    Transform,
    Texture,
    Audio,
    EncodedVideo,
    EncodedAudio,
    Tensor,
    Asset,
    Trigger,
    ListOf,
    Bundle,
    Named,
    Connection,
    NodeReference,
    PinTypeChoice,
];

impl PinType {
    /// The name of the built-in type this is.
    pub fn built_in_name(&self) -> BuiltInPinTypeName {
        match self {
            Self::Boolean {} => BuiltInPinTypeName::Boolean,
            Self::Integer { .. } => BuiltInPinTypeName::Integer,
            Self::Float { .. } => BuiltInPinTypeName::Float,
            Self::String {} => BuiltInPinTypeName::String,
            Self::Menu { .. } => BuiltInPinTypeName::Menu,
            Self::Color {} => BuiltInPinTypeName::Color,
            Self::Vector { .. } => BuiltInPinTypeName::Vector,
            Self::Rectangle {} => BuiltInPinTypeName::Rectangle,
            Self::Transform {} => BuiltInPinTypeName::Transform,
            Self::Texture { .. } => BuiltInPinTypeName::Texture,
            Self::Audio {} => BuiltInPinTypeName::Audio,
            Self::EncodedVideo { .. } => BuiltInPinTypeName::EncodedVideo,
            Self::EncodedAudio { .. } => BuiltInPinTypeName::EncodedAudio,
            Self::Tensor {} => BuiltInPinTypeName::Tensor,
            Self::Asset { .. } => BuiltInPinTypeName::Asset,
            Self::Trigger {} => BuiltInPinTypeName::Trigger,
            Self::ListOf { .. } => BuiltInPinTypeName::ListOf,
            Self::Bundle { .. } => BuiltInPinTypeName::Bundle,
            Self::Named { .. } => BuiltInPinTypeName::Named,
            Self::Connection { .. } => BuiltInPinTypeName::Connection,
            Self::NodeReference { .. } => BuiltInPinTypeName::NodeReference,
            Self::PinTypeChoice { .. } => BuiltInPinTypeName::PinTypeChoice,
        }
    }

    /// Whether this is a Connection, whose wire brings a node and carries no data.
    pub fn is_a_connection(&self) -> bool {
        matches!(self, Self::Connection { .. })
    }

    /// Whether a link may end at a pin of this type; the rows of the two that never may say so.
    pub fn takes_a_wire(&self) -> bool {
        !matches!(
            self,
            Self::NodeReference { .. } | Self::PinTypeChoice { .. }
        )
    }

    /// Whether this is a Boolean, an Integer or a Float, each a message of one number.
    pub(crate) fn is_a_number(&self) -> bool {
        matches!(
            self,
            Self::Boolean {} | Self::Integer { .. } | Self::Float { .. }
        )
    }
}

/// An annotation a pin of a type may state, by its key in [`super::PinAnnotations`].
///
/// A later runtime may add one, which a client of an earlier revision passes over.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[schemars(extend("x-may-grow" = true))]
#[serde(rename_all = "snake_case")]
pub enum PinAnnotationName {
    /// The lowest and highest number it holds.
    Range,
    /// The step a control moves a number by.
    Step,
    /// The unit a number is in.
    Unit,
    /// What its value stands for.
    Meaning,
    /// The control that edits or shows it.
    Control,
    /// The frame rate a Texture output's stream has.
    FrameRate,
    /// The sample rate an Audio output's stream has.
    SampleRate,
    /// The sample type an Audio output's stream has.
    SampleType,
    /// Where a Tensor output's values live.
    Residency,
    /// That a String holds the UUID of one of the project's assets.
    ProjectAsset,
    /// That the input is part of the picture's finish, with the value of the input that turns it off.
    FinishOff,
}

/// One built-in pin type, as the contract states it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinTypeDescription {
    /// Its name.
    pub name: BuiltInPinTypeName,
    /// The words a person reads for it.
    pub label: &'static str,
    /// What it carries, in a sentence or two.
    pub documentation: &'static str,
    /// The flows a pin of it may state, its default first.
    pub flows: &'static [PinFlow],
    /// The annotations a pin of it may state.
    pub annotations: &'static [PinAnnotationName],
    /// Each way a Python declaration writes it, as the authoring surface spells it.
    pub python_forms: &'static [&'static str],
    /// How the TypeScript SDK writes it: its name as a string literal.
    pub typescript_form: &'static str,
}

use PinAnnotationName::{
    Control, FinishOff, FrameRate, Meaning, ProjectAsset, Range, Residency, SampleRate, SampleType,
    Step, Unit,
};

const VALUE_THEN_STREAM: &[PinFlow] = &[PinFlow::Value, PinFlow::Stream];
const STREAM_THEN_VALUE: &[PinFlow] = &[PinFlow::Stream, PinFlow::Value];
const STREAM_ONLY: &[PinFlow] = &[PinFlow::Stream];
const VALUE_ONLY: &[PinFlow] = &[PinFlow::Value];
const TRIGGER_ONLY: &[PinFlow] = &[PinFlow::Trigger];

const NUMBER_ANNOTATIONS: &[PinAnnotationName] = &[Range, Step, Unit, Meaning, Control, FinishOff];
const VALUE_ANNOTATIONS: &[PinAnnotationName] = &[Meaning, Control];
/// The annotations of a Boolean or a Menu, whose finish-off value is one of its own values.
const SWITCHED_VALUE_ANNOTATIONS: &[PinAnnotationName] = &[Meaning, Control, FinishOff];
const STRING_ANNOTATIONS: &[PinAnnotationName] = &[Meaning, Control, ProjectAsset];
const MEANING_ONLY: &[PinAnnotationName] = &[Meaning];

/// One row per built-in pin type, in [`BuiltInPinTypeName::EVERY_NAME`] order.
pub fn built_in_pin_types() -> [PinTypeDescription; BuiltInPinTypeName::EVERY_NAME.len()] {
    BuiltInPinTypeName::EVERY_NAME.map(built_in_pin_type)
}

/// The row of one built-in pin type.
pub fn built_in_pin_type(name: BuiltInPinTypeName) -> PinTypeDescription {
    let row = |label,
               documentation,
               flows,
               annotations,
               python_forms: &'static [&'static str],
               typescript_form| {
        PinTypeDescription {
            name,
            label,
            documentation,
            flows,
            annotations,
            python_forms,
            typescript_form,
        }
    };
    match name {
        BuiltInPinTypeName::Boolean => row(
            "Boolean",
            "True or false.",
            VALUE_THEN_STREAM,
            SWITCHED_VALUE_ANNOTATIONS,
            &["bool"],
            "\"boolean\"",
        ),
        BuiltInPinTypeName::Integer => row(
            "Integer",
            "A whole number, exact to 2^53, or within the exact size the type states.",
            VALUE_THEN_STREAM,
            NUMBER_ANNOTATIONS,
            &[
                "int", "Int8", "Int16", "Int32", "Int64", "UInt8", "UInt16", "UInt32", "UInt64",
            ],
            "\"integer\"",
        ),
        BuiltInPinTypeName::Float => row(
            "Float",
            "A number, held as a 64-bit float unless the type states a size.",
            VALUE_THEN_STREAM,
            NUMBER_ANNOTATIONS,
            &["float", "Float32", "Float64"],
            "\"float\"",
        ),
        BuiltInPinTypeName::String => row(
            "String",
            "Text.",
            VALUE_THEN_STREAM,
            STRING_ANNOTATIONS,
            &["str"],
            "\"string\"",
        ),
        BuiltInPinTypeName::Menu => row(
            "Menu",
            "One of a fixed list of option names.",
            VALUE_THEN_STREAM,
            SWITCHED_VALUE_ANNOTATIONS,
            &["Literal"],
            "\"menu\"",
        ),
        BuiltInPinTypeName::Color => row(
            "Color",
            "An sRGB colour with alpha, four numbers from 0 to 1.",
            VALUE_THEN_STREAM,
            VALUE_ANNOTATIONS,
            &["Color"],
            "\"color\"",
        ),
        BuiltInPinTypeName::Vector => row(
            "Vector",
            "Two, three or four numbers, named x, y, z and w.",
            VALUE_THEN_STREAM,
            VALUE_ANNOTATIONS,
            &["Vector2", "Vector3", "Vector4"],
            "\"vector\"",
        ),
        BuiltInPinTypeName::Rectangle => row(
            "Rectangle",
            "A rectangle by its left and top edges, width and height.",
            VALUE_THEN_STREAM,
            VALUE_ANNOTATIONS,
            &["Rectangle"],
            "\"rectangle\"",
        ),
        BuiltInPinTypeName::Transform => row(
            "Transform",
            "A 4 by 4 matrix, row by row.",
            VALUE_THEN_STREAM,
            VALUE_ANNOTATIONS,
            &["Transform"],
            "\"transform\"",
        ),
        BuiltInPinTypeName::Texture => row(
            "Texture",
            "A GPU picture, in one of the pixel formats the type states.",
            STREAM_THEN_VALUE,
            &[FrameRate, Meaning, Control],
            &["Texture"],
            "\"texture\"",
        ),
        BuiltInPinTypeName::Audio => row(
            "Audio",
            "A stream of audio samples.",
            STREAM_ONLY,
            &[SampleRate, SampleType, Meaning, Control],
            &["Audio"],
            "\"audio\"",
        ),
        BuiltInPinTypeName::EncodedVideo => row(
            "Encoded video",
            "Encoded video, one access unit per message, in one of the codecs the type states.",
            STREAM_ONLY,
            MEANING_ONLY,
            &["EncodedVideo"],
            "\"encoded_video\"",
        ),
        BuiltInPinTypeName::EncodedAudio => row(
            "Encoded audio",
            "Encoded audio, one packet per message, in one of the codecs the type states.",
            STREAM_ONLY,
            MEANING_ONLY,
            &["EncodedAudio"],
            "\"encoded_audio\"",
        ),
        BuiltInPinTypeName::Tensor => row(
            "Tensor",
            "An array of numbers with a shape.",
            STREAM_THEN_VALUE,
            &[Residency, Meaning],
            &["Tensor"],
            "\"tensor\"",
        ),
        BuiltInPinTypeName::Asset => row(
            "Asset",
            "One of the project's assets, of the media the type states.",
            VALUE_THEN_STREAM,
            VALUE_ANNOTATIONS,
            &["Asset"],
            "\"asset\"",
        ),
        BuiltInPinTypeName::Trigger => row(
            "Trigger",
            "An event with no payload; its message's timestamp is the event.",
            TRIGGER_ONLY,
            VALUE_ANNOTATIONS,
            &["Trigger"],
            "\"trigger\"",
        ),
        BuiltInPinTypeName::ListOf => row(
            "List",
            "A list of values of the one type it names.",
            VALUE_THEN_STREAM,
            VALUE_ANNOTATIONS,
            &["list"],
            "\"list_of\"",
        ),
        BuiltInPinTypeName::Bundle => row(
            "Bundle",
            "Named members, each of its own type, carried as one message. It has no name of its \
             own: two bundles with the same members are one type.",
            VALUE_THEN_STREAM,
            MEANING_ONLY,
            &["dataclass"],
            "\"bundle\"",
        ),
        BuiltInPinTypeName::Named => row(
            "Named type",
            "A type a module declares by its class, carried as the bytes that class packs.",
            STREAM_THEN_VALUE,
            MEANING_ONLY,
            &["named_pin_type"],
            "\"named\"",
        ),
        BuiltInPinTypeName::Connection => row(
            "Connection",
            "A node given out on a wire, a module's class naming its kind: an output gives out \
             its own node, and an input takes the node its wire comes from. It carries no data.",
            VALUE_ONLY,
            &[],
            &["connection_type"],
            "\"connection\"",
        ),
        BuiltInPinTypeName::NodeReference => row(
            "Node reference",
            "An input naming another node of the graph. It never takes a wire.",
            VALUE_ONLY,
            &[],
            &["NodeReference"],
            "\"node_reference\"",
        ),
        BuiltInPinTypeName::PinTypeChoice => row(
            "Pin type choice",
            "An input that chooses another port's pin type; its value is a pin type. It never \
             takes a wire.",
            VALUE_ONLY,
            &[],
            &["PinTypeChoice"],
            "\"pin_type_choice\"",
        ),
    }
}

impl BuiltInPinTypeName {
    /// How a node declares a pin of this type where the type is built from another, a List of
    /// an element or a bundle of members; `None` for every type a name alone declares.
    pub fn how_to_declare(self) -> Option<&'static str> {
        match self {
            Self::ListOf => Some(
                "Annotate the pin `list[<element>]` in a Python declaration, as `list[float]`; \
                 its pin type is `{\"type\": \"list_of\", \"element_type\": <element's pin \
                 type>}`. Each element is of the one type it names.",
            ),
            Self::Bundle => Some(
                "Annotate the pin with a `@dataclass` whose fields are the members, each \
                 annotated with its own pin type and given a default where it may be left out; \
                 its pin type is `{\"type\": \"bundle\", \"members\": [...]}`. The class \
                 names nothing: a port of it is described member by member, and any two \
                 bundles with the same members connect.",
            ),
            Self::Boolean
            | Self::Integer
            | Self::Float
            | Self::String
            | Self::Menu
            | Self::Color
            | Self::Vector
            | Self::Rectangle
            | Self::Transform
            | Self::Texture
            | Self::Audio
            | Self::EncodedVideo
            | Self::EncodedAudio
            | Self::Tensor
            | Self::Asset
            | Self::Trigger
            | Self::Named
            | Self::Connection
            | Self::NodeReference
            | Self::PinTypeChoice => None,
        }
    }
}

impl BuiltInPinTypeName {
    /// The JSON Schema of the type's stored value, reading on its own outside the contract:
    /// every type it names written in place, and a type that names itself, as a pin type
    /// does, under the schema's own `$defs`; `None` for a type that stores no value.
    pub fn value_json_schema_on_its_own(self) -> Option<serde_json::Value> {
        let mut generator = schemars::generate::SchemaSettings::draft2020_12()
            .with(|settings| settings.inline_subschemas = true)
            .into_generator();
        let mut schema = self.value_json_schema(&mut generator)?.to_value();
        let definitions = generator.take_definitions(true);
        if !definitions.is_empty()
            && let Some(schema) = schema.as_object_mut()
        {
            schema.insert("$defs".to_owned(), serde_json::Value::Object(definitions));
        }
        Some(schema)
    }

    /// The JSON Schema of the type's stored value, its named types added to `generator`'s
    /// definitions; `None` for a type that stores no value.
    pub fn value_json_schema(
        self,
        generator: &mut schemars::SchemaGenerator,
    ) -> Option<schemars::Schema> {
        use super::stored_pin_values::{
            AssetPinValue, BooleanPinValue, BundlePinValue, ColorPinValue, FloatPinValue,
            IntegerPinValue, ListPinValue, MenuPinValue, RectanglePinValue, StringPinValue,
            TransformPinValue, VectorPinValue,
        };
        match self {
            Self::Boolean => Some(generator.subschema_for::<BooleanPinValue>()),
            Self::Integer => Some(generator.subschema_for::<IntegerPinValue>()),
            Self::Float => Some(generator.subschema_for::<FloatPinValue>()),
            Self::String => Some(generator.subschema_for::<StringPinValue>()),
            Self::Menu => Some(generator.subschema_for::<MenuPinValue>()),
            Self::Color => Some(generator.subschema_for::<ColorPinValue>()),
            Self::Vector => Some(generator.subschema_for::<VectorPinValue>()),
            Self::Rectangle => Some(generator.subschema_for::<RectanglePinValue>()),
            Self::Transform => Some(generator.subschema_for::<TransformPinValue>()),
            Self::Asset => Some(generator.subschema_for::<AssetPinValue>()),
            Self::ListOf => Some(generator.subschema_for::<ListPinValue>()),
            Self::Bundle => Some(generator.subschema_for::<BundlePinValue>()),
            Self::NodeReference => Some(generator.subschema_for::<crate::NodeReferenceInConfig>()),
            Self::PinTypeChoice => Some(generator.subschema_for::<PinType>()),
            Self::Texture
            | Self::Audio
            | Self::EncodedVideo
            | Self::EncodedAudio
            | Self::Tensor
            | Self::Trigger
            | Self::Named
            | Self::Connection => None,
        }
    }
}

/// A closed set of names, as the contract writes one: a `oneOf` of string `const`s, each
/// described by its row's documentation.
impl schemars::JsonSchema for BuiltInPinTypeName {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "BuiltInPinTypeName".into()
    }

    fn json_schema(_generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        let names: Vec<serde_json::Value> = Self::EVERY_NAME
            .iter()
            .map(|name| {
                serde_json::json!({
                    "type": "string",
                    "const": name,
                    "description": built_in_pin_type(*name).documentation,
                })
            })
            .collect();
        schemars::json_schema!({
            "oneOf": names,
            "description": "The name of a built-in pin type: the `type` tag of its pin type.",
        })
    }
}
