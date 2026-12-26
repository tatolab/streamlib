# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only


from __future__ import annotations

import hashlib
import json
import shlex
import subprocess
import uuid
from collections.abc import Callable
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from platform_the_suite_runs_on import (
    RUNS_ON_WINDOWS,
    VENV_INTERPRETER_RELATIVE_TO_THE_VENV,
    link_directory,
    link_file,
)
from project_clock_of_a_suite_comp import project_clock_of
from runtime_unit_under_test import (
    PROJECT_ON_RUNTIME_SUITE_DIRECTORY,
    SUITE_VENV_INTERPRETER,
    SUITE_VENV_PREFIX,
)
from tatolab.sdk._exposed_name_cast import (
    ExposedNameCastsToNothingError,
    cast_exposed_name_to_url_safe,
)
from tatolab.sdk._comp_graph_builder import run_graph_generator

#: The file that makes a directory a project: its UUID and its name.
PROJECT_FILE_NAME = "tatolab-project.json"

#: Where a project written here keeps its graph documents.
GRAPH_DOCUMENTS_DIRECTORY_NAME = "comps"

#: What every graph document's file name ends with; the comp's name is what comes before it.
GRAPH_DOCUMENT_FILE_SUFFIX = ".comp.json"

#: The top-level key of a graph document holding its comp asset's UUID.
GRAPH_DOCUMENT_ASSET_KEY = "asset"

#: The comp a hand-written graph is named when it names none of its own.
HAND_WRITTEN_COMP_NAME_WHEN_THE_GRAPH_NAMES_NONE = "main"

#: The key a hand-written graph handed to this module names its comp under; it is taken out
#: before the graph is written, since a graph document holds no such key.
HAND_WRITTEN_GRAPH_COMP_NAME_KEY = "comp"

#: The name an open project's root runs under, a part of its id: the root graph document
#: `project.comp.json` no file holds.
OPEN_PROJECT_ROOT_NAME = "project"

#: How the suite runs every `@graph_generator` a project's `comp.py` defines, in definition
#: order, in the suite venv, printing one JSON list of `{"generator", "graph"}`.
PROJECT_PY_COMPILE_INVOCATION = (
    "-I",
    "-c",
    "import json, runpy, sys\n"
    "sys.path.insert(0, '.')\n"
    "from tatolab.sdk import run_graph_generator\n"
    "from tatolab.sdk._comp_graph_builder import is_graph_generator\n"
    "namespace = runpy.run_path('comps.py', run_name='comps')\n"
    "print(json.dumps([\n"
    "    {'generator': name, 'graph': run_graph_generator(value)}\n"
    "    for name, value in namespace.items()\n"
    "    if is_graph_generator(value) and value.__module__ == 'comps'\n"
    "]))\n",
)

#: Bounded: a compile imports a few modules and runs each `@graph_generator` once.
PROJECT_PY_COMPILE_TIMEOUT_SECONDS = 60.0

#: Longest a project id is: the exposed-name cast's bound.
PROJECT_ID_MAXIMUM_LENGTH = 63

#: How many hex digits of the project's SHA-256 a project id carries.
PROJECT_ID_HASH_HEX_DIGITS = 6

#: Modules a project function is never run from: a test module imports pytest, the
#: harness and whatever it skips on.
MODULE_NAME_PREFIXES_A_PROJECT_FUNCTION_IS_NOT_RUN_FROM = ("test_", "conftest")

#: What the runtime syncs a project's `.venv` from. A project written here runs in the suite
#: venv as it is, so it holds none of them: their path sources are relative to the suite
#: directory, and a sync from a project anywhere else would not resolve them.
SUITE_FILES_THE_SUITE_VENV_IS_SYNCED_FROM = frozenset(
    {"pyproject.toml", "uv.lock", ".python-version"}
)

#: The stress projects `cargo xtask stress-benchmark` stages a project of its own for.
STRESS_PROJECTS_DIRECTORY_NAME = "stress-projects"

#: The suite directory's entries a project written here links none of: its own venv and what
#: it is synced from, what Python and pytest write beside the modules, what makes the project
#: a project, and the stress projects' comp documents, which are no comps of a project written here.
SUITE_DIRECTORY_ENTRIES_A_WRITTEN_PROJECT_LINKS_NONE_OF = frozenset(
    {
        ".venv",
        "__pycache__",
        ".pytest_cache",
        PROJECT_FILE_NAME,
        GRAPH_DOCUMENTS_DIRECTORY_NAME,
        STRESS_PROJECTS_DIRECTORY_NAME,
    }
) | SUITE_FILES_THE_SUITE_VENV_IS_SYNCED_FROM


@dataclass(frozen=True)
class TatolabRunOfAProject:
    """`tatolab open --dir <dir_as_typed>` from `working_directory`: a load of every project
    of the project `--dir` names, the working directory itself unless `dir_as_typed` is given."""

    working_directory: Path
    dir_as_typed: "str | None" = None

    @property
    def dir_argument(self) -> str:
        """The `--dir` `tatolab open` and `dev` are given."""
        return self.dir_as_typed if self.dir_as_typed is not None else str(self.working_directory)


#: A `@graph_generator` function of a suite module, a hand-written graph (a dict, or its
#: text verbatim), or a project's own `tatolab open`.
CompOrGraph = Any


class CompFunctionNotRunnableFromTheSuiteProject(ValueError):
    """A `@graph_generator` function whose node classes a one-comp project could not import."""


def write_the_project_file_unless_there(
    project_directory: Path,
    project_name: "str | None" = None,
    clock: "dict[str, Any] | None" = None,
) -> "dict[str, Any]":
    """The project file of `project_directory`, written with a fresh project UUID,
    `project_name` (default: the directory's name) and `clock`, the one every comp of the
    project runs on (default: none, the machine's clock), when it holds none."""
    project_file_path = project_directory / PROJECT_FILE_NAME
    if project_file_path.is_file():
        return json.loads(project_file_path.read_text(encoding="utf-8"))
    project_file: "dict[str, Any]" = {
        "project": str(uuid.uuid4()),
        "name": project_name if project_name is not None else project_directory.name,
        "dependencies": [],
    }
    if clock is not None:
        project_file["clock"] = clock
    project_directory.mkdir(parents=True, exist_ok=True)
    project_file_path.write_text(json.dumps(project_file), encoding="utf-8")
    return project_file


def graph_document_path_of(project_directory: Path, comp_name: str) -> Path:
    """Where the graph document of the comp `comp_name` sits in a project written here."""
    return (
        project_directory
        / GRAPH_DOCUMENTS_DIRECTORY_NAME
        / f"{comp_name}{GRAPH_DOCUMENT_FILE_SUFFIX}"
    )


def comp_asset_held_at(graph_document_path: Path) -> "str | None":
    """The comp asset UUID the graph document at `graph_document_path` holds, if it reads."""
    try:
        document = json.loads(graph_document_path.read_text(encoding="utf-8"))
    except (OSError, ValueError, RecursionError):
        return None
    asset = document.get(GRAPH_DOCUMENT_ASSET_KEY) if isinstance(document, dict) else None
    return asset if isinstance(asset, str) else None


def graph_nodes_holding_a_uuid_each(graph: "dict[str, Any]", asset: str) -> "dict[str, Any]":
    """`graph` with a UUID given to each node holding no `id` at every level, as the runtime
    gives one: the same UUID for a node of one path of names in every write of one project
    asset."""
    return nodes_holding_a_uuid_each(graph, uuid.UUID(asset), "")


def nodes_holding_a_uuid_each(
    level: "dict[str, Any]", asset_namespace: uuid.UUID, path_of_names: str
) -> "dict[str, Any]":
    """`level` — a graph or a fragment — with a UUID given to each node holding none, inside
    each fragment it holds too."""
    nodes = level.get("nodes")
    if not isinstance(nodes, list):
        return level
    nodes_with_a_uuid: "list[Any]" = []
    for node in nodes:
        if not isinstance(node, dict):
            nodes_with_a_uuid.append(node)
            continue
        node_path = f"{path_of_names}{node.get('name', '')}"
        node_with_a_uuid: "dict[str, Any]" = (
            node if "id" in node else {"id": str(uuid.uuid5(asset_namespace, node_path)), **node}
        )
        fragment = node_with_a_uuid.get("fragment")
        if isinstance(fragment, dict):
            node_with_a_uuid = {
                **node_with_a_uuid,
                "fragment": nodes_holding_a_uuid_each(
                    fragment, asset_namespace, f"{node_path}/"
                ),
            }
        nodes_with_a_uuid.append(node_with_a_uuid)
    return {**level, "nodes": nodes_with_a_uuid}


def refuse_a_constant_json_does_not_carry(constant: str) -> Any:
    """Refuse `NaN`, `Infinity` and `-Infinity`, which Python's JSON reads and JSON does not."""
    raise ValueError(f"{constant} is not JSON")


def graph_document_text_holding_an_asset(graph: "dict[str, Any] | str", asset: str) -> str:
    """`graph` as a graph document's text holding `asset`: a dict, or text that parses as a JSON
    object holding no `asset`, as JSON with a UUID for each node; text that is a JSON object
    but for a constant JSON does not carry, verbatim but for the `asset` key opened into it;
    any other text verbatim, so the runtime reads it as it was handed."""
    if isinstance(graph, str):
        try:
            parsed = json.loads(graph, parse_constant=refuse_a_constant_json_does_not_carry)
        except (ValueError, RecursionError):
            return graph_text_with_the_asset_opened_into_it(graph, asset)
        if not isinstance(parsed, dict) or GRAPH_DOCUMENT_ASSET_KEY in parsed:
            return graph
        graph = parsed
    return json.dumps(
        {GRAPH_DOCUMENT_ASSET_KEY: asset, **graph_nodes_holding_a_uuid_each(graph, asset)},
        allow_nan=False,
    )


def graph_text_with_the_asset_opened_into_it(graph_text: str, asset: str) -> str:
    """`graph_text` with the `asset` key opened into it when Python's JSON reads it as an
    object holding none, else verbatim."""
    try:
        parsed = json.loads(graph_text)
    except (ValueError, RecursionError):
        return graph_text
    if not isinstance(parsed, dict) or GRAPH_DOCUMENT_ASSET_KEY in parsed:
        return graph_text
    opened = graph_text.lstrip()[1:]
    separator = "" if opened.lstrip().startswith("}") else ", "
    return "{" + json.dumps(GRAPH_DOCUMENT_ASSET_KEY) + ": " + json.dumps(asset) + separator + opened


def write_a_graph_document(
    project_directory: Path, comp_name: str, graph: "dict[str, Any] | str"
) -> Path:
    """Write `graph` as the graph document of the comp `comp_name`, holding the comp
    asset UUID an earlier document of that comp held, else a fresh one; return its path."""
    graph_document_path = graph_document_path_of(project_directory, comp_name)
    asset = comp_asset_held_at(graph_document_path) or str(uuid.uuid4())
    if isinstance(graph, dict):
        graph = {
            key: value for key, value in graph.items() if key != HAND_WRITTEN_GRAPH_COMP_NAME_KEY
        }
    graph_document_path.parent.mkdir(parents=True, exist_ok=True)
    graph_document_path.write_text(
        graph_document_text_holding_an_asset(graph, asset), encoding="utf-8"
    )
    return graph_document_path


def link_every_suite_directory_entry_into(project_directory: Path) -> None:
    for suite_entry in sorted(PROJECT_ON_RUNTIME_SUITE_DIRECTORY.iterdir()):
        if suite_entry.name not in SUITE_DIRECTORY_ENTRIES_A_WRITTEN_PROJECT_LINKS_NONE_OF:
            link = link_directory if suite_entry.is_dir() else link_file
            link(project_directory / suite_entry.name, suite_entry)


def write_a_one_comp_project_of_a_suite_comp_function(
    project_directory: Path, project_function: "Callable[..., Any]"
) -> TatolabRunOfAProject:
    """Write a project at `project_directory` holding one graph document,
    `comps/<function>.comp.json`, the graph `project_function` compiles to in this
    process; return the `tatolab open` of it.

    Refused by name for a function whose node classes the project could not import:
    one defined inside another function, in a test module, or in `__main__`.
    Move it to one of the suite's `*_projects.py` modules.
    """
    module_name = project_function.__module__
    qualified_name = project_function.__qualname__
    target = f"{module_name}:{qualified_name}"
    if "<locals>" in qualified_name or "." in qualified_name:
        raise CompFunctionNotRunnableFromTheSuiteProject(
            f"the project function {target} is not a module-level function, so a project "
            f"cannot import what it wires; define it at module level in one of the suite's "
            f"`*_projects.py` modules, taking what varies from its config"
        )
    if module_name == "__main__" or module_name.startswith(
        MODULE_NAME_PREFIXES_A_PROJECT_FUNCTION_IS_NOT_RUN_FROM
    ):
        raise CompFunctionNotRunnableFromTheSuiteProject(
            f"the project function {target} lives in `{module_name}`, which every node "
            f"interpreter of the project would have to import — pytest, the harness and every "
            f"skip with it; move it to one of the suite's `*_projects.py` modules"
        )
    module_file = PROJECT_ON_RUNTIME_SUITE_DIRECTORY / f"{module_name.replace('.', '/')}.py"
    if not module_file.is_file():
        raise CompFunctionNotRunnableFromTheSuiteProject(
            f"the project function {target} lives in `{module_name}`, which is not a module "
            f"of the suite directory {PROJECT_ON_RUNTIME_SUITE_DIRECTORY}, whose modules a "
            f"one-comp project links"
        )
    project_directory.mkdir(parents=True)
    link_directory(project_directory / ".venv", SUITE_VENV_PREFIX)
    link_every_suite_directory_entry_into(project_directory)
    write_the_project_file_unless_there(
        project_directory, qualified_name, project_clock_of(project_function)
    )
    write_a_graph_document(
        project_directory, qualified_name, run_graph_generator(project_function)
    )
    return TatolabRunOfAProject(working_directory=project_directory)


def hand_written_comp_name_of(graph: "dict[str, Any] | str") -> str:
    """The comp a hand-written graph is the document of: its `comp` key, so two
    hand-written graphs of one project are two comps."""
    graph_document: Any = graph
    if isinstance(graph, str):
        try:
            graph_document = json.loads(graph)
        except (ValueError, RecursionError):
            graph_document = None
    comp_named = (
        graph_document.get(HAND_WRITTEN_GRAPH_COMP_NAME_KEY)
        if isinstance(graph_document, dict)
        else None
    )
    return (
        comp_named
        if isinstance(comp_named, str) and comp_named
        else HAND_WRITTEN_COMP_NAME_WHEN_THE_GRAPH_NAMES_NONE
    )


def project_id_named(project_name: str, comp_name: str, project: str, comp_asset: str) -> str:
    """The project id the runtime records a project under at its first load,
    `<project>-<comp>-<hash>`, written out from the plan's rule as the suite's own oracle:
    the project's name and the comp's, each cast, a part casting to nothing left out, both
    cut to fit 63 characters, and six hex digits of SHA-256 over `<project>\\n<comp asset>`."""
    location_hash = hashlib.sha256(f"{project}\n{comp_asset}".encode()).hexdigest()[
        :PROJECT_ID_HASH_HEX_DIGITS
    ]
    cast_parts: "list[str]" = []
    for part in (project_name, comp_name):
        try:
            cast_parts.append(cast_exposed_name_to_url_safe(part))
        except ExposedNameCastsToNothingError:
            continue
    characters_left = PROJECT_ID_MAXIMUM_LENGTH - PROJECT_ID_HASH_HEX_DIGITS - len(cast_parts)
    if sum(map(len, cast_parts)) > characters_left:
        if len(cast_parts) == 1:
            shares = [characters_left]
        else:
            first_even_share = characters_left // 2
            second_even_share = characters_left - first_even_share
            first_length, second_length = map(len, cast_parts)
            if first_length <= first_even_share:
                shares = [first_length, characters_left - first_length]
            elif second_length <= second_even_share:
                shares = [characters_left - second_length, second_length]
            else:
                shares = [first_even_share, second_even_share]
        cast_parts = [
            cut_part
            for cut_part in (part[:share].rstrip("-") for part, share in zip(cast_parts, shares))
            if cut_part
        ]
    return "-".join([*cast_parts, location_hash])


def project_id_of_the_project_in(project_directory: Path, comp_name: str = "") -> str:
    """The id the project at `project_directory` is first recorded under when it opens, from
    its project file: every comp of it, `comp_name` among them, runs in that open project."""
    del comp_name
    project_file = json.loads((project_directory / PROJECT_FILE_NAME).read_text(encoding="utf-8"))
    return project_id_named(
        project_file["name"], OPEN_PROJECT_ROOT_NAME, project_file["project"], project_file["project"]
    )


def project_id_of_a_one_comp_project(
    project_directory: Path, project_function: "Callable[..., Any]"
) -> str:
    """The project id the one-comp project of `project_function` at `project_directory` loads
    under."""
    return project_id_of_the_project_in(project_directory, project_function.__qualname__)


@dataclass(frozen=True)
class HandWrittenGraphProject:
    """A project holding a graph written by hand as its graph document."""

    project_directory: Path
    #: The graph document the graph was written as.
    graph_document_path: Path
    venv_interpreter: Path
    #: What the project's interpreter execs for every invocation.
    node_interpreter: Path
    #: The comp the graph document holds.
    comp_name: str

    @property
    def tatolab_run(self) -> TatolabRunOfAProject:
        """`tatolab open` from the project, loading its graph documents."""
        return TatolabRunOfAProject(working_directory=self.project_directory)

    @property
    def project_id(self) -> str:
        """The comp id the graph's comp is first recorded under."""
        return project_id_of_the_project_in(self.project_directory, self.comp_name)


def write_a_hand_written_graph_project(
    project_directory: Path,
    graph: "dict[str, Any] | str",
    *,
    reported_project_directory: "Path | None" = None,
    node_interpreter: "Path | None" = None,
) -> HandWrittenGraphProject:
    node_interpreter = node_interpreter or SUITE_VENV_INTERPRETER
    if reported_project_directory is None:
        project_directory.mkdir(parents=True)
        link_every_suite_directory_entry_into(project_directory)
    else:
        project_directory = reported_project_directory
        project_directory.mkdir(parents=True, exist_ok=True)
    venv_interpreter = project_directory / ".venv" / VENV_INTERPRETER_RELATIVE_TO_THE_VENV
    if not venv_interpreter.exists() and RUNS_ON_WINDOWS:
        assert node_interpreter == SUITE_VENV_INTERPRETER, (
            "a script cannot stand in for `python.exe`, so a project runs in the suite venv alone"
        )
        link_directory(project_directory / ".venv", SUITE_VENV_PREFIX)
    elif not venv_interpreter.exists():
        venv_interpreter.parent.mkdir(parents=True)
        # The runtime takes a `.venv` holding none for one half removed.
        (project_directory / ".venv" / "pyvenv.cfg").touch()
        venv_interpreter.write_text(
            f'#!/bin/sh\nexec {shlex.quote(str(node_interpreter))} "$@"\n', encoding="utf-8"
        )
        venv_interpreter.chmod(0o755)
    write_the_project_file_unless_there(project_directory)
    comp_name = hand_written_comp_name_of(graph)
    graph_document_path = write_a_graph_document(project_directory, comp_name, graph)
    return HandWrittenGraphProject(
        project_directory=project_directory,
        graph_document_path=graph_document_path,
        venv_interpreter=venv_interpreter,
        node_interpreter=node_interpreter,
        comp_name=comp_name,
    )


def write_the_graph_documents_the_comp_py_compiles_to(project_directory: Path) -> "list[str]":
    """Compile every `@graph_generator` of the `comps.py` at `project_directory` in the suite venv and
    write each graph as `comps/<function>.comp.json` beside the project file, keeping the
    comp asset of a document already there and removing each document no `@graph_generator` gives
    now; return the comp names. A `comps.py` that does not import, defines no `@graph_generator` or
    holds one that raises fails the test with why."""
    finished = subprocess.run(
        [str(SUITE_VENV_INTERPRETER), *PROJECT_PY_COMPILE_INVOCATION],
        cwd=project_directory,
        capture_output=True,
        encoding="utf-8",
        timeout=PROJECT_PY_COMPILE_TIMEOUT_SECONDS,
        check=False,
    )
    assert finished.returncode == 0, finished.stdout + finished.stderr
    compiled_projects = json.loads(finished.stdout.splitlines()[-1])
    assert compiled_projects, f"comps.py defines no @graph_generator: {finished.stderr}"
    write_the_project_file_unless_there(project_directory)
    comp_names: "list[str]" = []
    for compiled_project in compiled_projects:
        comp_name = compiled_project["generator"]
        write_a_graph_document(project_directory, comp_name, compiled_project["graph"])
        comp_names.append(comp_name)
    graph_documents_directory = project_directory / GRAPH_DOCUMENTS_DIRECTORY_NAME
    for graph_document_path in graph_documents_directory.glob(f"*{GRAPH_DOCUMENT_FILE_SUFFIX}"):
        if graph_document_path.name.removesuffix(GRAPH_DOCUMENT_FILE_SUFFIX) not in comp_names:
            graph_document_path.unlink()
    return comp_names


def project_id_of_a_hand_written_graph(graph: "dict[str, Any] | str", *, project_directory: Path) -> str:
    """The comp id the hand-written `graph` written into the project at `project_directory`
    is first recorded under."""
    return project_id_of_the_project_in(project_directory, hand_written_comp_name_of(graph))
