# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`comps/finished_scene.comp.json`, the module's ready-made Scene Render with its effects wired:
each link joins two ports of one type, each effect starts off leaving the picture alone but the
bloom, and Scene Render's own bloom is off, so the light glows once."""

from __future__ import annotations

import importlib
import json
import sys
from pathlib import Path
from typing import Any

import pytest

PACKAGE = Path(__file__).resolve().parent.parent
COMP = PACKAGE / "comps" / "finished_scene.comp.json"
CORE_NODES_PROJECT = PACKAGE.parent / "tatolab-core-nodes"
CORE_NODES_IMPORT = "imports/core-nodes/"


@pytest.fixture(scope="module")
def comp() -> "dict[str, Any]":
    return json.loads(COMP.read_text())


@pytest.fixture(scope="module")
def ports(comp: "dict[str, Any]") -> "dict[tuple[str, str, str], Any]":
    """What each port of each node carries, by the node's name, `in` or `out`, and the port."""
    if str(CORE_NODES_PROJECT) not in sys.path:
        sys.path.insert(0, str(CORE_NODES_PROJECT))
    carried: "dict[tuple[str, str, str], Any]" = {}
    for node in comp["nodes"]:
        name, node_type = node["name"], node["type"]
        if node_type in ("tatolab.sdk:GraphInput", "tatolab.sdk:GraphOutput"):
            side = "out" if node_type.endswith("Input") else "in"
            carried[name, side, "value"] = node["input_values"]["pin_type"]["type"]
            continue
        module, declared_as = node_type.removeprefix(CORE_NODES_IMPORT).split(":")
        declared = getattr(importlib.import_module(module), declared_as)
        for side, declared_ports in (
            ("in", declared.__tatolab_node_input_ports__),
            ("out", declared.__tatolab_node_output_ports__),
        ):
            for port in declared_ports:
                # A shader node's picture ports state a schema, and every other node's a pin type.
                stated = port.get("pin_declaration", {}).get("pin_type", {}).get("pin_type", {})
                carried[name, side, port["name"]] = stated.get("type", "texture")
    return carried


def test_the_document_is_written_as_the_runtime_writes_it(comp: "dict[str, Any]"):
    assert COMP.read_text() == json.dumps(comp, indent=2, sort_keys=True) + "\n"


def test_no_input_holds_a_value_since_the_runtime_takes_one_only_on_a_project_s_top_level(comp: "dict[str, Any]"):
    for node in comp["nodes"]:
        if node["type"] == "tatolab.sdk:GraphInput":
            assert set(node["input_values"]) == {"port", "pin_type"}, node["name"]


def test_each_link_joins_two_ports_that_carry_the_same(comp: "dict[str, Any]", ports: "dict[tuple[str, str, str], Any]"):
    name_of = {node["id"]: node["name"] for node in comp["nodes"]}
    fed: "set[tuple[str, str]]" = set()
    for link in comp["links"]:
        source, target = link["source"], link["target"]
        sent = ports[name_of[source["node"]], "out", source["port"]]
        fed_port = (name_of[target["node"]], target["port"])
        if fed_port[1].startswith("cards.0."):
            assert sent == ("string" if fed_port[1] == "cards.0.prim" else "texture")
        else:
            assert ports[fed_port[0], "in", fed_port[1]] == sent, fed_port
        assert fed_port not in fed
        fed.add(fed_port)


def test_the_picture_goes_through_each_effect_once_and_only_the_bloom_node_glows(comp: "dict[str, Any]"):
    node_of = {node["id"]: node for node in comp["nodes"]}
    into = {(node_of[link["target"]["node"]]["name"], link["target"]["port"]): link["source"] for link in comp["links"]}
    passed = []
    at, port = "picture", "value"
    while (at, port) in into:
        source = into[at, port]
        at = node_of[source["node"]]["name"]
        passed.append(at)
        port = {"film_finish": "image", "color_grade": "video", "output_transform": "picture", "bloom": "picture"}.get(at, "")
    assert passed == ["film_finish", "color_grade", "output_transform", "bloom", "scene_render"]
    by_name = {node["name"]: node for node in comp["nodes"]}
    assert by_name["scene_render"]["input_values"]["bloom"] is False
    assert by_name["bloom"]["input_values"] == {"threshold": 3.0}, "only the light sources glow, as in Scene Render's own"
    assert all(by_name[effect]["input_values"] == {} for effect in passed[:-1] if effect != "bloom"), "the other effects start at their own defaults"
    assert node_of[into["bloom", "mask"]["node"]]["name"] == "scene_render"
    assert into["bloom", "mask"]["port"] == "video_mask", "a camera card's video does not glow, as in Scene Render's own"
