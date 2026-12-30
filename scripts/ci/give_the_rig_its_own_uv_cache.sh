#!/usr/bin/env bash
# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only
#
# Points a GPU rig job's uv at a cache of the rig's own, out of the owner's `~/.cache/uv`, and
# empties it once it is larger than MOST_GIGABYTES. uv keeps what it unpacks from a find-links
# folder under that folder's address, and each project links the wheels the runtime unit carries
# at an address of its own, so every project a test makes adds a copy of them all that uv never
# takes for unused.
set -euo pipefail

MOST_GIGABYTES=60

cache_directory="${1:-$HOME/.cache/tatolab-gpu-rig/uv}"
mkdir -p "$cache_directory"
gigabytes="$(($(du -s --block-size=1M "$cache_directory" | cut -f1) / 1024))"
echo "the rig's uv cache holds $gigabytes GB"
if [ "$gigabytes" -ge "$MOST_GIGABYTES" ]; then
  UV_CACHE_DIR="$cache_directory" uv cache clean
fi
echo "UV_CACHE_DIR=$cache_directory" >> "${GITHUB_ENV:?names the file a job reads its environment from}"
