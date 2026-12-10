// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Built-in `TensorToTexture`: one `[h, w, c]` attribute of each Array frame as
//! one Image frame.

use streamlib::sdk::context::{
    NativeNodeOutputPixelBufferFrame, RuntimeContextFullAccess, RuntimeContextLimitedAccess,
};
use streamlib::sdk::descriptors::{PinConversionOutputPicked, PinType, TexturePixelFormat};
use streamlib::sdk::error::{Error, Result};
use streamlib::sdk::iceoryx2::{
    ArrayFrameAttributeResidency, ArrayFrameDescriptorBody, DataChannelPayloadDescriptor,
    DataChannelPayloadDescriptorKind, IMAGE_FRAME_NAMES_NO_COLOUR_SPACE, ImageFrameDescriptorBody,
    ImageFrameH273Colour, InputMailboxes, OutputWriter, array_frame_attribute_table_of,
};
use streamlib::sdk::nodes::{Input, computed};
use streamlib::sdk::rhi::{PixelFormat, TextureFormat};

use super::messages_read_by_a_conversion::refuse_unless_the_descriptor_is;
use super::texture_to_tensor::{
    TEXTURE_TO_TENSOR_IMAGE_ATTRIBUTE_NAME, tensor_element_and_channels_of_one_pixel,
};

const ARRAY_INPUT_PORT: &str = "array";
const IMAGE_OUTPUT_PORT: &str = "image";

fn default_image_format_wire_name() -> String {
    TextureFormat::Rgba8Unorm.wire_name().to_string()
}

#[streamlib::sdk::node(
    built_in_node,
    execution = reactive,
    input(
        "array",
        description = "The Array frames whose `attribute` is converted",
        delivery_profile = "newest",
        pin_type = Tensor
    ),
    input(
        "attribute",
        description = "The attribute of each Array frame read as the image.",
        value = String,
        default = TEXTURE_TO_TENSOR_IMAGE_ATTRIBUTE_NAME
    ),
    input(
        "format",
        description = "The texture format each Image frame states, by its wire name.",
        value = String,
        default = default_image_format_wire_name(),
        options = [
            "rgba8_unorm",
            "rgba8_unorm_srgb",
            "bgra8_unorm",
            "bgra8_unorm_srgb",
            "rgba16_float",
            "rgba32_float",
            "r8_unorm",
            "r16_float",
            "r32_float",
            "rg16_float"
        ]
    ),
    output(
        "image",
        description = "One Image frame per Array frame",
        pin_type = Texture,
        formats = [
            "rgba8_unorm",
            "rgba8_unorm_srgb",
            "bgra8_unorm",
            "bgra8_unorm_srgb",
            "rgba16_float",
            "rgba32_float",
            "r8_unorm",
            "r16_float",
            "r32_float",
            "rg16_float"
        ]
    ),
)]
#[meta(
    conversion = true,
    description = "Converts one attribute of each Array frame on `array`, `attribute` (`image` \
                   by default), into one Image frame on `image` stating `format` \
                   (`rgba8_unorm` by default; also `rgba8_unorm_srgb`, `bgra8_unorm`, \
                   `bgra8_unorm_srgb`, `rgba16_float`, `rgba32_float`, `r8_unorm`, `r16_float`, \
                   `r32_float` and `rg16_float`). The attribute is an `[h, w, c]` tensor of the \
                   format's element type and its `c` channels, in the format's order: `uint8` for \
                   the 8-bit formats, `float16` for the 16-bit float formats and `float32` for \
                   the 32-bit float formats; `c` is 4 for the four-channel formats, 2 for \
                   `rg16_float` and 1 for `r8_unorm`, `r16_float` and `r32_float`. A GPU \
                   attribute's pool slot becomes the Image frame's slot and nothing is copied, so the slot holds what `format` states, \
                   as an attribute `TextureToTensor` wrote does. A CPU attribute is copied once \
                   into a pixel buffer from this node's own output pool. A frame without the \
                   attribute, or whose attribute is of another dtype or another shape, is \
                   refused and writes nothing. Each Image frame states no colour."
)]
pub fn tensor_to_texture(
    attribute: Input<String>,
    format: Input<String>,
    inputs: InputMailboxes,
    outputs: OutputWriter,
    ctx: &RuntimeContextFullAccess<'_>,
) -> impl FnMut(&RuntimeContextLimitedAccess<'_>) -> Result<()> {
    // One build reads both, so a frame never pairs a new attribute with the format it replaced.
    let attribute_and_format =
        computed(move |_ctx| Ok::<_, Error>((attribute.get(), image_format_named(&format.get())?)));
    let node_run_id_of_this_node = ctx
        .node_run_id()
        .unwrap_or_else(|| "TensorToTexture".to_string());
    let mut output_pixel_buffer_pool = ctx
        .gpu_full_access()
        .create_node_output_pixel_buffer_pool_for_a_native_node(&node_run_id_of_this_node);
    move |_ctx| {
        let attribute_and_format = attribute_and_format.get();
        let (attribute, image_format) = &*attribute_and_format;
        while let Some(message) = inputs.read_raw(ARRAY_INPUT_PORT)? {
            match image_frame_of_the_array_frame(
                attribute,
                *image_format,
                message.payload_descriptor,
                message.payload.bytes(),
                |width, height, pixel_format| {
                    output_pixel_buffer_pool.acquire_the_next_output_pixel_buffer(
                        width,
                        height,
                        pixel_format,
                    )
                },
            ) {
                Ok(payload_descriptor) => outputs.write_bytes_described_by(
                    IMAGE_OUTPUT_PORT,
                    &[],
                    message.timestamp_ns,
                    message.group_boundary,
                    payload_descriptor,
                )?,
                Err(refusal) => {
                    tracing::warn!(%refusal, "TensorToTexture wrote nothing for a message")
                }
            }
        }
        Ok(())
    }
}

/// The `format` a `TensorToTexture` placed to feed an input of `input` holds, and the Texture it
/// then writes: the first format the input takes that one `[h, w, c]` tensor holds, or the
/// default `format` for an input that takes any; `None` for an input that takes no such format,
/// or is no Texture.
pub fn the_format_picked_for_the_input(input: &PinType) -> Option<PinConversionOutputPicked> {
    let PinType::Texture { pixel_formats } = input else {
        return None;
    };
    let format = if pixel_formats.is_empty() {
        default_image_format_wire_name()
    } else {
        pixel_formats
            .iter()
            .map(|format| format.wire_name())
            .find(|wire_name| {
                TextureFormat::from_wire_name(wire_name).is_some_and(|format| {
                    tensor_element_and_channels_of_one_pixel(format).is_some()
                })
            })?
            .to_string()
    };
    let output_pin_type = the_texture_of_the_format(&format);
    Some(PinConversionOutputPicked {
        input_values: streamlib::sdk::serde_json::Map::from_iter([(
            "format".to_string(),
            format.into(),
        )]),
        output_pin_type,
    })
}

/// The Texture a `TensorToTexture` holding the input values `held` writes: one of the `format`
/// it holds, or of the default `format` when it holds none; `None` when it holds a `format` no
/// one `[h, w, c]` tensor holds.
pub fn the_texture_written_under_the_input_values(
    held: &streamlib::sdk::serde_json::Map<String, streamlib::sdk::serde_json::Value>,
) -> Option<PinType> {
    let format = match held.get("format") {
        None => default_image_format_wire_name(),
        Some(format) => format.as_str()?.to_owned(),
    };
    TextureFormat::from_wire_name(&format)
        .filter(|format| tensor_element_and_channels_of_one_pixel(*format).is_some())?;
    Some(the_texture_of_the_format(&format))
}

/// A Texture of the one pixel format `format` names by its wire name.
fn the_texture_of_the_format(format: &str) -> PinType {
    PinType::Texture {
        pixel_formats: TexturePixelFormat::from_wire_name(format)
            .into_iter()
            .collect(),
    }
}

/// The texture format `format` names by its wire name, refused unless one `[h, w, c]` tensor
/// holds it.
pub fn image_format_named(format: &str) -> Result<TextureFormat> {
    image_formats_one_tensor_holds()
        .find(|known| known.wire_name() == format)
        .ok_or_else(|| {
            Error::Configuration(format!(
                "TensorToTexture: `format` is {format:?}; it is one of {}",
                image_formats_one_tensor_holds()
                    .map(|format| format.wire_name())
                    .collect::<Vec<_>>()
                    .join(", ")
            ))
        })
}

/// The texture formats one `[h, w, c]` tensor holds.
fn image_formats_one_tensor_holds() -> impl Iterator<Item = TextureFormat> {
    TextureFormat::EVERY_FORMAT
        .into_iter()
        .filter(|format| tensor_element_and_channels_of_one_pixel(*format).is_some())
}

/// The Image frame holding `attribute_name` of the Array frame
/// `payload_descriptor` and `payload` carry, as `image_format`: a GPU
/// attribute's own slot, or a CPU attribute copied into the pixel buffer
/// `acquire_output_pixel_buffer` hands out.
pub fn image_frame_of_the_array_frame(
    attribute_name: &str,
    image_format: TextureFormat,
    payload_descriptor: DataChannelPayloadDescriptor,
    payload: &[u8],
    acquire_output_pixel_buffer: impl FnOnce(
        u32,
        u32,
        PixelFormat,
    ) -> Result<NativeNodeOutputPixelBufferFrame>,
) -> Result<DataChannelPayloadDescriptor> {
    refuse_unless_the_descriptor_is(
        "TensorToTexture",
        ARRAY_INPUT_PORT,
        payload_descriptor,
        DataChannelPayloadDescriptorKind::ArrayFrame,
    )?;
    let attribute_table = array_frame_attribute_table_of(
        ArrayFrameDescriptorBody::from_descriptor_body(&payload_descriptor.body),
        payload,
    )
    .map_err(|refusal| Error::PortError(format!("TensorToTexture: {refusal}")))?;
    let attribute = attribute_table
        .iter()
        .find(|row| row.name == attribute_name)
        .ok_or_else(|| {
            Error::PortError(format!(
                "TensorToTexture: an Array frame on `array` has no attribute \
                 {attribute_name:?}; it has {:?}",
                attribute_table
                    .iter()
                    .map(|row| row.name.as_str())
                    .collect::<Vec<_>>()
            ))
        })?;
    let (image_dtype, image_channels) = tensor_element_and_channels_of_one_pixel(image_format)
        .ok_or_else(|| {
            Error::Configuration(format!(
                "TensorToTexture: {} has no one-tensor layout",
                image_format.wire_name()
            ))
        })?;
    if attribute.dtype != image_dtype {
        return Err(Error::PortError(format!(
            "TensorToTexture: attribute {attribute_name:?} is {}; a {} image is {image_dtype}",
            attribute.dtype,
            image_format.wire_name()
        )));
    }
    let (width, height) = match attribute.shape[..] {
        [height, width, channels] if channels == image_channels => (
            u32::try_from(width).ok().filter(|width| *width > 0),
            u32::try_from(height).ok().filter(|height| *height > 0),
        ),
        _ => (None, None),
    };
    let (Some(width), Some(height)) = (width, height) else {
        return Err(Error::PortError(format!(
            "TensorToTexture: attribute {attribute_name:?} has shape {:?}; it is read as [h, w, \
             {image_channels}]",
            attribute.shape
        )));
    };
    let slot = match attribute.residency {
        ArrayFrameAttributeResidency::GpuPoolSlot(attribute_slot) => attribute_slot,
        ArrayFrameAttributeResidency::Cpu {
            payload_byte_offset,
            byte_len,
        } => {
            let pixel_format = image_format.host_view_pixel_format().ok_or_else(|| {
                Error::Configuration(format!(
                    "TensorToTexture: no pixel buffer holds {}",
                    image_format.wire_name()
                ))
            })?;
            let attribute_bytes = payload
                .get(payload_byte_offset as usize..(payload_byte_offset + byte_len) as usize)
                .ok_or_else(|| {
                    Error::PortError(format!(
                        "TensorToTexture: attribute {attribute_name:?} runs past its payload"
                    ))
                })?;
            let output_frame = acquire_output_pixel_buffer(width, height, pixel_format)?;
            output_frame
                .pixel_buffer
                .write_this_plane_from(0, attribute_bytes)?;
            output_frame.gpu_pool_slot_frame.ok_or_else(|| {
                Error::GpuError(format!(
                    "TensorToTexture: pixel buffer {} has no claim-table row, so no reader could \
                     claim it",
                    output_frame.published_frame_id
                ))
            })?
        }
    };
    Ok(DataChannelPayloadDescriptor::image_frame(
        ImageFrameDescriptorBody {
            slot,
            width,
            height,
            format: image_format as u32,
            colour: ImageFrameH273Colour::UNSPECIFIED,
            colour_space: IMAGE_FRAME_NAMES_NO_COLOUR_SPACE,
        },
    ))
}
