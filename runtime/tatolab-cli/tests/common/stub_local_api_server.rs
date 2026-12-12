// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A runtime's local API stood in by a stub on a Unix socket: the official MCP SDK's server
//! answering scripted tool calls — by tool name, and `logs` paging a project's records by
//! sequence number — beside the `/mcp/stdio` upgrade playing a scripted project, each recording
//! what it was sent. Shared by the integration tests and, through `#[path]`, the unit tests.

#![allow(
    dead_code,
    reason = "each test binary compiles its own copy and uses part of it"
)]

use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};
use std::future::IntoFuture;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use hyper_util::rt::TokioIo;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
    ListToolsResult, PaginatedRequestParams, ProtocolVersion, ServerCapabilities, ServerConfig,
    Tool,
};
use rmcp::service::RequestContext;
use rmcp::transport::streamable_http_server::session::never::NeverSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{ErrorData, RoleServer, ServerHandler, ServiceExt};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    MCP_STDIO_UPGRADE_PROTOCOL_TOKEN, MCP_STDIO_UPGRADE_REQUEST_TARGET,
    MCP_STREAMABLE_HTTP_ROUTE_PATH,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// What the stub answers a tool call with when the script names no fixed answer.
pub(crate) const STUB_DEFAULT_TOOL_ANSWER_TEXT: &str = "{}";

/// A local API socket path nothing listens on: its directory does not exist, so a connect fails
/// at once rather than waiting on a slow answer.
pub(crate) const NOTHING_LISTENS_LOCAL_API_SOCKET_PATH: &str =
    "/nonexistent-tatolab-test/local-api.sock";

/// The local API tool that pages a project's log records by cursor.
const LOGS_TOOL_NAME: &str = "logs";

/// The local API tool that runs any operation by name.
const CALL_OPERATION_TOOL_NAME: &str = "call_operation";

/// The local API tools that queue a load of a project.
const OPEN_OR_RELOAD_PROJECT_TOOL_NAMES: [&str; 2] = ["open_project", "reload_project"];

/// The revision the stub serves, and the only one: a runtime's local API serves the latest alone.
const STUB_SERVED_MCP_PROTOCOL_VERSIONS: &[ProtocolVersion] = &[ProtocolVersion::LATEST];

/// A directory socket paths fit under: a socket path is capped near 104 bytes, and a
/// per-user temporary directory can eat most of that.
const SHORT_SOCKET_DIRECTORY_PARENT: &str = "/tmp";

/// How the stub answers one `tools/call`: the tool's text, whether the tool ran and failed, and
/// the re-load of the project the runtime made before answering, if it made one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StubToolAnswer {
    pub text: String,
    pub is_error: bool,
}

impl StubToolAnswer {
    /// A tool that ran and answered `text`.
    pub(crate) fn tool_result(text: &str) -> Self {
        Self {
            text: text.to_owned(),
            is_error: false,
        }
    }

    /// A tool that ran and failed, saying `text`.
    pub(crate) fn tool_failure(text: &str) -> Self {
        Self {
            text: text.to_owned(),
            is_error: true,
        }
    }
}

/// Which transport carried a `tools/call` to the stub.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StubToolCallTransport {
    /// One request over `POST /mcp`.
    StreamableHttpPost,
    /// A `/mcp/stdio` connection's upgraded project.
    McpStdioConnection,
}

/// One `tools/call` the stub received, as the runtime would have.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RecordedToolCall {
    pub tool_name: String,
    /// The call's arguments object; empty when it sent none.
    pub tool_arguments: serde_json::Value,
    pub tool_call_transport: StubToolCallTransport,
}

/// How the stub answers `GET /mcp/stdio`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum StubMcpStdioUpgradeAnswer {
    /// Answer `101` and serve the stub's MCP server — the handler `/mcp` serves — over the
    /// upgraded project until the client closes it, as a runtime does.
    #[default]
    ServeTheStubMcpServer,
    /// Answer `101`, write `written_once_upgraded`, echo every byte the client sends until it
    /// half-closes, then write `written_once_the_client_half_closed` and close.
    EchoUntilTheClientHalfCloses {
        written_once_upgraded: Vec<u8>,
        written_once_the_client_half_closed: Vec<u8>,
    },
    /// Answer `101` and close the upgraded project at once, whatever the client still sends.
    CloseOnceUpgraded,
    /// Refuse the upgrade with `http_status` and an empty body.
    RefuseTheUpgrade { http_status: u16 },
    /// Read the upgrade request and never answer it.
    NeverAnswer,
}

/// One request head the stub received, as HTTP parsed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RecordedHttpRequestHead {
    pub method: String,
    pub request_target: String,
    /// Every header line, its name lowercased by the parse, in no promised order.
    pub header_lines: Vec<(String, String)>,
}

/// The project log a stub's `logs` tool pages through: the cursor after record `n` (from 0) is
/// `1:<n + 1>`, and one call answers at most `page_size` of the records after the call's `after`.
/// Records `first_written_by_a_run` reach the log once a `open_project` or `reload_project` call is answered, as the
/// load's own writing does.
#[derive(Debug, Clone)]
pub(crate) struct StubProjectLogRecords {
    pub records: Vec<serde_json::Value>,
    pub page_size: usize,
    pub first_written_by_a_run: bool,
}

/// What the stub answers. A tool named in `tool_answers_by_name` drains its own answers in order,
/// the last repeating forever; `logs` pages `project_log_records` when set; every other call
/// drains `queued_tool_answers` in order, then `fixed_tool_answer` answers forever, so a test
/// names only the rounds it cares about.
#[derive(Debug, Clone, Default)]
pub(crate) struct StubLocalApiScript {
    /// Answers by tool name, in order, the last repeating.
    pub tool_answers_by_name: HashMap<String, Vec<StubToolAnswer>>,
    /// The records `logs` pages through by `after`, when set.
    pub project_log_records: Option<StubProjectLogRecords>,
    /// Answers every call once the queue is drained; `{}` when unset.
    pub fixed_tool_answer: Option<StubToolAnswer>,
    pub queued_tool_answers: Vec<StubToolAnswer>,
    /// Refuse every call with an invalid-params MCP error carrying this message.
    pub refuse_every_tool_call_with: Option<String>,
    /// The tools `tools/list` names, each taking any object; none when empty.
    pub listed_tool_names: Vec<String>,
    /// How `/mcp/stdio` answers; serving the stub's MCP server when unset.
    pub mcp_stdio_upgrade_answer: StubMcpStdioUpgradeAnswer,
    /// Tools whose calls are recorded and never answered.
    pub tools_that_never_answer: HashSet<String>,
    /// Tools whose calls are recorded and answered only once
    /// [`StubLocalApiServer::release_the_held_tool_answers`] is called.
    pub tools_answered_once_released: HashSet<String>,
}

impl StubLocalApiScript {
    /// A script answering every tool call with `stub_tool_answer`.
    pub(crate) fn answering_every_tool_call_with(stub_tool_answer: StubToolAnswer) -> Self {
        Self {
            fixed_tool_answer: Some(stub_tool_answer),
            ..Self::default()
        }
    }

    /// A script whose `/mcp/stdio` answers as `mcp_stdio_upgrade_answer` says.
    pub(crate) fn answering_the_mcp_stdio_upgrade_with(
        mcp_stdio_upgrade_answer: StubMcpStdioUpgradeAnswer,
    ) -> Self {
        Self {
            mcp_stdio_upgrade_answer,
            ..Self::default()
        }
    }
}

struct StubLocalApiState {
    tool_answers_by_name: Mutex<HashMap<String, VecDeque<StubToolAnswer>>>,
    project_log_records: Mutex<Vec<serde_json::Value>>,
    project_log_records_a_run_writes: Mutex<Vec<serde_json::Value>>,
    project_log_page_size: Option<usize>,
    mcp_stdio_connection_closing_generation: tokio::sync::watch::Sender<u64>,
    fixed_tool_answer: StubToolAnswer,
    queued_tool_answers: Mutex<VecDeque<StubToolAnswer>>,
    refuse_every_tool_call_with: Option<String>,
    recorded_tool_calls: Mutex<Vec<RecordedToolCall>>,
    tool_names_called: Mutex<Vec<String>>,
    listed_tool_names: Vec<String>,
    mcp_stdio_upgrade_answer: StubMcpStdioUpgradeAnswer,
    recorded_mcp_stdio_request_heads: Mutex<Vec<RecordedHttpRequestHead>>,
    recorded_mcp_stdio_client_bytes: Mutex<Vec<u8>>,
    tools_that_never_answer: HashSet<String>,
    tools_answered_once_released: HashSet<String>,
    held_tool_answers_released: tokio::sync::watch::Sender<bool>,
}

#[derive(Clone)]
struct StubLocalApiMcpServerHandler {
    stub_state: Arc<StubLocalApiState>,
    tool_call_transport: StubToolCallTransport,
}

impl ServerHandler for StubLocalApiMcpServerHandler {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("stub-local-api", "0"))
    }

    fn supported_protocol_versions(&self) -> Cow<'static, [ProtocolVersion]> {
        Cow::Borrowed(STUB_SERVED_MCP_PROTOCOL_VERSIONS)
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let any_object_input_schema = Arc::new(
            serde_json::json!({ "type": "object" })
                .as_object()
                .unwrap()
                .clone(),
        );
        Ok(ListToolsResult::with_all_items(
            self.stub_state
                .listed_tool_names
                .iter()
                .map(|listed_tool_name| {
                    Tool::new(
                        listed_tool_name.clone(),
                        "a scripted stub tool",
                        any_object_input_schema.clone(),
                    )
                })
                .collect(),
        ))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        self.stub_state
            .tool_names_called
            .lock()
            .unwrap()
            .push(request.name.to_string());
        let request = the_operation_a_tool_call_runs(request);
        self.stub_state
            .recorded_tool_calls
            .lock()
            .unwrap()
            .push(RecordedToolCall {
                tool_name: request.name.to_string(),
                tool_arguments: serde_json::Value::Object(
                    request.arguments.clone().unwrap_or_default(),
                ),
                tool_call_transport: self.tool_call_transport,
            });
        if let Some(refusal_message) = &self.stub_state.refuse_every_tool_call_with {
            return Err(ErrorData::invalid_params(refusal_message.clone(), None));
        }
        if self
            .stub_state
            .tools_that_never_answer
            .contains(request.name.as_ref())
        {
            return std::future::pending().await;
        }
        if self
            .stub_state
            .tools_answered_once_released
            .contains(request.name.as_ref())
        {
            let mut held_tool_answers_released =
                self.stub_state.held_tool_answers_released.subscribe();
            let _ = held_tool_answers_released
                .wait_for(|released| *released)
                .await;
        }
        let answer = self.stub_state.answer_for(&request);
        let content = vec![ContentBlock::text(answer.text)];
        Ok(if answer.is_error {
            CallToolResult::error(content)
        } else {
            CallToolResult::success(content)
        }
        .into())
    }
}

/// The call a `tools/call` runs: the operation and params a `call_operation` carries, as the
/// runtime unwraps it, and any other tool call as sent.
fn the_operation_a_tool_call_runs(request: CallToolRequestParams) -> CallToolRequestParams {
    if request.name != CALL_OPERATION_TOOL_NAME {
        return request;
    }
    let mut arguments = request.arguments.unwrap_or_default();
    let operation = match arguments.remove("operation") {
        Some(serde_json::Value::String(operation)) => operation,
        operation => panic!("`call_operation` names its operation, and was sent {operation:?}"),
    };
    let params = match arguments.remove("params") {
        Some(serde_json::Value::Object(params)) => params,
        None => serde_json::Map::new(),
        params => panic!("`call_operation`'s params are an object, and it was sent {params:?}"),
    };
    CallToolRequestParams::new(operation).with_arguments(params)
}

impl StubLocalApiState {
    fn answer_for(&self, request: &CallToolRequestParams) -> StubToolAnswer {
        if OPEN_OR_RELOAD_PROJECT_TOOL_NAMES.contains(&request.name.as_ref()) {
            let written_by_the_run =
                std::mem::take(&mut *self.project_log_records_a_run_writes.lock().unwrap());
            self.project_log_records
                .lock()
                .unwrap()
                .extend(written_by_the_run);
        }
        if let Some(answers_for_this_tool) = self
            .tool_answers_by_name
            .lock()
            .unwrap()
            .get_mut(request.name.as_ref())
            && let Some(next_answer) = answers_for_this_tool.front().cloned()
        {
            if answers_for_this_tool.len() > 1 {
                answers_for_this_tool.pop_front();
            }
            return next_answer;
        }
        if request.name == LOGS_TOOL_NAME
            && let Some(project_log_page_size) = self.project_log_page_size
        {
            return self.project_log_records_page(request, project_log_page_size);
        }
        self.queued_tool_answers
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| self.fixed_tool_answer.clone())
    }

    /// The `logs` page for `request`: the records after its cursor `after`, at most its `count`
    /// and at most `project_log_page_size` of them, in the local API's shape.
    fn project_log_records_page(
        &self,
        request: &CallToolRequestParams,
        project_log_page_size: usize,
    ) -> StubToolAnswer {
        let arguments = request.arguments.clone().unwrap_or_default();
        let after = arguments
            .get("after")
            .and_then(serde_json::Value::as_str)
            .and_then(|cursor| cursor.strip_prefix("1:"))
            .and_then(|lines_before| lines_before.parse::<usize>().ok())
            .unwrap_or(0);
        let requested_count = arguments
            .get("count")
            .and_then(serde_json::Value::as_u64)
            .map_or(usize::MAX, |count| count as usize);
        let records: Vec<serde_json::Value> = self
            .project_log_records
            .lock()
            .unwrap()
            .iter()
            .skip(after)
            .take(project_log_page_size.min(requested_count))
            .cloned()
            .collect();
        let next_after = format!("1:{}", after + records.len());
        StubToolAnswer::tool_result(
            &serde_json::json!({
                "project_directory": arguments.get("project_directory").cloned().unwrap_or_default(),
                "records": records,
                "next_after": next_after,
                "records_no_longer_held": false,
            })
            .to_string(),
        )
    }
}

/// `/mcp/stdio`: record the head, then refuse or answer `101` and play the scripted project.
async fn answer_mcp_stdio_upgrade_request(
    State(stub_state): State<Arc<StubLocalApiState>>,
    mut upgrade_request: axum::extract::Request,
) -> Response {
    stub_state
        .recorded_mcp_stdio_request_heads
        .lock()
        .unwrap()
        .push(RecordedHttpRequestHead {
            method: upgrade_request.method().to_string(),
            request_target: upgrade_request.uri().to_string(),
            header_lines: upgrade_request
                .headers()
                .iter()
                .map(|(header_name, header_value)| {
                    (
                        header_name.as_str().to_owned(),
                        header_value.to_str().unwrap().to_owned(),
                    )
                })
                .collect(),
        });
    match stub_state.mcp_stdio_upgrade_answer {
        StubMcpStdioUpgradeAnswer::RefuseTheUpgrade { http_status } => {
            return StatusCode::from_u16(http_status).unwrap().into_response();
        }
        StubMcpStdioUpgradeAnswer::NeverAnswer => {
            return std::future::pending::<Response>().await;
        }
        StubMcpStdioUpgradeAnswer::ServeTheStubMcpServer
        | StubMcpStdioUpgradeAnswer::EchoUntilTheClientHalfCloses { .. }
        | StubMcpStdioUpgradeAnswer::CloseOnceUpgraded => {}
    }
    let pending_upgrade = hyper::upgrade::on(&mut upgrade_request);
    tokio::spawn(async move {
        if let Ok(upgraded_connection) = pending_upgrade.await {
            play_the_upgraded_mcp_stdio_project(stub_state, TokioIo::new(upgraded_connection))
                .await;
        }
    });
    (
        StatusCode::SWITCHING_PROTOCOLS,
        [
            (header::CONNECTION, "upgrade"),
            (header::UPGRADE, MCP_STDIO_UPGRADE_PROTOCOL_TOKEN),
        ],
    )
        .into_response()
}

async fn play_the_upgraded_mcp_stdio_project(
    stub_state: Arc<StubLocalApiState>,
    mut upgraded_mcp_stdio_project: TokioIo<hyper::upgrade::Upgraded>,
) {
    match stub_state.mcp_stdio_upgrade_answer.clone() {
        StubMcpStdioUpgradeAnswer::ServeTheStubMcpServer => {
            let mut connection_closing_generation = stub_state
                .mcp_stdio_connection_closing_generation
                .subscribe();
            let mcp_server_handler = StubLocalApiMcpServerHandler {
                stub_state,
                tool_call_transport: StubToolCallTransport::McpStdioConnection,
            };
            if let Ok(running_mcp_server) =
                mcp_server_handler.serve(upgraded_mcp_stdio_project).await
            {
                let cancellation_token = running_mcp_server.cancellation_token();
                tokio::select! {
                    _served_until_the_client_closed = running_mcp_server.waiting() => {}
                    _closing_requested = connection_closing_generation.changed() => {
                        cancellation_token.cancel();
                    }
                }
            }
        }
        StubMcpStdioUpgradeAnswer::EchoUntilTheClientHalfCloses {
            written_once_upgraded,
            written_once_the_client_half_closed,
        } => {
            if upgraded_mcp_stdio_project
                .write_all(&written_once_upgraded)
                .await
                .is_err()
            {
                return;
            }
            let mut client_chunk = [0_u8; 4096];
            loop {
                let read_byte_count = match upgraded_mcp_stdio_project.read(&mut client_chunk).await
                {
                    Ok(0) | Err(_) => break,
                    Ok(read_byte_count) => read_byte_count,
                };
                stub_state
                    .recorded_mcp_stdio_client_bytes
                    .lock()
                    .unwrap()
                    .extend_from_slice(&client_chunk[..read_byte_count]);
                if upgraded_mcp_stdio_project
                    .write_all(&client_chunk[..read_byte_count])
                    .await
                    .is_err()
                {
                    return;
                }
            }
            let _written_or_the_client_gone = upgraded_mcp_stdio_project
                .write_all(&written_once_the_client_half_closed)
                .await;
            let _closed_or_already_gone = upgraded_mcp_stdio_project.shutdown().await;
        }
        StubMcpStdioUpgradeAnswer::CloseOnceUpgraded
        | StubMcpStdioUpgradeAnswer::RefuseTheUpgrade { .. }
        | StubMcpStdioUpgradeAnswer::NeverAnswer => {}
    }
}

/// The stub's router: `/mcp` as a runtime's local API configures it — stateless, JSON answers, no
/// allowed-hosts check since the socket's file mode is the gate — and the `/mcp/stdio` upgrade. Axum routes on the request target's path, so `rmcp`'s absolute-form `POST
/// http://localhost/mcp` reaches `/mcp` as RFC 9112 §3.2.2 requires.
fn stub_local_api_router(stub_state: Arc<StubLocalApiState>) -> axum::Router {
    let mcp_server_handler = StubLocalApiMcpServerHandler {
        stub_state: stub_state.clone(),
        tool_call_transport: StubToolCallTransport::StreamableHttpPost,
    };
    let local_api_mcp_service = StreamableHttpService::new(
        move || Ok(mcp_server_handler.clone()),
        Arc::new(NeverSessionManager::default()),
        StreamableHttpServerConfig::default()
            .with_legacy_session_mode(false)
            .with_stateless_protocol_metadata_required(true)
            .with_json_response(true)
            .disable_allowed_hosts(),
    );
    axum::Router::new()
        .route_service(MCP_STREAMABLE_HTTP_ROUTE_PATH, local_api_mcp_service)
        .route(
            MCP_STDIO_UPGRADE_REQUEST_TARGET,
            axum::routing::get(answer_mcp_stdio_upgrade_request),
        )
        .with_state(stub_state)
}

/// A stub local API being served; dropping it stops serving and removes its socket.
pub(crate) struct StubLocalApiServer {
    /// The socket the stub answers on.
    pub local_api_socket_path: PathBuf,
    stub_state: Arc<StubLocalApiState>,
    stop_serving: Option<tokio::sync::oneshot::Sender<()>>,
    serving_thread: Option<std::thread::JoinHandle<()>>,
    fresh_local_api_socket_directory: Option<tempfile::TempDir>,
}

impl StubLocalApiServer {
    /// Serve `stub_local_api_script` on a fresh socket; it accepts connections once this returns.
    pub(crate) fn serve(stub_local_api_script: StubLocalApiScript) -> Self {
        let local_api_socket_directory = tempfile::Builder::new()
            .prefix("tl-stub-")
            .tempdir_in(SHORT_SOCKET_DIRECTORY_PARENT)
            .unwrap();
        let mut stub_local_api_server = Self::serve_at(
            &local_api_socket_directory.path().join("local-api.sock"),
            stub_local_api_script,
        );
        stub_local_api_server.fresh_local_api_socket_directory = Some(local_api_socket_directory);
        stub_local_api_server
    }

    /// Serve `stub_local_api_script` on `local_api_socket_path`, whose directory exists; it
    /// accepts connections once this returns, and the socket is removed when it is dropped.
    pub(crate) fn serve_at(
        local_api_socket_path: &Path,
        stub_local_api_script: StubLocalApiScript,
    ) -> Self {
        let local_api_socket_path = local_api_socket_path.to_path_buf();
        let bound_listener =
            std::os::unix::net::UnixListener::bind(&local_api_socket_path).unwrap();
        bound_listener.set_nonblocking(true).unwrap();

        let stub_state = Arc::new(StubLocalApiState {
            tool_answers_by_name: Mutex::new(
                stub_local_api_script
                    .tool_answers_by_name
                    .into_iter()
                    .map(|(tool_name, answers)| (tool_name, answers.into()))
                    .collect(),
            ),
            project_log_page_size: stub_local_api_script
                .project_log_records
                .as_ref()
                .map(|project_log_records| project_log_records.page_size),
            project_log_records: Mutex::new(
                stub_local_api_script
                    .project_log_records
                    .as_ref()
                    .filter(|project_log_records| !project_log_records.first_written_by_a_run)
                    .map(|project_log_records| project_log_records.records.clone())
                    .unwrap_or_default(),
            ),
            project_log_records_a_run_writes: Mutex::new(
                stub_local_api_script
                    .project_log_records
                    .filter(|project_log_records| project_log_records.first_written_by_a_run)
                    .map(|project_log_records| project_log_records.records)
                    .unwrap_or_default(),
            ),
            mcp_stdio_connection_closing_generation: tokio::sync::watch::Sender::new(0),
            fixed_tool_answer: stub_local_api_script
                .fixed_tool_answer
                .unwrap_or_else(|| StubToolAnswer::tool_result(STUB_DEFAULT_TOOL_ANSWER_TEXT)),
            queued_tool_answers: Mutex::new(stub_local_api_script.queued_tool_answers.into()),
            refuse_every_tool_call_with: stub_local_api_script.refuse_every_tool_call_with,
            recorded_tool_calls: Mutex::new(Vec::new()),
            tool_names_called: Mutex::new(Vec::new()),
            listed_tool_names: stub_local_api_script.listed_tool_names,
            mcp_stdio_upgrade_answer: stub_local_api_script.mcp_stdio_upgrade_answer,
            recorded_mcp_stdio_request_heads: Mutex::new(Vec::new()),
            recorded_mcp_stdio_client_bytes: Mutex::new(Vec::new()),
            tools_that_never_answer: stub_local_api_script.tools_that_never_answer,
            tools_answered_once_released: stub_local_api_script.tools_answered_once_released,
            held_tool_answers_released: tokio::sync::watch::Sender::new(false),
        });
        let (stop_serving, serving_stopped) = tokio::sync::oneshot::channel::<()>();
        let served_stub_state = stub_state.clone();
        let serving_thread = std::thread::spawn(move || {
            let serving_tokio_runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            serving_tokio_runtime.block_on(async move {
                let local_api_listener =
                    tokio::net::UnixListener::from_std(bound_listener).unwrap();
                tokio::spawn(
                    axum::serve(local_api_listener, stub_local_api_router(served_stub_state))
                        .into_future(),
                );
                // Dropping the runtime on return ends every connection still open.
                let _stopped_or_abandoned = serving_stopped.await;
            });
        });
        Self {
            local_api_socket_path,
            stub_state,
            stop_serving: Some(stop_serving),
            serving_thread: Some(serving_thread),
            fresh_local_api_socket_directory: None,
        }
    }

    /// Serve a stub that answers every tool call with `stub_tool_answer`.
    pub(crate) fn serve_answering_every_tool_call_with(stub_tool_answer: StubToolAnswer) -> Self {
        Self::serve(StubLocalApiScript::answering_every_tool_call_with(
            stub_tool_answer,
        ))
    }

    /// Serve a stub that answers every tool call `{}`.
    pub(crate) fn serve_default() -> Self {
        Self::serve(StubLocalApiScript::default())
    }

    /// Serve a stub whose `/mcp/stdio` answers as `mcp_stdio_upgrade_answer` says.
    pub(crate) fn serve_answering_the_mcp_stdio_upgrade_with(
        mcp_stdio_upgrade_answer: StubMcpStdioUpgradeAnswer,
    ) -> Self {
        Self::serve(StubLocalApiScript::answering_the_mcp_stdio_upgrade_with(
            mcp_stdio_upgrade_answer,
        ))
    }

    /// Answer every call held by `tools_answered_once_released`, and each later one at once.
    pub(crate) fn release_the_held_tool_answers(&self) {
        self.stub_state
            .held_tool_answers_released
            .send_replace(true);
    }

    /// Every tool call received so far, in arrival order.
    pub(crate) fn recorded_tool_calls(&self) -> Vec<RecordedToolCall> {
        self.stub_state.recorded_tool_calls.lock().unwrap().clone()
    }

    /// The name each `tools/call` named, before a `call_operation` is unwrapped, in arrival
    /// order.
    pub(crate) fn recorded_tool_names_called(&self) -> Vec<String> {
        self.stub_state.tool_names_called.lock().unwrap().clone()
    }

    /// The transport of every call to `tool_name` received so far, in arrival order.
    pub(crate) fn recorded_transports_of(&self, tool_name: &str) -> Vec<StubToolCallTransport> {
        self.recorded_tool_calls()
            .into_iter()
            .filter(|recorded_tool_call| recorded_tool_call.tool_name == tool_name)
            .map(|recorded_tool_call| recorded_tool_call.tool_call_transport)
            .collect()
    }

    /// The arguments of every call to `tool_name` received so far, in arrival order.
    pub(crate) fn recorded_arguments_of(&self, tool_name: &str) -> Vec<serde_json::Value> {
        self.recorded_tool_calls()
            .into_iter()
            .filter(|recorded_tool_call| recorded_tool_call.tool_name == tool_name)
            .map(|recorded_tool_call| recorded_tool_call.tool_arguments)
            .collect()
    }

    /// Append `appended_records` to the project log `logs` pages through, after its last record.
    pub(crate) fn append_project_log_records(&self, appended_records: Vec<serde_json::Value>) {
        self.stub_state
            .project_log_records
            .lock()
            .unwrap()
            .extend(appended_records);
    }

    /// Close every `/mcp/stdio` connection serving the stub's MCP server, as a runtime that
    /// crashed or was stopped does; the stub keeps accepting new ones.
    pub(crate) fn close_every_mcp_stdio_connection(&self) {
        self.stub_state
            .mcp_stdio_connection_closing_generation
            .send_modify(|closing_generation| *closing_generation += 1);
    }

    /// The head of every `/mcp/stdio` request received so far, in arrival order.
    pub(crate) fn recorded_mcp_stdio_request_heads(&self) -> Vec<RecordedHttpRequestHead> {
        self.stub_state
            .recorded_mcp_stdio_request_heads
            .lock()
            .unwrap()
            .clone()
    }

    /// Every byte a client sent over an echoing `/mcp/stdio` project so far, in arrival order.
    pub(crate) fn recorded_mcp_stdio_client_bytes(&self) -> Vec<u8> {
        self.stub_state
            .recorded_mcp_stdio_client_bytes
            .lock()
            .unwrap()
            .clone()
    }
}

impl Drop for StubLocalApiServer {
    fn drop(&mut self) {
        if let Some(stop_serving) = self.stop_serving.take() {
            let _serving_already_ended = stop_serving.send(());
        }
        if let Some(serving_thread) = self.serving_thread.take() {
            let _serving_thread_outcome = serving_thread.join();
        }
        let _removed_or_already_gone = std::fs::remove_file(&self.local_api_socket_path);
    }
}

/// The text a runtime's `open_project` or `reload_project` answers with once it queued the load `action` of the
/// project in `project_directory`.
pub(crate) fn open_or_reload_project_tool_result_text(
    action: &str,
    project_directory: &Path,
) -> String {
    serde_json::json!({ "action": action, "project_directory": project_directory }).to_string()
}
