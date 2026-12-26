# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What the runtime lends a node interpreter.

`_engine` is the native extension behind every runtime-backed name
`tatolab.sdk` declares, and `_node_interpreter_bootstrap` is the
script the runtime starts each node interpreter with.
"""

import os

from ._bundled_vulkan_driver import point_the_vulkan_loader_at_the_bundled_driver
from ._bundled_visual_cpp_runtime import have_windows_find_the_bundled_visual_cpp_runtime

# Before `_engine` loads, so no Vulkan instance can predate the driver search.
point_the_vulkan_loader_at_the_bundled_driver(os.environ)
have_windows_find_the_bundled_visual_cpp_runtime()

__all__: "list[str]" = []
