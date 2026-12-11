# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""check_hardware_test_skip_lines.py fails a skip that names no closed-list reason, and fails a
validation test that skipped for want of the layer only in a run under synchronization
validation."""

import tempfile
import unittest
from pathlib import Path
from xml.sax.saxutils import escape

from check_hardware_test_skip_lines import check

SKIP_LINE_PREFIX = "hardware test skipped, needing "
SKIP_LINE_REASONS = ["Vulkan Video", "CUDA"]
EXPECTED_DEVICE = "llvmpipe"
SELECTED_DEVICE_LINE = "Selected Vulkan device: llvmpipe (LLVM 20.1.2, 256 bits)"
NO_MESSENGER_LINE = (
    "Skipping — no validation messenger installed. Re-run with STREAMLIB_VULKAN_VALIDATION=1 and "
    "VK_LAYER_KHRONOS_validation present."
)


def junit_report_of(directory: Path, *output_lines: str) -> Path:
    """A JUnit report of one engine test case that printed `output_lines`."""
    report = directory / "junit.xml"
    output = escape("\n".join((SELECTED_DEVICE_LINE, *output_lines)))
    report.write_text(
        '<testsuites><testsuite name="streamlib-engine">'
        '<testcase classname="streamlib-engine" name="a_test">'
        f"<system-out>{output}</system-out>"
        "</testcase></testsuite></testsuites>",
        encoding="utf-8",
    )
    return report


def failures_of(*output_lines: str, synchronization_validation_is_on: bool = False) -> list[str]:
    with tempfile.TemporaryDirectory() as directory:
        return check(
            [junit_report_of(Path(directory), *output_lines)],
            SKIP_LINE_PREFIX,
            SKIP_LINE_REASONS,
            EXPECTED_DEVICE,
            synchronization_validation_is_on,
        )


class SkipLinesTest(unittest.TestCase):
    def test_a_skip_naming_a_closed_list_reason_passes(self):
        self.assertEqual(failures_of(SKIP_LINE_PREFIX + "CUDA: no CUDA device"), [])

    def test_a_skip_naming_no_closed_list_reason_fails(self):
        self.assertEqual(len(failures_of("Skipping - no GPU device available")), 1)

    def test_a_validation_test_skipped_for_want_of_the_layer_passes_in_a_run_without_it(self):
        self.assertEqual(failures_of(NO_MESSENGER_LINE), [])

    def test_a_validation_test_skipped_for_want_of_the_layer_fails_under_synchronization_validation(self):
        failures = failures_of(NO_MESSENGER_LINE, synchronization_validation_is_on=True)
        self.assertEqual(len(failures), 1)
        self.assertIn("no validation messenger installed", failures[0])

    def test_an_engine_log_line_saying_skip_passes_under_synchronization_validation(self):
        self.assertEqual(
            failures_of("Manual mode: skipping thread priority", synchronization_validation_is_on=True), []
        )


if __name__ == "__main__":
    unittest.main()
