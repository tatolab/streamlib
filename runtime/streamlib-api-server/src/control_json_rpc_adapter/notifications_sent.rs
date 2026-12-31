// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A notification sent to a control connection.

use serde_json::{Value, json};
use streamlib_control_contract::ControlNotification;
use tokio::sync::mpsc;

use super::JSON_RPC_VERSION;

/// Send `Notification` with each of `each_params` to the client, in order; an error once the
/// connection has ended.
pub(super) async fn send_each_notification<Notification: ControlNotification>(
    outgoing_message_sender: &mpsc::Sender<Value>,
    each_params: impl IntoIterator<Item = Notification::Params>,
) -> Result<(), ()> {
    for params in each_params {
        send_a_notification::<Notification>(outgoing_message_sender, params).await?;
    }
    Ok(())
}

/// Send `Notification` with `params` to the client; an error once the connection has ended.
pub(super) async fn send_a_notification<Notification: ControlNotification>(
    outgoing_message_sender: &mpsc::Sender<Value>,
    params: Notification::Params,
) -> Result<(), ()> {
    outgoing_message_sender
        .send(json!({
            "jsonrpc": JSON_RPC_VERSION,
            "method": Notification::METHOD_NAME,
            "params": params,
        }))
        .await
        .map_err(drop)
}
