# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Has Windows find the Visual C++ runtime the wheel carries.

CPython carries `vcruntime140.dll` alone, and many packages' extension modules
(numba's and OpenColorIO's among them) also need `msvcp140.dll`, which a machine
without Visual Studio may lack. A wheel built without the directory staged
carries none, and there, as on every other system, this is a no-op.
"""

import os
import sys
from pathlib import Path

# Staged by `cargo xtask build-runtime` on Windows.
BUNDLED_VISUAL_CPP_RUNTIME_DIRECTORY = Path(__file__).resolve().parent / "_visual_cpp_runtime"


def have_windows_find_the_bundled_visual_cpp_runtime(
    bundled_visual_cpp_runtime_directory: Path = BUNDLED_VISUAL_CPP_RUNTIME_DIRECTORY,
) -> None:
    """Add the bundled runtime's directory to where Windows looks for an extension module's DLLs."""
    if sys.platform == "win32" and bundled_visual_cpp_runtime_directory.is_dir():
        os.add_dll_directory(str(bundled_visual_cpp_runtime_directory))
