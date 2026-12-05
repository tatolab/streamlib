// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The contents edits a helper's node still owes an answer for, each by the command it was
//! asked in, so the reader hands each answer to the one caller waiting on it.

use std::collections::HashMap;
use std::sync::mpsc::SyncSender;

use parking_lot::Mutex;

use crate::core::nodes::{ContentsEditAnswer, OutOfProcessCommandId};

#[cfg(test)]
mod tests;

/// The rpc tag a helper answers an `edit_contents` with once its node made the edit. Carries
/// `command_id` and `input_values`, the new value of each input the edit is kept in.
pub(crate) const OUT_OF_PROCESS_CONTENTS_EDITED_RPC: &str = "contents_edited";

/// The rpc tag a helper answers an `edit_contents` with when its node refused the edit, or
/// edits no contents. Carries `command_id` and `reason`.
pub(crate) const OUT_OF_PROCESS_CONTENTS_EDIT_REFUSED_RPC: &str = "contents_edit_refused";

/// What became of one helper's answer to an `edit_contents`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ContentsEditAnswerNoted {
    /// It reached the caller waiting on it.
    HandedToItsCaller,
    /// It answers a command this helper was never sent, one already answered, or one whose
    /// caller stopped waiting.
    DroppedAsTheAnswerToNoEditAwaited,
}

/// The contents edits a helper still owes an answer for, by command.
#[derive(Debug, Default)]
pub(crate) struct ContentsEditsAwaitingTheirAnswer {
    answer_of_each_edit: Mutex<HashMap<OutOfProcessCommandId, SyncSender<ContentsEditAnswer>>>,
}

impl ContentsEditsAwaitingTheirAnswer {
    /// Wait for the answer to the edit asked in `command_id`, handing it to `answer`.
    pub(crate) fn await_the_answer_to(
        &self,
        command_id: OutOfProcessCommandId,
        answer: SyncSender<ContentsEditAnswer>,
    ) {
        self.answer_of_each_edit.lock().insert(command_id, answer);
    }

    /// Stop waiting for the answer to the edit asked in `command_id`, whose command never went
    /// out.
    pub(crate) fn forget(&self, command_id: OutOfProcessCommandId) {
        self.answer_of_each_edit.lock().remove(&command_id);
    }

    /// Hand the helper's answer to the edit asked in `command_id` to the caller waiting on it.
    pub(crate) fn note_the_answer_to(
        &self,
        command_id: OutOfProcessCommandId,
        answered: ContentsEditAnswer,
    ) -> ContentsEditAnswerNoted {
        let Some(answer) = self.answer_of_each_edit.lock().remove(&command_id) else {
            return ContentsEditAnswerNoted::DroppedAsTheAnswerToNoEditAwaited;
        };
        match answer.try_send(answered) {
            Ok(()) => ContentsEditAnswerNoted::HandedToItsCaller,
            Err(_) => ContentsEditAnswerNoted::DroppedAsTheAnswerToNoEditAwaited,
        }
    }

    /// Answer every edit still awaiting an answer with `reason`, as a helper given up on owes
    /// them nothing more.
    pub(crate) fn refuse_every_edit_still_awaiting_an_answer(&self, reason: &str) {
        for (_, answer) in self.answer_of_each_edit.lock().drain() {
            let _ = answer.try_send(Err(reason.to_owned()));
        }
    }
}

/// The answer an `edit_contents` answer frame carries, when its rpc tag is one: the input
/// values of an edit made, or why it was refused.
pub(crate) fn the_contents_edit_answer_a_frame_carries(
    frame: &serde_json::Value,
) -> Option<ContentsEditAnswer> {
    match frame.get("rpc").and_then(|rpc| rpc.as_str()) {
        Some(OUT_OF_PROCESS_CONTENTS_EDITED_RPC) => Some(
            match frame
                .get("input_values")
                .and_then(|values| values.as_object())
            {
                Some(input_values) => Ok(input_values.clone()),
                None => Err(
                    "its node answered the edit naming no input values to keep it in".to_owned(),
                ),
            },
        ),
        Some(OUT_OF_PROCESS_CONTENTS_EDIT_REFUSED_RPC) => Some(Err(frame
            .get("reason")
            .and_then(|reason| reason.as_str())
            .unwrap_or("its node did not say why")
            .to_owned())),
        _ => None,
    }
}
