# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The suite's platform markers, the iceoryx2 domain and log route a test standing in for a helper is handed, and the stand-in parent a helper process test speaks to."""

import os
import shutil
import sys
import tempfile
from pathlib import Path
from typing import Any, Dict, Iterator, List, Optional, Tuple

import pytest

from helper_process_stand_in_parent import StandInParent
from helper_process_test_support import SHARED_TEMPORARY_DIRECTORY
from tatolab.sdk import log

ICEORYX2_DOMAIN_ROOT_ENVIRONMENT_VARIABLE = "STREAMLIB_ICEORYX2_DOMAIN_ROOT"
DOMAIN_ROOT_NAME_PREFIX = "sl-iox2-"


#: Set to 1 to run the tests an `awaiting_macos_parity` mark would not run on
#: macOS — what the ticket bringing them does to prove it.
RUN_AWAITING_MACOS_PARITY_ENVIRONMENT_VARIABLE = "STREAMLIB_RUN_AWAITING_MACOS_PARITY"

#: Set to 1, with someone listening, to run the tests an `audible_on_macos`
#: mark would not run on macOS. The standing sweep there stays silent.
RUN_ATTENDED_AUDIBLE_TESTS_ENVIRONMENT_VARIABLE = "STREAMLIB_RUN_ATTENDED_AUDIBLE_TESTS"


def pytest_collection_modifyitems(config: pytest.Config, items: "list[pytest.Item]") -> None:
    """Turns the platform markers and the audible marker into a skip or a strict xfail."""
    for item in items:
        audible = item.get_closest_marker("audible_on_macos")
        if audible is not None:
            reason = audible.kwargs.get("reason")
            if not reason:
                raise pytest.UsageError(f"{item.nodeid}: audible_on_macos needs reason=")
            if (
                sys.platform == "darwin"
                and os.environ.get(RUN_ATTENDED_AUDIBLE_TESTS_ENVIRONMENT_VARIABLE) != "1"
            ):
                item.add_marker(
                    pytest.mark.skip(
                        reason=f"audible on a Mac, so attended only ({reason}) — set "
                        f"{RUN_ATTENDED_AUDIBLE_TESTS_ENVIRONMENT_VARIABLE}=1 with someone listening"
                    )
                )
        linux_only = item.get_closest_marker("linux_only_capability")
        if linux_only is not None:
            reason = linux_only.kwargs.get("reason")
            if not reason:
                raise pytest.UsageError(f"{item.nodeid}: linux_only_capability needs reason=")
            if sys.platform != "linux":
                item.add_marker(pytest.mark.skip(reason=f"Linux-only: {reason}"))
        missing_on_macos = item.get_closest_marker("missing_on_macos_capability")
        if missing_on_macos is not None:
            reason = missing_on_macos.kwargs.get("reason")
            if not reason:
                raise pytest.UsageError(f"{item.nodeid}: missing_on_macos_capability needs reason=")
            if sys.platform == "darwin":
                item.add_marker(pytest.mark.skip(reason=f"not on macOS: {reason}"))
        awaiting = item.get_closest_marker("awaiting_macos_parity")
        if awaiting is not None:
            issue = awaiting.kwargs.get("issue")
            if not isinstance(issue, int):
                raise pytest.UsageError(f"{item.nodeid}: awaiting_macos_parity needs issue=<number>")
            if sys.platform == "darwin":
                # Not run by default: a test waiting on another ticket's code
                # fails slowly, often at a timeout. The ticket that brings it
                # sets the variable, and the strict xfail then turns red the
                # moment the test passes, forcing the mark off.
                item.add_marker(
                    pytest.mark.xfail(
                        strict=True,
                        run=os.environ.get(RUN_AWAITING_MACOS_PARITY_ENVIRONMENT_VARIABLE) == "1",
                        reason=f"#{issue} brings this to macOS",
                    )
                )


def _refuse_a_process_that_is_gone(process_id: int) -> None:
    """Raises `ProcessLookupError` once `process_id` names no running process."""
    if sys.platform != "win32":
        os.kill(process_id, 0)
        return
    # Windows' `os.kill(pid, 0)` sends that process Ctrl-C.
    import ctypes
    import ctypes.wintypes

    synchronize_access, wait_timed_out, error_invalid_parameter = 0x0010_0000, 0x102, 87
    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel32.OpenProcess.restype = ctypes.wintypes.HANDLE
    kernel32.WaitForSingleObject.argtypes = [ctypes.wintypes.HANDLE, ctypes.wintypes.DWORD]
    kernel32.CloseHandle.argtypes = [ctypes.wintypes.HANDLE]
    process = kernel32.OpenProcess(synchronize_access, False, process_id)
    if not process:
        if ctypes.get_last_error() == error_invalid_parameter:
            raise ProcessLookupError(process_id)
        return
    try:
        if kernel32.WaitForSingleObject(process, 0) != wait_timed_out:
            raise ProcessLookupError(process_id)
    finally:
        kernel32.CloseHandle(process)


def _remove_iceoryx2_domain_roots_whose_test_process_is_gone() -> None:
    """A root outlives its session: a node can still be dropping as the process
    exits, and iceoryx2 warns when its files vanish first. So a root is swept by
    a later session once the process named in it has gone."""
    for domain_root in SHARED_TEMPORARY_DIRECTORY.glob(f"{DOMAIN_ROOT_NAME_PREFIX}*"):
        try:
            owning_process_id = int(domain_root.name[len(DOMAIN_ROOT_NAME_PREFIX) :].split("-")[0])
            _refuse_a_process_that_is_gone(owning_process_id)
        except ProcessLookupError:
            shutil.rmtree(domain_root, ignore_errors=True)
        except (ValueError, PermissionError, OSError):
            continue


HelperProcessLogRecord = Tuple[str, str, Optional[Dict[str, Any]]]


@pytest.fixture(scope="module")
def log_records_this_process_sends_its_stand_in_parent() -> "Iterator[List[HelperProcessLogRecord]]":
    """Stands in for the parent's end of a helper's log route.

    A helper's `tatolab.sdk.log` records travel to its parent, and a record
    made anywhere else is refused; this process stands in for a helper, so the
    records it makes land here.
    """
    sent_records: "List[HelperProcessLogRecord]" = []

    def send_to_the_stand_in_parent(
        level: str, message: str, attrs: "Optional[Dict[str, Any]]"
    ) -> None:
        sent_records.append((level, message, attrs))

    with pytest.MonkeyPatch.context() as monkeypatch:
        monkeypatch.setattr(log, "_helper_process_sink", send_to_the_stand_in_parent)
        yield sent_records


@pytest.fixture(scope="session")
def private_iceoryx2_domain_for_this_test_process() -> "Iterator[Path]":
    """Stands in for the parent runtime: gives this process's helper nodes an
    iceoryx2 domain of their own, handed over the way a parent hands a helper
    its root.

    A test that opens `open_node_link_data_access_for_helper_process()` directly has no parent to
    hand it one, and a helper handed none refuses to start. Every node this
    process opens then shares the one domain, which is what lets a source and a
    destination built side by side reach each other, and no other process's
    nodes are in it. The root is short: iceoryx2's socket paths are budgeted.
    """
    _remove_iceoryx2_domain_roots_whose_test_process_is_gone()
    domain_root = Path(
        tempfile.mkdtemp(
            prefix=f"{DOMAIN_ROOT_NAME_PREFIX}{os.getpid()}-", dir=SHARED_TEMPORARY_DIRECTORY
        )
    )
    previous_domain_root = os.environ.get(ICEORYX2_DOMAIN_ROOT_ENVIRONMENT_VARIABLE)
    os.environ[ICEORYX2_DOMAIN_ROOT_ENVIRONMENT_VARIABLE] = str(domain_root)
    try:
        yield domain_root
    finally:
        if previous_domain_root is None:
            os.environ.pop(ICEORYX2_DOMAIN_ROOT_ENVIRONMENT_VARIABLE, None)
        else:
            os.environ[ICEORYX2_DOMAIN_ROOT_ENVIRONMENT_VARIABLE] = previous_domain_root


@pytest.fixture
def stand_in_parent():
    parent = StandInParent()
    try:
        yield parent
    finally:
        parent.close()
