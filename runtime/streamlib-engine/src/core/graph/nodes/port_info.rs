// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use serde::{Deserialize, Serialize};

/// Metadata about a port (input or output).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortInfo {
    pub name: String,
    /// Human-readable description declared alongside the port. Mirrors the
    /// field on [`crate::core::descriptors::PortDescriptor`].
    #[serde(default)]
    pub description: String,
    /// What a person calls the port, as its author sets it; `None` for a port called by its name.
    /// Mirrors the field on [`crate::core::descriptors::PortDescriptor`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default)]
    pub delivery_profile: Option<String>,
    /// Borrow quota declared by this input port, or `None` for the engine's
    /// default. Mirrors the field on
    /// [`crate::core::descriptors::PortDescriptor`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub borrow_quota: Option<usize>,
    /// Window contract declared by this audio input port, or `None`. Mirrors
    /// the field on [`crate::core::descriptors::PortDescriptor`]; absent from
    /// the rendering entirely on a port that declares none, so a contract-less
    /// port renders exactly what it always did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_window: Option<crate::core::descriptors::AudioWindowContract>,
    /// The value this input reads while nothing is linked into it and no pin
    /// value is set on its node. Mirrors the field on
    /// [`crate::core::descriptors::PortDescriptor`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin_default: Option<serde_json::Value>,
    /// The pin type this port carries, resolved from what its node type declares, and its
    /// flow; `None` on a port whose type its graph finds, from a link or a setting.
    #[serde(flatten)]
    pub pin: Option<crate::core::descriptors::ResolvedPin>,
    /// The pin type this port's node type declares, or how its graph finds it, and its flow;
    /// `None` on a port that declares no pin. Not rendered here: `graph` serves the type it
    /// resolves to.
    #[serde(skip)]
    pub declared_pin_type: Option<PinTypeAsDeclared>,
    /// Whether a value set live on this input is kept across the project's close and a restart of
    /// the runtime, or reset at the close. Mirrors the field on [`crate::core::descriptors::PortDescriptor`].
    #[serde(
        default,
        skip_serializing_if = "crate::core::descriptors::NodeValueLifetime::is_kept"
    )]
    pub lifetime: crate::core::descriptors::NodeValueLifetime,
    /// Names this port had before, each of which still finds it. Mirrors the declaration's on
    /// [`crate::core::descriptors::PortDescriptor`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub former_names: Vec<String>,
    /// Whether this input may hold no value, and then reads as nothing. Mirrors the
    /// declaration's on [`crate::core::descriptors::PortDescriptor`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub may_be_unset: bool,
    /// Whether this input takes a wire, a stored value, or both; `None` for an input port that
    /// takes a wire, and on every output port. Mirrors the field on
    /// [`crate::core::descriptors::PortDescriptor`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_mode: Option<crate::core::descriptors::NodeInputMode>,
    /// What this port's pin states besides its type, as its node type declares it or, on a
    /// `GraphInput`'s `value` input, as its settings state it: its range, step, unit, meaning and
    /// control among them. Not rendered here: `graph` renders it beside the port's pin type.
    #[serde(skip)]
    pub(crate) annotations: PortAnnotations,
}

/// What a port's pin states besides its type, compared number by number bit for bit, so a port
/// compares equal to itself.
#[derive(Debug, Clone, Default)]
pub(crate) struct PortAnnotations(pub(crate) crate::core::descriptors::PinAnnotations);

impl PartialEq for PortAnnotations {
    fn eq(&self, other: &Self) -> bool {
        let crate::core::descriptors::PinAnnotations {
            range,
            step,
            unit,
            meaning,
            control,
            frame_rate,
            sample_rate,
            sample_type,
            residency,
            project_asset,
            finish_off,
        } = &self.0;
        let crate::core::descriptors::PinAnnotations {
            range: other_range,
            step: other_step,
            unit: other_unit,
            meaning: other_meaning,
            control: other_control,
            frame_rate: other_frame_rate,
            sample_rate: other_sample_rate,
            sample_type: other_sample_type,
            residency: other_residency,
            project_asset: other_project_asset,
            finish_off: other_finish_off,
        } = &other.0;
        range.map(InputNumberRange) == other_range.map(InputNumberRange)
            && step.map(f64::to_bits) == other_step.map(f64::to_bits)
            && unit == other_unit
            && meaning == other_meaning
            && control == other_control
            && frame_rate == other_frame_rate
            && sample_rate == other_sample_rate
            && sample_type == other_sample_type
            && residency == other_residency
            && project_asset == other_project_asset
            && finish_off == other_finish_off
    }
}

impl Eq for PortAnnotations {}

/// The pin type a port's node type declares, or how its graph finds it: exactly one, one of
/// several, any, the type linked into an input, or the type a setting chooses; and its flow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinTypeAsDeclared {
    /// The type, or how it is found.
    pub pin_type: crate::core::descriptors::DeclaredPinType,
    /// How its messages are read.
    pub flow: crate::core::descriptors::PinFlow,
}

/// The lowest and highest number an input takes, compared bound by bound bit for bit.
#[derive(Debug, Clone, Copy)]
struct InputNumberRange(crate::core::descriptors::PinNumberRange);

impl InputNumberRange {
    /// Each bound's bits, the form two ranges are compared in.
    fn bounds_as_bits(&self) -> (Option<u64>, Option<u64>) {
        (
            self.0.minimum.map(f64::to_bits),
            self.0.maximum.map(f64::to_bits),
        )
    }
}

impl PartialEq for InputNumberRange {
    fn eq(&self, other: &Self) -> bool {
        self.bounds_as_bits() == other.bounds_as_bits()
    }
}

impl Eq for InputNumberRange {}

impl From<&crate::core::descriptors::PortDescriptor> for PortInfo {
    fn from(port: &crate::core::descriptors::PortDescriptor) -> Self {
        let declared_pin = port.declared_pin();
        Self {
            name: port.name.clone(),
            description: port.description.clone(),
            label: port.label.clone(),
            delivery_profile: port.delivery_profile.clone(),
            borrow_quota: port.borrow_quota,
            audio_window: port.audio_window.clone(),
            pin_default: port.pin_default.clone(),
            former_names: declared_pin
                .as_ref()
                .map(|declared| declared.former_names.clone())
                .unwrap_or_default(),
            may_be_unset: declared_pin
                .as_ref()
                .is_some_and(|declared| declared.may_be_unset),
            annotations: PortAnnotations(
                declared_pin
                    .as_ref()
                    .map(|declared| declared.annotations.clone())
                    .unwrap_or_default(),
            ),
            declared_pin_type: declared_pin.as_ref().map(|declared| PinTypeAsDeclared {
                pin_type: declared.pin_type.clone(),
                flow: declared.flow,
            }),
            pin: declared_pin.and_then(crate::core::descriptors::PinDeclaration::into_resolved),
            lifetime: port.lifetime,
            input_mode: port.input_mode,
        }
    }
}

impl PortInfo {
    /// A port named `name` that no node type declares, carrying `pin` when one is known, such as
    /// a port of a node whose node code did not describe it, held by the links and values its
    /// nodes have.
    pub(crate) fn declared_by_no_node_type(
        name: &str,
        pin: Option<crate::core::descriptors::ResolvedPin>,
    ) -> Self {
        Self {
            name: name.to_string(),
            description: String::new(),
            label: None,
            delivery_profile: None,
            borrow_quota: None,
            audio_window: None,
            pin_default: None,
            pin,
            declared_pin_type: None,
            lifetime: Default::default(),
            former_names: Vec::new(),
            may_be_unset: false,
            input_mode: None,
            annotations: PortAnnotations::default(),
        }
    }

    /// The lowest and highest number this input takes, as its pin states them; `None` when it
    /// states no range.
    pub fn range(&self) -> Option<crate::core::descriptors::PinNumberRange> {
        self.annotations.0.range
    }

    /// What this port's value stands for, as its pin states it, such as `frequency`; `None` when
    /// it states none.
    pub fn meaning(&self) -> Option<&str> {
        self.annotations.0.meaning.as_deref()
    }

    /// The frame rate this output's project has, stated or read from one of its node's settings,
    /// as its pin states it; `None` when it states none.
    pub fn stated_frame_rate(&self) -> Option<&crate::core::descriptors::ImageOutputPortFrameRate> {
        self.annotations.0.frame_rate.as_ref()
    }

    /// Whether a link may end at this input of a node of `node_type` declaring `pin_groups`: as
    /// the one rule [`crate::core::descriptors::an_input_takes_a_wire`] answers, save the count
    /// of one of `pin_groups`, whose slots follow only the value set on it, never a wire.
    pub(crate) fn takes_a_wire_on_a_node_of(
        &self,
        node_type: &crate::core::NodeClassImportPath,
        pin_groups: &[crate::core::descriptors::PinGroupDescriptor],
    ) -> bool {
        crate::core::descriptors::an_input_takes_a_wire(
            node_type,
            self.input_mode,
            self.pin.as_ref().map(|pin| &pin.pin_type),
        ) && !pin_groups
            .iter()
            .any(|group| group.is_counted_by(&self.name))
    }

    /// Whether the engine hands this input's value to its node, rather than delivering it.
    pub(crate) fn is_handed_to_its_node(&self) -> bool {
        self.input_mode
            .is_some_and(crate::core::descriptors::NodeInputMode::is_handed_to_its_node)
    }

    /// Whether this port is a Connection, whose wire brings a node and carries no data.
    pub fn takes_a_connection(&self) -> bool {
        self.pin
            .as_ref()
            .is_some_and(|pin| pin.pin_type.is_a_connection())
    }

    /// Whether this port is a Trigger, whose messages each carry an event and no value.
    pub fn is_a_trigger(&self) -> bool {
        self.pin
            .as_ref()
            .is_some_and(|pin| pin.flow == crate::core::descriptors::PinFlow::Trigger)
    }

    /// This port as it is typed while its node holds `input_values`, beside `inputs`, its node's
    /// inputs: a port whose type a setting chooses carries the type that setting holds, else its
    /// default; any other port, or one whose setting chooses nothing yet, as it is.
    pub fn typed_by_its_setting_in(
        &self,
        inputs: &[PortInfo],
        input_values: &serde_json::Map<String, serde_json::Value>,
    ) -> std::borrow::Cow<'_, PortInfo> {
        let Some(PinTypeAsDeclared {
            pin_type: crate::core::descriptors::DeclaredPinType::SetByInput { input_name },
            flow,
        }) = &self.declared_pin_type
        else {
            return std::borrow::Cow::Borrowed(self);
        };
        let chosen = inputs
            .iter()
            .find(|setting| &setting.name == input_name)
            .and_then(|setting| {
                input_values
                    .get(&setting.name)
                    .or(setting.pin_default.as_ref())
            })
            .and_then(|held| {
                serde_json::from_value::<crate::core::descriptors::PinType>(held.clone()).ok()
            });
        match chosen {
            Some(pin_type) => std::borrow::Cow::Owned(PortInfo {
                pin: Some(crate::core::descriptors::ResolvedPin {
                    pin_type,
                    flow: *flow,
                }),
                ..self.clone()
            }),
            None => std::borrow::Cow::Borrowed(self),
        }
    }

    /// The value `value` taken as this input's stored value, or what it takes instead, by the
    /// pin it declares; `None` for a port that names no pin type.
    pub fn check_value(
        &self,
        value: &serde_json::Value,
    ) -> Option<Result<(), crate::core::descriptors::PinValueNotTaken>> {
        let pin = self.pin.as_ref()?;
        if value.is_null() && self.may_be_unset {
            return Some(Ok(()));
        }
        Some(pin.pin_type.check_value(value))
    }
}

impl PortInfo {
    /// Whether `other` is the input of the same name that takes the values this one takes: its
    /// pin type and how its graph finds it, its range, its input mode, its lifetime
    /// and whether it may be unset, whatever its description.
    pub(crate) fn takes_the_values_it_takes(&self, other: &PortInfo) -> bool {
        self.name == other.name
            && self.pin == other.pin
            && self.declared_pin_type == other.declared_pin_type
            && self.range().map(InputNumberRange) == other.range().map(InputNumberRange)
            && self.input_mode == other.input_mode
            && self.lifetime == other.lifetime
            && self.may_be_unset == other.may_be_unset
    }
}
