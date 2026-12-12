# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The built-in node classes `tatolab.sdk` publishes, generated from the
runtime's own descriptors: each named by the type the runtime registers, each
compiled into a graph by pure Python. That the generated types are exactly the
ones the runtime registers is tested against the runtime."""

import inspect

import pytest

import tatolab.sdk
from tatolab.sdk import _built_in_nodes
from tatolab.sdk._built_in_node import BuiltInNode
from tatolab.sdk._comp_graph_builder import graph_generator, run_graph_generator
from tatolab.sdk._typed_node_pins import TypedNodePins

BUILT_IN_NODE_TYPE_PREFIX = "tatolab.sdk:"

GENERATED_BUILT_IN_NODE_CLASSES = [
    exported
    for exported in vars(_built_in_nodes).values()
    if inspect.isclass(exported)
    and issubclass(exported, BuiltInNode)
    and exported is not BuiltInNode
]


def test_the_generated_module_holds_every_built_in():
    assert len(GENERATED_BUILT_IN_NODE_CLASSES) == 13


@pytest.mark.parametrize(
    "built_in_node_class", GENERATED_BUILT_IN_NODE_CLASSES, ids=lambda cls: cls.__name__
)
def test_a_built_in_is_named_by_its_own_class_in_the_stream_package(built_in_node_class):
    class_name = built_in_node_class.__name__
    assert built_in_node_class.type == f"{BUILT_IN_NODE_TYPE_PREFIX}{class_name}"
    assert getattr(tatolab.sdk, class_name) is built_in_node_class
    assert class_name in tatolab.sdk.__all__


@pytest.mark.parametrize(
    "built_in_node_class", GENERATED_BUILT_IN_NODE_CLASSES, ids=lambda cls: cls.__name__
)
def test_every_built_in_declares_fields_and_pins_and_publishes_no_config_class(
    built_in_node_class,
):
    class_name = built_in_node_class.__name__
    assert TypedNodePins.of(built_in_node_class, class_name) is not None
    assert f"{class_name}Config" not in tatolab.sdk.__all__
    assert not hasattr(_built_in_nodes, f"{class_name}Config")


@pytest.mark.parametrize("removed_class_name", ["ChannelsToRecords", "RecordsToChannels"])
def test_no_class_is_published_for_a_removed_record_conversion(removed_class_name):
    assert not hasattr(tatolab.sdk, removed_class_name)
    assert not hasattr(tatolab.sdk, f"{removed_class_name}Config")
    assert removed_class_name not in tatolab.sdk.__all__


def test_a_typed_built_ins_settings_are_fields_handed_to_their_node_with_their_defaults():
    pins = TypedNodePins.of(tatolab.sdk.TensorToAudio, "TensorToAudio")
    assert pins is not None
    assert pins.stored_input_values(
        {"attribute": "gains", "channel_names": ["left", "right"], "sample_rate": 44_100}
    ) == {"attribute": "gains", "channel_names": ["left", "right"], "sample_rate": 44_100}
    assert tatolab.sdk.TensorToAudio.sample_rate == 48_000
    assert tatolab.sdk.TensorToTexture.format == "rgba8_unorm"
    inputs = {
        port["name"]: port
        for port in getattr(tatolab.sdk.TensorToTexture, "__tatolab_node_input_ports__")
    }
    assert inputs["format"]["input_mode"] == {"mode": "handed_to_its_node"}
    assert inputs["format"]["pin_declaration"]["pin_type"]["pin_type"]["type"] == "menu"


@pytest.mark.parametrize(
    "built_in_node_class", GENERATED_BUILT_IN_NODE_CLASSES, ids=lambda cls: cls.__name__
)
def test_the_built_in_class_cannot_be_instantiated(built_in_node_class):
    with pytest.raises(TypeError):
        built_in_node_class()


def test_a_built_in_is_never_constructed_and_says_how_to_add_it():
    with pytest.raises(TypeError, match=r"comp_builder\.add\(TensorToAudio, input_values="):
        tatolab.sdk.TensorToAudio()  # pyright: ignore[reportCallIssue]


@graph_generator
def a_tensor_to_audio_conversion(comp_builder: tatolab.sdk.CompBuilder) -> None:
    comp_builder.add(
        _built_in_nodes.TensorToAudio,
        input_values={"channel_names": ["level"]},
    )


def test_a_stream_of_built_ins_compiles_with_no_runtime_installed():
    graph = run_graph_generator(a_tensor_to_audio_conversion)

    assert [(node["name"], node["type"]) for node in graph["nodes"]] == [
        ("tensortoaudio", "tatolab.sdk:TensorToAudio"),
    ]
    assert graph["nodes"][0]["input_values"] == {"channel_names": ["level"]}


@graph_generator
def an_audio_round_trip(comp_builder: tatolab.sdk.CompBuilder) -> None:
    to_array = comp_builder.add(tatolab.sdk.AudioToTensor)
    back_to_channels = comp_builder.add(
        tatolab.sdk.TensorToAudio,
        input_values={"channel_names": ["gain"], "sample_rate": 30},
    )
    comp_builder.connect(to_array.output("array"), back_to_channels.input("array"))


def test_the_conversion_built_ins_compile_with_no_runtime_installed():
    graph = run_graph_generator(an_audio_round_trip)

    assert [node["type"] for node in graph["nodes"]] == [
        "tatolab.sdk:AudioToTensor",
        "tatolab.sdk:TensorToAudio",
    ]
    assert graph["nodes"][1]["input_values"] == {"channel_names": ["gain"], "sample_rate": 30}


@pytest.mark.parametrize(
    ("input_values", "refused"),
    [
        ({"sample_rate": "fast"}, r"input `sample_rate` is set 'fast'"),
        ({"format": "nv12"}, r"input `format` is set 'nv12'"),
        ({"gain": 2.0}, r"declares no input `gain`"),
    ],
)
def test_a_typed_built_in_refuses_a_value_its_input_does_not_take(input_values, refused):
    node_class = (
        tatolab.sdk.TensorToTexture if "format" in input_values else tatolab.sdk.TensorToAudio
    )

    with pytest.raises((TypeError, ValueError), match=refused):
        tatolab.sdk.CompBuilder("rig").add(node_class, input_values=input_values)


def test_a_typed_built_in_refuses_a_config():
    with pytest.raises(TypeError, match=r"`config=` is retired, and .*TensorToTexture.* takes its values as `input_values="):
        tatolab.sdk.CompBuilder("rig").add(
            tatolab.sdk.TensorToTexture,  # pyright: ignore[reportArgumentType]
            config={"format": "bgra8_unorm"},  # pyright: ignore[reportArgumentType, reportCallIssue]
        )
