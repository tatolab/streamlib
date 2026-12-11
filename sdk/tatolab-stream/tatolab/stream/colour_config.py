# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The OpenColorIO config a project's colour nodes take their colour spaces, displays, views and
looks from: the one the project names in `tatolab-project.json` as `ocio`, a built-in
config by its `ocio://` name or a config file by its path inside the project, or OCIO's ACES
studio config where it names none.

OpenColorIO is imported only to open a config, so this module costs a node that never opens one
nothing.
"""

from __future__ import annotations

import importlib
import json
from dataclasses import dataclass
from pathlib import Path
from typing import Any

__all__ = [
    "DEFAULT_DISPLAY",
    "DEFAULT_VIEW",
    "PROJECT_COLOUR_CONFIG_KEY",
    "STUDIO_CONFIG",
    "ColourConfigOfTheProject",
    "FollowedColourConfig",
    "colour_config_file",
    "colour_config_listing",
    "open_colour_config",
    "the_colour_space_a_view_writes",
    "the_projects_colour_config",
]

#: OCIO's built-in ACES studio config, at the version the runtime names colour spaces by, so a
#: newer OCIO changes no picture.
STUDIO_CONFIG = "ocio://studio-config-v5.0.0_aces-v2.1_ocio-v2.6"

#: The display and view a scene-linear picture is shown through unless a node names another: the
#: studio config's sRGB display, through its ACES 2.0 SDR view.
DEFAULT_DISPLAY = "sRGB - Display"
DEFAULT_VIEW = "ACES 2.0 - SDR 100 nits (Rec.709)"

#: The key of `tatolab-project.json` naming the project's config.
PROJECT_COLOUR_CONFIG_KEY = "ocio"

_PROJECT_FILE_NAME = "tatolab-project.json"


def _opencolorio() -> Any:
    """OpenColorIO's module, imported only once a config is opened; a compiled module with no
    type information, so it is typed as `Any`. Raises `ImportError` where it is not installed."""
    return importlib.import_module("PyOpenColorIO")


def colour_config_file(name: str, project_directory: str) -> "Path | None":
    """The project's config file `name` names by its path inside the project; `None` for one of
    OCIO's built-in configs, named by its `ocio://` name. Raises `ValueError` for a path that
    leaves the project or holds no file."""
    if name.startswith("ocio://"):
        return None
    project = Path(project_directory).resolve()
    path = (project / name).resolve()
    if not path.is_relative_to(project):
        raise ValueError(f"the OCIO config {name} is not inside the project")
    if not path.is_file():
        raise ValueError(f"there is no OCIO config at {path}")
    return path


def open_colour_config(name: str, project_directory: str) -> Any:
    """The OCIO config `name` names: one of OCIO's built-in configs by its `ocio://` name, or a
    config file by its path inside the project. Raises `ValueError` saying why where none opens."""
    try:
        OCIO = _opencolorio()
    except ImportError as missing:
        raise ValueError(f"OpenColorIO is not installed in this project's environment: {missing}") from missing
    path = colour_config_file(name, project_directory)
    opened = name if path is None else str(path)
    try:
        return OCIO.Config.CreateFromFile(opened)
    except OCIO.Exception as why:
        raise ValueError(f"the OCIO config {opened} does not open: {why}") from why


@dataclass(frozen=True)
class ColourConfigOfTheProject:
    """The config a project names, and what it is known by: its name, and its file's change time
    when it is a file, so a node opens it again once the project names another or the file
    changes."""

    name: str
    changed_at: "float | None"


def the_projects_colour_config(project_directory: str) -> ColourConfigOfTheProject:
    """The config the project at `project_directory` names, `STUDIO_CONFIG` where it names none
    or its project file does not read, with its file's change time."""
    try:
        project_file = json.loads((Path(project_directory) / _PROJECT_FILE_NAME).read_text())
    except (OSError, ValueError):
        project_file = {}
    name = project_file.get(PROJECT_COLOUR_CONFIG_KEY) if isinstance(project_file, dict) else None
    if not isinstance(name, str) or not name:
        name = STUDIO_CONFIG
    return ColourConfigOfTheProject(name, _changed_at(name, project_directory))


class FollowedColourConfig:
    """The config a colour node draws with, opened once and opened again as soon as the project
    names another or its file changes, without restarting the node. A config that does not open
    is remembered with why, so it is not read again each frame."""

    def __init__(self, project_directory: str) -> None:
        self._project_directory = project_directory
        self._project_file = Path(project_directory) / _PROJECT_FILE_NAME
        # The project file's change time when its config was last read, and that config.
        self._projects: "tuple[float | None, ColourConfigOfTheProject] | None" = None
        # The config last opened or refused, by what it is known by, and why it was refused.
        self._opened: "tuple[tuple[str, float | None], Any, str | None] | None" = None

    def _projects_config(self) -> ColourConfigOfTheProject:
        try:
            project_file_changed_at: "float | None" = self._project_file.stat().st_mtime
        except OSError:
            project_file_changed_at = None
        if self._projects is None or self._projects[0] != project_file_changed_at:
            self._projects = (project_file_changed_at, the_projects_colour_config(self._project_directory))
            return self._projects[1]
        named = self._projects[1].name
        return ColourConfigOfTheProject(named, _changed_at(named, self._project_directory))

    def opened(self, name: str = "") -> "tuple[tuple[str, float | None], Any]":
        """The config `name` names, the project's with none, and what it is known by: its name
        and its file's change time. Raises `ValueError` saying why where it does not open."""
        if name:
            known_by = (name, _changed_at(name, self._project_directory))
        else:
            projects = self._projects_config()
            known_by = (projects.name, projects.changed_at)
        if self._opened is None or self._opened[0] != known_by:
            try:
                self._opened = (known_by, open_colour_config(known_by[0], self._project_directory), None)
            except ValueError as why:
                self._opened = (known_by, None, str(why))
        if self._opened[2] is not None:
            raise ValueError(self._opened[2])
        return known_by, self._opened[1]


def _changed_at(name: str, project_directory: str) -> "float | None":
    """The change time of the config file `name` names in the project; `None` for a built-in
    config or a path that names no file in it."""
    try:
        path = colour_config_file(name, project_directory)
    except ValueError:
        return None
    return path.stat().st_mtime if path is not None else None


def the_colour_space_a_view_writes(config: Any, display: str, view: str) -> str:
    """The colour space, by name, of the picture `view` on `display` in `config` writes: the
    display's own for a view every display shares."""
    space = str(config.getDisplayViewColorSpaceName(display, view))
    if space == _opencolorio().OCIO_VIEW_USE_DISPLAY_NAME:
        return display
    return space


def colour_config_listing(config: Any) -> "dict[str, Any]":
    """What `config` offers by name: its colour spaces with their family, encoding and aliases,
    its displays with their views and the colour space each view writes, and its looks with the
    colour space each is applied in."""
    OCIO = _opencolorio()
    colour_spaces = [
        {
            "name": space.getName(),
            "category": space.getFamily(),
            "encoding": space.getEncoding(),
            "aliases": list(space.getAliases()),
        }
        for space in config.getColorSpaces(OCIO.SEARCH_REFERENCE_SPACE_ALL, OCIO.COLORSPACE_ALL)
    ]
    displays = [
        {
            "name": display,
            "views": list(config.getViews(display)),
            "colour_space_of_each_view": {
                view: the_colour_space_a_view_writes(config, display, view) for view in config.getViews(display)
            },
        }
        for display in config.getDisplays()
    ]
    looks = [{"name": look.getName(), "process_space": look.getProcessSpace()} for look in config.getLooks()]
    return {
        "default_display": config.getDefaultDisplay(),
        "default_view": config.getDefaultView(config.getDefaultDisplay()),
        "colour_spaces": colour_spaces,
        "displays": displays,
        "looks": looks,
    }
