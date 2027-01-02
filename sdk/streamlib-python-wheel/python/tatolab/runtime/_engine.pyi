# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Type stubs for the compiled engine module's private bootstrap surface.

A type checker and an editor can read nothing out of `_engine.abi3.so`, so this
file describes the native names only the runtime's own Python reaches — the
bootstrap's calls and the tapped-bag decoder.

What a node is handed while it runs is declared once, in `tatolab.sdk`: its
classes as `typing.Protocol`s and its functions as runtime-backed functions.
None of it is declared here: the bootstrap reaches those classes only through
the functions that open them, typed as their Protocols.

Two gates keep this honest against the built module in CI.
`tests/runtime_backed_protocol_conformance.py` holds every native class and
function `tatolab.sdk` declares to its declaration member for member, and
holds every name the module exports to exactly one declaration, here or
there. `mypy.stubtest` checks the rest of this file, skipping the names the
conformance gate prints as its allowlist.
"""

import sys
import types
from collections.abc import Callable, Sequence
from typing import Any, Literal, TypeVar, final

from tatolab.sdk import _message
from tatolab.sdk import _node_context_protocols as _project_protocols
from tatolab.sdk import _node_function as _project_node_function

__all__ = [
    "MODULE_HOST_TABLE_ABI_MAJOR",
    "MODULE_HOST_TABLE_ABI_MINOR",
    "BlocksAndValuesOfThisHelpersNode",
    "ComputeKernelReleased",
    "DeviceOpenedInAFrame",
    "FrameDroppedAtTheFramesInFlightBudget",
    "FunctionNodeEvaluatedAsAStandaloneNode",
    "GarbageCollectionUnderWay",
    "GraphicsKernelNotReady",
    "GraphicsKernelRefused",
    "KernelCreatedInAFrame",
    "BuildsOfANodeScopeComputedValue",
    "LastBuildOfANodeScopeComputedValue",
    "NodeScopeBeingDeclared",
    "NodeScopeComputedOutsideADeclaration",
    "NodeScopeComputedValueNotYetBuilt",
    "NodeScopeHandleOfAnotherScope",
    "NodeScopeInput",
    "NodeScopeReadInTheBody",
    "NodeScopeReadOutsideABuildOrAFrame",
    "RunningNodeScope",
    "SessionStartedInAFrame",
    "TimedBlock",
    "WaitForTheEngine",
    "begin_to_wait_for_the_engine",
    "capture_this_helper_processes_engine_log_records",
    "drain_the_engine_log_records_this_helper_captured",
    "engine_build_id_compiled_into_this_extension",
    "feed_an_input_port_from_a_function_node_island",
    "finish_waiting_for_the_engine",
    "hand_an_unread_message_on",
    "limited_access_view_of_runtime_context_for_helper_process",
    "not_ready_report_on_runtime_context",
    "contents_report_on_runtime_context",
    "contents_editor_on_runtime_context",
    "note_execution_mode_from_parent_on_runtime_context",
    "note_stop_request_from_parent_on_runtime_context",
    "open_node_link_data_access_for_helper_process",
    "open_runtime_context_full_access_for_helper_process",
    "queue_a_fire_of_each_trigger_input",
    "read_each_unlinked_input_port_as_its_pin_value",
    "read_the_control_value_at_an_input_port",
    "read_the_named_value_at_an_input_port",
    "read_the_parts_at_an_input_port",
    "read_the_stored_value_at_an_input_port",
    "read_the_message_at_an_input_port_unread",
    "read_the_message_of_a_named_value_at_an_input_port",
    "read_the_message_of_a_stored_value_at_an_input_port",
    "run_the_scheduling_loop_of_this_helper",
    "stop_feeding_an_input_port_from_a_function_node_island",
    "take_each_function_node_raise_newly_noted",
    "wait_until_readable",
    "why_each_function_node_its_islands_call_is_raising",
    "write_the_named_value_on_an_output_port",
    "write_the_stored_value_on_an_output_port",
]

_TimedFunction = TypeVar("_TimedFunction", bound=Callable[..., Any])

MODULE_HOST_TABLE_ABI_MAJOR: int
"""The module host table major this runtime serves; a module's native code built for another is refused."""

MODULE_HOST_TABLE_ABI_MINOR: int
"""The module host table minor this runtime serves; a module's native code built for a newer one is refused."""

@final
class FunctionNodeEvaluatedAsAStandaloneNode:
    """A function node a helper runs as a standalone node, once it is promoted out of its readers' islands."""

    def __new__(
        cls,
        *,
        link_data_access: _project_protocols.NodeLinkDataAccess,
        node_id: str,
        called_through: int | object,
        input_count: int,
        config_values: list[float],
        config_value_indices_set_by_the_inputs_past_its_own: list[int],
        initial_state_values: list[float],
        output_count: int,
        outputs_that_may_hand_out_nothing: list[int] = ...,
        inputs_carrying_an_unread_message: list[int] = ...,
        outputs_carrying_an_unread_message: list[int] = ...,
        inputs_carried_in_parts: list[tuple[int, str]] = ...,
        outputs_carried_in_parts: list[tuple[int, str]] = ...,
    ) -> FunctionNodeEvaluatedAsAStandaloneNode:
        """`called_through` is a compiled evaluate entry's address, or the object that runs the body as Python.

        Of a compiled node's `input_count` inputs, the last set the config values these indices name.
        """
    def evaluate(
        self,
        input_values: list[float | dict[str, Any] | bytes | _project_protocols.UnreadMessage | None],
    ) -> list[float | dict[str, Any] | bytes | _project_protocols.UnreadMessage | None]:
        """Call the node with `input_values` at the project's time now, answering its outputs, a `float`, a `dict`, the `bytes` of a named type, the `UnreadMessage` it hands on, or `None` for one that hands out nothing."""

class ComputeKernelReleased(RuntimeError):
    """The compute kernel was released: its `close()` ran, so it dispatches nothing."""

class NodeScopeReadOutsideABuildOrAFrame(RuntimeError):
    """`.get()` reads only in a computed value's build or in the per-frame function."""

class NodeScopeReadInTheBody(RuntimeError):
    """`.get()` can't read in the node's body, which runs once; read it in a computed value's build or in the per-frame function."""

class FrameDroppedAtTheFramesInFlightBudget(BaseException):
    """The node already has its project's budget of frames on the GPU, so the engine dropped this frame: nothing of the batch was submitted. The rest of the call of the node's per-frame function is skipped and the drop is counted, without the node being shown raising. A `BaseException`, as `KeyboardInterrupt` is, so an `except Exception` in the frame does not catch it."""

class GraphicsKernelNotReady(RuntimeError):
    """The graphics kernel is still being built; draw with it once `state` is "ready"."""

class GraphicsKernelRefused(RuntimeError):
    """The engine refused to build the graphics kernel; `refusal` says why."""

class KernelCreatedInAFrame(RuntimeError):
    """A kernel was created in the per-frame function; create it in a computed value instead."""

class DeviceOpenedInAFrame(RuntimeError):
    """A device was opened in the per-frame function; open it in a computed value instead."""

class SessionStartedInAFrame(RuntimeError):
    """A session was started in the per-frame function; start it in a computed value instead."""

class NodeScopeHandleOfAnotherScope(RuntimeError):
    """The handle belongs to another node's scope than the one it was handed to."""

class NodeScopeComputedOutsideADeclaration(RuntimeError):
    """`computed` declares only while a node's body declares its scope."""

class NodeScopeComputedValueNotYetBuilt(RuntimeError):
    """A build read a computed value that has no value yet; it builds again once that value is built."""

@final
class NodeScopeInput:
    """An input of a Python node's scope, read with `get()` in a build or a frame."""

    def get(self) -> Any:
        """The input's value: in a build, as the build started, recorded as read; in a frame, as of the frame's boundary."""

@final
class NodeScopeBeingDeclared:
    """A Python node's scope while its body declares it: its inputs, then its computed values."""

    def __new__(cls) -> NodeScopeBeingDeclared: ...
    def input(self, value: Any) -> NodeScopeInput:
        """An input holding `value` until it is written."""
    def declare(self, body: Callable[[], Any]) -> Any:
        """Call the node's body once, with every `computed` it calls declared into this scope, and answer what it returned."""
    def write(self, writes: Sequence[tuple[NodeScopeInput, Any]]) -> None:
        """Write each `(input, value)` of `writes` before the scope starts, so every computed value is first built reading them, as though each input had been declared holding its value."""
    def start(self) -> RunningNodeScope:
        """Start the scope's worker, which builds every computed value from here on."""

@final
class LastBuildOfANodeScopeComputedValue:
    """How the last build of a computed value went, for a node's diagnostics."""

    @property
    def state(self) -> Literal["not_yet_built", "built", "failed"]:
        """`"not_yet_built"`, `"built"` or `"failed"`."""
    @property
    def builds(self) -> int:
        """How many builds have run."""
    @property
    def failure(
        self,
    ) -> (
        Literal[
            "raised",
            "device_missing",
            "device_busy",
            "device_not_permitted",
            "device_list_not_read",
            "device_stream_ended_by_the_runtime",
            "read_a_computed_value_not_yet_built",
            "panicked",
            "comparison_panicked",
        ]
        | None
    ):
        """Of a failed build: `"raised"`, `"device_missing"`, `"device_busy"`, `"device_not_permitted"`, `"device_list_not_read"`, `"device_stream_ended_by_the_runtime"`, `"read_a_computed_value_not_yet_built"`, `"panicked"` or `"comparison_panicked"`."""
    @property
    def why(self) -> str | None:
        """Of a failed build: why, as the exception, the panic or the runtime said it."""

@final
class BuildsOfANodeScopeComputedValue:
    """How the builds of one computed value of a scope stand, for its node's diagnostics."""

    @property
    def declared(self) -> str:
        """The computed value, as its node's diagnostics name it: its build function and where it is declared."""
    @property
    def has_a_value(self) -> bool:
        """Whether its first build landed."""
    @property
    def building_again(self) -> bool:
        """Whether it is left to build again."""
    @property
    def last_build(self) -> LastBuildOfANodeScopeComputedValue:
        """Its latest build, as `RunningNodeScope.last_build_of` answers it."""

@final
class RunningNodeScope:
    """A Python node's running scope: sets and wires write its inputs, and the frame thread runs each frame through it.

    Close it with `close()`: the cycle a build function can make back to the node holding it is not
    one the garbage collector can see. A scope left open is closed at interpreter exit.
    """

    def write(self, writes: Sequence[tuple[NodeScopeInput, Any]]) -> None:
        """Write each `(input, value)` of `writes` in one write, so a build or a frame sees all of them or none, and a computed value reading several builds once; a value equal to the one its input holds builds nothing."""
    def run_frame(self, frame: Callable[[], object]) -> bool:
        """Take the values built since the last frame, then call `frame` with `get()` reading them, once every computed value has its first value; whether `frame` ran."""
    def last_build_of(self, computed_value: _project_node_function.NodeScopeComputedValue[Any]) -> LastBuildOfANodeScopeComputedValue:
        """How the last build of `computed_value` went."""
    def builds_of_each_computed_value(self) -> list[BuildsOfANodeScopeComputedValue]:
        """How the builds of each computed value stand, in the order the node's body declared them."""
    def wait_until_settled(self, timeout_seconds: float) -> bool:
        """Wait up to `timeout_seconds` until no computed value is left to build; whether it settled."""
    def close(self) -> None:
        """Wait for a frame running on another thread, stop the worker once its build in flight returns, and close every value a build made. Refused inside a frame or a build of this scope."""

def feed_an_input_port_from_a_function_node_island(
    *,
    link_data_access: _project_protocols.NodeLinkDataAccess,
    input_port: str,
    function_nodes: list[
        tuple[
            str,
            int,
            int | object,
            list[tuple[tuple[int, int] | None, float | None]],
            list[float],
            list[float],
            int,
            list[int],
        ]
    ],
    island_output: tuple[int, int],
    how_each_node_carries_its_values: list[dict[str, Any]] = ...,
) -> None:
    """Feed `input_port` from an island of function nodes, evaluated at each read.

    Each node, after the nodes it reads, is its id, the breadcrumb number its
    calls are noted under, its compiled evaluate entry's address or the object
    whose `evaluate(input_values, now_ns)` runs its body as Python,
    where each input takes its value (an earlier node's output, or `None` and its
    pin value), its config values, its initial state values, its output count,
    and the index among its config values each input past its own sets.
    `island_output` names the node and output the port reads. An island
    already feeding the port is replaced, and each stateful node it shares
    resumes from its state. `how_each_node_carries_its_values` names, per
    node, the inputs a link from outside the island feeds, the inputs that
    take `None`, the inputs and outputs carrying an `UnreadMessage`, and the
    outputs that may hand out nothing.
    """

def stop_feeding_an_input_port_from_a_function_node_island(
    *,
    link_data_access: _project_protocols.NodeLinkDataAccess,
    input_port: str,
) -> bool:
    """Stop feeding `input_port` from the island feeding it; whether one did."""

def take_each_function_node_raise_newly_noted(
    *,
    link_data_access: _project_protocols.NodeLinkDataAccess,
) -> list[tuple[str, str, str | None]]:
    """Each first raise of a run of a function node's raises noted since the last call, in the order noted: the node's id, what it raised as the graph shows it, and its Python traceback, `None` for a call refused outside Python."""

def why_each_function_node_its_islands_call_is_raising(
    *,
    link_data_access: _project_protocols.NodeLinkDataAccess,
) -> dict[str, str]:
    """What each function node this helper's islands call raised at its last call, by the node's id; a node that ran cleanly is left out."""

def read_the_message_at_an_input_port_unread(
    *,
    link_data_access: _project_protocols.NodeLinkDataAccess,
    input_port: str,
) -> _project_protocols.UnreadMessage | None:
    """The message `input_port` holds for this read, handed back unread; `None` when it holds none."""

def read_the_control_value_at_an_input_port(
    *,
    link_data_access: _project_protocols.NodeLinkDataAccess,
    node_id: str,
    input_port: str,
) -> float | None:
    """The number `input_port` holds for this read, as an island reads one: a Channels block's first sample, f32 or f64; `None` when none arrived."""

def read_the_parts_at_an_input_port(
    *,
    link_data_access: _project_protocols.NodeLinkDataAccess,
    node_id: str,
    input_port: str,
    value_type: str,
) -> tuple[float, ...] | None:
    """The parts of the Color, Vector, Rectangle or Transform `input_port` holds for this read, as an island reads them off a control message; `None` when none arrived."""

def read_the_stored_value_at_an_input_port(
    *,
    link_data_access: _project_protocols.NodeLinkDataAccess,
    node_id: str,
    input_port: str,
    pin_type: str,
) -> dict[str, Any] | None:
    """The record `{"value": ...}` of the String, Menu, Asset or List of `pin_type` (JSON) `input_port` holds for this read; `None` when none arrived."""

def read_the_message_of_a_stored_value_at_an_input_port(
    *,
    link_data_access: _project_protocols.NodeLinkDataAccess,
    node_id: str,
    input_port: str,
    pin_type: str,
) -> _message.Message[dict[str, Any]] | None:
    """The message `input_port` holds for this read, its payload the record `read_the_stored_value_at_an_input_port` reads off it; `None` when none arrived."""

def read_the_message_of_a_named_value_at_an_input_port(
    *,
    link_data_access: _project_protocols.NodeLinkDataAccess,
    node_id: str,
    input_port: str,
) -> _message.Message[bytes] | None:
    """The message `input_port` holds for this read, its payload the bytes `read_the_named_value_at_an_input_port` reads off it; `None` when none arrived."""

def read_the_bundle_frame_at_an_input_port(
    *,
    inputs: _project_protocols.LinkInputDataReader,
    node_id: str,
    input_port: str,
    pin_type: str,
) -> dict[str, Any] | None:
    """Each member of the bundle holding a Texture of `pin_type` (JSON) `input_port` holds for this read, by name: a small member its stored JSON form, a Texture as it was read; `None` when none arrived."""

def write_the_bundle_frame_on_an_output_port(
    *,
    outputs: _project_protocols.LinkOutputDataWriter,
    output_port: str,
    pin_type: str,
    small_members: str,
    textures: dict[str, Any],
    timestamp_ns: int | None = None,
) -> None:
    """Write a bundle holding a Texture of `pin_type` (JSON) on `output_port` as one Bundle frame: `small_members` (JSON) by name, and each Texture by name."""

def write_the_stored_value_on_an_output_port(
    *,
    link_data_access: _project_protocols.NodeLinkDataAccess,
    output_port: str,
    pin_type: str,
    record: dict[str, Any],
    timestamp_ns: int | None = None,
) -> None:
    """Write `record`, `{"value": ...}` of a String, Menu, Asset or List of `pin_type` (JSON), on `output_port` as that type packs, stamped `timestamp_ns` or project time now."""

def read_the_named_value_at_an_input_port(
    *,
    link_data_access: _project_protocols.NodeLinkDataAccess,
    node_id: str,
    input_port: str,
) -> bytes | None:
    """The bytes of the value of a named type `input_port` holds for this read, off a Bytes message; `None` when none arrived."""

def write_the_named_value_on_an_output_port(
    *,
    link_data_access: _project_protocols.NodeLinkDataAccess,
    output_port: str,
    payload: bytes,
    timestamp_ns: int | None = None,
) -> None:
    """Write `payload`, the bytes a value of a named type packs as, on `output_port` as a Bytes message, stamped `timestamp_ns` or project time now."""

def hand_an_unread_message_on(
    *,
    link_data_access: _project_protocols.NodeLinkDataAccess,
    output_port: str,
    message: _project_protocols.UnreadMessage,
) -> None:
    """Write `message` on `output_port` exactly as it arrived, its descriptor, stamp and group boundary unchanged."""

def an_unread_message_carries_what_another_does(
    *,
    message: _project_protocols.UnreadMessage,
    other: _project_protocols.UnreadMessage,
) -> bool:
    """Whether `message` carries what `other` does: the same payload, described the same way, whatever each was stamped with."""

def read_each_unlinked_input_port_as_its_pin_value(
    *,
    link_data_access: _project_protocols.NodeLinkDataAccess,
    pin_values: dict[str, float],
) -> None:
    """Read each input port of `pin_values` as its pin value while no link feeds it, in place of the pin values read before; a port left out reads only its links again."""

def queue_a_fire_of_each_trigger_input(
    *,
    link_data_access: _project_protocols.NodeLinkDataAccess,
    fired: list[str],
) -> None:
    """Queue one fire of each Trigger input of `fired`, in order and stamped with this helper's project time, for its node to read as a Trigger message; an input named twice fires twice."""

@final
class BlocksAndValuesOfThisHelpersNode:
    """Takes what a helper's node measures of itself to the helper's parent, for `tatolab.sdk.performance`."""

    def __new__(
        cls, link_data_access: _project_protocols.NodeLinkDataAccess
    ) -> BlocksAndValuesOfThisHelpersNode: ...
    def timed_block(self, name: object) -> TimedBlock:
        """What times a block `name` of this helper's node."""

    def begin_a_garbage_collection(self, generation: int) -> GarbageCollectionUnderWay | None:
        """Begin a garbage collection of `generation` on this thread; `None` while the project is not recorded."""

    def finish_a_garbage_collection(self, collection: GarbageCollectionUnderWay) -> None:
        """Finish `collection`."""

    def take_each_request_to_the_engine(self) -> None:
        """Be told of each request this helper makes to the engine from here on too."""

    def report_a_value(self, name: object, value: float) -> None:
        """Report that what `name` names is `value` now."""

    def tell_nobody(self) -> None:
        """Tell nothing more from here on, as in a process the node forked, blocks under way included."""

@final
class TimedBlock:
    """Times a block of a helper's node's own code, as `tatolab.sdk.performance.timed_block` says."""

    def __enter__(self) -> None: ...
    def __exit__(
        self,
        raised_type: type[BaseException] | None,
        raised: BaseException | None,
        traceback: types.TracebackType | None,
        /,
    ) -> None: ...
    def __call__(self, function: _TimedFunction, /) -> _TimedFunction: ...

@final
class GarbageCollectionUnderWay:
    """A garbage collection under way, for `finish_a_garbage_collection`."""

@final
class WaitForTheEngine:
    """A wait for the engine under way, for `finish_waiting_for_the_engine`."""

def begin_to_wait_for_the_engine(op: str) -> WaitForTheEngine | None:
    """Begin to wait on this thread for the engine to do `op`; `None` while the project is not recorded."""

def finish_waiting_for_the_engine(
    wait: WaitForTheEngine, request_id: str, byte_count: int, raised: bool
) -> None:
    """Finish `wait`, the request known by `request_id`, which took `byte_count` to send, having been
    answered, or refused or never answered where `raised`."""

def open_node_link_data_access_for_helper_process() -> _project_protocols.NodeLinkDataAccess:
    """A helper process's own data plane, opened in the iceoryx2 domain its parent handed it.

    Raises `RuntimeError` in a process its parent handed no domain root.
    """

def open_runtime_context_full_access_for_helper_process(
    link_data_access: _project_protocols.NodeLinkDataAccess,
    runtime_id: str,
    node_id: str,
    escalate_request_to_parent: Callable[[dict[str, Any]], dict[str, Any]] | None = None,
    release_to_parent_without_waiting: Callable[[dict[str, Any]], None] | None = None,
) -> _project_protocols.RuntimeContextFullAccess:
    """The context a helper process hands its own node's privileged hooks.

    With both callables and the surface-share socket the parent's environment
    names, the GPU surface works here; without any of them, GPU calls refuse by
    name.
    """

def limited_access_view_of_runtime_context_for_helper_process(
    full_access_context: _project_protocols.RuntimeContextFullAccess,
) -> _project_protocols.RuntimeContextLimitedAccess:
    """The limited-access view of the same node: same links and not-ready report."""

def note_execution_mode_from_parent_on_runtime_context(
    full_access_context: _project_protocols.RuntimeContextFullAccess, execution_mode: str
) -> None:
    """Record on a helper's context the execution mode its parent runs the node
    in, refusing one that drives `process()` from inputs lent to native code."""

def contents_editor_on_runtime_context(
    full_access_context: _project_protocols.RuntimeContextFullAccess,
) -> Callable[[dict[str, Any]], dict[str, Any]] | None:
    """The callable the node edits what it holds inside it with, as it last named one with
    `edit_contents_with`; `None` for a node that edits no contents."""

def contents_report_on_runtime_context(
    full_access_context: _project_protocols.RuntimeContextFullAccess, reports_taken: int
) -> tuple[int, str | None] | None:
    """What the node last reported holding inside it, `None` where it has reported nothing since
    its `reports_taken`th: `(reports made, the rows as JSON)`, the rows `None` after a report that
    took them away."""

def not_ready_report_on_runtime_context(
    full_access_context: _project_protocols.RuntimeContextFullAccess,
) -> tuple[str, int, int] | None:
    """What the node last reported on its context: `(reason, placeholder image
    width, placeholder image height)` while it is not ready, `None` while it is."""

def note_stop_request_from_parent_on_runtime_context(
    full_access_context: _project_protocols.RuntimeContextFullAccess, stop_requested: bool
) -> None:
    """Record on a helper's context whether its parent asked the node to stop."""

def wait_until_readable(fd: int, longest_wait_seconds: float | None = None) -> bool:
    """Wait up to `longest_wait_seconds`, forever when `None`, for `fd` to
    become readable, or on Windows for the event whose handle it is, with the
    GIL released; whether it did. On macOS the main thread does what
    CoreMediaIO hands it meanwhile."""
    ...


if sys.platform == "win32":

    class ParentProcessPipe:
        """The pipe a Windows helper process talks to its parent over."""

        def __init__(self, path: str) -> None: ...
        def read(self, most_bytes: int) -> bytes:
            """Up to `most_bytes` bytes, waiting for the first; none once the
            parent has closed its end."""
            ...

        def write(self, bytes: bytes) -> None: ...
        def close(self) -> None: ...

    class ArrivalEvent:
        """An event `wait_until_readable` waits on, signaled until it is cleared."""

        def __init__(self) -> None: ...
        def signal(self) -> None: ...
        def clear(self) -> None: ...
        def handle(self) -> int: ...


def keep_this_helper_process_at_its_full_rate() -> None:
    """Have this helper's timed waits end on time, whatever window is in front."""

def run_the_scheduling_loop_of_this_helper(
    *,
    node_interpreter: Any,
    link_data_access: _project_protocols.NodeLinkDataAccess,
    lifecycle_command_arrival_fd: int,
    execution_mode: str,
    interval_ms: int,
    paced_by_real_time: bool,
    project_clock_may_step: bool,
) -> None:
    """Run the hosted node on the engine's scheduling loop for
    `execution_mode`, `"reactive"` or `"continuous"`, until a lifecycle command
    stops it, raising what any callback into `node_interpreter` raised."""

def set_the_depth_of_this_helpers_node_in_each_step(depth: int) -> None:
    """Note the depth this helper's node runs at in each step among its project's
    nodes that run in each step, the continuous nodes and the reactive nodes
    following them: it runs in a step once the step's open wave reaches it."""

def set_the_beat_inbound_links_of_this_helpers_node(link_ids: list[str]) -> None:
    """Note the inbound links from nodes on its project's beat this helper's
    reactive node follows: while the project runs free of the step barrier, it
    runs once for each tick those links bring, and behind it once each step, in
    its wave."""

def engine_build_id_compiled_into_this_extension() -> str:
    """The build id of the engine compiled into this extension:
    `<crate version>+<git sha>.<per-build nonce>`, the sha `unknown` where the
    build had no git checkout.

    A helper process compares it with the id its parent handed it in
    `STREAMLIB_ENGINE_BUILD_ID` and refuses to start on any difference, so two
    builds of one commit are still two ids.
    """

def capture_this_helper_processes_engine_log_records() -> None:
    """Start capturing this helper process's engine `tracing` records,
    iceoryx2's own included, into the ring
    `drain_the_engine_log_records_this_helper_captured` empties.

    Called by the node interpreter bootstrap once its channel to the
    parent is up and before it opens anything, and by nothing else. Raises on a
    second call and on a process that already has a `tracing` subscriber.
    """

def drain_the_engine_log_records_this_helper_captured(
    wait_seconds: float,
) -> tuple[list[dict[str, Any]], int]:
    """The engine records captured so far and how many the ring dropped since
    the last drain, waiting up to `wait_seconds` for the first record.

    Each record carries `level`, `target`, `message`, `pipeline_id`,
    `node_run_id`, `rhi_op`, `attrs`, `emitted_at_wall_clock_nanoseconds` and
    `emitted_at_monotonic_nanoseconds`. The wait releases the GIL.
    """

if sys.platform == "darwin":
    __all__ += [
        "note_this_helper_processes_callbacks_returned_after_its_parent_went_away",
        "watch_for_this_helper_processes_parent_going_away",
    ]

    def watch_for_this_helper_processes_parent_going_away(parent_channel_fd: int) -> None:
        """Arm this helper's watch on its parent: kqueue `NOTE_EXIT` on the
        parent's pid, and the surface-share service's dead-name notification.

        macOS only — Linux binds a helper to its parent with
        `PR_SET_PDEATHSIG`. Either signal shuts `parent_channel_fd` down, so
        the helper reads the end of its channel and runs `stop` and
        `teardown()`; whatever is still alive about six and a half seconds
        later has its process group killed. Called by the node
        interpreter bootstrap before any node code runs, and by nothing
        else. Raises on a second call and when the pid watch cannot be armed.
        """

    def note_this_helper_processes_callbacks_returned_after_its_parent_went_away() -> None:
        """Say the helper's `stop` rung returned after its parent went away,
        which spares its callback the interrupt."""


