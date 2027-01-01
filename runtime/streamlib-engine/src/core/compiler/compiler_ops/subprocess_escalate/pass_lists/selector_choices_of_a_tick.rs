// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What each selector of a pass list chooses for one tick, set on the pass it
//! chooses for.

use super::frame_program_declared::{SelectorDeclared, TemporalHistoryFallback, WhenNeverWritten};
use super::frame_program_ops::{OneTickRefused, WhatRefusedATick};
use super::frame_program_resolved::{PassResolvedOnce, refused_in};
use crate::core::error::Error;

/// Set the binding or target of `passes` each of `selectors` chooses for to
/// read the candidate it chooses this tick: the candidate a fallback of
/// `fallbacks_this_tick`, those of never-written previous views, names for
/// it, else the one `choices` names by its index among the selector's
/// candidates, else its first. Refused, naming the selector, for a choice
/// past its candidates.
pub(super) fn set_each_selector_to_its_choice_this_tick(
    selectors: &[SelectorDeclared],
    passes: &mut [PassResolvedOnce],
    fallbacks_this_tick: &[&TemporalHistoryFallback],
    choices: &[u8],
) -> std::result::Result<(), OneTickRefused> {
    for (index, selector) in selectors.iter().enumerate() {
        let fallen_back_to =
            fallbacks_this_tick
                .iter()
                .find_map(|fallback| match fallback.when_never_written {
                    WhenNeverWritten::SelectorCandidate { selector, resource }
                        if selector == index =>
                    {
                        Some(resource)
                    }
                    WhenNeverWritten::SelectorCandidate { .. } | WhenNeverWritten::Clear(_) => None,
                });
        let chosen = match (fallen_back_to, choices.get(index)) {
            (Some(fallen_back_to), _) => fallen_back_to,
            (None, Some(&choice)) => selector.candidate_at(choice).ok_or_else(|| {
                Error::GpuError(format!(
                    "selector `{}` is handed choice {choice}, and chooses among {} candidate(s)",
                    selector.name,
                    selector.candidates().len()
                ))
            })?,
            (None, None) => selector.first_candidate,
        };
        let held = passes.len();
        let pass = passes.get_mut(selector.pass).ok_or_else(|| {
            Error::GpuError(format!(
                "selector `{}` chooses for pass {}, and the program holds {held} pass(es)",
                selector.name, selector.pass
            ))
        })?;
        let place = pass
            .resolved
            .place_a_selector_chooses(&selector.chooses)
            .ok_or_else(|| OneTickRefused {
                refused_by: Some(WhatRefusedATick::Pass(selector.pass)),
                refusal: refused_in(
                    &pass.name,
                    Error::GpuError(format!(
                        "selector `{}` chooses for a binding or target the pass does not hold",
                        selector.name
                    )),
                ),
            })?;
        *place = chosen;
    }
    Ok(())
}
