// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A value the escalate wire clears a texture to, read as the one a texture
//! of its aspect takes.

use crate::core::context::pass_declaration::ClearValue;

/// A clear naming a count of values the aspect of its texture does not
/// take, carrying the count it takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ClearValueOfTheWrongCount {
    values_named: usize,
    is_depth: bool,
}

impl ClearValueOfTheWrongCount {
    /// How many values a texture of this clear's aspect clears to.
    pub(super) fn values_it_takes(self) -> usize {
        if self.is_depth { 1 } else { 4 }
    }
}

impl std::fmt::Display for ClearValueOfTheWrongCount {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let aspect = if self.is_depth { "depth" } else { "color" };
        write!(
            formatter,
            "clears to {} value(s); a {aspect} texture clears to {}",
            self.values_named,
            self.values_it_takes()
        )
    }
}

/// The value a texture clears to from `values`, as the wire names it: red,
/// green, blue and alpha for a color texture, one depth for a depth
/// texture, which `is_depth` says it is. Refused, carrying the count it
/// takes, for any other count of values.
pub(super) fn clear_value_of_the_wire(
    values: &[f32],
    is_depth: bool,
) -> std::result::Result<ClearValue, ClearValueOfTheWrongCount> {
    match (is_depth, values) {
        (false, [red, green, blue, alpha]) => Ok(ClearValue::Color([*red, *green, *blue, *alpha])),
        (true, [depth]) => Ok(ClearValue::Depth(*depth)),
        _ => Err(ClearValueOfTheWrongCount {
            values_named: values.len(),
            is_depth,
        }),
    }
}
