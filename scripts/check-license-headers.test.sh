#!/usr/bin/env bash
# Unit tests for scripts/check-license-headers.sh.
#
# The gate holds GPL-3.0-only over every first-party source file while leaving a
# vendored tree's own license headers alone, and those two pull against each
# other. The exemption is the side that fails silently: an over-wide pathspec
# stops covering first-party code and nothing goes red. So every exempt path is
# paired with a sibling a typo would reach: a name one suffix longer, or that
# same name with one more character and no separator at all. The three sibling
# cases after the vulkanalia pass case cover the three exempt dirs between them.
#
# No toolchain, no network: bash + git. Each case is a throwaway repo, because
# the gate discovers files with `git ls-files` and would otherwise read the
# checkout it is running from.
set -uo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
gate="$repo_root/scripts/check-license-headers.sh"
[ -f "$gate" ] || { echo "gate not found at $gate" >&2; exit 2; }

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

passed=0
failed=0
out=""
status=0
case_no=0
repo=""

new_repo() {
  case_no=$((case_no + 1))
  repo="$work/case-$case_no"
  mkdir -p "$repo"
  git -C "$repo" init -q
  git -C "$repo" config user.email t@example.com
  git -C "$repo" config user.name t
  # The gate discovers untracked files through `--exclude-standard`, so the
  # developer's own global ignore file would otherwise decide what a case sees.
  git -C "$repo" config core.excludesFile /dev/null
}

# plant <path> — contents on stdin, staged. `--cached` is how the gate sees the
# clean checkout CI walks, so it is the mode most cases should run in.
plant() {
  mkdir -p "$repo/$(dirname "$1")"
  cat >"$repo/$1"
  git -C "$repo" add -- "$1"
}

# plant_untracked <path> — written and left unstaged, for the `--others` half:
# the gate deliberately walks new-but-unstaged files so a missing header fails
# before the push rather than on the PR.
plant_untracked() {
  mkdir -p "$repo/$(dirname "$1")"
  cat >"$repo/$1"
}

gpl_rust() { printf '// Copyright (c) 2025 Tatolab LLC\n// SPDX-License-Identifier: GPL-3.0-only\n\npub fn f() {}\n'; }
gpl_python() { printf '# Copyright (c) 2025 Tatolab LLC\n# SPDX-License-Identifier: GPL-3.0-only\n\ndef f(): ...\n'; }

apache_rust() { printf '// SPDX-License-Identifier: Apache-2.0\n\npub fn f() {}\n'; }

run_gate() {
  out="$(cd "$repo" && bash "$gate" 2>&1)"
  status=$?
}

ok() { passed=$((passed + 1)); printf '  ok   %s\n' "$1"; }
bad() {
  failed=$((failed + 1))
  printf '  FAIL %s\n' "$1"
  printf '%s\n' "$out" | sed 's/^/       | /'
}

expect_pass() {
  run_gate
  if [ "$status" -eq 0 ]; then ok "$1"; else bad "$1 (expected exit 0, got $status)"; fi
}

# expect_fail_naming <label> <language> <path> — red, naming the file, and with
# <language> the ONLY walk that went red. Both halves are needed: a case that
# greps the path alone stays green when an unrelated exemption regresses and
# takes the other language down with it.
expect_fail_naming() {
  run_gate
  if [ "$status" -eq 1 ] \
    && printf '%s' "$out" | grep -qF -- "$3" \
    && printf '%s' "$out" | grep -qE -- "License header check failed for: ${2}\$"; then
    ok "$1"
  else
    bad "$1 (expected exit 1, $2 only, naming $3 — got $status)"
  fi
}

echo "scripts/check-license-headers.sh"

new_repo
gpl_rust | plant runtime/streamlib-engine/src/lib.rs
gpl_python | plant sdk/tatolab-sdk/tatolab/sdk/__init__.py
expect_pass "first-party Rust and Python carrying the GPL header pass"

new_repo
printf 'pub fn f() {}\n' | plant runtime/streamlib-engine/src/lib.rs
expect_fail_naming "a tracked Rust file with no header fails" Rust \
  "runtime/streamlib-engine/src/lib.rs"

new_repo
printf 'pub fn f() {}\n' | plant_untracked runtime/streamlib-engine/src/lib.rs
expect_fail_naming "an untracked Rust file with no header fails too" Rust \
  "runtime/streamlib-engine/src/lib.rs"

new_repo
printf '// Copyright (c) 2025 Tatolab LLC\n\npub fn f() {}\n' | plant runtime/streamlib-engine/src/lib.rs
expect_fail_naming "the copyright line without the SPDX line fails" Rust \
  "runtime/streamlib-engine/src/lib.rs"

new_repo
printf '// Copyright (c) 2024 Someone Else\n// SPDX-License-Identifier: GPL-3.0-only\n' | plant runtime/streamlib-engine/src/lib.rs
expect_fail_naming "the SPDX line without the copyright line fails" Rust \
  "runtime/streamlib-engine/src/lib.rs"

new_repo
printf '// Copyright (c) 2025 Tatolab LLC, All Rights Reserved\n// SPDX-License-Identifier: GPL-3.0-only\n' | plant runtime/streamlib-engine/src/lib.rs
expect_fail_naming "a copyright line with trailing text fails — it is matched whole" Rust \
  "runtime/streamlib-engine/src/lib.rs"

new_repo
printf '// Copyright (c) 2025 Tatolab LLC\n// SPDX-License-Identifier: GPL-3.0-only AND MIT\n' | plant runtime/streamlib-engine/src/lib.rs
expect_fail_naming "an SPDX line with trailing text fails — so is that one" Rust \
  "runtime/streamlib-engine/src/lib.rs"

new_repo
{ printf '#!/usr/bin/env python3\n'; gpl_python; } | plant tools/thing.py
expect_pass "a shebang moves the Python header to lines 2-3"

new_repo
apache_rust | plant vendor/tatolab-vulkanalia/src/lib.rs
apache_rust | plant vendor/tatolab-vulkanalia-sys/src/lib.rs
apache_rust | plant vendor/tatolab-vulkanalia-vma/src/lib.rs
expect_pass "the three vendored vulkanalia trees keep their Apache-2.0 headers"

new_repo
apache_rust | plant vendor/tatolab-vulkanalia-extras/src/lib.rs
expect_fail_naming "a vulkanalia sibling the exclusions do not name still fails" Rust \
  "vendor/tatolab-vulkanalia-extras/src/lib.rs"

new_repo
apache_rust | plant vendor/tatolab-vulkanalia-sys-extras/src/lib.rs
expect_fail_naming "a sibling of the -sys tree still fails" Rust \
  "vendor/tatolab-vulkanalia-sys-extras/src/lib.rs"

new_repo
apache_rust | plant vendor/tatolab-vulkanalia-vmax/src/lib.rs
expect_fail_naming "a sibling of the -vma tree, no separator, still fails" Rust \
  "vendor/tatolab-vulkanalia-vmax/src/lib.rs"

new_repo
apache_rust | plant vendor/iceoryx2-pal-posix/src/lib.rs
expect_pass "iceoryx2's vendored platform layer keeps its own headers"

new_repo
apache_rust | plant vendor/iceoryx2-pal-posix-extras/src/lib.rs
expect_fail_naming "a sibling of iceoryx2's platform layer still fails" Rust \
  "vendor/iceoryx2-pal-posix-extras/src/lib.rs"

# Every exemption is Rust-only, and deliberately so: no vendored tree ships
# a single `.py`, so the Python check buys its simplicity for free.
new_repo
apache_rust | plant vendor/tatolab-vulkanalia/src/lib.rs
printf 'def f(): ...\n' | plant vendor/tatolab-vulkanalia/generator/gen.py
expect_fail_naming "a Python file inside a vendored tree is not exempt" Python \
  "vendor/tatolab-vulkanalia/generator/gen.py"

echo
echo "$passed passed, $failed failed"
[ "$failed" -eq 0 ]
