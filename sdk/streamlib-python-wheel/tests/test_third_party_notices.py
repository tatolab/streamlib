# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The installed wheel carries the notices it owes, with real text in them.

Shipping a wheel is binary distribution, so the BSD-3 and MIT reproduce-the-
notice terms and Apache-2.0 §4(d) both bite. PEP 639 `license-files` is how a
wheel discharges that: the files land in `.dist-info/licenses/` and are named
by `License-File:` in `METADATA`.

Read through `importlib.metadata` rather than off disk, because the failure
this guards against is not a missing file in the repo — it is a file that is
present in the repo and absent from the artifact. Only the installed
distribution can tell those apart.
"""

from importlib.metadata import distribution

import pytest

# The projects whose notices `cargo about` structurally cannot produce, appended
# to the file by hand. VulkanMemoryAllocator and Vulkan-Headers are checked
# into `vendor/tatolab-vulkanalia-vma/` and compiled by its build script;
# PipeWire's SPA layer is checked into `vendor/pipewire-headers/` and compiled
# by the engine's own build script — no PipeWire library is linked, but its
# header-only inline code ships in the binary. `cargo about` reads `cargo
# metadata`, and none of those is a package in that graph, so tooling cannot
# find them.
#
# The macOS and Linux wheels carry the Slang shader compiler prebuilt, so Slang
# and the projects compiled into it have their notices checked in under
# `vendor/slang-compiler-notices/`: glslang, SPIRV-Tools and SPIRV-Headers,
# miniz, LZ4, unordered_dense, fast_float, cmark-gfm and the DirectX Shader
# Compiler's API header.
#
# They also carry a prebuilt Vulkan loader and a driver —
# MoltenVK on macOS, Mesa's lavapipe on Linux and Windows — so the projects compiled into
# them have their notices checked in under `vendor/bundled-vulkan-driver-notices/`
# and appended the same way: Vulkan-Loader and its cJSON on every system; MoltenVK,
# SPIRV-Cross and cereal on macOS; Mesa, the LLVM it links statically, and the
# Zstandard and zlib LLVM links on Linux and Windows. Mesa's tree carries xxHash, Berkeley
# SoftFloat and Fuchsia's radix sort under terms of their own, and LLVM's
# carries OpenBSD's regex and strlcpy and two Unicode-licensed pieces.
#
# The runtime unit carries the CPython build, pip inside it, and the NumPy, numba,
# llvmlite, Pillow and OpenColorIO wheels a new project installs offline; their license files
# are checked in under `vendor/runtime-unit-carried-package-notices/`.
NOTICES_CARGO_ABOUT_CANNOT_PRODUCE = (
    "Slang",
    "DirectX Shader Compiler API header",
    "glslang",
    "SPIRV-Tools",
    "SPIRV-Headers",
    "miniz",
    "LZ4",
    "unordered_dense",
    "fast_float",
    "cmark-gfm",
    "VulkanMemoryAllocator",
    "Vulkan-Headers",
    "PipeWire",
    "MoltenVK",
    "SPIRV-Cross",
    "cereal",
    "Vulkan-Loader",
    "cJSON",
    "Mesa",
    "xxHash",
    "Berkeley SoftFloat",
    "Fuchsia radix sort",
    "LLVM",
    "OpenBSD regex",
    "OpenBSD strlcpy",
    "Unicode ConvertUTF",
    "Unicode Character Database",
    "Zstandard",
    "zlib",
    "CPython",
    "pip",
    "NumPy",
    "numba",
    "llvmlite",
    "Pillow",
    "OpenColorIO",
)

# A thin sample of the Rust closure, one per link shape: the same-host IPC
# transport, the binding layer this wheel is built on, the library the Slang
# compiler is opened through, and the control plane's HTTP server. Enough to
# catch a notices file generated against the wrong manifest; not so many that a
# dependency swap fails an unrelated test.
SAMPLED_RUST_DEPENDENCY_NAMES = ("iceoryx2", "pyo3", "libloading", "axum")

NOTICES_LICENSE_FILE_NAME = "THIRD-PARTY-NOTICES.md"
PROJECT_LICENSE_FILE_NAME = "LICENSE"


@pytest.fixture(scope="module")
def installed_streamlib_distribution():
    return distribution("streamlib")


def read_shipped_license_file(installed_streamlib_distribution, license_file_name):
    """Read one `.dist-info/licenses/` entry out of the installed distribution.

    `Distribution.read_text` resolves relative to the `.dist-info` directory,
    which is where PEP 639 puts `licenses/` — so this reads the artifact's own
    copy, never the repo's.
    """
    contents = installed_streamlib_distribution.read_text(
        f"licenses/{license_file_name}"
    )
    assert contents is not None, (
        f"{license_file_name} is not in the installed .dist-info/licenses/ — "
        "the wheel ships third-party code and discharges its notice obligation nowhere"
    )
    return contents


def test_metadata_names_both_license_files(installed_streamlib_distribution):
    declared = installed_streamlib_distribution.metadata.get_all("License-File") or []
    assert PROJECT_LICENSE_FILE_NAME in declared
    assert NOTICES_LICENSE_FILE_NAME in declared


def test_the_shipped_license_is_the_gpl_text_with_its_copyright_notice(
    installed_streamlib_distribution,
):
    """GPL-3.0 §4 conveys each copy with the license text, and the notice names the holder.

    The SPDX id alone gives a recipient neither, so the text has to travel in the wheel.
    """
    contents = read_shipped_license_file(
        installed_streamlib_distribution, PROJECT_LICENSE_FILE_NAME
    )
    assert "GNU GENERAL PUBLIC LICENSE" in contents
    assert "Version 3, 29 June 2007" in contents
    assert "GPL-3.0-only" in contents
    assert "Tatolab LLC" in contents


def test_the_shipped_notices_carry_what_cargo_about_cannot_produce(
    installed_streamlib_distribution,
):
    contents = read_shipped_license_file(
        installed_streamlib_distribution, NOTICES_LICENSE_FILE_NAME
    )
    missing = [name for name in NOTICES_CARGO_ABOUT_CANNOT_PRODUCE if name not in contents]
    assert not missing, f"hand-appended notices absent from the file: {missing}"
    # Naming the project is not reproducing its notice — these two carry no
    # license file at all, so the copyright line is the only thing that proves
    # the generator read the header rather than the directory name.
    assert "Advanced Micro Devices" in contents
    assert "The Khronos Group Inc" in contents


def test_the_shipped_notices_carry_the_rust_closure(installed_streamlib_distribution):
    contents = read_shipped_license_file(
        installed_streamlib_distribution, NOTICES_LICENSE_FILE_NAME
    )
    missing = [name for name in SAMPLED_RUST_DEPENDENCY_NAMES if name not in contents]
    assert not missing, f"Rust dependencies absent from the notices: {missing}"


def test_the_shipped_notices_reproduce_license_text_not_just_identifiers(
    installed_streamlib_distribution,
):
    """A list of SPDX ids discharges nothing — the terms require the text.

    Checks a distinctive clause from each of the two families that carry the
    obligation: Apache-2.0's redistribution section and the MIT permission
    grant.
    """
    contents = read_shipped_license_file(
        installed_streamlib_distribution, NOTICES_LICENSE_FILE_NAME
    )
    assert "You must retain, in the Source form" in contents
    assert "Permission is hereby granted, free of charge" in contents
