# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A compiled model answers in PyTorch from its first call, changes over once its compiled form
is built and agrees, and stays on PyTorch, saying why, when it doesn't."""

from __future__ import annotations

import os
import subprocess
import sys
import time
from collections.abc import Callable
from pathlib import Path
from types import SimpleNamespace
from typing import Any

import compiler_under_test
import pytest
import torch
from blocks_kept import BlocksKept
from tatolab.sdk import CompiledModel, _compiled_model, compiled_model

#: A cold interpreter that imports torch, on a loaded machine.
BUILT_TIMEOUT_SECONDS = 120.0

#: Told apart from PyTorch's answer, yet within the tolerance for answers near 1.
A_LITTLE_OFF = 0.001


class TimesItsWeight(torch.nn.Module):
    def __init__(self, weight: float) -> None:
        super().__init__()
        self.weight = torch.nn.Parameter(torch.tensor([weight]))
        self.factor = 1.0

    def forward(self, value: torch.Tensor) -> torch.Tensor:
        return value * self.weight * self.factor


class TimesItsConfiguredFactor(TimesItsWeight):
    def __init__(self, factor: float) -> None:
        super().__init__(1.0)
        self.configuration = SimpleNamespace(factor=factor)

    def forward(self, value: torch.Tensor) -> torch.Tensor:
        return super().forward(value) * self.configuration.factor


class AnswersATupleOfOne(TimesItsWeight):
    def forward(self, value: torch.Tensor) -> tuple[torch.Tensor]:  # type: ignore[override]
        return (super().forward(value),)


class AddsTwoTimesItsWeight(TimesItsWeight):
    def forward(self, value: torch.Tensor, other: torch.Tensor) -> torch.Tensor:  # type: ignore[override]
        return super().forward(value) + super().forward(other)


class ReportsKept:
    """A node's context, as far as a build is reported through it."""

    def __init__(self) -> None:
        self.reports: list[tuple[Any, ...]] = []

    def report_background_work(self, name: str, *, share_done: float | None = None) -> None:
        self.reports.append(("under way", name, share_done))

    def report_background_work_done(self, name: str) -> None:
        self.reports.append(("done", name))

    def report_background_work_failed(self, name: str, reason: str) -> None:
        self.reports.append(("failed", name, reason))


class Machine:
    """The builds and the kept models of one test."""

    def __init__(self, directory: Path, monkeypatch: pytest.MonkeyPatch) -> None:
        self.kept = directory / "compiled-models"
        self._builds = directory / "builds"
        self._monkeypatch = monkeypatch
        self.models: list[CompiledModel] = []
        self.context = ReportsKept()
        monkeypatch.setenv(compiler_under_test.BUILDS_FILE_VARIABLE, str(self._builds))
        monkeypatch.setitem(
            _compiled_model._COMPILER_BY_DEVICE_TYPE, "cpu", compiler_under_test.__name__
        )
        self.each_build(A_LITTLE_OFF)

    def each_build(self, how: float | str) -> None:
        self._monkeypatch.setenv(compiler_under_test.BUILD_VARIABLE, str(how))

    @property
    def build_process_ids(self) -> list[int]:
        return (
            [int(line) for line in self._builds.read_text().split()]
            if self._builds.exists()
            else []
        )

    def compiled(
        self, model: torch.nn.Module, made_by: Callable[[], torch.nn.Module] | None = None
    ) -> CompiledModel:
        made = CompiledModel(
            self.context,
            model,
            (torch.ones(3),),
            name="Times its weight",
            made_by=made_by,
            tolerance=0.02,
            cache_directory=self.kept,
        )
        self.models.append(made)
        return made


@pytest.fixture(autouse=True)
def no_runtime_to_log_to(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(_compiled_model.log, "info", lambda message, **attributes: None)


@pytest.fixture
def machine(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    machine = Machine(tmp_path, monkeypatch)
    yield machine
    for model in machine.models:
        model.close()


def called_until(model: CompiledModel, settled: Callable[[], bool]) -> None:
    deadline = time.monotonic() + BUILT_TIMEOUT_SECONDS
    while not settled():
        assert time.monotonic() < deadline, model.stays_on_pytorch_because
        model(torch.ones(3))
        time.sleep(0.01)


def is_running(process_id: int) -> bool:
    """Whether the process runs; one that ended and that nobody has waited for yet does not."""
    state = subprocess.run(
        ["ps", "-o", "stat=", "-p", str(process_id)], capture_output=True, text=True
    ).stdout.strip()
    return state != "" and not state.startswith("Z")


def test_it_answers_in_pytorch_at_once_then_compiled_and_builds_once(machine: Machine) -> None:
    model = machine.compiled(TimesItsWeight(1.0).eval())
    assert not model.runs_compiled
    assert torch.equal(model(torch.ones(3)), torch.ones(3))

    called_until(model, lambda: model.runs_compiled)
    assert torch.allclose(model(torch.ones(3)), torch.full((3,), 1.0 + A_LITTLE_OFF))
    # Another shape than it was built for is PyTorch's to answer.
    assert torch.equal(model(torch.ones(5)), torch.ones(5))
    assert machine.context.reports[0] == ("under way", "Compiling Times its weight", None)
    assert ("under way", "Compiling Times its weight", 0.5) in machine.context.reports
    assert machine.context.reports[-1] == ("done", "Compiling Times its weight")

    again = machine.compiled(TimesItsWeight(1.0).eval())
    called_until(again, lambda: again.runs_compiled)
    assert len(machine.build_process_ids) == 1, "the kept form was built again"

    other_weights = machine.compiled(TimesItsWeight(2.0).eval())
    called_until(other_weights, lambda: other_weights.runs_compiled)
    assert len(machine.build_process_ids) == 2, "other weights ran another model's build"
    assert [path.name for path in machine.kept.iterdir() if path.is_dir()] == []


def test_one_example_given_for_two_inputs_reaches_the_build_as_two(machine: Machine) -> None:
    example = torch.ones(3)
    model = CompiledModel(
        machine.context,
        AddsTwoTimesItsWeight(1.0).eval(),
        (example, example),
        name="Adds two",
        made_by=None,
        tolerance=0.02,
        cache_directory=machine.kept,
    )
    machine.models.append(model)
    deadline = time.monotonic() + BUILT_TIMEOUT_SECONDS
    while machine.context.reports[-1:] in ([], [("under way", "Compiling Adds two", None)]):
        assert time.monotonic() < deadline
        time.sleep(0.01)
    assert machine.context.reports[-1] in (
        ("under way", "Compiling Adds two", 0.5),
        ("done", "Compiling Adds two"),
    )


def test_its_calls_its_build_and_where_its_compiled_form_came_from_are_timed(
    machine: Machine, blocks: BlocksKept
) -> None:
    model = machine.compiled(TimesItsWeight(1.0).eval())
    called_until(model, lambda: model.runs_compiled)
    model(torch.ones(3))
    timed = blocks.take_each_once()
    assert set(timed) == {
        ("run in PyTorch: Times its weight", False),
        ("compile: Times its weight", False),
        ("load compiled, just built: Times its weight", False),
        ("check compiled: Times its weight", False),
        ("run compiled: Times its weight", False),
    }
    assert timed[-1] == ("run compiled: Times its weight", False)

    again = machine.compiled(TimesItsWeight(1.0).eval())
    called_until(again, lambda: again.runs_compiled)
    assert set(blocks.take_each_once()) == {
        ("run in PyTorch: Times its weight", False),
        ("load compiled, kept: Times its weight", False),
        ("check compiled: Times its weight", False),
    }


def test_a_build_stopped_as_its_model_is_closed_did_not_raise(
    machine: Machine, blocks: BlocksKept
) -> None:
    machine.each_build("hang")
    model = machine.compiled(TimesItsWeight(1.0).eval())
    called_until(model, lambda: machine.build_process_ids != [])
    blocks.finished.clear()
    model.close()
    deadline = time.monotonic() + BUILT_TIMEOUT_SECONDS
    while not blocks.finished:
        assert time.monotonic() < deadline, "its build went on"
        time.sleep(0.01)
    assert blocks.finished == [("compile: Times its weight", False)]


def test_a_recording_calls_it_what_it_was_told_to(blocks: BlocksKept) -> None:
    model = compiled_model(
        ReportsKept(),
        TimesItsWeight(1.0).train(),
        (torch.ones(3),),
        name="Times its weight at 3",
        name_in_recordings="Times its weight",
    )
    model(torch.ones(3))
    model.close()
    assert blocks.finished == [("run in PyTorch: Times its weight", False)]


def test_a_build_that_fails_is_timed_as_one_that_raised(
    machine: Machine, blocks: BlocksKept
) -> None:
    machine.each_build("fail")
    model = machine.compiled(TimesItsWeight(1.0).eval())
    called_until(model, lambda: model.stays_on_pytorch_because is not None)
    assert ("compile: Times its weight", True) in blocks.finished


def times_one_with_a_hook() -> TimesItsWeight:
    """A model no pickle takes, its hook a function of this one's, as `transformers` makes them."""
    model = TimesItsWeight(1.0).eval()
    model.register_forward_hook(lambda module, inputs, answer: answer * 2.0)
    return model


def test_a_model_no_pickle_takes_is_made_anew_with_its_own_weights(machine: Machine) -> None:
    unpicklable = machine.compiled(times_one_with_a_hook())
    called_until(unpicklable, lambda: unpicklable.stays_on_pytorch_because is not None)
    assert "`made_by`" in str(unpicklable.stays_on_pytorch_because)

    network = times_one_with_a_hook()
    with torch.no_grad():
        network.weight.fill_(3.0)
    model = machine.compiled(network, made_by=times_one_with_a_hook)
    called_until(model, lambda: model.runs_compiled)
    assert torch.allclose(model(torch.ones(3)), torch.full((3,), 6.0 + A_LITTLE_OFF))


def test_a_compiled_form_that_answers_otherwise_is_refused(machine: Machine) -> None:
    machine.each_build(0.5)
    model = machine.compiled(TimesItsWeight(1.0).eval())
    called_until(model, lambda: model.stays_on_pytorch_because is not None)
    assert "lies 0.5 from PyTorch's" in str(model.stays_on_pytorch_because)
    assert torch.equal(model(torch.ones(3)), torch.ones(3))


def test_a_build_that_fails_leaves_pytorch_running_and_says_why(machine: Machine) -> None:
    machine.each_build("fail")
    model = machine.compiled(TimesItsWeight(1.0).eval())
    called_until(model, lambda: model.stays_on_pytorch_because is not None)
    assert "an operator it can't build" in str(model.stays_on_pytorch_because)
    state, name, reason = machine.context.reports[-1]
    assert (state, name) == ("failed", "Compiling Times its weight")
    assert "an operator it can't build" in reason
    assert torch.equal(model(torch.ones(3)), torch.ones(3))


def test_a_model_whose_weights_change_goes_back_to_pytorch(machine: Machine) -> None:
    network = TimesItsWeight(1.0).eval()
    model = machine.compiled(network)
    called_until(model, lambda: model.runs_compiled)
    with torch.no_grad():
        network.weight.fill_(3.0)
    assert torch.equal(model(torch.ones(3)), torch.full((3,), 3.0))
    assert not model.runs_compiled
    assert "weights changed" in str(model.stays_on_pytorch_because)


def test_a_model_given_another_weight_goes_back_to_pytorch(machine: Machine) -> None:
    network = TimesItsWeight(1.0).eval()
    model = machine.compiled(network)
    called_until(model, lambda: model.runs_compiled)
    network.weight = torch.nn.Parameter(torch.tensor([3.0]))
    assert torch.equal(model(torch.ones(3)), torch.full((3,), 3.0))
    assert "weights changed" in str(model.stays_on_pytorch_because)


def test_a_model_given_another_layer_goes_back_to_pytorch(machine: Machine) -> None:
    network = torch.nn.Sequential(TimesItsWeight(1.0)).eval()
    model = machine.compiled(network)
    called_until(model, lambda: model.runs_compiled)
    network[0] = TimesItsWeight(3.0).eval()
    assert torch.equal(model(torch.ones(3)), torch.full((3,), 3.0))
    assert "weights changed" in str(model.stays_on_pytorch_because)


@pytest.mark.parametrize("in_a_configuration", [False, True])
def test_models_that_differ_in_a_setting_are_built_apart(
    machine: Machine, in_a_configuration: bool
) -> None:
    for factor in (1.0, 2.0):
        network = TimesItsConfiguredFactor(factor) if in_a_configuration else TimesItsWeight(1.0)
        if not in_a_configuration:
            network.factor = factor
        network.eval()
        model = machine.compiled(network)
        called_until(model, lambda: model.runs_compiled)
        assert torch.allclose(model(torch.ones(3)), torch.full((3,), factor + A_LITTLE_OFF))
    assert len(machine.build_process_ids) == 2


def test_a_model_that_answers_a_tuple_of_one_answers_one_compiled(machine: Machine) -> None:
    model = machine.compiled(AnswersATupleOfOne(1.0).eval())
    called_until(model, lambda: model.runs_compiled)
    (answer,) = model(torch.ones(3))
    assert torch.allclose(answer, torch.full((3,), 1.0 + A_LITTLE_OFF))


def test_a_compiled_form_that_stops_running_hands_back_to_pytorch(machine: Machine) -> None:
    model = machine.compiled(TimesItsWeight(1.0).eval())
    called_until(model, lambda: model.runs_compiled)

    def stops_running(inputs: tuple[torch.Tensor, ...]) -> tuple[torch.Tensor, ...]:
        raise RuntimeError("the GPU is full")

    model._compiled_form = stops_running
    assert torch.equal(model(torch.ones(3)), torch.ones(3))
    assert "the GPU is full" in str(model.stays_on_pytorch_because)


def test_a_model_being_trained_is_never_built(machine: Machine) -> None:
    model = machine.compiled(TimesItsWeight(1.0).train())
    called_until(model, lambda: model.stays_on_pytorch_because is not None)
    assert model.stays_on_pytorch_because == "it is being trained"
    assert machine.build_process_ids == []


def test_a_model_on_a_gpu_too_old_for_the_compiler_stays_on_pytorch_and_builds_nothing(
    machine: Machine, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setenv(compiler_under_test.GPU_TOO_OLD_VARIABLE, "the GTX 1080 is too old")
    model = machine.compiled(TimesItsWeight(1.0).eval())
    called_until(model, lambda: model.stays_on_pytorch_because is not None)
    assert model.stays_on_pytorch_because == "the GTX 1080 is too old"
    assert machine.build_process_ids == []


def test_closing_it_stops_its_build(machine: Machine) -> None:
    machine.each_build("hang")
    model = machine.compiled(TimesItsWeight(1.0).eval())
    called_until(model, lambda: machine.build_process_ids != [])
    (building,) = machine.build_process_ids
    assert is_running(building)
    model.close()
    deadline = time.monotonic() + BUILT_TIMEOUT_SECONDS
    while is_running(building):
        assert time.monotonic() < deadline, "the build outlived the model it was for"
        time.sleep(0.05)


#: Starts a build that never ends, in a process that is then killed as a crashed node's is.
KILLED_NODE = """
import os, pathlib, signal, sys, time
import torch
from tatolab.sdk import _compiled_model
from test_compiled_model import ReportsKept, TimesItsWeight

kept, builds = map(pathlib.Path, sys.argv[1:])
_compiled_model._COMPILER_BY_DEVICE_TYPE["cpu"] = "compiler_under_test"
model = _compiled_model.CompiledModel(
    ReportsKept(), TimesItsWeight(1.0).eval(), (torch.ones(3),),
    name="Times its weight", made_by=None, tolerance=0.02, cache_directory=kept,
)
while not (builds.exists() and builds.read_text().endswith("\\n")):
    time.sleep(0.01)
os.kill(os.getpid(), signal.SIGKILL)
"""


def test_a_killed_node_leaves_neither_a_build_nor_its_model_behind(
    machine: Machine, tmp_path: Path
) -> None:
    machine.each_build("hang")
    subprocess.run(
        [sys.executable, "-c", KILLED_NODE, str(machine.kept), str(tmp_path / "builds")],
        env={**os.environ, "PYTHONPATH": os.pathsep.join(entry for entry in sys.path if entry)},
        timeout=BUILT_TIMEOUT_SECONDS,
    )
    (building,) = machine.build_process_ids
    deadline = time.monotonic() + BUILT_TIMEOUT_SECONDS
    while left := [path.name for path in machine.kept.iterdir() if path.is_dir()]:
        assert time.monotonic() < deadline, left
        time.sleep(0.05)
    while is_running(building):
        assert time.monotonic() < deadline, "the build outlived the node it was for"
        time.sleep(0.05)


def test_the_public_function_makes_one() -> None:
    made = compiled_model(
        ReportsKept(), TimesItsWeight(1.0).eval(), (torch.ones(3),), name="Times its weight"
    )
    called_until(made, lambda: made.stays_on_pytorch_because is not None)
    assert made.stays_on_pytorch_because == "there is no compiler for cpu here"
    made.close()
