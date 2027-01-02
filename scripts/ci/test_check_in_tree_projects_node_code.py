# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""check_in_tree_projects_node_code.py reaches every project and first-party module, and judges
`tatolab check --json` by its codes: an error or an unfinished Python node declaration check
fails a project, and so does a declaration in a retired form."""

import json
import re
import shutil
import tempfile
import unittest
from pathlib import Path

import tomllib
from check_in_tree_projects_node_code import (
    FAILED_EXIT_CODE,
    NOT_FULLY_CHECKED_EXIT_CODE,
    PASSED_EXIT_CODE,
    InTreeProject,
    ProjectCheckOutcome,
    holds_python_of_its_own,
    in_tree_projects,
    judge_a_check_answer,
    link_what_the_runtime_unit_carries,
    the_directory_to_check,
    the_exit_code_of,
    the_report,
    the_venv_sync_command,
    the_workspace_sources_of,
    this_checkouts_tatolab_sdk_version,
)

THE_LINES_THE_RUNTIME_WRITES = (
    '[project]\nname = "lens"\ndependencies = ["tatolab-sdk", "tatolab-core-nodes"]\n\n'
    '[tool.uv]\nfind-links = [".tatolab/first-party-imports", ".tatolab/carried-wheels"]\n\n'
    '[tool.uv.sources]\ntatolab-core-nodes = { path = "imports/core-nodes", package = false }\n'
)

MODULES_THE_RUNTIME_UNIT_LINKS_INTO_A_PROJECT = {"tatolab-compositor", "tatolab-testpattern"}
"""The packages of the checkout whose wheels the unit carries, which uv finds in the links folder."""

A_PROJECT = InTreeProject("examples/a", Path("examples/a"), True)


def write(path: Path, text: str = "") -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")


def python_node_declarations_run(state: str, **extra: object) -> dict[str, object]:
    return {"check": "python_node_declarations", "state": state, **extra}


def finding(finding_code: str, severity: str, **extra: object) -> dict[str, object]:
    return {
        "check": "python_node_declarations",
        "finding_code": finding_code,
        "severity": severity,
        "words": "what was found",
        "path": "nodes/a.py",
        "line": 4,
        **extra,
    }


class InTreeProjectsTest(unittest.TestCase):
    def test_every_project_file_and_every_first_party_module_without_one_is_reached(self) -> None:
        with tempfile.TemporaryDirectory() as scratch:
            repository = Path(scratch)
            write(repository / "examples/sample/tatolab-project.json", "{}")
            write(repository / "examples/no-project/pyproject.toml", '[project]\nname = "paint"\n')
            write(repository / "packages/tatolab-camera/tatolab-project.json", "{}")
            write(repository / "packages/tatolab-camera/pyproject.toml", '[project]\nname = "tatolab-camera"\n')
            write(repository / "packages/tatolab-camera/examples/module-camera/tatolab-project.json", "{}")
            write(repository / "packages/tatolab-camera/.venv/lib/x/tatolab-project.json", "{}")
            write(repository / "packages/tatolab-compositor/pyproject.toml", '[project]\nname = "tatolab-compositor"\n')
            write(repository / "packages/test-fixtures/Cargo.toml")
            write(repository / "packages/third-party/pyproject.toml", '[project]\nname = "someone-elses"\n')

            reached = [(project.name, project.has_a_project_file) for project in in_tree_projects(repository)]

        self.assertEqual(
            reached,
            [
                ("examples/sample", True),
                ("packages/tatolab-camera", True),
                ("packages/tatolab-camera/examples/module-camera", True),
                ("packages/tatolab-compositor", False),
            ],
        )

    def test_python_only_in_nested_projects_imports_or_tests_is_not_a_projects_own(self) -> None:
        with tempfile.TemporaryDirectory() as scratch:
            directory = Path(scratch)
            project = InTreeProject("p", directory, True)
            write(directory / "projects/nested/tatolab-project.json", "{}")
            write(directory / "projects/nested/node.py")
            write(directory / "imports/m/node.py")
            write(directory / "tests/test_node.py")
            write(directory / ".venv/lib/site.py")
            self.assertFalse(holds_python_of_its_own(project))
            write(directory / "python/tatolab/m/node.py")
            self.assertTrue(holds_python_of_its_own(project))

    def test_python_in_a_comps_folder_that_is_no_project_is_a_projects_own(self) -> None:
        with tempfile.TemporaryDirectory() as scratch:
            directory = Path(scratch)
            write(directory / "comps/s/node.py")
            self.assertTrue(holds_python_of_its_own(InTreeProject("p", directory, True)))

    def test_a_module_without_a_project_file_is_checked_in_a_scratch_project_of_its_package(self) -> None:
        with tempfile.TemporaryDirectory() as scratch:
            package = Path(scratch) / "packages/tatolab-compositor"
            write(package / "pyproject.toml", '[project]\nname = "tatolab-compositor"\n')
            write(package / "python/tatolab/compositor/node.py")
            write(package / "comps/s/main.comp.json", "{}")
            write(package / "tests/test_node.py")
            scratch_projects = Path(scratch) / "scratch"
            scratch_projects.mkdir()

            checked = the_directory_to_check(
                InTreeProject("packages/tatolab-compositor", package, False), scratch_projects
            )

            self.assertEqual(checked, scratch_projects / "packages/tatolab-compositor")
            self.assertTrue((checked / "python/tatolab/compositor/node.py").is_file())
            self.assertTrue((checked / "comps/s/main.comp.json").is_file())
            self.assertFalse((checked / "tests").exists())
            self.assertEqual(json.loads((checked / "tatolab-project.json").read_text())["name"], "tatolab-compositor")
            self.assertFalse((package / "tatolab-project.json").exists())

    def test_a_module_without_a_project_file_is_built_with_the_workspace_sources_it_names(self) -> None:
        with tempfile.TemporaryDirectory() as scratch:
            package = Path(scratch) / "packages/tatolab-compositor"
            write(
                package / "pyproject.toml",
                '[project]\nname = "tatolab-compositor"\n\n[tool.tatolab.workspace-sources]\n'
                'tatolab-scene = { path = "../tatolab-scene" }\n',
            )

            checked = the_directory_to_check(
                InTreeProject("packages/tatolab-compositor", package, False), Path(scratch) / "scratch"
            )

            pyproject = tomllib.loads((checked / "pyproject.toml").read_text(encoding="utf-8"))
            self.assertEqual(
                pyproject["tool"]["uv"]["sources"],
                {"tatolab-scene": {"path": str((package.parent / "tatolab-scene").resolve())}},
            )

    def test_an_example_naming_workspace_sources_is_checked_in_a_copy_that_builds_this_checkouts_packages(
        self,
    ) -> None:
        with tempfile.TemporaryDirectory() as scratch:
            repository = Path(scratch) / "repository"
            example = repository / "examples/camera-display"
            pyproject_text = (
                '[project]\nname = "camera-display"\ndependencies = ["tatolab-camera"]\n\n'
                '[[tool.uv.index]]\nname = "tatolab"\nurl = "https://get.tatolab.com/simple/"\n\n'
                "[tool.tatolab.workspace-sources]\n"
                'tatolab-camera = { path = "../../packages/tatolab-camera", editable = false }\n'
            )
            write(example / "pyproject.toml", pyproject_text)
            write(example / "tatolab-project.json", "{}")
            write(example / "nodes/a.py")
            (repository / "packages/tatolab-camera").mkdir(parents=True)
            scratch_projects = Path(scratch) / "scratch"
            scratch_projects.mkdir()

            checked = the_directory_to_check(InTreeProject("examples/camera-display", example, True), scratch_projects)

            self.assertEqual(checked, scratch_projects / "examples/camera-display")
            self.assertTrue((checked / "nodes/a.py").is_file())
            pyproject = tomllib.loads((checked / "pyproject.toml").read_text(encoding="utf-8"))
            self.assertEqual(
                pyproject["tool"]["uv"]["sources"],
                {"tatolab-camera": {"path": str((repository / "packages/tatolab-camera").resolve()), "editable": False}},
            )
            self.assertEqual((example / "pyproject.toml").read_text(encoding="utf-8"), pyproject_text)

    def test_workspace_sources_join_the_sources_an_example_holds_and_its_core_nodes_link_is_not_copied(self) -> None:
        with tempfile.TemporaryDirectory() as scratch:
            repository = Path(scratch) / "repository"
            example = repository / "examples/camera-display"
            write(
                example / "pyproject.toml",
                THE_LINES_THE_RUNTIME_WRITES + "\n[tool.tatolab.workspace-sources]\n"
                'tatolab-camera = { path = "../../packages/tatolab-camera", editable = false }\n',
            )
            write(example / "tatolab-project.json", "{}")
            write(repository / "core/pyproject.toml")
            (example / "imports").mkdir()
            (example / "imports/core-nodes").symlink_to(repository / "core")
            scratch_projects = Path(scratch) / "scratch"
            scratch_projects.mkdir()

            checked = the_directory_to_check(InTreeProject("examples/camera-display", example, True), scratch_projects)

            sources = tomllib.loads((checked / "pyproject.toml").read_text(encoding="utf-8"))["tool"]["uv"]["sources"]
            self.assertEqual(sorted(sources), ["tatolab-camera", "tatolab-core-nodes"])
            self.assertFalse((checked / "imports/core-nodes").exists())

    def test_what_the_unit_carries_is_linked_into_a_fresh_an_opened_and_another_units_project(self) -> None:
        with tempfile.TemporaryDirectory() as scratch:
            unit, other_unit = Path(scratch) / "unit", Path(scratch) / "other-unit"
            for each, version in ((unit, "2"), (other_unit, "1")):
                write(each / f"lib/tatolab/imports/tatolab_sdk-{version}-py3-none-any.whl", version)
                write(each / "lib/tatolab/core-projects/tatolab-core-nodes/pyproject.toml")
            project = Path(scratch) / "project"
            write(project / "pyproject.toml", THE_LINES_THE_RUNTIME_WRITES)
            links = project / ".tatolab/first-party-imports"

            def assert_it_holds_the_units_links() -> None:
                self.assertFalse(links.is_symlink())
                self.assertEqual([link.name for link in links.iterdir()], ["tatolab_sdk-2-py3-none-any.whl"])
                self.assertEqual((links / "tatolab_sdk-2-py3-none-any.whl").read_text(), "2")
                self.assertEqual(list((project / ".tatolab/carried-wheels").iterdir()), [])
                self.assertEqual(
                    (project / "imports/core-nodes").resolve(),
                    (unit / "lib/tatolab/core-projects/tatolab-core-nodes").resolve(),
                )

            link_what_the_runtime_unit_carries(unit, project)
            assert_it_holds_the_units_links()
            link_what_the_runtime_unit_carries(other_unit, project)
            link_what_the_runtime_unit_carries(unit, project)
            assert_it_holds_the_units_links()
            shutil.rmtree(links)
            links.symlink_to(other_unit / "lib/tatolab/imports")
            link_what_the_runtime_unit_carries(unit, project)
            assert_it_holds_the_units_links()
            self.assertTrue((other_unit / "lib/tatolab/imports/tatolab_sdk-1-py3-none-any.whl").is_file())

    def test_a_project_naming_no_workspace_source_is_checked_where_it_is(self) -> None:
        with tempfile.TemporaryDirectory() as scratch:
            example = Path(scratch) / "examples/plain"
            write(example / "pyproject.toml", '[project]\nname = "plain"\n')
            write(example / "tatolab-project.json", "{}")

            self.assertEqual(the_directory_to_check(InTreeProject("examples/plain", example, True), Path(scratch)), example)


class SourcesOfThisCheckoutsPackagesTest(unittest.TestCase):
    def test_every_in_tree_project_names_a_source_for_each_package_of_the_checkout_it_depends_on(self) -> None:
        repository = Path(__file__).resolve().parents[2]
        packages_of_the_checkout = {
            tomllib.loads(pyproject.read_text(encoding="utf-8")).get("project", {}).get("name")
            for pyproject in repository.glob("packages/*/pyproject.toml")
        }
        self.assertIn("tatolab-scene", packages_of_the_checkout)
        without_a_source: list[str] = []
        for project in in_tree_projects(repository):
            pyproject_file = project.directory / "pyproject.toml"
            if not pyproject_file.is_file():
                continue
            pyproject = tomllib.loads(pyproject_file.read_text(encoding="utf-8"))
            uv_table = pyproject.get("tool", {}).get("uv", {})
            sourced = the_workspace_sources_of(project.directory).keys() | uv_table.get("sources", {}).keys()
            if ".tatolab/first-party-imports" in uv_table.get("find-links", []):
                sourced |= MODULES_THE_RUNTIME_UNIT_LINKS_INTO_A_PROJECT
            for requirement in pyproject.get("project", {}).get("dependencies", []):
                distribution = re.split(r"[^\w.-]", requirement, maxsplit=1)[0]
                if distribution in packages_of_the_checkout and distribution not in sourced:
                    without_a_source.append(f"{project.name}: {distribution}")
        self.assertEqual(
            without_a_source, [], "to fix: name each under [tool.tatolab.workspace-sources] in its pyproject.toml"
        )


class JudgeACheckAnswerTest(unittest.TestCase):
    def test_an_error_finding_fails_with_its_code_and_words(self) -> None:
        outcome = judge_a_check_answer(
            A_PROJECT,
            {
                "verdict": "failed",
                "checks": [python_node_declarations_run("failed")],
                "findings": [finding("value_input_has_no_default", "error")],
            },
        )
        self.assertEqual(outcome.failed_because, ["nodes/a.py:4: value_input_has_no_default: what was found"])

    def test_a_finding_in_a_tests_folder_is_left_out(self) -> None:
        outcome = judge_a_check_answer(
            A_PROJECT,
            {
                "verdict": "failed",
                "checks": [python_node_declarations_run("failed")],
                "findings": [
                    finding("module_does_not_import", "error", path="tests/test_nodes.py"),
                    finding("declaration_retired", "error", path="tests/live/sink.py", node_type="Sink"),
                    finding("declaration_retired", "error", path="python/tests_of_mine.py", node_type="Kept"),
                ],
            },
        )
        self.assertEqual(
            outcome.failed_because, ["python/tests_of_mine.py:4: declaration_retired: what was found"]
        )

    def test_a_python_node_declaration_check_that_did_not_finish_fails(self) -> None:
        for state in ["not_checked", "a_state_added_later"]:
            with self.subTest(state=state):
                outcome = judge_a_check_answer(
                    A_PROJECT,
                    {
                        "verdict": "not_fully_checked",
                        "checks": [
                            python_node_declarations_run(
                                state,
                                not_checked_because={
                                    "refusal_code": "check_ran_out_of_time",
                                    "runtime_words": "ran out of time",
                                },
                            )
                        ],
                        "findings": [],
                    },
                )
                self.assertEqual(
                    outcome.failed_because,
                    ["python_node_declarations: not checked: check_ran_out_of_time: ran out of time"],
                )

    def test_another_check_that_did_not_finish_passes(self) -> None:
        outcome = judge_a_check_answer(
            A_PROJECT,
            {
                "verdict": "not_fully_checked",
                "checks": [python_node_declarations_run("passed"), {"check": "views", "state": "not_checked"}],
                "findings": [],
            },
        )
        self.assertEqual(outcome.failed_because, [])

    def test_an_answer_with_no_python_node_declaration_check_fails(self) -> None:
        outcome = judge_a_check_answer(A_PROJECT, {"verdict": "passed", "checks": [], "findings": []})
        self.assertEqual(outcome.failed_because, ["python_node_declarations: the runtime did not run it"])


class ReportTest(unittest.TestCase):
    def test_the_report_names_a_retired_declaration_among_its_projects_failures(self) -> None:
        failed = ProjectCheckOutcome(A_PROJECT, failed_because=["nodes/a.py:4: declaration_retired: Hum"])
        report = the_report([failed], [])
        self.assertIn("examples/a: failed: nodes/a.py:4: declaration_retired: Hum\n", report)

    def test_a_failure_outranks_an_unfinished_run(self) -> None:
        passed = ProjectCheckOutcome(A_PROJECT)
        failed = ProjectCheckOutcome(A_PROJECT, failed_because=["x"])
        unfinished = ProjectCheckOutcome(A_PROJECT, not_fully_checked_because=["y"])
        self.assertEqual(the_exit_code_of([passed]), PASSED_EXIT_CODE)
        self.assertEqual(the_exit_code_of([passed, unfinished]), NOT_FULLY_CHECKED_EXIT_CODE)
        self.assertEqual(the_exit_code_of([unfinished, failed]), FAILED_EXIT_CODE)


class VenvSyncTest(unittest.TestCase):
    def test_the_sync_holds_tatolab_sdk_at_this_checkouts_version(self) -> None:
        with tempfile.TemporaryDirectory() as scratch:
            repository = Path(scratch)
            write(
                repository / "sdk" / "tatolab-sdk" / "pyproject.toml",
                '[project]\nname = "tatolab-sdk"\nversion = "1.2.3"\n',
            )
            version = this_checkouts_tatolab_sdk_version(repository)
        self.assertEqual(version, "1.2.3")
        command = the_venv_sync_command(Path("examples/a"), version)
        self.assertEqual(command[:2], ["uv", "sync"])
        self.assertIn("examples/a", command)
        self.assertEqual(command[command.index("--upgrade-package") + 1], "tatolab-sdk==1.2.3")


if __name__ == "__main__":
    unittest.main()
