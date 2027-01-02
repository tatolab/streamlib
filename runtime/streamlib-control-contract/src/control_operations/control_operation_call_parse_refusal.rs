// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Why a method and its params do not make a call.

use serde_json::Value;

use crate::control_operation::ControlOperation;
use crate::control_operation_refusals::{ParamsThatDoNotMatchTheirSchema, the_params_read_as};

/// Why a method and its params do not make a call.
#[derive(Debug, PartialEq, Eq)]
pub enum ControlOperationCallParseRefusal {
    /// No registered operation has the method name.
    NoSuchMethod {
        /// The method name as sent.
        method_name: String,
    },
    /// The params do not match the operation's request.
    InvalidParams {
        /// The method name.
        method_name: &'static str,
        /// What the request's parse said.
        why: String,
        /// The JSON pointer of the value the parse stopped at; absent when it stopped at the
        /// params as a whole.
        params_pointer: Option<String>,
    },
}

impl std::fmt::Display for ControlOperationCallParseRefusal {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoSuchMethod { method_name } => {
                write!(
                    formatter,
                    "the runtime serves no operation named `{method_name}`"
                )
            }
            Self::InvalidParams {
                method_name, why, ..
            } => {
                write!(
                    formatter,
                    "`{method_name}`'s params do not match its request: {why}"
                )
            }
        }
    }
}

/// `params` read as the request of `Operation`.
pub(super) fn the_request_of<Operation: ControlOperation>(
    params: Value,
) -> Result<Operation::Request, ControlOperationCallParseRefusal> {
    the_params_read_as(params).map_err(|ParamsThatDoNotMatchTheirSchema { pointer, why }| {
        ControlOperationCallParseRefusal::InvalidParams {
            method_name: Operation::METHOD_NAME,
            why,
            params_pointer: pointer,
        }
    })
}
