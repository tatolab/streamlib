// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The numbers the shaders of a recording's passes told, where it asks for them, added up as it
//! records and kept beside its file.

use std::collections::BTreeMap;
use std::sync::Arc;

use streamlib_runtime_client_contract::local_api_wire_contract::{
    TotalOfARecordedShaderNumber, TotalRecordedShaderNumbersToolResult,
};

use super::SavedPerformanceRecordings;
use super::performance_recorder_of_one_project::{NodeOfARow, RowOfANodeInRecordings};
use super::questions_of_a_saved_recording::how_many_rows_to_answer;
use crate::core::{Error, Result};
use crate::vulkan::rhi::NumberToldInAPass;

/// What one pass told of one number, added up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ToldOfANumber {
    counted_in_passes: u64,
    times: u64,
    /// `None` once one pass told more than the card adds up to.
    added_up: Option<u64>,
    most: u64,
}

impl ToldOfANumber {
    const NOTHING: Self = Self {
        counted_in_passes: 0,
        times: 0,
        added_up: Some(0),
        most: 0,
    };

    fn add(&mut self, told: &NumberToldInAPass) {
        self.counted_in_passes += 1;
        self.times += told.times;
        self.added_up = self
            .added_up
            .zip(told.added_up)
            .map(|(sum, more)| sum + more);
        self.most = self.most.max(told.most);
    }

    fn average_in_thousandths(&self) -> Option<u64> {
        let in_thousandths = u128::from(self.added_up?) * 1000;
        let times = u128::from(self.times);
        u64::try_from((in_thousandths + times / 2).checked_div(times)?).ok()
    }
}

/// What each pass of a row of a recording under way told of each number so far.
#[derive(Debug, Default)]
pub(super) struct ShaderNumbersToldSoFar {
    of_each_pass: BTreeMap<(RowOfANodeInRecordings, String), BTreeMap<Arc<str>, ToldOfANumber>>,
}

impl ShaderNumbersToldSoFar {
    /// Add `numbers`, told once, as the pass `name` of the node of `row` ran.
    pub(super) fn add_a_pass(
        &mut self,
        row: RowOfANodeInRecordings,
        name: &str,
        numbers: &[NumberToldInAPass],
    ) {
        if numbers.is_empty() {
            return;
        }
        let of_the_pass = self.of_each_pass.entry((row, name.to_owned())).or_default();
        for told in numbers {
            of_the_pass
                .entry(Arc::clone(&told.name))
                .or_insert(ToldOfANumber::NOTHING)
                .add(told);
        }
    }

    /// Each number of each pass, its node as `node_of_the_row` names it: in the order of their
    /// nodes and passes, the numbers of one pass by their names.
    pub(super) fn totals(
        self,
        node_of_the_row: impl Fn(RowOfANodeInRecordings) -> Option<NodeOfARow>,
    ) -> Vec<TotalOfARecordedShaderNumber> {
        let mut totals: Vec<_> = self
            .of_each_pass
            .into_iter()
            .filter_map(|((row, pass), numbers)| Some((node_of_the_row(row)?, pass, numbers)))
            .flat_map(|(node, pass, numbers)| {
                numbers
                    .into_iter()
                    .map(move |(number, told)| TotalOfARecordedShaderNumber {
                        number: number.to_string(),
                        pass: pass.clone(),
                        node: node.row_name().to_owned(),
                        node_id: node.node_uuid.map(|uuid| uuid.to_string()),
                        counted_in_passes: told.counted_in_passes,
                        told: told.times,
                        average_in_thousandths: told.average_in_thousandths(),
                        most: told.most,
                    })
            })
            .collect();
        totals.sort_by(|one, other| {
            (&one.node, &one.pass, &one.number).cmp(&(&other.node, &other.pass, &other.number))
        });
        totals
    }
}

impl SavedPerformanceRecordings {
    /// The numbers the shaders of each pass of the recording `recording_id` told: the first
    /// `at_most`, of the node `node` alone, by its path of names or its id, and of the pass `pass`
    /// alone, where they are said. Refused for a recording that did not ask for them.
    pub fn totals_of_shader_numbers(
        &self,
        recording_id: &str,
        node: Option<&str>,
        pass: Option<&str>,
        at_most: Option<u32>,
    ) -> Result<TotalRecordedShaderNumbersToolResult> {
        let at_most = how_many_rows_to_answer(at_most)?;
        let _it_ended = self.path_of_one_that_ended(recording_id)?;
        let mut numbers = self
            .shader_numbers_it_counted(recording_id)?
            .ok_or_else(|| {
                Error::Configuration(format!(
                    "the recording `{recording_id}` counted no number a shader tells; one started \
                     with `count_shader_numbers` does, on a card that counts"
                ))
            })?;
        numbers.retain(|total| {
            node.is_none_or(|node| total.node == node || total.node_id.as_deref() == Some(node))
                && pass.is_none_or(|pass| total.pass == pass)
        });
        let more = numbers.len() > at_most;
        numbers.truncate(at_most);
        Ok(TotalRecordedShaderNumbersToolResult { numbers, more })
    }
}

#[cfg(test)]
mod tests;
