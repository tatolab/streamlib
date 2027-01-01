// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A value part of the way from one stored value of a pin type to another: every number of a
//! number, color, vector, rectangle or transform moved by the same share, and every member of a
//! bundle by its own type.

use serde_json::{Map, Number, Value};

use crate::core::descriptors::PinType;

/// The value `share` of the way from `from` to `to`, two stored values of `pin_type`, with 0
/// `from` and 1 `to`; `None` for a type whose values have nothing between them, and where the two
/// hold different numbers.
pub(crate) fn the_value_part_way_to_another(
    pin_type: &PinType,
    from: &Value,
    to: &Value,
    share: f64,
) -> Option<Value> {
    match pin_type {
        PinType::Integer { .. } => {
            let (from, to) = (from.as_f64()?, to.as_f64()?);
            Some(Value::from((from + (to - from) * share).round() as i64))
        }
        PinType::Float { .. }
        | PinType::Color {}
        | PinType::Vector { .. }
        | PinType::Rectangle {}
        | PinType::Transform {} => every_number_part_way(from, to, share),
        PinType::Bundle { members, .. } => {
            let (from, to) = (from.as_object()?, to.as_object()?);
            let mut any_member_moves = false;
            let bundle: Map<String, Value> = to
                .iter()
                .map(|(name, member_to)| {
                    let part_way = members
                        .iter()
                        .find(|member| member.name == *name)
                        .zip(from.get(name))
                        .and_then(|(member, member_from)| {
                            the_value_part_way_to_another(
                                &member.member_type,
                                member_from,
                                member_to,
                                share,
                            )
                        });
                    any_member_moves |= part_way.is_some();
                    (name.clone(), part_way.unwrap_or_else(|| member_to.clone()))
                })
                .collect();
            any_member_moves.then_some(Value::Object(bundle))
        }
        _ => None,
    }
}

/// Every number of `from` moved by `share` towards the one in its place in `to`.
fn every_number_part_way(from: &Value, to: &Value, share: f64) -> Option<Value> {
    match (from, to) {
        (Value::Number(from), Value::Number(to)) => {
            let (from, to) = (from.as_f64()?, to.as_f64()?);
            Number::from_f64(from + (to - from) * share).map(Value::Number)
        }
        (Value::Array(from), Value::Array(to)) if from.len() == to.len() => from
            .iter()
            .zip(to)
            .map(|(from, to)| every_number_part_way(from, to, share))
            .collect::<Option<Vec<Value>>>()
            .map(Value::Array),
        (Value::Object(from), Value::Object(to)) if from.len() == to.len() => to
            .iter()
            .map(|(name, to)| {
                every_number_part_way(from.get(name)?, to, share).map(|value| (name.clone(), value))
            })
            .collect::<Option<Map<String, Value>>>()
            .map(Value::Object),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn part_way(pin_type: Value, from: Value, to: Value, share: f64) -> Option<Value> {
        let pin_type: PinType = serde_json::from_value(pin_type).expect("a pin type");
        the_value_part_way_to_another(&pin_type, &from, &to, share)
    }

    #[test]
    fn numbers_colors_and_positions_move_by_their_share() {
        assert_eq!(
            part_way(json!({"type": "float"}), json!(0), json!(1), 0.25),
            Some(json!(0.25))
        );
        assert_eq!(
            part_way(json!({"type": "integer"}), json!(0), json!(3), 0.5),
            Some(json!(2)),
            "a whole number stays one"
        );
        assert_eq!(
            part_way(
                json!({"type": "color"}),
                json!({"red": 0.0, "green": 1.0, "blue": 0.5, "alpha": 1.0}),
                json!({"red": 1.0, "green": 0.0, "blue": 0.5, "alpha": 1.0}),
                0.5
            ),
            Some(json!({"red": 0.5, "green": 0.5, "blue": 0.5, "alpha": 1.0}))
        );
        assert_eq!(
            part_way(
                json!({"type": "vector", "component_count": 2}),
                json!({"x": 0.0, "y": 10.0}),
                json!({"x": 4.0, "y": 20.0}),
                0.5
            ),
            Some(json!({"x": 2.0, "y": 15.0}))
        );
    }

    #[test]
    fn a_choice_a_switch_and_words_have_nothing_between_them() {
        assert_eq!(
            part_way(json!({"type": "boolean"}), json!(false), json!(true), 0.5),
            None
        );
        assert_eq!(
            part_way(json!({"type": "string"}), json!("day"), json!("night"), 0.5),
            None
        );
    }

    #[test]
    fn each_member_of_a_bundle_moves_as_its_own_type_does() {
        let lamp = json!({
            "type": "bundle",
            "members": [
                {"name": "level", "member_type": {"type": "float"}},
                {"name": "is_on", "member_type": {"type": "boolean"}},
            ],
        });
        assert_eq!(
            part_way(
                lamp,
                json!({"level": 0.0, "is_on": false}),
                json!({"level": 1.0, "is_on": true}),
                0.5
            ),
            Some(json!({"level": 0.5, "is_on": true}))
        );
    }
}
