# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The node file templates `create_node_file` writes, held to the current `tatolab.sdk` idiom.

The runtime renders one by dropping the license header and renaming its node after the file; the
render's own refusals are the runtime's, and tested there.
"""

import importlib.util
import sys
from pathlib import Path
from typing import Any

import pytest

from tatolab.sdk._project_node_declaration_check_entry import (
    check_the_node_declarations_of_a_project,
)
from tatolab.sdk._project_node_type_listing_entry import (
    list_the_node_types_and_graph_generators_of_a_project,
)
from tatolab.sdk.description_lint import lint_the_descriptions_of_a_node_type

NODE_FILE_TEMPLATE_DIRECTORY = Path(__file__).resolve().parents[1] / "node_file_template"
TEMPLATE_LICENSE_HEADER = "# Copyright (c) 2025 Tatolab LLC\n# SPDX-License-Identifier: GPL-3.0-only\n\n"
#: Each template's file, by the name its node has there.
TEMPLATE_BY_ITS_NODE = {"NewNode": "new_node.py", "NewPictureEffect": "new_picture_effect.py"}
#: The kind, inputs and outputs of each template's node.
KIND_AND_PORTS_BY_ITS_NODE = {
    "NewNode": ("process", ["picture_in", "every_nth"], ["picture_out"]),
    "NewPictureEffect": ("shader", ["image", "amount"], ["result"]),
}
every_template = pytest.mark.parametrize("template_node", list(TEMPLATE_BY_ITS_NODE))


def a_project_holding_the_template_rendered_at_nodes_edge_glow(project_directory: Path, template_node: str) -> Path:
    template = (NODE_FILE_TEMPLATE_DIRECTORY / TEMPLATE_BY_ITS_NODE[template_node]).read_text(encoding="utf-8")
    assert template.startswith(TEMPLATE_LICENSE_HEADER)
    rendered = template.removeprefix(TEMPLATE_LICENSE_HEADER).replace(template_node, "EdgeGlow")
    node_file = project_directory / "nodes" / "edge_glow.py"
    node_file.parent.mkdir(parents=True)
    node_file.write_text(rendered, encoding="utf-8")
    return node_file


@every_template
def test_the_rendered_template_is_listed_as_a_node_type_of_the_project(tmp_path: Path, template_node: str) -> None:
    a_project_holding_the_template_rendered_at_nodes_edge_glow(tmp_path, template_node)

    listing = list_the_node_types_and_graph_generators_of_a_project(
        tmp_path, [], installed_distribution_search_path=[]
    )

    (project_source,) = [source for source in listing["sources"] if source["source"] == "project"]
    assert project_source["unreadable_modules"] == []
    (node_type,) = project_source["node_types"]
    kind, inputs, outputs = KIND_AND_PORTS_BY_ITS_NODE[template_node]
    assert node_type["type"] == "nodes.edge_glow:EdgeGlow"
    assert node_type["kind"] == kind
    assert node_type["description"]
    assert [port["name"] for port in node_type["inputs"]] == inputs
    assert [port["name"] for port in node_type["outputs"]] == outputs


@every_template
def test_the_rendered_template_imports_as_a_declared_node_with_every_description(
    tmp_path: Path, template_node: str
) -> None:
    node_file = a_project_holding_the_template_rendered_at_nodes_edge_glow(tmp_path, template_node)
    module_spec = importlib.util.spec_from_file_location("nodes.edge_glow", node_file)
    assert module_spec is not None and module_spec.loader is not None
    module = importlib.util.module_from_spec(module_spec)
    module_spec.loader.exec_module(module)

    assert lint_the_descriptions_of_a_node_type(module.EdgeGlow) == []


@every_template
def test_the_rendered_template_passes_the_declaration_check_with_no_finding(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, template_node: str
) -> None:
    """The check imports the module with the project first on `sys.path`, as the runtime starts it."""
    a_project_holding_the_template_rendered_at_nodes_edge_glow(tmp_path, template_node)
    monkeypatch.syspath_prepend(str(tmp_path))
    for module in ("nodes", "nodes.edge_glow"):
        monkeypatch.delitem(sys.modules, module, raising=False)
    lines: list[dict[str, Any]] = []

    check_the_node_declarations_of_a_project(tmp_path, ["nodes/edge_glow.py"], lines.append)

    (modules_line, module_line) = lines
    assert modules_line["modules"] == [{"module": "nodes.edge_glow", "path": "nodes/edge_glow.py"}]
    assert module_line["findings"] == []
