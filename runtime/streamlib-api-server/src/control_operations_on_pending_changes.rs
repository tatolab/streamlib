// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The operations on a project's pending changes: each request's edits listed as one change,
//! accepted, undone at once, put back value by value, or left out of a duplicate.

use std::sync::Arc;

use streamlib_control_contract::{
    AcceptOrUndoChangeRequest, DuplicateProjectBeforeChangeRequest,
    OneProjectByItsDirectoryRequest, PutBackChangeValuesRequest,
};
use streamlib_project_repository::ValueOfAChange;
use streamlib_runtime_client_contract::local_api_wire_contract::{
    DuplicateProjectToolResult, ListPendingChangesToolResult, ProjectTransactionOnTheWire,
};

use crate::control_operation_dispatcher::{
    ControlOperationDispatcher, ControlOperationRefusal, ControlRequestOrigin,
    the_author_of_a_change,
};
use crate::control_operations_on_project_assets::the_idempotency_key_a_caller_sent;
use crate::mcp_project_change_feed::project_transaction_on_the_wire;

impl ControlOperationDispatcher {
    pub(crate) async fn list_pending_changes(
        &self,
        OneProjectByItsDirectoryRequest { project_directory }: OneProjectByItsDirectoryRequest,
    ) -> Result<ListPendingChangesToolResult, ControlOperationRefusal> {
        self.a_project_repository_call_off_the_async_runtime(
            "list_pending_changes",
            project_directory,
            |project_repository| {
                Ok(ListPendingChangesToolResult {
                    changes: project_repository.the_pending_changes()?,
                })
            },
        )
        .await
    }

    pub(crate) async fn accept_change(
        &self,
        AcceptOrUndoChangeRequest {
            project_directory,
            change,
            author,
            idempotency_key,
        }: AcceptOrUndoChangeRequest,
        request_origin: &ControlRequestOrigin,
    ) -> Result<ProjectTransactionOnTheWire, ControlOperationRefusal> {
        let author = the_author_of_a_change(author, request_origin);
        let project_repositories = Arc::clone(&self.project_repositories);
        self.a_project_repository_call_off_the_async_runtime(
            "accept_change",
            project_directory,
            move |project_repository| {
                let idempotency_key = the_idempotency_key_a_caller_sent(idempotency_key)?;
                let outcome =
                    project_repository.accept_change(&author, idempotency_key.as_ref(), &change)?;
                project_repositories
                    .announce_the_transaction_if_applied_now(project_repository, &outcome);
                let applied = outcome.into_applied_transaction();
                let undo_state_of_each_transaction =
                    project_repository.the_undo_state_of_each_of(std::slice::from_ref(&applied))?;
                Ok(project_transaction_on_the_wire(
                    applied,
                    &undo_state_of_each_transaction,
                ))
            },
        )
        .await
    }

    pub(crate) async fn undo_change(
        &self,
        AcceptOrUndoChangeRequest {
            project_directory,
            change,
            author,
            idempotency_key,
        }: AcceptOrUndoChangeRequest,
        request_origin: &ControlRequestOrigin,
    ) -> Result<ProjectTransactionOnTheWire, ControlOperationRefusal> {
        self.a_reversal_applied(
            "undo_change",
            project_directory,
            the_author_of_a_change(author, request_origin),
            idempotency_key,
            move |project_repository, _| project_repository.undo_of_the_change(&change),
        )
        .await
    }

    pub(crate) async fn put_back_change_values(
        &self,
        PutBackChangeValuesRequest {
            project_directory,
            change,
            values,
            author,
            idempotency_key,
        }: PutBackChangeValuesRequest,
        request_origin: &ControlRequestOrigin,
    ) -> Result<ProjectTransactionOnTheWire, ControlOperationRefusal> {
        let values: Vec<ValueOfAChange> = values
            .into_iter()
            .map(|value| ValueOfAChange {
                comp: value.comp,
                node: value.node,
                input: value.input,
                member: value.member,
            })
            .collect();
        self.a_reversal_applied(
            "put_back_change_values",
            project_directory,
            the_author_of_a_change(author, request_origin),
            idempotency_key,
            move |project_repository, _| {
                project_repository.values_put_back_to_before_the_change(&change, &values)
            },
        )
        .await
    }

    pub(crate) async fn duplicate_project_before_change(
        &self,
        DuplicateProjectBeforeChangeRequest {
            project_directory,
            change,
            into,
            author,
        }: DuplicateProjectBeforeChangeRequest,
        request_origin: &ControlRequestOrigin,
    ) -> Result<DuplicateProjectToolResult, ControlOperationRefusal> {
        let author = the_author_of_a_change(author, request_origin);
        self.a_project_repository_call_off_the_async_runtime(
            "duplicate_project_before_change",
            project_directory,
            move |project_repository| {
                let duplicate =
                    project_repository.duplicate_before_the_change_into(&change, &into, &author)?;
                Ok(DuplicateProjectToolResult {
                    project_directory: duplicate.project_directory().to_path_buf(),
                    project: duplicate.project_file().project.to_string(),
                    project_name: duplicate.project_file().name.clone(),
                    commit: duplicate.history().head_commit()?.unwrap_or_default(),
                })
            },
        )
        .await
    }
}
