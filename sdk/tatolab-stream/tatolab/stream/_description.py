# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`Description` and `Label`: what a config key or a node's port is, and what a person calls a port, written on its annotation."""

from __future__ import annotations

import typing
from typing import Any, Optional

__all__ = ["Description", "Label"]


class Description:
    """A config key's or a function node port's description: `Annotated[int, Description("…")]`.

    CommonMark with no raw HTML, served exactly as written. The text is a string
    value, a literal or a variable holding one; nothing is read from a file.
    """

    __slots__ = ("_text",)

    def __init__(self, text: str) -> None:
        self._text = refuse_a_description_that_is_not_a_string(text, "Description(...)")

    @property
    def text(self) -> str:
        """The description as written."""
        return self._text

    def __eq__(self, other: object) -> bool:
        return isinstance(other, Description) and other._text == self._text

    def __hash__(self) -> int:
        return hash((Description, self._text))

    def __repr__(self) -> str:
        return f"Description({self._text!r})"


class Label:
    """What a person calls a node's port, beside its description: `Annotated[int, Label("Rotation depth")]`.

    Plain words, served exactly as written; a port with none is called by its name. Set one where
    the name, read as words, says nothing to someone who has not read the node's code.
    """

    __slots__ = ("_words",)

    def __init__(self, words: str) -> None:
        if not isinstance(words, str):
            raise TypeError(f"Label(...) takes the words a person calls the port by as a str, got {words!r}.")
        if words.strip() == "":
            raise ValueError(
                "Label(...) takes the words a person calls the port by, and got none. To fix: "
                "drop it, and the port is called by its name."
            )
        self._words = words

    @property
    def words(self) -> str:
        """The label as written."""
        return self._words

    def __eq__(self, other: object) -> bool:
        return isinstance(other, Label) and other._words == self._words

    def __hash__(self) -> int:
        return hash((Label, self._words))

    def __repr__(self) -> str:
        return f"Label({self._words!r})"


def label_and_annotation_without_it(annotation: Any, labelled: str) -> "tuple[Optional[str], Any]":
    """The `Label` an `Annotated[...]` carries, and the annotation with it taken off.

    `labelled` names what the annotation types, for the refusal of two labels.
    """
    if typing.get_origin(annotation) is not typing.Annotated:
        return None, annotation
    annotated, *metadata = typing.get_args(annotation)
    labels = [entry for entry in metadata if isinstance(entry, Label)]
    if len(labels) > 1:
        raise TypeError(f"{labelled} carries {len(labels)} `Label`s; it takes one.")
    if not labels:
        return None, annotation
    other_metadata = [entry for entry in metadata if not isinstance(entry, Label)]
    if not other_metadata:
        return labels[0].words, annotated
    return labels[0].words, typing.Annotated[annotated, *other_metadata]  # pyright: ignore[reportInvalidTypeArguments]


class PortWords(typing.NamedTuple):
    """The words a port's annotation carries beside its type: its `Description` and its `Label`."""

    description: Optional[str]
    label: Optional[str]

    def are_written(self) -> bool:
        """Whether the annotation carries either."""
        return self.description is not None or self.label is not None

    def on_a_port(self) -> "dict[str, str]":
        """The port's `description`, empty for none, and its `label` where it has one."""
        if self.label is None:
            return {"description": self.description or ""}
        return {"description": self.description or "", "label": self.label}


NO_PORT_WORDS = PortWords(None, None)


def port_words_and_annotation_without_them(annotation: Any, described: str) -> "tuple[PortWords, Any]":
    """The `Description` and `Label` an `Annotated[...]` carries, and the annotation with both taken off."""
    description, annotation = description_and_annotation_without_it(annotation, described)
    label, annotation = label_and_annotation_without_it(annotation, described)
    return PortWords(description, label), annotation


def refuse_a_description_that_is_not_a_string(description: object, declared_on: str) -> str:
    """`description` itself, refused unless it is a `str`."""
    if not isinstance(description, str):
        raise TypeError(
            f"{declared_on} takes its description as a str, got {description!r}. A "
            f"description is a string value written in the code, never a path to read it "
            f"from."
        )
    return description


def description_and_annotation_without_it(annotation: Any, described: str) -> "tuple[Optional[str], Any]":
    """The `Description` an `Annotated[...]` carries, and the annotation with it taken off.

    `described` names what the annotation types, for the refusal of two descriptions.
    """
    if typing.get_origin(annotation) is not typing.Annotated:
        return None, annotation
    annotated, *metadata = typing.get_args(annotation)
    descriptions = [entry for entry in metadata if isinstance(entry, Description)]
    if len(descriptions) > 1:
        raise TypeError(
            f"{described} carries {len(descriptions)} `Description`s; it takes one."
        )
    if not descriptions:
        return None, annotation
    other_metadata = [entry for entry in metadata if not isinstance(entry, Description)]
    if not other_metadata:
        return descriptions[0].text, annotated
    return descriptions[0].text, typing.Annotated[annotated, *other_metadata]  # pyright: ignore[reportInvalidTypeArguments]
