#!/usr/bin/env bash
# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only
#
# Stands in for MSVC's `cl` and `lib` where there is no MSVC, so a crate's C and C++ build step
# finishes and rustc can check the Rust that links it. It compiles nothing: it writes each object
# or library it is asked for, empty.

set -euo pipefail

write_empty() {
  mkdir -p "$(dirname "$1")"
  : > "$1"
}

next_argument_is_an_output=false
for argument in "$@"; do
  if "$next_argument_is_an_output"; then
    write_empty "$argument"
    next_argument_is_an_output=false
    continue
  fi
  case "$argument" in
    [-/]Fo*) write_empty "${argument:3}" ;;
    [-/]out:* | [-/]OUT:*) write_empty "${argument:5}" ;;
    -o) next_argument_is_an_output=true ;;
  esac
done
