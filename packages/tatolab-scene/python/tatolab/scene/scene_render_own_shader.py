# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A shader of the project's own that Scene Render draws one part of its light with, in place of
its built-in one.

The project holds the shader as a Slang file with one function in it. Scene Render writes the
rest of the fragment stage around it: before it, what the function reads the scene through, and
after it, the entry point that calls it. The kernel is built off the frame, so the picture never
waits for it, and the file is read again whenever it changes, so an edit shows in the picture
while the project runs. While the first one is building, and while the file cannot be drawn with,
which is said once with why, the built-in shader draws.
"""

from __future__ import annotations

import re
import time
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from tatolab.sdk import log

#: How long the file is taken as unchanged after it was last looked at, in seconds.
LOOKED_AT_EVERY_SECONDS = 0.25


@dataclass(frozen=True)
class OwnShaderPart:
    """A part of the light a project's own shader may draw: what it is called, the function its
    file holds, the Slang written before and after that file, what its kernel is built with
    beside its fragment stage, and the names of the textures it is handed to read."""

    called: str
    function: str
    signature: str
    slang_before: str
    slang_after: str
    kernel_arguments: "dict[str, Any]"
    bindings_handed: "frozenset[str]"

    def fragment_of(self, text: str, file_name: str) -> str:
        """The whole fragment stage around `text`, an error in which names its own line of
        `file_name`."""
        return f"{self.slang_before}{numbered(text, file_name)}{self.slang_after}"


def numbered(text: str, file_name: str) -> str:
    """`text` as it stands in a larger shader, an error in it naming its own line of `file_name`."""
    shown_as = re.sub(r'["\\\r\n]', "_", file_name)
    return f'\n#line 1 "{shown_as}"\n{text}\n#line 1 "Scene Render"\n'


def shader_file(name: str, project_directory: str) -> Path:
    """The project's shader file `name` names by its path inside the project. Raises `ValueError`
    for a path that leaves the project or holds no file."""
    project = Path(project_directory).resolve()
    try:
        path = (project / name).resolve()
    except RuntimeError as why:  # What Python before 3.13 raises for links that lead in a circle.
        raise ValueError(f"the shader {name} cannot be found: {why}") from why
    if not path.is_relative_to(project):
        raise ValueError(f"the shader {name} is not inside the project")
    if not path.is_file():
        raise ValueError(f"there is no shader at {path}")
    return path


class OwnShader:
    """The kernel of the shader file a project names for one part of the light, followed as the
    file changes."""

    def __init__(self, part: OwnShaderPart, project_directory: str) -> None:
        self._part = part
        self._project_directory = project_directory
        #: The kernel to draw with, or `None` while the built-in shader draws.
        self.kernel: Any = None
        #: The project's text `kernel` was built from, as `numbered` hands it back.
        self.drawn_text: "str | None" = None
        self._name = ""
        self._looked_at = 0.0
        # The file's change time and size when it was last read, and what it held.
        self._changed_at: "tuple[int, int] | None" = None
        self._text: "str | None" = None
        self._building: Any = None
        self._said: "str | None" = None

    def take_up(self, gpu: Any, name: str) -> None:
        """Follow the shader file `name` names, none with an empty name: ask `gpu` for its kernel
        when the file is new or changed, and draw with the one asked for last once it is built. An
        edit draws with the shader before it until then."""
        name = name.strip()
        now = time.monotonic()
        if name != self._name:
            self._name, self._changed_at, self._text = name, None, None
            self.kernel = self.drawn_text = self._building = self._said = None
        elif now - self._looked_at < LOOKED_AT_EVERY_SECONDS:
            self._land()
            return
        self._looked_at = now
        if name:
            self._read_again_if_changed(gpu)
            self._land()

    def _read_again_if_changed(self, gpu: Any) -> None:
        try:
            path = shader_file(self._name, self._project_directory)
            status = path.stat()
            changed_at = (status.st_mtime_ns, status.st_size)
            if changed_at == self._changed_at:
                return
            text = path.read_text(encoding="utf-8")
        except (OSError, ValueError) as why:
            self._changed_at = self._text = None
            self._drawn_built_in(str(why))
            return
        self._changed_at = changed_at
        if text == self._text:
            return
        # Each edit is answered, even one refused for the reason the last one was.
        self._text, self._said = text, None
        if re.search(rf"\b{re.escape(self._part.function)}\s*\(", text) is None:
            self._drawn_built_in(f"{self._name} holds no function `{self._part.signature}`")
            return
        self._building = gpu.request_graphics_kernel(
            fragment_source=self._part.fragment_of(text, self._name),
            label=f"scene-render own {self._part.called}",
            **self._part.kernel_arguments,
        )

    def _land(self) -> None:
        """Draw with the kernel asked for once it is built, or with the built-in one once it was
        refused or reads what it is not handed, which no frame could be drawn with."""
        if self._building is None:
            return
        if self._building.state == "refused":
            self._drawn_built_in(f"{self._name} does not compile: {self._building.refusal}")
        elif self._building.state == "ready":
            built = self._building.kernel()
            not_handed = sorted(set(built.binding_names) - self._part.bindings_handed)
            if not_handed:
                self._drawn_built_in(f"{self._name} reads {', '.join(not_handed)}, which Scene Render does not hand it")
                return
            self.kernel, self._building, self._said = built, None, None
            self.drawn_text = None if self._text is None else numbered(self._text, self._name)
            log.info(f"Scene Render draws its {self._part.called} with {self._name}")

    def _drawn_built_in(self, why: str) -> None:
        self.kernel = self.drawn_text = self._building = None
        if why != self._said:
            self._said = why
            log.warning(f"Scene Render draws its built-in {self._part.called}: {why}")
