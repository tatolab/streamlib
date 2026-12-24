# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

# torch and the compilers come with the node that calls this, never with the SDK.
# pyright: reportMissingImports=false

"""The process that builds one model's compiled form: `python -m
tatolab.sdk._compiled_model_build_process <compiler module> <directory> <kept form>`.

It reads the model, or the function that makes it and its weights, and its example inputs from
`model.pt` in the directory, and moves the built
form into place whole. It writes one JSON object a line: `share_done` as the build moves on, and
`failed_because` when it can't. It ends when its input closes, which is when the node that
started it does.
"""

from __future__ import annotations

import json
import os
import shutil
import sys
import threading
from importlib import import_module
from pathlib import Path

from . import log
from ._entry_standard_output import carry_every_later_stdout_write_to_stderr


class _ToldToTheNode:
    """What the node reads of the build, apart from anything a library prints."""

    def __init__(self) -> None:
        self._descriptor = carry_every_later_stdout_write_to_stderr()

    def tell(self, **told: object) -> None:
        os.write(self._descriptor, (json.dumps(told) + "\n").encode())


def _end_with_the_node(directory: Path) -> None:
    sys.stdin.read()
    # A node that was killed never cleared away the model it handed over.
    shutil.rmtree(directory, ignore_errors=True)
    os._exit(1)


def _build(compiler_module: str, directory: Path, kept_form: Path, node: _ToldToTheNode) -> None:
    import fcntl

    # One build at a time on the machine, as each takes the GPU's memory and its time.
    with open(kept_form.parent / "building.lock", "w") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        if kept_form.is_file():
            return
        import torch

        (model_or_maker, weights), example_inputs = torch.load(
            directory / "model.pt", weights_only=False
        )
        model = model_or_maker
        if weights is not None:
            model = model_or_maker().eval()
            model.load_state_dict(weights)
        built = directory / "built"
        import_module(compiler_module).build(
            model,
            example_inputs,
            directory,
            built,
            lambda share_done: node.tell(share_done=share_done),
        )
        os.replace(built, kept_form)


def main() -> None:
    node = _ToldToTheNode()
    # The function that makes the model may log, and no runtime takes this process's records.
    log._emit = lambda *record: None
    # The project's own work goes first.
    os.nice(19)
    compiler_module, directory, kept_form = sys.argv[1:]
    threading.Thread(target=_end_with_the_node, args=(Path(directory),), daemon=True).start()
    try:
        _build(compiler_module, Path(directory), Path(kept_form), node)
    except Exception as error:
        node.tell(failed_because=f"{type(error).__name__}: {error}"[:2000])
        sys.exit(1)


if __name__ == "__main__":
    main()
