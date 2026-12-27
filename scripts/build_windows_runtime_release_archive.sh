#!/usr/bin/env bash
# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only
#
# Builds the release's Windows runtime archive, in Git's bash on an x86_64 Windows machine:
#
#   scripts/build_windows_runtime_release_archive.sh <output-directory>
#
# writes tatolab-runtime-<version>-x86_64-windows.tar.gz and its .sha256 there, the archive
# install.ps1 installs. It holds `cargo xtask build-runtime --release`'s install prefix, bin/ and
# lib/, plus streamlib-commit, the commit it was built from, which names the build install.ps1
# installs it as.

set -euo pipefail

output_directory="${1:?usage: build_windows_runtime_release_archive.sh <output-directory>}"
case "$(uname -s)" in
	MINGW* | MSYS*) ;;
	*)
		echo "this builds the Windows runtime in Git's bash on Windows, not on $(uname -s)" >&2
		exit 1
		;;
esac
cd "$(dirname "$0")/.."
mkdir -p "$output_directory"
output_directory="$(cd "$output_directory" && pwd)"
streamlib_commit="$(git rev-parse HEAD)"
[ -z "$(git status --porcelain --untracked-files=no)" ] || {
	echo "the workspace has uncommitted changes: the archive would not be $streamlib_commit" >&2
	exit 1
}

# The browser host BrowserSource opens pages in ships in the unit, built
# against the CEF distribution cef-dll-sys pins.
CEF_PATH="$(cygpath -m "${RUNNER_TEMP:-${TEMP:?}}")/cef-binary-distribution"
[ -f "$CEF_PATH/archive.json" ] || python -I scripts/fetch_cef_binary_distribution.py "$CEF_PATH"
export CEF_PATH

cargo fetch --locked
cargo xtask build-runtime --release

runtime_unit_root="$PWD/target/tatolab-runtime"
for required in bin/tatolabd.exe bin/tatolab.exe bin/uv.exe lib/tatolab/lend \
	lib/tatolab/core-projects/tatolab-core-nodes/tatolab-project.json \
	lib/tatolab/browser-host/tatolab-browser-host.exe lib/tatolab/browser-host/tatolab-browser-subprocess.exe \
	lib/tatolab/browser-host/libcef.dll lib/tatolab/browser-host/LICENSE.txt \
	lib/tatolab/browser-host/locales/en-US.pak; do
	[ -e "$runtime_unit_root/$required" ] || {
		echo "the runtime unit has no $required" >&2
		exit 1
	}
done
for first_party_module in tatolab_testpattern tatolab_compositor; do
	compgen -G "$runtime_unit_root/lib/tatolab/imports/$first_party_module-*.whl" >/dev/null || {
		echo "the runtime unit has no lib/tatolab/imports/$first_party_module-*.whl: a release ships every core module" >&2
		exit 1
	}
done

tatolabd_version_line="$("$runtime_unit_root/bin/tatolabd.exe" --version | tr -d '\r')"
archive_name="tatolab-runtime-${tatolabd_version_line##* }-x86_64-windows.tar.gz"
printf '%s\n' "$streamlib_commit" >"$runtime_unit_root/streamlib-commit"
tar -C "$runtime_unit_root" -czf "$output_directory/$archive_name" bin lib streamlib-commit
# Text mode's two spaces, on Windows too, where sha256sum would mark the file binary with a `*`.
(cd "$output_directory" && sha256sum --text "$archive_name" >"$archive_name.sha256")
echo "built $output_directory/$archive_name"
