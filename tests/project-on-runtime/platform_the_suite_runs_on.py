# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What the suite does differently on Windows: starting, interrupting and killing a process,
looking at another process, linking files into a project, and reaching the local API."""

from __future__ import annotations

import asyncio
import contextlib
import json
import os
import shutil
import signal
import socket
import stat
import subprocess
import sys
import tempfile
import venv
from collections.abc import AsyncIterator, Iterable, Iterator
from pathlib import Path
from typing import Any

import httpcore2
import httpx2

RUNS_ON_WINDOWS = sys.platform == "win32"

#: What a program's file name ends with.
EXECUTABLE_FILE_NAME_SUFFIX = ".exe" if RUNS_ON_WINDOWS else ""

#: Where a venv keeps its interpreter.
VENV_INTERPRETER_RELATIVE_TO_THE_VENV = (
    Path("Scripts/python.exe") if RUNS_ON_WINDOWS else Path("bin/python")
)

#: Short: on Unix the runtime binds sockets under a directory made here, whose `sun_path` holds
#: 104 bytes on macOS, and pytest's own `tmp_path` overruns it.
SHORT_TEMPORARY_DIRECTORY = Path(tempfile.gettempdir()) if RUNS_ON_WINDOWS else Path("/tmp")

#: What a test's machine root is named before its random part. On Windows the iceoryx2 domain root
#: under it holds 62 bytes, and a user's own temporary directory leaves few of them.
MACHINE_ROOT_NAME_PREFIX = "t" if RUNS_ON_WINDOWS else "tl-"

#: How `subprocess` reports a process ended by `kill_process_at_once`.
EXIT_STATUS_OF_A_PROCESS_KILLED_AT_ONCE = signal.SIGTERM.value if RUNS_ON_WINDOWS else -9

#: How Rust words a process that ended with an exit code, ahead of the code.
PROCESS_ENDED_WITH_AN_EXIT_CODE = "exit code" if RUNS_ON_WINDOWS else "exit status"

#: How Rust words a process ended by `kill_process_at_once`.
HOW_A_PROCESS_KILLED_AT_ONCE_ENDED = (
    f"{PROCESS_ENDED_WITH_AN_EXIT_CODE}: {EXIT_STATUS_OF_A_PROCESS_KILLED_AT_ONCE}"
    if RUNS_ON_WINDOWS
    else "signal: 9"
)

LOCAL_API_SOCKET_FILE_NAME = "local-api.sock"

#: The local API's named pipe on Windows, before the fingerprint of the runtime directory it serves.
LOCAL_API_NAMED_PIPE_BEFORE_ITS_FINGERPRINT = "\\\\.\\pipe\\tatolab-local-api-"

#: Where Windows lists every named pipe.
NAMED_PIPES_DIRECTORY = "\\\\.\\pipe\\"

FNV_1A_64_OFFSET_BASIS = 0xCBF29CE484222325
FNV_1A_64_PRIME = 0x100000001B3

#: What Windows answers when asked to open a process that no longer exists.
ERROR_INVALID_PARAMETER = 87

#: The security identifiers of the system and of administrators, whom the runtime's access lists
#: name beside its own user.
ACCOUNTS_EVERY_WINDOWS_FILE_IS_OPEN_TO = ("S-1-5-18", "S-1-5-32-544")

#: The security identifier that stands for whoever owns a file, which Python names in place of the
#: user on a folder it makes at mode 0o700.
OWNER_OF_THE_FILE = "S-1-3-4"

WINDOWS_PROCESS_LISTING_TIMEOUT_SECONDS = 30.0
SECONDS_A_TREE_OF_PROCESSES_IS_GIVEN_TO_DIE = 30.0


def options_that_start_a_process_in_a_group_of_its_own() -> "dict[str, Any]":
    """The `subprocess.Popen` options under which an interrupt sent to the process reaches it
    alone, and never the test runner."""
    if RUNS_ON_WINDOWS:
        return {"creationflags": subprocess.CREATE_NEW_PROCESS_GROUP}
    return {"start_new_session": True}


def interrupt_process(process: "subprocess.Popen[str]") -> None:
    """Interrupt a process started in a group of its own, as a terminal's Ctrl-C does.

    Windows delivers no Ctrl+C to such a group, so it is sent Ctrl+Break, which the runtime and
    `tatolab` answer the same way.
    """
    process.send_signal(signal.CTRL_BREAK_EVENT if RUNS_ON_WINDOWS else signal.SIGINT)


def terminate_process(process: "subprocess.Popen[str]") -> None:
    """Ask a process started in a group of its own to end: SIGTERM, and Ctrl+Break on Windows,
    which has no such signal and whose `Popen.terminate` kills."""
    process.send_signal(signal.CTRL_BREAK_EVENT if RUNS_ON_WINDOWS else signal.SIGTERM)


def kill_process_at_once(process_id: int) -> None:
    """End one process, as a crash ends it: no teardown, and none of its children touched.
    Raises `ProcessLookupError` when there is no such process."""
    try:
        os.kill(process_id, signal.SIGTERM if RUNS_ON_WINDOWS else signal.SIGKILL)
    except OSError as failure:
        if getattr(failure, "winerror", None) == ERROR_INVALID_PARAMETER:
            raise ProcessLookupError(process_id) from failure
        raise


def kill_a_process_and_every_descendant(process_id: int) -> None:
    """End a process and everything it started. A process already gone is no failure."""
    if RUNS_ON_WINDOWS:
        subprocess.run(
            ["taskkill", "/F", "/T", "/PID", str(process_id)],
            capture_output=True,
            check=False,
            timeout=SECONDS_A_TREE_OF_PROCESSES_IS_GIVEN_TO_DIE,
        )
        return
    # A node interpreter, a describe and a compile each lead a process group of their own.
    for each_process_id in [process_id, *_descendant_process_ids(process_id)]:
        for kill, target in ((os.killpg, os.getpgid), (os.kill, int)):
            try:
                kill(target(each_process_id), signal.SIGKILL)
            except (ProcessLookupError, PermissionError):
                pass


def process_exists(process_id: int) -> bool:
    """Whether `process_id` names a live process."""
    if RUNS_ON_WINDOWS:
        return _windows_process_is_running(process_id)
    try:
        os.kill(process_id, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    return True


def parent_process_id_of(process_id: int) -> int:
    """`process_id`'s parent, or 0 once it is gone."""
    if RUNS_ON_WINDOWS:
        return int(_windows_process_facts(process_id).get("ParentProcessId") or 0)
    return int(_ps_column_of(process_id, "ppid=").strip() or 0)


def command_line_of(process_id: int) -> str:
    """The command line `process_id` was started with, or nothing once it is gone."""
    if RUNS_ON_WINDOWS:
        return str(_windows_process_facts(process_id).get("CommandLine") or "")
    if Path("/proc/self").exists():
        try:
            raw_command_line = Path(f"/proc/{process_id}/cmdline").read_bytes()
        except (FileNotFoundError, ProcessLookupError):
            return ""
        return raw_command_line.replace(b"\0", b" ").decode(errors="replace")
    return _ps_column_of(process_id, "command=")


def is_a_link_to_a_directory(path: Path) -> bool:
    """Whether `path` stands for another directory: a symlink, or on Windows a junction."""
    return path.is_symlink() or path.is_junction()


def assert_only_its_owner_can_open(path: Path, file_mode: int) -> None:
    """Require the file or folder at `path` to be its owner's alone: at `file_mode`, and on Windows
    by an access list naming no one past this user, the system and administrators."""
    if RUNS_ON_WINDOWS:
        access = _what_powershell_answers(
            f"$access = Get-Acl -LiteralPath '{path}'; "
            "$as_identifier = [Security.Principal.SecurityIdentifier]; "
            "@{ owner = $access.GetOwner($as_identifier).Value; allowed = "
            "@($access.GetAccessRules($true, $true, $as_identifier).IdentityReference.Value) }"
        )
        this_user = account_this_process_runs_as()
        assert access["owner"] == this_user, f"{path} is {access}"
        allowed = {this_user if name == OWNER_OF_THE_FILE else name for name in access["allowed"]}
        assert this_user in allowed, f"{path} is {access}"
        assert allowed <= {this_user, *ACCOUNTS_EVERY_WINDOWS_FILE_IS_OPEN_TO}, (
            f"{path} is {access}"
        )
        return
    status = os.lstat(path)
    assert stat.S_IMODE(status.st_mode) == file_mode, f"{path} is {stat.S_IMODE(status.st_mode):o}"
    assert status.st_uid == os.getuid()


def account_this_process_runs_as() -> str:
    """This user as the runtime names one: `uid <uid>`, and on Windows the security identifier."""
    if RUNS_ON_WINDOWS:
        return str(
            _what_powershell_answers(
                "[Security.Principal.WindowsIdentity]::GetCurrent().User.Value"
            )
        )
    return f"uid {os.getuid()}"


def iceoryx2_file_name_prefix_of_this_user() -> str:
    """What the name of each iceoryx2 file the runtime makes for this user starts with."""
    if RUNS_ON_WINDOWS:
        return f"sl{_fnv_1a_64(account_this_process_runs_as().encode()) & 0xFF_FFFF:06x}_"
    return f"sl{os.getuid()}_"


def windows_module_files_loaded_into(process_id: int) -> "list[str]":
    """The path of the program and of every DLL loaded into `process_id`."""
    return _what_powershell_answers(f"@((Get-Process -Id {process_id}).Modules.FileName)")


def windows_tcp_listeners_of(process_id: int) -> "list[tuple[str, int]]":
    """The local address and port of every TCP socket in LISTEN `process_id` holds."""
    listeners = _what_powershell_answers(
        f"@(Get-NetTCPConnection -State Listen | Where-Object OwningProcess -eq {process_id} | "
        "Select-Object LocalAddress, LocalPort)"
    )
    return [(listener["LocalAddress"], listener["LocalPort"]) for listener in listeners]


def lower_this_windows_process_to_what_an_app_a_person_opens_runs_at() -> None:
    """Take this process, and each one it starts, down to Windows' medium integrity level. The
    Vulkan loader passes over the variables naming its drivers in a program above it, as a service
    and an administrator's terminal are. This process and its token are relabeled with it: left
    above medium, they would refuse this process itself, which making a junction needs."""
    import ctypes

    class SidAndAttributes(ctypes.Structure):
        _fields_ = [("sid", ctypes.c_void_p), ("attributes", ctypes.c_uint32)]

    token_adjust_default_access = 0x0080
    write_owner_access = 0x00080000
    label_security_information = 0x10
    security_descriptor_revision = 1
    labeled_medium_with_no_write_up = "S:(ML;;NW;;;ME)"
    win_medium_label_sid = 67
    token_integrity_level = 25
    se_group_integrity = 0x20
    security_max_sid_size = 68
    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    advapi32 = ctypes.WinDLL("advapi32", use_last_error=True)
    kernel32.GetCurrentProcess.restype = ctypes.c_void_p
    kernel32.CloseHandle.argtypes = [ctypes.c_void_p]
    kernel32.LocalFree.argtypes = [ctypes.c_void_p]
    advapi32.OpenProcessToken.argtypes = [ctypes.c_void_p, ctypes.c_uint32, ctypes.c_void_p]
    advapi32.CreateWellKnownSid.argtypes = [
        ctypes.c_int,
        ctypes.c_void_p,
        ctypes.c_void_p,
        ctypes.c_void_p,
    ]
    advapi32.SetTokenInformation.argtypes = [
        ctypes.c_void_p,
        ctypes.c_int,
        ctypes.c_void_p,
        ctypes.c_uint32,
    ]
    advapi32.ConvertStringSecurityDescriptorToSecurityDescriptorW.argtypes = [
        ctypes.c_wchar_p,
        ctypes.c_uint32,
        ctypes.c_void_p,
        ctypes.c_void_p,
    ]
    advapi32.SetKernelObjectSecurity.argtypes = [
        ctypes.c_void_p,
        ctypes.c_uint32,
        ctypes.c_void_p,
    ]

    medium_level_sid = ctypes.create_string_buffer(security_max_sid_size)
    sid_size = ctypes.c_uint32(security_max_sid_size)
    if not advapi32.CreateWellKnownSid(
        win_medium_label_sid, None, medium_level_sid, ctypes.byref(sid_size)
    ):
        raise ctypes.WinError(ctypes.get_last_error())
    token = ctypes.c_void_p()
    if not advapi32.OpenProcessToken(
        kernel32.GetCurrentProcess(),
        token_adjust_default_access | write_owner_access,
        ctypes.byref(token),
    ):
        raise ctypes.WinError(ctypes.get_last_error())
    medium_label = ctypes.c_void_p()
    try:
        if not advapi32.ConvertStringSecurityDescriptorToSecurityDescriptorW(
            labeled_medium_with_no_write_up,
            security_descriptor_revision,
            ctypes.byref(medium_label),
            None,
        ):
            raise ctypes.WinError(ctypes.get_last_error())
        for relabeled_object in (kernel32.GetCurrentProcess(), token):
            if not advapi32.SetKernelObjectSecurity(
                relabeled_object, label_security_information, medium_label
            ):
                raise ctypes.WinError(ctypes.get_last_error())
        label = SidAndAttributes(ctypes.addressof(medium_level_sid), se_group_integrity)
        if not advapi32.SetTokenInformation(
            token,
            token_integrity_level,
            ctypes.byref(label),
            ctypes.sizeof(label) + sid_size.value,
        ):
            raise ctypes.WinError(ctypes.get_last_error())
    finally:
        kernel32.LocalFree(medium_label)
        kernel32.CloseHandle(token)


def windows_process_serving_the_named_pipe(named_pipe: Path) -> int:
    """The pid of the process that serves `named_pipe`."""
    import ctypes
    import msvcrt

    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel32.GetNamedPipeServerProcessId.argtypes = [ctypes.c_void_p, ctypes.c_void_p]
    server_process_id = ctypes.c_uint32()
    with open(named_pipe, "r+b", buffering=0) as connected:
        answered = kernel32.GetNamedPipeServerProcessId(
            msvcrt.get_osfhandle(connected.fileno()), ctypes.byref(server_process_id)
        )
        if not answered:
            raise ctypes.WinError(ctypes.get_last_error())
    return server_process_id.value


def surface_share_endpoints_of(runtime_process_id: int, runtime_directory: Path) -> "set[str]":
    """Where the runtime `runtime_process_id` serves surfaces: its sockets in `runtime_directory`,
    or on Windows its named pipes, whose names carry its pid."""
    if RUNS_ON_WINDOWS:
        return {
            name
            for name in os.listdir(NAMED_PIPES_DIRECTORY)
            if name.startswith("streamlib-surface-share-") and f"-{runtime_process_id}-" in name
        }
    return {str(path) for path in runtime_directory.glob("surface-share-*.sock")}


def write_a_venv_that_drops_the_runtimes_lend(venv_directory: Path, suite_venv: Path) -> None:
    """Make a Windows venv holding `suite_venv`'s packages, whose interpreter forgets every directory
    `PYTHONPATH` gave it as it starts. A shell script does this elsewhere, and none can be
    `python.exe`."""
    venv.create(venv_directory, with_pip=False)
    site_packages = venv_directory / "Lib" / "site-packages"
    # A `.pth` line starting with `import` runs as the interpreter starts.
    (site_packages / "drops_the_runtimes_lend.pth").write_text(
        f"{suite_venv / 'Lib' / 'site-packages'}\n"
        "import os, sys; lent = os.environ.pop('PYTHONPATH', '').split(os.pathsep); "
        "sys.path[:] = [entry for entry in sys.path if entry not in lent]\n",
        encoding="utf-8",
    )


@contextlib.contextmanager
def another_process_listening_at(local_api_socket_path: Path) -> "Iterator[None]":
    """Serve `local_api_socket_path` from this process, as one that is no runtime would."""
    if not RUNS_ON_WINDOWS:
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as listener:
            listener.bind(str(local_api_socket_path))
            listener.listen(1)
            yield
        return
    import _winapi

    bytes_buffered_each_way = 4096
    pipe_handle = _winapi.CreateNamedPipe(
        str(local_api_socket_path),
        _winapi.PIPE_ACCESS_DUPLEX,
        _winapi.PIPE_WAIT,
        _winapi.PIPE_UNLIMITED_INSTANCES,
        bytes_buffered_each_way,
        bytes_buffered_each_way,
        0,
        _winapi.NULL,
    )
    try:
        yield
    finally:
        _winapi.CloseHandle(pipe_handle)


def link_directory(link: Path, linked_directory: Path) -> None:
    """Make `link` stand for `linked_directory`: a symlink, or on Windows a junction, which needs
    no privilege."""
    if RUNS_ON_WINDOWS:
        import _winapi

        _winapi.CreateJunction(str(linked_directory), str(link))
        return
    link.symlink_to(linked_directory, target_is_directory=True)


def link_file(link: Path, linked_file: Path) -> None:
    """Make `link` stand for `linked_file`: a symlink, or on Windows a hard link, which needs no
    privilege, or a copy where the two are on different drives."""
    if not RUNS_ON_WINDOWS:
        link.symlink_to(linked_file)
        return
    try:
        os.link(linked_file, link)
    except OSError:
        shutil.copy2(linked_file, link)


def local_api_socket_path_in(runtime_directory: Path) -> Path:
    """What the runtime serves its local API on: `local-api.sock` in `runtime_directory`, and on
    Windows a named pipe named for the FNV-1a 64-bit hash of that directory's path."""
    if not RUNS_ON_WINDOWS:
        return runtime_directory / LOCAL_API_SOCKET_FILE_NAME
    fingerprint = _fnv_1a_64(str(runtime_directory).encode())
    return Path(f"{LOCAL_API_NAMED_PIPE_BEFORE_ITS_FINGERPRINT}{fingerprint:016x}")


def http_transport_over_the_local_api(local_api_socket_path: Path) -> httpx2.AsyncBaseTransport:
    """An HTTP transport every request of which goes to the local API at `local_api_socket_path`."""
    if RUNS_ON_WINDOWS:
        return _HttpTransportOverANamedPipe(str(local_api_socket_path))
    # `verify=False` spares every request a TLS context, which plain HTTP never uses.
    return httpx2.AsyncHTTPTransport(uds=str(local_api_socket_path), verify=False)


def _fnv_1a_64(hashed: bytes) -> int:
    fingerprint = FNV_1A_64_OFFSET_BASIS
    for byte in hashed:
        fingerprint = (fingerprint ^ byte) * FNV_1A_64_PRIME % 2**64
    return fingerprint


def _descendant_process_ids(ancestor_process_id: int) -> "list[int]":
    descendants: "list[int]" = []
    frontier = [ancestor_process_id]
    while frontier:
        listed = subprocess.run(
            ["pgrep", "-P", str(frontier.pop())], capture_output=True, text=True, check=False
        )
        children = [int(process_id) for process_id in listed.stdout.split()]
        descendants.extend(children)
        frontier.extend(children)
    return descendants


def _ps_column_of(process_id: int, column: str) -> str:
    return subprocess.run(
        ["ps", "-o", column, "-p", str(process_id)], capture_output=True, text=True, check=False
    ).stdout


def _windows_process_is_running(process_id: int) -> bool:
    import ctypes

    process_synchronize_access = 0x00100000
    error_access_denied = 5
    wait_timeout = 0x102
    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel32.OpenProcess.restype = ctypes.c_void_p
    kernel32.WaitForSingleObject.argtypes = [ctypes.c_void_p, ctypes.c_uint32]
    kernel32.CloseHandle.argtypes = [ctypes.c_void_p]
    process_handle = kernel32.OpenProcess(process_synchronize_access, False, process_id)
    if not process_handle:
        return ctypes.get_last_error() == error_access_denied
    try:
        return kernel32.WaitForSingleObject(process_handle, 0) == wait_timeout
    finally:
        kernel32.CloseHandle(process_handle)


def _windows_process_facts(process_id: int) -> "dict[str, Any]":
    return (
        _what_powershell_answers(
            f"Get-CimInstance Win32_Process -Filter 'ProcessId = {process_id}' | "
            "Select-Object ParentProcessId, CommandLine"
        )
        or {}
    )


def _what_powershell_answers(expression: str) -> Any:
    """What a PowerShell `expression` comes to, or `None` when it answers nothing. A list stays one
    whatever its length when the expression is `@(…)`."""
    answered = subprocess.run(
        [
            "powershell",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "[Console]::OutputEncoding = [Text.Encoding]::UTF8; "
            f"$answer = & {{ {expression} }}; "
            + ("$answer = @($answer); " if expression.startswith("@(") else "")
            + "ConvertTo-Json -Compress -Depth 4 -InputObject $answer",
        ],
        capture_output=True,
        encoding="utf-8",
        errors="replace",
        check=False,
        timeout=WINDOWS_PROCESS_LISTING_TIMEOUT_SECONDS,
    )
    return json.loads(answered.stdout) if answered.stdout.strip() else None


class _ConnectionOverANamedPipe(httpcore2.AsyncNetworkStream):
    def __init__(self, reader: asyncio.StreamReader, writer: asyncio.StreamWriter) -> None:
        self._reader = reader
        self._writer = writer

    async def read(self, max_bytes: int, timeout: "float | None" = None) -> bytes:
        try:
            return await asyncio.wait_for(self._reader.read(max_bytes), timeout)
        except TimeoutError as timed_out:
            raise httpcore2.ReadTimeout from timed_out
        except OSError as failure:
            raise httpcore2.ReadError(str(failure)) from failure

    async def write(self, buffer: bytes, timeout: "float | None" = None) -> None:
        try:
            self._writer.write(buffer)
            await asyncio.wait_for(self._writer.drain(), timeout)
        except TimeoutError as timed_out:
            raise httpcore2.WriteTimeout from timed_out
        except OSError as failure:
            raise httpcore2.WriteError(str(failure)) from failure

    async def aclose(self) -> None:
        self._writer.close()


class _NamedPipeNetworkBackend(httpcore2.AsyncNetworkBackend):
    async def connect_unix_socket(
        self,
        path: str,
        timeout: "float | None" = None,
        socket_options: "Iterable[Any] | None" = None,
    ) -> httpcore2.AsyncNetworkStream:
        loop: Any = asyncio.get_running_loop()
        reader = asyncio.StreamReader()
        reader_protocol = asyncio.StreamReaderProtocol(reader)
        try:
            transport, _ = await asyncio.wait_for(
                loop.create_pipe_connection(lambda: reader_protocol, path), timeout
            )
        except TimeoutError as timed_out:
            raise httpcore2.ConnectTimeout from timed_out
        except OSError as failure:
            raise httpcore2.ConnectError(str(failure)) from failure
        return _ConnectionOverANamedPipe(
            reader, asyncio.StreamWriter(transport, reader_protocol, reader, loop)
        )

    async def sleep(self, seconds: float) -> None:
        await asyncio.sleep(seconds)


@contextlib.contextmanager
def _failures_raised_as_httpx_raises_them() -> "Iterator[None]":
    try:
        yield
    except httpcore2.TimeoutException as timed_out:
        raise httpx2.TimeoutException(str(timed_out)) from timed_out
    except httpcore2.NetworkError as failure:
        raise httpx2.NetworkError(str(failure)) from failure
    except httpcore2.ProtocolError as failure:
        raise httpx2.ProtocolError(str(failure)) from failure


class _BodyReadOffANamedPipe(httpx2.AsyncByteStream):
    def __init__(self, body: Any) -> None:
        self._body = body

    async def __aiter__(self) -> "AsyncIterator[bytes]":
        with _failures_raised_as_httpx_raises_them():
            async for part in self._body:
                yield part

    async def aclose(self) -> None:
        await self._body.aclose()


class _HttpTransportOverANamedPipe(httpx2.AsyncBaseTransport):
    def __init__(self, named_pipe: str) -> None:
        self._connection_pool = httpcore2.AsyncConnectionPool(
            uds=named_pipe, network_backend=_NamedPipeNetworkBackend()
        )

    async def handle_async_request(self, request: httpx2.Request) -> httpx2.Response:
        with _failures_raised_as_httpx_raises_them():
            response = await self._connection_pool.handle_async_request(
                httpcore2.Request(
                    method=request.method,
                    url=httpcore2.URL(
                        scheme=request.url.raw_scheme,
                        host=request.url.raw_host,
                        port=request.url.port,
                        target=request.url.raw_path,
                    ),
                    headers=request.headers.raw,
                    content=request.stream,
                    extensions=request.extensions,
                )
            )
        return httpx2.Response(
            status_code=response.status,
            headers=response.headers,
            stream=_BodyReadOffANamedPipe(response.stream),
            extensions=response.extensions,
        )

    async def aclose(self) -> None:
        await self._connection_pool.aclose()
