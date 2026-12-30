# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

from __future__ import annotations

import pytest
from blocks_kept import BlocksKept
from tatolab.sdk import performance


@pytest.fixture
def blocks():
    kept = BlocksKept()
    performance.install_helper_process_sink(kept)
    yield kept
    performance.install_helper_process_sink(None)
