# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only
"""Temporary: the stress projects' pictures on an unpaced stepped clock, hashed to files."""
import json, os, re, shutil
from pathlib import Path

import pytest
from project_clock_of_a_suite_comp import stepped_project_clock
from project_runs_on_tatolabd import link_every_suite_directory_entry_into, write_a_hand_written_graph_project, write_the_project_file_unless_there
from runtime_process_under_test import NOT_A_MARKER_LINE, NOT_YET_SEEN, MarkerLineParser

THE_PROJECT_FAILED = re.compile(r"the project `[^`]+` failed")
pytestmark = pytest.mark.requires_gpu
HERE = Path(__file__).resolve().parent
OUT = Path.home() / "worktrees/scratch/tat-1095/pictures-out"


@pytest.mark.parametrize("scene_name", ["cubes-moving", "camera-orbiting"])
def test_pictures(start_tatolabd_running_project, tmp_path, scene_name):
    graph = json.loads((HERE / f"stress-projects/virtual-set-50-materials-{scene_name}.comp.json").read_text())
    render = next(n for n in graph["nodes"] if n["type"].endswith(":SceneRender"))
    render["input_values"]["anti_aliasing"] = False  # its jitter and history make every picture new, so none could be matched
    if scene_name == "cubes-moving":
        offset = next(n for n in graph["nodes"] if n["name"] == "cubes_offset")
        lfo = next(n for n in graph["nodes"] if n["name"] == "cubes_swing")
        graph["nodes"].remove(lfo)
        graph["links"] = [each for each in graph["links"] if each["source"]["node"] != lfo["id"]]
        offset["type"], offset["input_values"], offset["name"] = "stepped_stress_probes:PoseHeldForSteps", {}, "pose"
    hasher = "0f0f0f0f-1111-4222-8333-444455556666"
    graph["nodes"].append({
        "id": hasher, "name": "hasher", "type": "stepped_stress_probes:HashesEachPictureOnceWarm",
        "input_values": {"pictures_hashed": 482, "keep_every": 1 if scene_name == "cubes-moving" else 40}})
    graph["links"].append({"source": {"node": render["id"], "port": "render"}, "target": {"node": hasher, "port": "picture"}})
    directory = tmp_path / "project"
    directory.mkdir()
    write_the_project_file_unless_there(directory, "stress pictures", stepped_project_clock(step_ns=16_000_000))
    link_every_suite_directory_entry_into(directory)
    shutil.copytree(HERE.parents[1] / "examples/virtual-set/scenes", directory / "scenes")
    project = write_a_hand_written_graph_project(directory, graph, reported_project_directory=directory)
    tatolabd = start_tatolabd_running_project(project.tatolab_run)
    marker = MarkerLineParser("PROBE_RESULT")

    def observe(line):
        assert not THE_PROJECT_FAILED.search(line), line
        payload = marker.payload_of(line)
        return NOT_YET_SEEN if payload is NOT_A_MARKER_LINE else payload

    reported = tatolabd._await_stderr_line_satisfying(observe, "PROBE_RESULT or the project failing", 600.0)
    tatolabd.interrupt()
    tatolabd.await_clean_exit()
    assert "failure" not in reported, reported["failure"]
    assert "RTX 3090" in tatolabd.stderr_text
    named = OUT / f"{scene_name}-{os.environ['PICTURES_LABEL']}"
    shutil.rmtree(named, ignore_errors=True)
    (OUT / str(reported["pid"])).rename(named)
