# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A client of the machine's runtime's local API, from the suite venv alone.

Nothing here imports `tatolab.runtime`: `/health` and the JSON-RPC route
`/control` are plain HTTP over the local API's socket — a named pipe on Windows — and
MCP is the official MCP Python SDK's streamable-HTTP client over the same one.
One runtime holds every project open in it, so a call or wait about one
project's graph names that project by its id; `graph` without one answers
`{"machine", "projects": [...]}`. An open project's graph places each of its comps
as one node holding the comp's graph, and `graph` here lifts every comp's nodes,
links and groups into one level, as a one-comp project's tests read them. A graph's
nodes carry their state at `components["state"]`, its links at `state`.
"""

from __future__ import annotations

import asyncio
import json
import time
from collections.abc import Awaitable, Callable, Coroutine, Iterable
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from typing import Any, TypeVar

import httpx2
from mcp.client.client import Client
from mcp.client.streamable_http import streamable_http_client
from mcp.shared.exceptions import MCPError
from mcp.types import TextContent

from platform_the_suite_runs_on import http_transport_over_the_local_api

#: Fills `Host`; the socket path is the address.
LOCAL_API_BASE_URL = "http://localhost"

LOCAL_API_MCP_URL = f"{LOCAL_API_BASE_URL}/mcp"

LOCAL_API_REQUEST_TIMEOUT_SECONDS = 30.0
EVERY_NODE_RUNNING_TIMEOUT_SECONDS = 90.0
LINK_STATE_TIMEOUT_SECONDS = 15.0
GRAPH_POLL_INTERVAL_SECONDS = 0.05
#: How long a project action is followed: a first sync fetches the project's dependencies.
PROJECT_ACTION_FOLLOW_DEADLINE_SECONDS = 480.0
PROJECT_ACTION_FOLLOW_POLL_SECONDS = 0.1

RUNNING_NODE_STATE = "Running"
#: The diagnostic a node carries while one of its computed values builds its first value; the
#: node runs no frame until every one has.
COMPUTED_VALUE_NOT_YET_BUILT_DIAGNOSTIC_KIND = "computed_value_not_yet_built"
#: The diagnostic a node carries once a build of one of its computed values failed.
COMPUTED_VALUE_BUILD_FAILED_DIAGNOSTIC_KIND = "computed_value_build_failed"
#: The component an interface node carries what it declares under.
GRAPH_INTERFACE_COMPONENT_KEY = "graph_interface"
#: The component a variable node carries what it holds under.
GRAPH_VARIABLE_COMPONENT_KEY = "graph_variable"
#: The states a node passes through before its `setup` has run, as the engine renders them.
NODE_STATES_BEFORE_SETUP_COMPLETED = ("Pending", "Idle")
LINK_ERROR_STATE = "error"

McpAnswer = TypeVar("McpAnswer")


#: The JSON-RPC route every control operation is a method of.
CONTROL_JSON_RPC_ROUTE = "/control"

#: The MCP tool that runs any operation the runtime serves to agents, by name.
CALL_OPERATION_TOOL_NAME = "call_operation"


def call_operation_tool_call(
    operation_name: str, params: "dict[str, Any] | None" = None
) -> "tuple[str, dict[str, Any]]":
    """The MCP tool and arguments that run `operation_name` with `params`."""
    return CALL_OPERATION_TOOL_NAME, {"operation": operation_name, "params": params or {}}


def run_to_completion(work: "Coroutine[Any, Any, Any]") -> Any:
    """What `work` answers, run on a thread of its own, so a test's own event loop may call this."""
    with ThreadPoolExecutor(max_workers=1) as thread_of_its_own:
        return thread_of_its_own.submit(asyncio.run, work).result()


class LocalApiRefusedTheRequest(Exception):
    """A local API route answered with a status other than 200."""


class LocalApiRefusedTheCall(LocalApiRefusedTheRequest):
    """A control operation answered with a JSON-RPC error, held as `error`."""

    def __init__(self, method: str, error: "dict[str, Any]") -> None:
        super().__init__(f"`{method}` was refused: {error}")
        self.error = error


def mcp_error_raised_in(raised: BaseException) -> MCPError:
    """The protocol error an MCP client raised, out of any exception group anyio wrapped it in."""
    if isinstance(raised, MCPError):
        return raised
    for inner in getattr(raised, "exceptions", ()):
        try:
            return mcp_error_raised_in(inner)
        except AssertionError:
            continue
    raise AssertionError(f"no protocol error in {raised!r}")


class LocalApiClient:
    """The machine's runtime's local API, reached at its socket."""

    def __init__(self, local_api_socket_path: Path) -> None:
        self.local_api_socket_path = Path(local_api_socket_path)

    def _http_request(
        self, method: str, route: str, *, json_body: "dict[str, Any] | None" = None
    ) -> httpx2.Response:
        """One request on a connection of its own; a runtime that is not there raises
        `ConnectionError`."""

        async def requested() -> httpx2.Response:
            async with httpx2.AsyncClient(
                transport=http_transport_over_the_local_api(self.local_api_socket_path),
                base_url=LOCAL_API_BASE_URL,
                timeout=LOCAL_API_REQUEST_TIMEOUT_SECONDS,
            ) as http_client:
                return await http_client.request(method, route, json=json_body)

        try:
            return run_to_completion(requested())
        except httpx2.TransportError as failure:
            raise ConnectionError(
                f"{method} {route} at {self.local_api_socket_path} failed: {failure!r}"
            ) from failure

    def get_text(self, route: str) -> str:
        """GET `route` and return its body as text; any status but 200 raises."""
        response = self._http_request("GET", route)
        if response.status_code != 200:
            raise LocalApiRefusedTheRequest(
                f"GET {route} answered {response.status_code}: {response.text}"
            )
        return response.text

    def control_call(self, method: str, params: "dict[str, Any] | None" = None) -> Any:
        """One JSON-RPC call on `POST /control`; its result, and a JSON-RPC error raises."""
        request = {"jsonrpc": "2.0", "id": 1, "method": method, "params": params or {}}
        response = self._http_request("POST", CONTROL_JSON_RPC_ROUTE, json_body=request)
        if response.status_code != 200:
            raise LocalApiRefusedTheRequest(
                f"POST {CONTROL_JSON_RPC_ROUTE} answered {response.status_code}: {response.text}"
            )
        answered = response.json()
        if "error" in answered:
            raise LocalApiRefusedTheCall(method, answered["error"])
        return answered["result"]

    def health(self) -> str:
        """`GET /health`: `ok` from a local API that answers."""
        return self.get_text("/health")

    def graph_as_rendered(self, project: "str | None" = None) -> "dict[str, Any]":
        """`graph`: the open project's live graph as the runtime renders it — a node placing
        each comp, holding the comp's graph — or, with no project, `{"machine", "projects"}`."""
        return self.control_call("graph", {} if project is None else {"comp": project})

    def graph(self, project: "str | None" = None) -> "dict[str, Any]":
        """The open project's live graph, each comp's nodes, links and groups lifted into one
        level; with no project, `{"machine", "projects"}` as rendered."""
        rendered = self.graph_as_rendered(project)
        return rendered if project is None else each_comp_lifted_into_one_level(rendered)

    def the_comp_placed_alone(self, project: str) -> str:
        """The asset UUID of the one comp the open project `project` places, which a graph edit
        names as its `comp`."""
        placing = self.graph_as_rendered(project)["nodes"]
        assert len(placing) == 1, f"the project {project} places other than one comp: {placing}"
        return str(placing[0]["id"])

    def graph_of_a_project_holding_one(self, project: str) -> "dict[str, Any] | None":
        """`project`'s graph, as `graph` answers it; `None` when the runtime refuses it, holding no
        graph for it, as for a project recorded failed before its graph loaded."""
        try:
            return self.graph(project)
        except LocalApiRefusedTheCall as refusal:
            if refusal.error.get("data", {}).get("refusal_code") in ("refused", "comp_not_found"):
                return None
            raise

    def list_open_projects(self) -> "list[dict[str, Any]]":
        """MCP `list_open_projects`: each project the runtime holds open, `{project_id,
        display_name, location, state, condition, node_count, failed_because,
        capture_devices_whose_access_was_never_asked_for, action, step, time_held}`."""
        return self.call_tool("list_open_projects")["projects"]

    def project_action_once_ended(
        self, action: str, *, timeout: float = PROJECT_ACTION_FOLLOW_DEADLINE_SECONDS
    ) -> "dict[str, Any]":
        """MCP `describe_project_action` of `action`, once its `state` is `done`, `failed` or
        `canceled`."""
        deadline = time.monotonic() + timeout
        while True:
            described = self.call_tool("describe_project_action", {"action": action})
            if described["state"] in ("done", "failed", "canceled"):
                return described
            assert time.monotonic() < deadline, (
                f"the project action {action} did not end within {timeout}s: {described}"
            )
            time.sleep(PROJECT_ACTION_FOLLOW_POLL_SECONDS)

    def answer_over_mcp(
        self,
        operation: "Callable[[Client], Awaitable[McpAnswer]]",
        *,
        mode: str = "auto",
        timeout: float = LOCAL_API_REQUEST_TIMEOUT_SECONDS,
    ) -> McpAnswer:
        """Run one operation on an MCP client connected for it alone, each request
        waiting up to `timeout` seconds."""

        async def connected_operation() -> McpAnswer:
            async with httpx2.AsyncClient(
                transport=http_transport_over_the_local_api(self.local_api_socket_path),
                timeout=timeout,
            ) as http_client, Client(
                streamable_http_client(LOCAL_API_MCP_URL, http_client=http_client), mode=mode
            ) as client:
                return await operation(client)

        return run_to_completion(connected_operation())

    def call_tool(
        self,
        tool_name: str,
        arguments: "dict[str, Any] | None" = None,
        *,
        timeout: float = LOCAL_API_REQUEST_TIMEOUT_SECONDS,
    ) -> Any:
        """The operation `tool_name` run through the MCP tool `call_operation`.

        Its first text content parsed as JSON; a tool error raises.
        """
        result = self.answer_over_mcp(
            lambda client: client.call_tool(*call_operation_tool_call(tool_name, arguments)),
            timeout=timeout,
        )
        assert result.is_error is False, f"`{tool_name}` failed: {result.content}"
        stated = result.content[0]
        assert isinstance(stated, TextContent), result.content
        return json.loads(stated.text)

    def call_tool_refusal(
        self,
        tool_name: str,
        arguments: "dict[str, Any] | None" = None,
        *,
        timeout: float = LOCAL_API_REQUEST_TIMEOUT_SECONDS,
    ) -> str:
        """The operation `tool_name` run through `call_operation`, which must fail.

        Returns why, and a success raises.

        The reason is the protocol error's message when the server refused the
        request, else the `runtime_words` of the refusal its tool error carries.
        """
        try:
            result = self.answer_over_mcp(
                lambda client: client.call_tool(*call_operation_tool_call(tool_name, arguments)),
                timeout=timeout,
            )
        except Exception as raised:
            return str(mcp_error_raised_in(raised))
        assert result.is_error is True, f"`{tool_name}` succeeded: {result.content}"
        stated = result.content[0]
        assert isinstance(stated, TextContent), result.content
        refusal = json.loads(stated.text)
        assert refusal == (result.structured_content or {}).get("refusal"), result
        return str(refusal["runtime_words"])

    def await_every_node_running(
        self,
        *,
        project: str,
        expected_node_names: "Iterable[str] | None" = None,
        timeout: float = EVERY_NODE_RUNNING_TIMEOUT_SECONDS,
    ) -> "dict[str, Any]":
        """Poll the project's graph until every node — and each of `expected_node_names` — is Running
        with every computed value built.

        A node inside a fragment counts under its path of names, `look/soft/sink`; the
        fragment itself runs nothing and has no state. A Running node whose computed value is
        still building its first value runs no frame, so the project's condition carries none of
        those. Once every node is Running, a computed value whose build failed fails the wait
        at once, naming it, since it gets no value until an input it read changes. Returns the graph that satisfied it;
        past the timeout raises naming each node's last state and each computed value still
        building.
        """
        expected = set(expected_node_names or ())
        deadline = time.monotonic() + timeout
        node_states: "dict[str, Any]" = {}
        still_building: "list[dict[str, Any]]" = []
        while True:
            graph = self.graph(project)
            node_states = node_states_at_every_level(graph["nodes"], "")
            if (
                node_states
                and expected <= node_states.keys()
                and all(state == RUNNING_NODE_STATE for state in node_states.values())
            ):
                still_building = self._computed_values_still_building_in(project)
                if not still_building:
                    return graph
            if time.monotonic() >= deadline:
                raise AssertionError(
                    f"not every node was {RUNNING_NODE_STATE} with its computed values built "
                    f"within {timeout}s (expected {sorted(expected)}): {node_states}; still "
                    f"building: {still_building}"
                )
            time.sleep(GRAPH_POLL_INTERVAL_SECONDS)

    def _computed_values_still_building_in(self, project: str) -> "list[dict[str, Any]]":
        """Each diagnostic of a computed value building its first value the project's condition
        carries; a failed build raises naming it."""
        (listed,) = [listed for listed in self.list_open_projects() if listed["project_id"] == project]
        diagnostics = listed["condition"]["diagnostics"]
        failed = [
            diagnostic
            for diagnostic in diagnostics
            if diagnostic["kind"] == COMPUTED_VALUE_BUILD_FAILED_DIAGNOSTIC_KIND
        ]
        if failed:
            raise AssertionError(f"a computed value of the project failed its build: {failed}")
        return [
            diagnostic
            for diagnostic in diagnostics
            if diagnostic["kind"] == COMPUTED_VALUE_NOT_YET_BUILT_DIAGNOSTIC_KIND
        ]

    def await_every_node_past_setup(
        self, *, project: str, timeout: float = EVERY_NODE_RUNNING_TIMEOUT_SECONDS
    ) -> "dict[str, Any]":
        """Poll the project's graph until no node is still before setup, and return each node's state.

        `Running` is a setup that returned and `Error` one that refused, so a
        caller asserting a refusal reads it here without waiting out a timeout
        for a `Running` that will never come. Past the timeout raises naming
        each node's last state.
        """
        deadline = time.monotonic() + timeout
        node_states: "dict[str, Any]" = {}
        while True:
            node_states = {
                node["name"]: node.get("components", {}).get("state")
                for node in self.graph(project)["nodes"]
            }
            if node_states and not any(
                state in NODE_STATES_BEFORE_SETUP_COMPLETED for state in node_states.values()
            ):
                return node_states
            if time.monotonic() >= deadline:
                raise AssertionError(
                    f"a node was still before setup after {timeout}s: {node_states}"
                )
            time.sleep(GRAPH_POLL_INTERVAL_SECONDS)

    def await_the_diagnostic_of_a_node(
        self,
        *,
        project: str,
        node_name: str,
        kind: str,
        timeout: float = EVERY_NODE_RUNNING_TIMEOUT_SECONDS,
    ) -> "dict[str, Any]":
        """Poll `list_open_projects` until the project's condition carries a diagnostic of `kind` placed
        on the node named `node_name`, and return it. Past the timeout raises naming the
        diagnostics the project carried last."""
        deadline = time.monotonic() + timeout
        diagnostics: "list[dict[str, Any]]" = []
        while True:
            (listed,) = [listed for listed in self.list_open_projects() if listed["project_id"] == project]
            diagnostics = listed["condition"]["diagnostics"]
            for diagnostic in diagnostics:
                place = diagnostic["place"]
                if (
                    diagnostic["kind"] == kind
                    and place.get("on") == "node"
                    and place.get("node_name") == node_name
                ):
                    return diagnostic
            if time.monotonic() >= deadline:
                raise AssertionError(
                    f"the node {node_name} carried no {kind} diagnostic within {timeout}s: "
                    f"{diagnostics}"
                )
            time.sleep(GRAPH_POLL_INTERVAL_SECONDS)

    def await_link_state(
        self,
        link_id: str,
        wanted_state: str,
        *,
        project: str,
        timeout: float = LINK_STATE_TIMEOUT_SECONDS,
    ) -> str:
        """Poll the project's graph until the link reaches `wanted_state`, and report what it reached.

        A link that reaches `error` is returned as `error (<reason>)`, so the
        caller's assertion carries the refusal; a timeout returns `still <state>`.
        """
        deadline = time.monotonic() + timeout
        link: "dict[str, Any] | None" = None
        while time.monotonic() < deadline:
            link = next(
                (each for each in self.graph(project)["links"] if each["id"] == link_id), None
            )
            if link is not None and link["state"] in (wanted_state, LINK_ERROR_STATE):
                return link["state"] + (
                    f" ({link['error_reason']})" if link.get("error_reason") else ""
                )
            time.sleep(GRAPH_POLL_INTERVAL_SECONDS)
        return f"still {link['state'] if link else 'absent'} after {timeout}s"


def node_states_at_every_level(nodes: "list[dict[str, Any]]", path_of_names: str) -> "dict[str, Any]":
    """Each running node's state under its path of names, inside every fragment `nodes` holds;
    an interface or variable node inside a fragment runs nothing and is left out."""
    node_states: "dict[str, Any]" = {}
    for node in nodes:
        node_path = f"{path_of_names}{node['name']}"
        fragment = node.get("fragment")
        components = node.get("components", {})
        if isinstance(fragment, dict):
            node_states.update(node_states_at_every_level(fragment["nodes"], f"{node_path}/"))
        elif path_of_names and (
            GRAPH_INTERFACE_COMPONENT_KEY in components or GRAPH_VARIABLE_COMPONENT_KEY in components
        ):
            continue
        else:
            node_states[node_path] = components.get("state")
    return node_states


def each_comp_lifted_into_one_level(rendered: "dict[str, Any]") -> "dict[str, Any]":
    """An open project's rendered graph with each comp it places lifted into one level: the
    comps' nodes, links and groups in place of the nodes placing them, as a graph of one comp
    reads. Any other graph is returned as it is."""
    if rendered.get("project_root") is not True:
        return rendered
    lifted = {
        key: value
        for key, value in rendered.items()
        if key not in ("project_root", "nodes", "links", "groups", "references")
    }
    nodes: "list[Any]" = []
    links: "list[Any]" = []
    groups: "list[Any]" = []
    references: "list[Any]" = []
    for placing in rendered.get("nodes", []):
        comp = placing.get("fragment") or {}
        nodes.extend(comp.get("nodes", []))
        links.extend(comp.get("links", []))
        groups.extend(comp.get("groups", []))
        running_under = f"{placing['name']}-"
        for reference in rendered.get("references", []):
            node, referenced = reference.get("node", ""), reference.get("referenced_node", "")
            if node.startswith(running_under) and referenced.startswith(running_under):
                references.append(
                    {
                        "node": node[len(running_under):],
                        "referenced_node": referenced[len(running_under):],
                    }
                )
        if "studio" not in lifted and "studio" in comp:
            lifted["studio"] = comp["studio"]
    lifted["nodes"] = nodes
    lifted["links"] = links
    if groups:
        lifted["groups"] = groups
    if references:
        lifted["references"] = references
    return lifted
