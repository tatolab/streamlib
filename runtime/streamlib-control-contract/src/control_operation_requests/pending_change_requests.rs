// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The params of the operations on a pending change: every edit made for one request.

use std::path::PathBuf;

use schemars::JsonSchema;
use serde::Deserialize;
use uuid::Uuid;

use super::{
    AUTHOR_ARGUMENT_DESCRIPTION, IDEMPOTENCY_KEY_ARGUMENT_DESCRIPTION,
    PROJECT_DIRECTORY_ARGUMENT_DESCRIPTION, ProjectTransactionAuthorArgument,
};

/// What a pending change's `change` argument says.
const CHANGE_ARGUMENT_DESCRIPTION: &str =
    "The pending change, by the id of its request, as `list_pending_changes` answers it.";

/// The params of `accept_change` and `undo_change`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AcceptOrUndoChangeRequest {
    /// The project's directory.
    #[schemars(description = PROJECT_DIRECTORY_ARGUMENT_DESCRIPTION)]
    pub project_directory: PathBuf,
    /// The pending change.
    #[schemars(description = CHANGE_ARGUMENT_DESCRIPTION)]
    pub change: String,
    /// Who accepts or undoes it.
    #[schemars(description = AUTHOR_ARGUMENT_DESCRIPTION)]
    pub author: Option<ProjectTransactionAuthorArgument>,
    /// The key the caller minted for this gesture.
    #[schemars(description = IDEMPOTENCY_KEY_ARGUMENT_DESCRIPTION)]
    pub idempotency_key: Option<String>,
}

/// `put_back_change_values`' params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PutBackChangeValuesRequest {
    /// The project's directory.
    #[schemars(description = PROJECT_DIRECTORY_ARGUMENT_DESCRIPTION)]
    pub project_directory: PathBuf,
    /// The pending change.
    #[schemars(description = CHANGE_ARGUMENT_DESCRIPTION)]
    pub change: String,
    /// The values.
    #[schemars(
        description = "The values to put back, each as `list_pending_changes` names it under the change's `values_changed`."
    )]
    pub values: Vec<ChangeValueArgument>,
    /// Who puts them back.
    #[schemars(description = AUTHOR_ARGUMENT_DESCRIPTION)]
    pub author: Option<ProjectTransactionAuthorArgument>,
    /// The key the caller minted for this gesture.
    #[schemars(description = IDEMPOTENCY_KEY_ARGUMENT_DESCRIPTION)]
    pub idempotency_key: Option<String>,
}

/// One value of a pending change.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangeValueArgument {
    /// The comp.
    #[schemars(description = "The UUID of the comp asset whose graph the node is in.")]
    pub comp: Uuid,
    /// The node.
    #[schemars(description = "The node's UUID.")]
    pub node: Uuid,
    /// The input.
    #[schemars(description = "The input the value is on.")]
    pub input: String,
    /// The member.
    #[schemars(
        description = "The member of a bundle input the value is of, where the change names one."
    )]
    pub member: Option<String>,
}

/// `duplicate_project_before_change`'s params.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DuplicateProjectBeforeChangeRequest {
    /// The project's directory.
    #[schemars(description = PROJECT_DIRECTORY_ARGUMENT_DESCRIPTION)]
    pub project_directory: PathBuf,
    /// The pending change.
    #[schemars(description = CHANGE_ARGUMENT_DESCRIPTION)]
    pub change: String,
    /// Where the duplicate goes.
    #[schemars(
        description = "Where the duplicate goes, by absolute path: a folder that does not exist yet, outside the project."
    )]
    pub into: PathBuf,
    /// Who the duplicate is by.
    #[schemars(description = AUTHOR_ARGUMENT_DESCRIPTION)]
    pub author: Option<ProjectTransactionAuthorArgument>,
}
