# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Each node the module brings is filed in the node search under the category the catalog lists
the module in, so the Marketplace and Add node name the same place."""

from __future__ import annotations

import tomllib
from pathlib import Path

from tatolab.stream._node_type_source_reader import (
    read_node_types_and_graph_generators_from_module_sources,
)

MODULE_ROOT = Path(__file__).resolve().parents[1]


def _catalog_category() -> str:
    pyproject = tomllib.loads((MODULE_ROOT / "pyproject.toml").read_text())
    return pyproject["tool"]["tatolab"]["catalog"]["category"]


def _category_of_each_node_as_the_listing_reads_it() -> dict[str, "str | None"]:
    pyproject = tomllib.loads((MODULE_ROOT / "pyproject.toml").read_text())
    entry_points = pyproject["project"]["entry-points"]["tatolab.nodes"]
    module_names = sorted({entry_point.split(":", 1)[0] for entry_point in entry_points.values()})
    sources = []
    for module_name in module_names:
        path = MODULE_ROOT / "python" / Path(*module_name.split(".")).with_suffix(".py")
        sources.append((module_name, str(path), path.read_text()))
    read = read_node_types_and_graph_generators_from_module_sources(sources)
    categories = {node_type["type"]: node_type.get("category") for node_type in read["node_types"]}
    assert set(categories) == set(entry_points.values())
    return categories


def test_every_node_is_filed_under_the_modules_catalog_category() -> None:
    catalog_category = _catalog_category()

    for node_type, category in _category_of_each_node_as_the_listing_reads_it().items():
        assert category is not None, f"{node_type} declares no category"
        assert category.split("/", 1)[0] == catalog_category, (
            f"{node_type} is filed under {category!r}, outside the catalog's {catalog_category!r}"
        )
