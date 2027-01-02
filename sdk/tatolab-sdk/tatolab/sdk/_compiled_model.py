# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

# torch and the compilers come with the node that calls this, never with the SDK.
# pyright: reportMissingImports=false

"""A PyTorch model a node runs at once, and compiled for the machine's GPU as soon as that is ready.

`compiled_model` hands back a `CompiledModel` the node calls as it would the model. The first
time a model runs on a machine, its compiled form is built in a process of its own while the
model answers in PyTorch; from then on the build is kept on disk, and loads in well under a
second. The node changes over between two calls, once the compiled form gave the answer PyTorch
gave to the same input, within a stated tolerance.

A model no compiler here takes, or whose build fails, stays on PyTorch, and says why in the log
and in `stays_on_pytorch_because`. A build shows on the node as background work.

A recording of the node's project shows each call as a block that says whether it ran compiled or
in PyTorch, the build as another, the compiled form loading, which says whether it was kept from an
earlier build, and the one run it is checked in. A call's block is the time it took of its thread:
a GPU may go on with the work after it.
"""

from __future__ import annotations

import contextlib
import hashlib
import inspect
import json
import operator
import os
import shutil
import subprocess
import sys
import tempfile
import threading
from collections.abc import Callable, Sequence
from importlib import import_module
from pathlib import Path
from typing import Any, Protocol

from . import log, performance

__all__ = ["COMPILED_MODEL_CACHE_DIRECTORY", "CompiledModel", "compiled_model"]

#: Where the compiled models of every project on the machine are kept.
COMPILED_MODEL_CACHE_DIRECTORY = Path.home() / ".cache" / "tatolab" / "compiled-models"

#: The module that compiles for each kind of torch device.
_COMPILER_BY_DEVICE_TYPE = {"cuda": f"{__package__}._tensorrt_model_compiler"}


class _ReportsBackgroundWork(Protocol):
    """The part of a node's context a build is reported through."""

    def report_background_work(self, name: str, *, share_done: float | None = None) -> None: ...

    def report_background_work_done(self, name: str) -> None: ...

    def report_background_work_failed(self, name: str, reason: str) -> None: ...


class _StaysOnPyTorch(Exception):
    """Why the model has no compiled form."""


class _Closed(Exception):
    """The model was closed while its compiled form was on its way."""


def compiled_model(
    ctx: _ReportsBackgroundWork,
    model: Any,
    example_inputs: Sequence[Any],
    *,
    name: str,
    made_by: Callable[[], Any] | None = None,
    tolerance: float = 0.02,
    name_in_recordings: str | None = None,
) -> CompiledModel:
    """`model`, a `torch.nn.Module` on the GPU, as a `CompiledModel` that answers from the first
    call and runs compiled as soon as it can.

    `example_inputs` are tensors like the ones it is called with; only their shapes, types and
    device are read, since a compiled form takes those alone. `name` says which model it is, in
    the log and on the node. `tolerance` is how far the compiled answer may lie from PyTorch's
    before the compiled form is refused: the root mean square of the difference over all values,
    as a share of that of PyTorch's answer.

    `made_by` makes the same model anew, whatever its weights, for the process that builds the
    compiled form, which then gives it this one's weights: a module's own function, or a
    `functools.partial` of one. Without it the model itself is pickled, which a model with hooks
    refuses, as many from `transformers` do.

    `name_in_recordings` is what a recording and the node's timings call it, `name` where it is
    left out: one without what an input changes, such as a size, as both hold only so many names.
    It is cut after 37 bytes of UTF-8 at the least.

    The model takes tensors in order and answers one tensor or a tuple of them.
    """
    return CompiledModel(
        ctx,
        model,
        example_inputs,
        name=name,
        made_by=made_by,
        tolerance=tolerance,
        name_in_recordings=name_in_recordings,
    )


class CompiledModel:
    """A PyTorch model that runs compiled once its compiled form is ready. `compiled_model` makes
    one; a computed value of a node closes it when it is replaced and when the node stops."""

    def __init__(
        self,
        ctx: _ReportsBackgroundWork,
        model: Any,
        example_inputs: Sequence[Any],
        *,
        name: str,
        made_by: Callable[[], Any] | None,
        tolerance: float,
        name_in_recordings: str | None = None,
        cache_directory: Path = COMPILED_MODEL_CACHE_DIRECTORY,
    ) -> None:
        self._ctx = ctx
        self._model = model
        self._name = name
        self._name_in_recordings = name if name_in_recordings is None else name_in_recordings
        self._made_by = made_by
        self._tolerance = tolerance
        self._cache_directory = cache_directory
        self._input_forms = [_form_of(tensor) for tensor in example_inputs]
        # Each a tensor of its own, as an export takes one tensor given twice for a single input.
        self._example_inputs = tuple(tensor.clone() for tensor in example_inputs)
        # The modules' own tables of weights, read at each call, where walking the modules anew
        # would take a large model a millisecond.
        self._weight_tables = [
            table for module in model.modules() for table in (module._parameters, module._buffers)
        ]
        self._layer_tables = [module._modules for module in model.modules()]
        self._layers = self._layers_now()
        self._weights = self._weights_now()
        self._weight_writes = [
            weight._version for weight in self._weights if _counts_writes(weight)
        ]
        self._compiled_form: Any = None
        self._answers_a_tuple = False
        self._stays_on_pytorch_because: str | None = None
        self._building: subprocess.Popen[str] | None = None
        self._closed = threading.Event()
        self._a_call_is_wanted = False
        self._call_to_compare_with: tuple[tuple[Any, ...], tuple[Any, ...]] | None = None
        self._a_call_was_kept = threading.Event()
        threading.Thread(target=self._become_compiled, name=f"compile {name}", daemon=True).start()

    @property
    def runs_compiled(self) -> bool:
        """Whether the next call runs the compiled form."""
        return self._compiled_form is not None

    @property
    def stays_on_pytorch_because(self) -> str | None:
        """Why the model keeps running in PyTorch, or `None` while it runs compiled or its
        compiled form is on its way."""
        return self._stays_on_pytorch_because

    def __call__(self, *inputs: Any) -> Any:
        """The model's answer to `inputs`, carrying no gradient. Inputs of another shape or type
        than the example's are answered in PyTorch."""
        import torch

        compiled_form = self._compiled_form
        as_the_example = [_form_of(tensor) for tensor in inputs] == self._input_forms
        if compiled_form is not None:
            if self._model.training or self._weights_changed():
                self._stay_on_pytorch("its weights changed after it was compiled")
            elif as_the_example:
                try:
                    with performance.timed_block(f"run compiled: {self._name_in_recordings}"):
                        answers = compiled_form(inputs)
                except Exception as error:
                    self._stay_on_pytorch(f"its compiled form stopped running: {error}")
                else:
                    return answers if self._answers_a_tuple else answers[0]
        with torch.no_grad():
            with performance.timed_block(f"run in PyTorch: {self._name_in_recordings}"):
                answer = self._model(*inputs)
            if self._a_call_is_wanted and as_the_example:
                self._a_call_is_wanted = False
                answers = _tensors_of(answer)
                if answers is not None:
                    self._answers_a_tuple = not isinstance(answer, torch.Tensor)
                    self._call_to_compare_with = (
                        tuple(tensor.clone() for tensor in inputs),
                        tuple(tensor.clone() for tensor in answers),
                    )
                self._a_call_was_kept.set()
        return answer

    def close(self) -> None:
        """Stop a build under way and let the compiled form go."""
        self._closed.set()
        self._a_call_was_kept.set()
        building = self._building
        if building is not None and building.poll() is None:
            building.kill()
        self._compiled_form = None

    def _weights_now(self) -> list[Any]:
        return [
            weight
            for table in self._weight_tables
            for weight in table.values()
            if weight is not None
        ]

    def _layers_now(self) -> list[Any]:
        return [layer for table in self._layer_tables for layer in table.values()]

    def _weights_changed(self) -> bool:
        """Whether a weight was written, or another weight or layer put in one's place, since the
        start."""
        weights = self._weights_now()
        return (
            not _are_the_same(self._layers_now(), self._layers)
            or not _are_the_same(weights, self._weights)
            or [weight._version for weight in weights] != self._weight_writes
        )

    def _stay_on_pytorch(self, reason: str) -> None:
        self._compiled_form = None
        self._stays_on_pytorch_because = reason
        log.info("model runs in PyTorch", model=self._name, because=reason)

    def _become_compiled(self) -> None:
        try:
            compiler, compiler_module = self._compiler()
            kept_form = self._cache_directory / f"{self._cache_key(compiler)}{compiler.SUFFIX}"
            was_kept = kept_form.is_file()
            if not was_kept:
                with performance.timed_block(f"compile: {self._name_in_recordings}"):
                    if not self._was_built(compiler_module, kept_form):
                        return
            loading = "load compiled, kept" if was_kept else "load compiled, just built"
            with performance.timed_block(f"{loading}: {self._name_in_recordings}"):
                compiled_form = compiler.loaded(kept_form, self._input_forms)
            self._compare_with_pytorch(compiled_form)
        except _Closed:
            return
        except _StaysOnPyTorch as reason:
            self._stay_on_pytorch(str(reason))
            return
        except Exception as error:
            if not self._closed.is_set():
                self._stay_on_pytorch(f"{type(error).__name__}: {error}")
            return
        self._compiled_form = compiled_form
        # Closed since it was compared, so nothing calls it again.
        if self._closed.is_set():
            self._compiled_form = None
            return
        log.info("model runs compiled", model=self._name, compiler=compiler.NAME)

    def _compiler(self) -> tuple[Any, str]:
        device_types = {device.type for _, _, device in self._input_forms}
        if self._model.training:
            raise _StaysOnPyTorch("it is being trained")
        if not all(_counts_writes(weight) for weight in self._weights):
            raise _StaysOnPyTorch(
                "it was made in inference mode, where a change of its weights goes unseen"
            )
        if len(device_types) != 1:
            raise _StaysOnPyTorch("its inputs are not all on one device")
        (device_type,) = device_types
        compiler_module = _COMPILER_BY_DEVICE_TYPE.get(device_type)
        if compiler_module is None:
            raise _StaysOnPyTorch(f"there is no compiler for {device_type} here")
        compiler = import_module(compiler_module)
        too_old = compiler.why_the_gpu_is_too_old()
        if too_old is not None:
            raise _StaysOnPyTorch(too_old)
        missing = compiler.missing_packages()
        if missing:
            raise _StaysOnPyTorch(f"{', '.join(missing)} is not installed")
        return compiler, compiler_module

    def _cache_key(self, compiler: Any) -> str:
        """The name the compiled form is kept under, which changes with anything it is built
        from: the model's code, settings and weights, the inputs' shapes and types, the GPU and
        the compiler."""
        import torch

        digest = hashlib.sha256()
        digest.update(
            json.dumps(
                [
                    torch.__version__,
                    compiler.built_for(),
                    [[list(shape), str(dtype)] for shape, dtype, _ in self._input_forms],
                    repr(self._model),
                    [_plain_settings_of(module) for module in self._model.modules()],
                ]
            ).encode()
        )
        for module_class in sorted(
            {type(module) for module in self._model.modules()},
            key=lambda module_class: f"{module_class.__module__}.{module_class.__qualname__}",
        ):
            digest.update(_source_of(module_class).encode())
        for weight_name, weight in self._model.state_dict().items():
            if self._closed.is_set():
                raise _Closed
            digest.update(f"{weight_name} {tuple(weight.shape)} {weight.dtype}".encode())
            as_bytes = weight.detach().cpu().contiguous().reshape(-1).view(torch.uint8)
            digest.update(as_bytes.numpy())
        plain_name = "".join(c if c.isalnum() else "-" for c in self._name.lower()).strip("-")
        return f"{plain_name}-{digest.hexdigest()[:24]}"

    def _was_built(self, compiler_module: str, kept_form: Path) -> bool:
        """Build the compiled form into `kept_form` in a process of its own, so no frame of the
        node waits for it, reported on the node as it goes; False where the model was closed
        first."""
        import torch

        work = f"Compiling {self._name}"
        self._ctx.report_background_work(work)
        try:
            self._cache_directory.mkdir(parents=True, exist_ok=True)
            with tempfile.TemporaryDirectory(
                dir=self._cache_directory, prefix="building-"
            ) as directory:
                self._clear_away_builds_a_killed_node_left(Path(directory))
                try:
                    torch.save(
                        (
                            (self._model, None)
                            if self._made_by is None
                            else (self._made_by, self._model.state_dict()),
                            self._example_inputs,
                        ),
                        Path(directory) / "model.pt",
                    )
                except Exception as error:
                    raise _StaysOnPyTorch(
                        f"it can't be handed to the process that builds it: {error}. A function "
                        "given as `made_by`, which makes it there, avoids that"
                    ) from error
                self._run_the_build(work, compiler_module, Path(directory), kept_form)
        except _Closed:
            # The node may go on with another model, so this build no longer shows on it.
            self._ctx.report_background_work_done(work)
            return False
        except Exception as error:
            self._ctx.report_background_work_failed(work, str(error) or type(error).__name__)
            raise
        self._ctx.report_background_work_done(work)
        return True

    def _clear_away_builds_a_killed_node_left(self, just_made: Path) -> None:
        a_day_ago = just_made.stat().st_mtime - 24 * 60 * 60
        for left in self._cache_directory.glob("building-*"):
            with contextlib.suppress(OSError):  # Another node may be clearing it away.
                if left.stat().st_mtime < a_day_ago:
                    shutil.rmtree(left)

    def _run_the_build(
        self, work: str, compiler_module: str, directory: Path, kept_form: Path
    ) -> None:
        # Its input stays open for as long as this process lives, and the build stops when it
        # closes, so none outlives the node, however the node ends.
        library_words = directory / "stderr"
        with open(library_words, "wb") as library_words_written:
            building = subprocess.Popen(
                [
                    sys.executable,
                    "-X",
                    "utf8",
                    "-m",
                    f"{__package__}._compiled_model_build_process",
                    compiler_module,
                    str(directory),
                    str(kept_form),
                ],
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                stderr=library_words_written,
                text=True,
                env={
                    **os.environ,
                    "PYTHONPATH": os.pathsep.join(entry for entry in sys.path if entry),
                },
            )
        self._building = building
        failed_because = None
        with building:
            if self._closed.is_set():
                building.kill()
            assert building.stdout is not None
            for line in building.stdout:
                told = json.loads(line)
                if "share_done" in told:
                    self._ctx.report_background_work(work, share_done=told["share_done"])
                else:
                    failed_because = told["failed_because"]
        if self._closed.is_set():
            raise _Closed
        if failed_because is not None:
            raise _StaysOnPyTorch(failed_because)
        if building.returncode != 0:
            last_words = library_words.read_text(errors="replace")[-500:].strip()
            raise _StaysOnPyTorch(
                f"its build ended with exit code {building.returncode}: {last_words}"
            )

    def _compare_with_pytorch(self, compiled_form: Any) -> None:
        """Refuse a compiled form whose answer to one of the node's own inputs is not PyTorch's."""
        self._a_call_is_wanted = True
        self._a_call_was_kept.wait()
        if self._closed.is_set():
            raise _Closed
        if self._call_to_compare_with is None:
            raise _StaysOnPyTorch("it answers something other than a tensor or a tuple of them")
        inputs, expected_answers = self._call_to_compare_with
        self._call_to_compare_with = None
        with performance.timed_block(f"check compiled: {self._name_in_recordings}"):
            answers = compiled_form(inputs)
        if [_form_of(answer) for answer in answers] != [_form_of(e) for e in expected_answers]:
            raise _StaysOnPyTorch("its compiled form answers other shapes or types than PyTorch")
        for answer, expected in zip(answers, expected_answers, strict=True):
            if expected.numel() == 0:
                continue
            # Over all values: at half precision a single value at an edge of a picture may lie
            # further off than any that shows.
            size = float(expected.double().square().mean().sqrt())
            difference = float((answer.double() - expected.double()).square().mean().sqrt())
            # Written so that a difference that is no number is refused too.
            if not difference <= self._tolerance * size:
                raise _StaysOnPyTorch(
                    f"its compiled answer lies {difference:.3g} from PyTorch's, itself {size:.3g} "
                    "in size, both as a root mean square"
                )


def _form_of(tensor: Any) -> tuple[Any, Any, Any]:
    return (tensor.shape, tensor.dtype, tensor.device)


def _tensors_of(answer: Any) -> tuple[Any, ...] | None:
    import torch

    answers = answer if type(answer) in (tuple, list) else (answer,)
    return tuple(answers) if all(isinstance(each, torch.Tensor) for each in answers) else None


def _are_the_same(some: list[Any], others: list[Any]) -> bool:
    return len(some) == len(others) and all(map(operator.is_, some, others))


def _counts_writes(weight: Any) -> bool:
    return not weight.is_inference()


def _type_and_attributes_of(value: Any) -> list[Any]:
    return [type(value).__qualname__, getattr(value, "__dict__", None)]


def _plain_settings_of(module: Any) -> dict[str, Any]:
    """The module's own attributes, such as a factor its `forward` reads or a configuration that
    holds one: the plain values they come down to, and the type of what is none."""
    settings: dict[str, Any] = {}
    for name, value in vars(module).items():
        if name in ("_parameters", "_buffers", "_modules") or "_hooks" in name:
            continue
        try:
            settings[name] = json.loads(
                json.dumps(value, skipkeys=True, default=_type_and_attributes_of)
            )
        except (ValueError, RecursionError):  # One that holds itself.
            settings[name] = type(value).__qualname__
    return settings


def _source_of(module_class: type) -> str:
    try:
        return inspect.getsource(module_class)
    except (OSError, TypeError):
        return module_class.__qualname__
