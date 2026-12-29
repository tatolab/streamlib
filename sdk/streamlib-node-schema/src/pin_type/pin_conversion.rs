// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::PinType;
use crate::NodeClassImportPath;
use crate::descriptors::{NodeDescriptor, PortDescriptor};
use crate::pin_type::NodeInputMode;

/// One pair of pins a node type of more pins states it converts between.
#[derive(
    Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
#[serde(deny_unknown_fields)]
pub struct PinsConvertedBetween {
    /// The input it converts; an input of a pin group is `<group>.<pin>`.
    pub input: String,
    /// The output it converts into; an output of a pin group is `<group>.<pin>`.
    pub output: String,
}

/// A node type's statement that it converts one of its inputs' type into one of its outputs'.
#[derive(Debug, Clone, PartialEq)]
pub struct PinConversion {
    /// The node type that converts.
    pub node_type: NodeClassImportPath,
    /// The input it converts: its one input that is no setting, or the one it names of several.
    pub input_port_name: String,
    /// The type that input takes.
    pub input_pin_type: PinType,
    /// What that input states its value stands for.
    pub input_meaning: Option<String>,
    /// The output it converts into: its one output, or the one it names of several.
    pub output_port_name: String,
    /// The type that output gives.
    pub output_pin_type: PinType,
    /// What that output states its value stands for.
    pub output_meaning: Option<String>,
    /// Whether the node type has other pins and names these two of them. Nothing places it by
    /// itself or casts a saved value with it; a refusal names it with the two pins to link.
    pub names_its_pins: bool,
    /// The settings it picks for the input its output feeds, when what its output gives
    /// follows a setting; `None` when its output gives `output_pin_type` whatever it holds.
    pub output_picked_for_the_input: Option<PinConversionOutputPick>,
    /// The function that casts one saved value its input takes into the value its output gives,
    /// with no project started: a host function, or one run of a module's function node out of
    /// project; `None` when it converts only inside a started project, as a module's node class or
    /// shader does.
    pub saved_value_cast: Option<PinConversionSavedValueCast>,
}

impl PinConversion {
    /// Whether a transaction's `connect` places a node of it, a built-in's, on a link it bridges.
    pub fn may_be_inserted(&self) -> bool {
        !self.names_its_pins && self.node_type.names_a_built_in_node()
    }

    /// Whether what it converts may carry what an output of `output_meaning` stands for, and
    /// gives what an input of `input_meaning` needs: an output that states another meaning than
    /// its input's is not converted by it, and one that gives a stated meaning feeds only an
    /// input stating that meaning.
    pub(super) fn converts_between_meanings(
        &self,
        output_meaning: Option<&str>,
        input_meaning: Option<&str>,
    ) -> bool {
        let takes_it = match (output_meaning, self.input_meaning.as_deref()) {
            (Some(output_meaning), Some(taken)) => output_meaning == taken,
            _ => true,
        };
        takes_it
            && (self.output_meaning.is_none() || self.output_meaning.as_deref() == input_meaning)
    }

    /// Whether it states that it converts what `output_meaning` stands for into what
    /// `input_meaning` stands for.
    pub(super) fn converts_one_meaning_into_the_other(
        &self,
        output_meaning: &str,
        input_meaning: &str,
    ) -> bool {
        self.input_meaning.as_deref() == Some(output_meaning)
            && self.output_meaning.as_deref() == Some(input_meaning)
    }

    /// The settings a node of it holds to feed an input of `input`, and the type its output then
    /// gives; `None` when no setting makes it give a type that input takes.
    pub fn output_picked_for(&self, input: &PinType) -> Option<PinConversionOutputPicked> {
        match self.output_picked_for_the_input {
            None => Some(PinConversionOutputPicked {
                input_values: serde_json::Map::new(),
                output_pin_type: self.output_pin_type.clone(),
            }),
            Some(PinConversionOutputPick { picked_for, .. }) => picked_for(input),
        }
    }

    /// The type a node of it gives on its output while it holds `held`, each setting by its
    /// input's name; `None` when its output gives `output_pin_type` whatever it holds, or `held`
    /// names no setting it takes.
    pub fn output_given_under(
        &self,
        held: &serde_json::Map<String, serde_json::Value>,
    ) -> Option<PinType> {
        let PinConversionOutputPick { given_under, .. } = self.output_picked_for_the_input?;
        given_under(held)
    }
}

/// The two functions a conversion whose output follows a setting supplies.
#[derive(Clone, Copy)]
pub struct PinConversionOutputPick {
    /// For the type of the input its output feeds, the settings it then holds and the type its
    /// output then gives; `None` when none of its settings gives a type that input takes.
    pub picked_for: fn(&PinType) -> Option<PinConversionOutputPicked>,
    /// For the settings a node of it holds, each by its input's name, the type its output gives;
    /// `None` when they name no setting it takes.
    pub given_under: fn(&serde_json::Map<String, serde_json::Value>) -> Option<PinType>,
}

impl std::fmt::Debug for PinConversionOutputPick {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("PinConversionOutputPick(..)")
    }
}

// `fn_addr_eq` compares addresses, so one function may compare unequal across codegen units.
impl PartialEq for PinConversionOutputPick {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::fn_addr_eq(self.picked_for, other.picked_for)
            && std::ptr::fn_addr_eq(self.given_under, other.given_under)
    }
}

/// What a conversion casts one saved value with, with no project started: a function of the
/// host's, or one run of a module's own conversion outside a project.
type SavedValueCastFunction = dyn Fn(&serde_json::Value, &PinType) -> Result<serde_json::Value, SavedValueNotCast>
    + Send
    + Sync;

/// Why a conversion's cast gives no value for a saved value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SavedValueNotCast {
    /// What casts it did not run with no project started, in words: the comp cannot run the
    /// conversion's body outside a project, or its run failed.
    DidNotRun(String),
    /// It ran and refused the value, in words.
    RefusedTheValue(String),
}

/// The function a conversion supplies that casts one saved value with no project started.
#[derive(Clone)]
pub struct PinConversionSavedValueCast {
    cast: std::sync::Arc<SavedValueCastFunction>,
    starts_a_process: bool,
}

impl PinConversionSavedValueCast {
    /// The cast `cast` makes: for a value the conversion's input takes and the type of the value
    /// to give, its output's type or a size of it, the value cast; why not when it gives none.
    pub fn new(
        cast: impl Fn(&serde_json::Value, &PinType) -> Result<serde_json::Value, SavedValueNotCast>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self {
            cast: std::sync::Arc::new(cast),
            starts_a_process: false,
        }
    }

    /// The cast `cast` makes, as [`Self::new`] does, by starting a process: a module's body run
    /// in the project's interpreter, which a caller holding a lock is not to wait on.
    pub fn that_starts_a_process(
        cast: impl Fn(&serde_json::Value, &PinType) -> Result<serde_json::Value, SavedValueNotCast>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self {
            starts_a_process: true,
            ..Self::new(cast)
        }
    }

    /// A cast that never runs, for a conversion the comp cannot run outside a project: why, in
    /// words.
    pub fn that_does_not_run(why: impl Into<String>) -> Self {
        let why = why.into();
        Self::new(move |_value, _into| Err(SavedValueNotCast::DidNotRun(why.clone())))
    }

    /// Whether the cast starts a process, as [`Self::that_starts_a_process`] makes one.
    pub fn starts_a_process(&self) -> bool {
        self.starts_a_process
    }

    /// `value`, a value the conversion's input takes, cast into a value of `into`; why not when
    /// it gives none.
    pub fn cast(
        &self,
        value: &serde_json::Value,
        into: &PinType,
    ) -> Result<serde_json::Value, SavedValueNotCast> {
        (self.cast)(value, into)
    }
}

impl std::fmt::Debug for PinConversionSavedValueCast {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("PinConversionSavedValueCast(..)")
    }
}

// Two casts are one when they share one function, as a clone of one does.
impl PartialEq for PinConversionSavedValueCast {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.cast, &other.cast)
    }
}

/// What a conversion picks to feed one input: the settings its node holds and the type its output
/// gives under them.
#[derive(Debug, Clone, PartialEq)]
pub struct PinConversionOutputPicked {
    /// Each setting picked, by its input's name, as the node's input values hold it.
    pub input_values: serde_json::Map<String, serde_json::Value>,
    /// The type the output gives under them.
    pub output_pin_type: PinType,
}

impl NodeDescriptor {
    /// Every conversion this node type states: the one of its one input into its one output,
    /// and one for each pair of its pins it names. Refused as [`Self::pin_conversion`] refuses,
    /// and for a pair naming a pin it does not have or one stating no one pin type.
    pub fn pin_conversions(&self) -> Result<Vec<PinConversion>, PinConversionRefusal> {
        let mut conversions: Vec<PinConversion> = self.pin_conversion()?.into_iter().collect();
        let with_a_slot_in_each_group = self.with_one_slot_in_each_pin_group();
        for PinsConvertedBetween { input, output } in &self.converts_between {
            let input =
                self.the_end_a_conversion_names("input", input, &with_a_slot_in_each_group.inputs)?;
            let output = self.the_end_a_conversion_names(
                "output",
                output,
                &with_a_slot_in_each_group.outputs,
            )?;
            conversions.push(PinConversion {
                node_type: self.node_class_import_path.clone(),
                input_port_name: input.port_name,
                input_pin_type: input.pin_type,
                input_meaning: input.meaning,
                output_port_name: output.port_name,
                output_pin_type: output.pin_type,
                output_meaning: output.meaning,
                names_its_pins: true,
                output_picked_for_the_input: None,
                saved_value_cast: None,
            });
        }
        Ok(conversions)
    }

    /// The pin `named` names among `ports`, which hold slot 0 of each pin group: a port of the
    /// node type, or, as `<group>.<pin>`, that slot's.
    fn the_end_a_conversion_names(
        &self,
        direction: &str,
        named: &str,
        ports: &[PortDescriptor],
    ) -> Result<EndOfAConversionNamed, PinConversionRefusal> {
        let refused = |why: String| PinConversionRefusal::OfAPairOfPins {
            node_type: self.node_class_import_path.clone(),
            why,
        };
        let port_name = named
            .split_once('.')
            .and_then(|(group, pin)| {
                let group = self
                    .pin_groups
                    .iter()
                    .find(|declared| declared.name == group)?;
                Some(group.slot_port_name(0, pin))
            })
            .unwrap_or_else(|| named.to_owned());
        let port = ports
            .iter()
            .find(|port| port.name == port_name)
            .ok_or_else(|| refused(format!("it has no {direction} `{named}`")))?;
        if direction == "input"
            && self
                .pin_groups
                .iter()
                .any(|group| group.is_counted_by(&port.name))
        {
            return Err(refused(format!(
                "its {direction} `{named}` counts the slots of its pin group, which takes no wire"
            )));
        }
        let resolved = port
            .declared_pin()
            .and_then(|declared| declared.into_resolved())
            .ok_or_else(|| refused(format!("its {direction} `{named}` states no one pin type")))?;
        if !resolved.pin_type.takes_a_wire() {
            return Err(refused(format!(
                "its {direction} `{named}` is a {}, which takes no wire",
                resolved.pin_type
            )));
        }
        Ok(EndOfAConversionNamed {
            port_name,
            pin_type: resolved.pin_type,
            meaning: meaning_of(port),
        })
    }

    /// The conversion this node type states, refused on any shape but the one a conversion has.
    pub fn pin_conversion(&self) -> Result<Option<PinConversion>, PinConversionRefusal> {
        if !self.conversion {
            return Ok(None);
        }
        let node_type = &self.node_class_import_path;
        let refused = |why: String| {
            Err(PinConversionRefusal::OfItsShape {
                node_type: node_type.clone(),
                why,
            })
        };
        let mut wired_inputs: Vec<&PortDescriptor> = self
            .inputs
            .iter()
            .filter(|input| !input.is_handed_to_its_node())
            .collect();
        // Beside other inputs, a value input, which holds a value of its own until a wire
        // carries one, is read by the node's builds, and is not what the conversion converts.
        // `tatolab.sdk` reads a node function so at declaration, and refuses a class node's
        // plain field beside its pin before the descriptor reaches here.
        if wired_inputs.len() > 1
            && wired_inputs
                .iter()
                .any(|input| input.input_mode != Some(NodeInputMode::WireOrValue))
        {
            wired_inputs.retain(|input| input.input_mode != Some(NodeInputMode::WireOrValue));
        }
        let ([wired_input], [output]) = (wired_inputs.as_slice(), self.outputs.as_slice()) else {
            return refused(format!(
                "it has {} inputs besides its settings and {} outputs",
                wired_inputs.len(),
                self.outputs.len()
            ));
        };
        let exact_pin_type_of = |port: &PortDescriptor| {
            port.declared_pin()
                .and_then(|declared| declared.into_resolved())
                .map(|resolved| (resolved.pin_type, meaning_of(port)))
        };
        let Some((input_pin_type, input_meaning)) = exact_pin_type_of(wired_input) else {
            return refused(format!(
                "its input `{}` states no one pin type",
                wired_input.name
            ));
        };
        let Some((output_pin_type, output_meaning)) = exact_pin_type_of(output) else {
            return refused(format!(
                "its output `{}` states no one pin type",
                output.name
            ));
        };
        for (direction, port, pin_type) in [
            ("input", *wired_input, &input_pin_type),
            ("output", output, &output_pin_type),
        ] {
            if !pin_type.takes_a_wire() {
                return refused(format!(
                    "its {direction} `{}` is a {pin_type}, which takes no wire",
                    port.name
                ));
            }
        }
        Ok(Some(PinConversion {
            node_type: node_type.clone(),
            input_port_name: wired_input.name.clone(),
            input_pin_type,
            input_meaning,
            output_port_name: output.name.clone(),
            output_pin_type,
            output_meaning,
            names_its_pins: false,
            output_picked_for_the_input: None,
            saved_value_cast: None,
        }))
    }
}

/// One end of a conversion between two pins its node type names.
struct EndOfAConversionNamed {
    port_name: String,
    pin_type: PinType,
    meaning: Option<String>,
}

/// What `port` states its value stands for.
fn meaning_of(port: &PortDescriptor) -> Option<String> {
    port.pin_declaration.as_ref()?.annotations.meaning.clone()
}

/// Why a node type's statement that it is a conversion is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PinConversionRefusal {
    /// It states that it converts its one input into its one output, and has another shape.
    OfItsShape {
        /// The node type.
        node_type: NodeClassImportPath,
        /// What its shape has that a conversion's does not.
        why: String,
    },
    /// It names a pair of its pins it converts between, and one of them is no pin it can convert.
    OfAPairOfPins {
        /// The node type.
        node_type: NodeClassImportPath,
        /// What is wrong with the pin it names.
        why: String,
    },
}

impl std::fmt::Display for PinConversionRefusal {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::OfItsShape { node_type, why } => write!(
                formatter,
                "`{node_type}` states that it is a conversion, and {why}; a conversion has exactly \
                 one input besides its settings, exactly one output and any number of setting \
                 inputs, each wired pin stating one pin type"
            ),
            Self::OfAPairOfPins { node_type, why } => write!(
                formatter,
                "`{node_type}` states the pins it converts between, and {why}. To fix: name an \
                 input and an output it has, each of one pin type a wire carries"
            ),
        }
    }
}

impl std::error::Error for PinConversionRefusal {}
