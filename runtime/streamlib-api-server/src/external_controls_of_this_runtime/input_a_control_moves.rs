// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! An input of an open project a control moves: the values at the control's two ends, and the
//! value it reads now.

use serde_json::{Value, json};
use streamlib::sdk::descriptors::PinType;
use streamlib_node_schema::pin_type::PinNumberRange;
use streamlib_runtime_client_contract::local_api_wire_contract::{
    ExternalControlBehavior, ExternalControlBinding, GraphNodeOnTheWire, GraphNodePortOnTheWire,
    InputValueComesFromOnTheWire, InputValueReadOnTheWire,
};
use uuid::Uuid;

use super::what_a_control_did::{HoldOfATarget, PressOrRelease, WhatAControlDid};

/// The value a control that is no number or switch changes at.
pub(super) const HALFWAY: f64 = 0.5;

/// An input as one binding moves it.
#[derive(Debug)]
pub(super) struct InputAControlMoves {
    pin_type: PinType,
    low: Value,
    high: Value,
    component: Option<String>,
    /// The whole value the input, or its member, reads now.
    pub(super) value: Option<Value>,
    /// The whole value the project last said it reads.
    pub(super) value_announced: Option<Value>,
}

impl InputAControlMoves {
    /// The input `input` of `node` of `nodes`, or its member `member`, as `binding` moves it, or
    /// why the input does not follow the control.
    pub(super) fn find(
        nodes: &[GraphNodeOnTheWire],
        binding: &ExternalControlBinding,
        InputNamed {
            node,
            input,
            member,
            component,
        }: InputNamed<'_>,
    ) -> Result<Self, String> {
        let node_held = the_node_drawn_as(nodes, &node.to_string())
            .ok_or_else(|| format!("the project has no node {node}"))?;
        let port = node_held
            .ports
            .inputs
            .iter()
            .find(|port| port.name == input)
            .ok_or_else(|| format!("`{}` has no input `{input}`", node_held.name))?;
        let (pin_type, range, value) = the_value_held(port, member)?;
        if is_fed_by_a_wire(port, member) {
            return Err(format!("a wire feeds `{input}` of `{}`", node_held.name));
        }
        refuse_a_behavior_the_type_does_not_have(&pin_type, binding.behavior)?;
        let (low, high) = the_ends(&pin_type, range, component, binding)?;
        let value = value.or_else(|| component.and(an_example_of(&pin_type)));
        Ok(Self {
            pin_type,
            low,
            high,
            component: component.map(str::to_owned),
            value_announced: value.clone(),
            value,
        })
    }

    /// Each value to set on the input, in order, after `did`, none when it stays as it is; a
    /// fire of a Trigger is no value.
    pub(super) fn the_sets_after(
        &mut self,
        behavior: ExternalControlBehavior,
        did: WhatAControlDid,
    ) -> Vec<Option<Value>> {
        let pressed = matches!(
            did.press,
            Some(PressOrRelease::Pressed | PressOrRelease::PressedWithNoRelease)
        );
        let moved_to = match behavior {
            ExternalControlBehavior::Fire if pressed => return vec![None],
            ExternalControlBehavior::Follow => vec![self.value_at(did.position)],
            ExternalControlBehavior::Toggle if pressed => {
                vec![if self.position_shown() >= HALFWAY {
                    self.low.clone()
                } else {
                    self.high.clone()
                }]
            }
            ExternalControlBehavior::Hold => match did.hold {
                Some(HoldOfATarget::Begins) => vec![self.high.clone()],
                Some(HoldOfATarget::Ends) => vec![self.low.clone()],
                Some(HoldOfATarget::BeginsAndEnds) => vec![self.high.clone(), self.low.clone()],
                None => return Vec::new(),
            },
            ExternalControlBehavior::Fire | ExternalControlBehavior::Toggle => return Vec::new(),
        };
        moved_to
            .into_iter()
            .filter_map(|moved_to| {
                let whole = self.the_whole_value_with(moved_to);
                (self.value.as_ref() != Some(&whole)).then(|| {
                    self.value = Some(whole.clone());
                    Some(whole)
                })
            })
            .collect()
    }

    /// How far from its low end, 0, to its high end, 1, the value read now puts a control.
    pub(super) fn position_shown(&self) -> f64 {
        let value = self.value.as_ref().and_then(|value| match &self.component {
            Some(component) => value.get(component),
            None => Some(value),
        });
        value
            .and_then(|value| how_far_between(&self.pin_type, &self.low, &self.high, value))
            .unwrap_or(0.0)
    }

    fn the_whole_value_with(&self, moved_to: Value) -> Value {
        match (&self.component, &self.value) {
            (Some(component), Some(whole)) => {
                let mut whole = whole.clone();
                whole[component.as_str()] = moved_to;
                whole
            }
            _ => moved_to,
        }
    }

    fn value_at(&self, position: f64) -> Value {
        if let PinType::Menu { option_names } = &self.pin_type
            && let (Some(low), Some(high)) = (
                place_among(option_names, &self.low),
                place_among(option_names, &self.high),
            )
        {
            let place = (low + (high - low) * position).round();
            return option_names
                .iter()
                .zip(0_u32..)
                .find(|(_, at)| f64::from(*at) == place)
                .map_or_else(|| self.low.clone(), |(name, _)| json!(name));
        }
        let between = the_value_between(&self.low, &self.high, position);
        match (&self.pin_type, between.as_f64()) {
            (PinType::Integer { .. }, Some(number)) => the_whole_number_nearest(number),
            _ => between,
        }
    }
}

/// The input a binding names.
#[derive(Clone, Copy)]
pub(super) struct InputNamed<'binding> {
    pub(super) node: Uuid,
    pub(super) input: &'binding str,
    pub(super) member: Option<&'binding str>,
    pub(super) component: Option<&'binding str>,
}

/// The value `value_read` says an input, or the member it was read for, holds, or `None` with
/// whether a wire feeds it.
pub(super) fn the_value_in(value_read: &InputValueReadOnTheWire) -> Option<Value> {
    value_read.value.clone().filter(|value| !value.is_null())
}

fn the_node_drawn_as<'graph>(
    nodes: &'graph [GraphNodeOnTheWire],
    node: &str,
) -> Option<&'graph GraphNodeOnTheWire> {
    nodes.iter().find_map(|held| {
        if held.id == node {
            return Some(held);
        }
        the_node_drawn_as(&held.fragment.as_ref()?.nodes, node)
    })
}

type TypeRangeAndValue = (PinType, Option<PinNumberRange>, Option<Value>);

/// The type `port`, or its member `member`, carries, the range it declares, and the value it
/// reads.
fn the_value_held(
    port: &GraphNodePortOnTheWire,
    member: Option<&str>,
) -> Result<TypeRangeAndValue, String> {
    let name = &port.name;
    let pin = port
        .pin
        .as_ref()
        .ok_or_else(|| format!("the type `{name}` carries is not known yet"))?;
    let Some(member) = member else {
        if let PinType::Bundle { .. } = &pin.pin_type {
            return Err(format!(
                "`{name}` is a bundle, of which a control moves one `member`"
            ));
        }
        return Ok((
            pin.pin_type.clone(),
            port.annotations.range,
            port.value_read.as_ref().and_then(the_value_in),
        ));
    };
    let PinType::Bundle { members, .. } = &pin.pin_type else {
        return Err(format!("`{name}` is no bundle, so it has no `{member}`"));
    };
    let member_type = members
        .iter()
        .find(|held| held.name == member)
        .map(|held| held.member_type.clone())
        .ok_or_else(|| format!("`{name}` has no member `{member}`"))?;
    let value = port
        .value_read
        .as_ref()
        .and_then(|read| read.member_values.as_ref())
        .and_then(|members| members.iter().find(|read| read.member == member))
        .and_then(|read| read.value.clone())
        .filter(|value| !value.is_null());
    Ok((member_type, None, value))
}

pub(super) fn is_fed_by_a_wire(port: &GraphNodePortOnTheWire, member: Option<&str>) -> bool {
    let Some(read) = &port.value_read else {
        return false;
    };
    let comes_from = match member {
        None => read.value_comes_from,
        Some(member) => read
            .member_values
            .iter()
            .flatten()
            .find(|read| read.member == member)
            .and_then(|read| read.value_comes_from),
    };
    comes_from == Some(InputValueComesFromOnTheWire::Wire)
}

fn refuse_a_behavior_the_type_does_not_have(
    pin_type: &PinType,
    behavior: ExternalControlBehavior,
) -> Result<(), String> {
    let is_a_trigger = matches!(pin_type, PinType::Trigger {});
    match (is_a_trigger, behavior) {
        (true, ExternalControlBehavior::Fire) => Ok(()),
        (true, _) => Err("the input is a Trigger, which only `fire` fires".to_owned()),
        (false, ExternalControlBehavior::Fire) => {
            Err("`fire` fires a Trigger, and the input is none".to_owned())
        }
        (false, _) => Ok(()),
    }
}

/// The values at the low and the high end of the control of `binding`.
fn the_ends(
    pin_type: &PinType,
    range: Option<PinNumberRange>,
    component: Option<&str>,
    binding: &ExternalControlBinding,
) -> Result<(Value, Value), String> {
    let (low, high) = match (pin_type, component) {
        (PinType::Trigger {}, _) => return Ok((Value::Null, Value::Null)),
        (PinType::Vector { .. } | PinType::Color {} | PinType::Rectangle {}, Some(component)) => {
            if an_example_of(pin_type).is_none_or(|example| example.get(component).is_none()) {
                return Err(format!("the input's value has no `{component}`"));
            }
            the_ends_of_a_number(range)
        }
        (_, Some(component)) => return Err(format!("the input's value has no `{component}`")),
        (PinType::Integer { .. } | PinType::Float { .. }, None) => the_ends_of_a_number(range),
        (PinType::Boolean {}, None) => (Some(json!(false)), Some(json!(true))),
        (PinType::Menu { option_names }, None) => (
            option_names.first().map(|name| json!(name)),
            option_names.last().map(|name| json!(name)),
        ),
        _ => (None, None),
    };
    match (binding.low.clone().or(low), binding.high.clone().or(high)) {
        (Some(low), Some(high)) => Ok((low, high)),
        _ => Err(
            "the input takes no number or switch, so the binding needs a `low` and a `high`"
                .to_owned(),
        ),
    }
}

/// A value of `pin_type`, which holds every component one has.
fn an_example_of(pin_type: &PinType) -> Option<Value> {
    Some(pin_type.check_value(&Value::Null).err()?.example)
}

fn the_ends_of_a_number(range: Option<PinNumberRange>) -> (Option<Value>, Option<Value>) {
    let range = range.unwrap_or_default();
    (
        Some(json!(range.minimum.unwrap_or(0.0))),
        Some(json!(range.maximum.unwrap_or(1.0))),
    )
}

/// The value as far between `low` and `high` as `position`: each number of them between its two,
/// and anything else one or the other.
fn the_value_between(low: &Value, high: &Value, position: f64) -> Value {
    match (low, high) {
        (Value::Number(_), Value::Number(_)) => {
            let (low, high) = (low.as_f64().unwrap_or(0.0), high.as_f64().unwrap_or(1.0));
            json!(low + (high - low) * position)
        }
        (Value::Array(lows), Value::Array(highs)) if lows.len() == highs.len() => lows
            .iter()
            .zip(highs)
            .map(|(low, high)| the_value_between(low, high, position))
            .collect(),
        (Value::Object(lows), Value::Object(highs)) => lows
            .iter()
            .map(|(key, low)| {
                let high = highs.get(key).unwrap_or(low);
                (key.clone(), the_value_between(low, high, position))
            })
            .collect(),
        _ if position >= HALFWAY => high.clone(),
        _ => low.clone(),
    }
}

/// How far `value` is from `low`, 0, to `high`, 1, judged by the first number the two differ in.
fn how_far_between(pin_type: &PinType, low: &Value, high: &Value, value: &Value) -> Option<f64> {
    let (low_number, high_number, number) = match pin_type {
        PinType::Menu { option_names } => (
            place_among(option_names, low)?,
            place_among(option_names, high)?,
            place_among(option_names, value)?,
        ),
        _ => match (low, high) {
            (Value::Object(lows), Value::Object(highs)) => {
                let differing = lows.keys().find(|key| lows.get(*key) != highs.get(*key))?;
                return how_far_between(
                    pin_type,
                    &lows[differing],
                    highs.get(differing)?,
                    value.get(differing)?,
                );
            }
            (Value::Array(lows), Value::Array(highs)) => {
                let differing = lows.iter().zip(highs).position(|(low, high)| low != high)?;
                return how_far_between(
                    pin_type,
                    &lows[differing],
                    &highs[differing],
                    value.get(differing)?,
                );
            }
            (Value::Number(_), Value::Number(_)) => {
                (low.as_f64()?, high.as_f64()?, value.as_f64()?)
            }
            _ => return Some(if value == high { 1.0 } else { 0.0 }),
        },
    };
    (low_number != high_number)
        .then(|| ((number - low_number) / (high_number - low_number)).clamp(0.0, 1.0))
}

fn place_among(option_names: &[String], option: &Value) -> Option<f64> {
    option_names
        .iter()
        .zip(0_u32..)
        .find(|(name, _)| option.as_str() == Some(name.as_str()))
        .map(|(_, place)| f64::from(place))
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "a float past the whole numbers of 64 bits is held to the nearest, which the input refuses"
)]
fn the_whole_number_nearest(number: f64) -> Value {
    json!(number.round() as i64)
}
