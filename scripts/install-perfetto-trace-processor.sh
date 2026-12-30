#!/usr/bin/env bash
# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only
#
# Installs the pinned release of Perfetto's trace_processor_shell, which reads a performance
# recording back, under target/tools/, from its release archive checked against a recorded
# SHA-256, and prints the program's absolute path. A second run reuses the installed program.

set -euo pipefail
cd "$(dirname "$0")/.."

PERFETTO_VERSION=v60.0

case "$(uname -s)-$(uname -m)" in
  Linux-x86_64) archive=linux-amd64.zip expected_sha256=62c848fba22e66fb870e2832f697ba0a6a7ce91305b2b16454dadf20051d8e10 ;;
  *) echo "install-perfetto-trace-processor.sh: no pinned Perfetto archive for $(uname -s)-$(uname -m)" >&2; exit 1 ;;
esac

install_directory="${PWD}/target/tools/perfetto-trace-processor-${PERFETTO_VERSION}"
if [[ ! -x "${install_directory}/trace_processor_shell" ]]; then
  mkdir -p target/tools
  download_directory="$(mktemp -d target/tools/perfetto-download.XXXXXX)"
  trap 'rm -rf "${download_directory}"' EXIT
  curl -sSfL --retry 3 -o "${download_directory}/${archive}" \
    "https://github.com/google/perfetto/releases/download/${PERFETTO_VERSION}/${archive}"
  echo "${expected_sha256}  ${download_directory}/${archive}" | sha256sum --check --quiet >&2
  unzip -q -j "${download_directory}/${archive}" "*/trace_processor_shell" -d "${download_directory}/unpacked"
  chmod +x "${download_directory}/unpacked/trace_processor_shell"
  mkdir -p "${install_directory}"
  mv "${download_directory}/unpacked/trace_processor_shell" "${install_directory}/trace_processor_shell"
fi
echo "${install_directory}/trace_processor_shell"
