// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The Image frames on a `video` port: read by an encoder off a message's
//! descriptor, with the pooled frame it names lent and claimed, and written
//! by a decoder in the slot of the output-pool texture it converted into.

use streamlib_consumer_rhi::H273ColorVui;

use crate::VIDEO_PORT;
use streamlib_consumer_rhi::h273_color_vui::{matrix, primaries, transfer};
use tatolab_module_sdk::color_space_names::{ColorSpaceName, color_space_id_of};
use tatolab_module_sdk::{
    MODULE_HOST_H273_UNSPECIFIED, ModuleHostImageFrame, ModuleHostImageFrameH273Color,
    ModuleHostReadMessage, ModuleHostSurface, ModuleHostTablePayloadDescriptor,
};

/// One Image frame an encoder reads: its pooled frame lent, claimed until
/// this drops, and what its message states.
#[derive(Debug)]
pub struct ImageFrameReadByTheEncoder {
    lent_pooled_frame: ModuleHostSurface,
    pub stated: ImageFrameStatedByItsMessage,
}

/// What an Image frame's message states to the encoder reading it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageFrameStatedByItsMessage {
    pub width: u32,
    pub height: u32,
    /// Monotonic nanoseconds, the stamp the media frame carries.
    pub timestamp_ns: i64,
    pub color_vui: H273ColorVui,
    /// The value the frame's write signals on its surface's `produce_done`
    /// timeline once the GPU has done it, as its descriptor names it; 0 for a
    /// frame whose write was done before it was sent.
    pub produce_done_value: u64,
}

impl ImageFrameStatedByItsMessage {
    /// What the Image frame `payload_descriptor` states, stamped
    /// `timestamp_ns`, refused as [`image_frame_an_encoder_reads`] refuses.
    pub fn of_the_payload_descriptor(
        payload_descriptor: &ModuleHostTablePayloadDescriptor,
        timestamp_ns: i64,
    ) -> Result<Self, String> {
        let image_frame = image_frame_an_encoder_reads(payload_descriptor)?;
        let produce_done_value =
            ModuleHostImageFrame::completion_value_of_the_payload_descriptor(payload_descriptor)
                .map_err(|refusal| format!("a `video` message's frame: {refusal}"))?;
        Ok(Self {
            width: image_frame.width,
            height: image_frame.height,
            timestamp_ns,
            color_vui: color_vui_of_the_image_frame_color(image_frame.color),
            produce_done_value,
        })
    }
}

impl ImageFrameReadByTheEncoder {
    /// Read one `video` message, refusing by name what is not an Image frame.
    pub fn of_the_video_message(message: &ModuleHostReadMessage) -> Result<Self, String> {
        let payload_descriptor = message
            .payload_descriptor()
            .map_err(|refusal| format!("a `video` message's descriptor: {refusal}"))?;
        let stated = ImageFrameStatedByItsMessage::of_the_payload_descriptor(
            &payload_descriptor,
            message.timestamp_ns(),
        )?;
        let lent_pooled_frame = message
            .lend_pooled_gpu_frame()
            .map_err(|refusal| format!("a `video` message's frame: {refusal}"))?;
        Ok(Self {
            lent_pooled_frame,
            stated,
        })
    }

    /// The published surface the frame's pixels are checked out from.
    pub fn surface_id(&self) -> &str {
        self.lent_pooled_frame.surface_id()
    }

    /// The frame's surface, lent to convert from.
    pub fn lent_pooled_frame(&self) -> &ModuleHostSurface {
        &self.lent_pooled_frame
    }
}

/// The Image frame `payload_descriptor` states, as an encoder reads it: refused when it is no
/// Image frame, and, as an encoder takes 8-bit display pictures, when it is a float picture or
/// one in a linear color space, in the words a Python node's input uses, before its frame is
/// lent.
pub fn image_frame_an_encoder_reads(
    payload_descriptor: &ModuleHostTablePayloadDescriptor,
) -> Result<ModuleHostImageFrame, String> {
    let image_frame = ModuleHostImageFrame::of_the_payload_descriptor(payload_descriptor)
        .map_err(|refusal| format!("a `video` message is not an Image frame: {refusal}"))?;
    match image_frame.refusal_by_an_8_bit_display_input(VIDEO_PORT) {
        Some(refusal) => Err(refusal),
        None => Ok(image_frame),
    }
}

/// The color an Image frame's H.273 code points state, an unspecified axis
/// `None`.
pub fn color_vui_of_the_image_frame_color(color: ModuleHostImageFrameH273Color) -> H273ColorVui {
    let stated =
        |code_point: u8| (code_point != MODULE_HOST_H273_UNSPECIFIED).then_some(code_point);
    H273ColorVui {
        primaries: stated(color.primaries),
        transfer: stated(color.transfer),
        matrix: stated(color.matrix),
        full_range: match color.range {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        },
    }
}

/// The H.273 code points `color_vui` states, an axis it leaves `None`
/// unspecified.
pub fn image_frame_color_of_the_color_vui(
    color_vui: &H273ColorVui,
) -> ModuleHostImageFrameH273Color {
    ModuleHostImageFrameH273Color {
        primaries: color_vui.primaries.unwrap_or(MODULE_HOST_H273_UNSPECIFIED),
        transfer: color_vui.transfer.unwrap_or(MODULE_HOST_H273_UNSPECIFIED),
        matrix: color_vui.matrix.unwrap_or(MODULE_HOST_H273_UNSPECIFIED),
        range: color_vui
            .full_range
            .map_or(MODULE_HOST_H273_UNSPECIFIED, u8::from),
    }
}

/// The Image frame descriptor of a decoded picture converted into
/// `decoded_picture_texture`, an output-pool texture of
/// `texture_format_wire_name`, naming `color_space`.
pub fn image_frame_payload_descriptor_of_a_decoded_picture(
    decoded_picture_texture: &ModuleHostSurface,
    texture_format_wire_name: &str,
    width: u32,
    height: u32,
    color_vui: &H273ColorVui,
    color_space: Option<&ColorSpaceName>,
) -> Result<ModuleHostTablePayloadDescriptor, String> {
    let image_frame = image_frame_of_a_decoded_picture(
        texture_format_wire_name,
        width,
        height,
        color_vui,
        color_space,
    )?;
    let gpu_pool_slot_frame = decoded_picture_texture
        .gpu_pool_slot_frame()
        .map_err(|refusal| refusal.to_string())?;
    image_frame
        .payload_descriptor_in_the_slot(&gpu_pool_slot_frame)
        .map_err(|refusal| refusal.to_string())
}

/// The Image frame a decoded picture of `texture_format_wire_name` is, its color read from the
/// stream's `color_vui`, naming `color_space`.
fn image_frame_of_a_decoded_picture(
    texture_format_wire_name: &str,
    width: u32,
    height: u32,
    color_vui: &H273ColorVui,
    color_space: Option<&ColorSpaceName>,
) -> Result<ModuleHostImageFrame, String> {
    let texture_format =
        ModuleHostImageFrame::texture_format_of_the_wire_name(texture_format_wire_name)
            .ok_or_else(|| format!("{texture_format_wire_name:?} names no texture format"))?;
    Ok(ModuleHostImageFrame {
        width,
        height,
        texture_format,
        color: image_frame_color_of_the_color_vui(color_vui),
        color_space: color_space_id_of(color_space),
    })
}

/// `ColorInfo.primaries` wire names and the H.273 enumerants they stand for.
const PRIMARIES_WIRE_NAMES: &[(&str, u8)] = &[
    ("bt709", primaries::BT709),
    ("bt470_m", primaries::BT470_M),
    ("bt470_bg", primaries::BT470_BG),
    ("smpte170m", primaries::SMPTE170M),
    ("smpte240m", primaries::SMPTE240M),
    ("film", primaries::FILM),
    ("bt2020", primaries::BT2020),
    ("smpte428", primaries::SMPTE428),
    ("smpte431", primaries::SMPTE431),
    ("smpte432", primaries::SMPTE432),
    ("ebu3213", primaries::EBU3213),
];

/// `ColorInfo.transfer` wire names and the H.273 enumerants they stand for.
const TRANSFER_WIRE_NAMES: &[(&str, u8)] = &[
    ("bt709", transfer::BT709),
    ("gamma22", transfer::GAMMA22),
    ("gamma28", transfer::GAMMA28),
    ("smpte170m", transfer::SMPTE170M),
    ("smpte240m", transfer::SMPTE240M),
    ("linear", transfer::LINEAR),
    ("log100", transfer::LOG100),
    ("log100_sqrt10", transfer::LOG100_SQRT10),
    ("xvycc", transfer::XVYCC),
    ("bt1361", transfer::BT1361),
    ("srgb", transfer::SRGB),
    ("bt2020_ten_bit", transfer::BT2020_TEN_BIT),
    ("bt2020_twelve_bit", transfer::BT2020_TWELVE_BIT),
    ("smpte2084", transfer::SMPTE2084),
    ("smpte428", transfer::SMPTE428),
    ("arib_std_b67", transfer::ARIB_STD_B67),
];

/// `ColorInfo.matrix` wire names and the H.273 enumerants they stand for.
const MATRIX_WIRE_NAMES: &[(&str, u8)] = &[
    ("identity", matrix::IDENTITY),
    ("bt709", matrix::BT709),
    ("fcc", matrix::FCC),
    ("bt470_bg", matrix::BT470_BG),
    ("smpte170m", matrix::SMPTE170M),
    ("smpte240m", matrix::SMPTE240M),
    ("ycgco", matrix::YCGCO),
    ("bt2020_ncl", matrix::BT2020_NCL),
    ("bt2020_cl", matrix::BT2020_CL),
    ("smpte2085", matrix::SMPTE2085),
    ("chroma_ncl", matrix::CHROMA_NCL),
    ("chroma_cl", matrix::CHROMA_CL),
    ("ictcp", matrix::ICTCP),
];

fn wire_name_of_byte(wire_names: &[(&'static str, u8)], byte: u8) -> Option<&'static str> {
    wire_names
        .iter()
        .find(|(_, named_byte)| *named_byte == byte)
        .map(|&(name, _)| name)
}

/// A color's `ColorInfo` wire names, which the engine's color conversion
/// reads; an axis H.273 leaves unspecified or the vocabulary does not name is
/// `None`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct H273ColorVuiWireNames {
    pub primaries: Option<&'static str>,
    pub transfer: Option<&'static str>,
    pub matrix: Option<&'static str>,
    pub range: Option<&'static str>,
}

impl H273ColorVuiWireNames {
    /// The wire names `color_vui`'s enumerants stand for.
    pub fn of_h273_color_vui(color_vui: &H273ColorVui) -> Self {
        Self {
            primaries: color_vui
                .primaries
                .and_then(|byte| wire_name_of_byte(PRIMARIES_WIRE_NAMES, byte)),
            transfer: color_vui
                .transfer
                .and_then(|byte| wire_name_of_byte(TRANSFER_WIRE_NAMES, byte)),
            matrix: color_vui
                .matrix
                .and_then(|byte| wire_name_of_byte(MATRIX_WIRE_NAMES, byte)),
            range: color_vui
                .full_range
                .map(|full_range| if full_range { "full" } else { "limited" }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tatolab_module_sdk::MODULE_HOST_NO_COLOR_SPACE;
    use tatolab_module_sdk::color_space_names::color_space_of_name;

    /// The Image frame descriptor of an `rgba8_unorm` picture naming `color_space`.
    fn an_8_bit_picture_naming(color_space: u16) -> ModuleHostTablePayloadDescriptor {
        use tatolab_module_sdk::module_host_table_abi::{
            MODULE_HOST_TABLE_PAYLOAD_DESCRIPTOR_BODY_BYTES,
            MODULE_HOST_TABLE_PAYLOAD_KIND_GPU_POOL_SLOT_FRAME,
        };
        let slot = ModuleHostTablePayloadDescriptor {
            kind: MODULE_HOST_TABLE_PAYLOAD_KIND_GPU_POOL_SLOT_FRAME,
            body: [0u8; MODULE_HOST_TABLE_PAYLOAD_DESCRIPTOR_BODY_BYTES],
        };
        ModuleHostImageFrame {
            width: 64,
            height: 36,
            texture_format: ModuleHostImageFrame::texture_format_of_the_wire_name("rgba8_unorm")
                .unwrap(),
            color: image_frame_color_of_the_color_vui(&H273ColorVui::default()),
            color_space,
        }
        .payload_descriptor_in_the_slot(&slot)
        .unwrap()
    }

    /// Fail-without-fix: read the frame without the check, and an encoder encodes light as
    /// display color.
    #[test]
    fn a_decoded_picture_names_the_color_space_its_footage_was_shot_in() {
        let s_log3 = color_space_of_name("S-Log3 S-Gamut3.Cine").unwrap();
        let named = image_frame_of_a_decoded_picture(
            "rgba8_unorm",
            64,
            36,
            &H273ColorVui::default(),
            Some(s_log3),
        )
        .unwrap();
        assert_eq!(named.color_space, s_log3.id);
        let unnamed =
            image_frame_of_a_decoded_picture("rgba8_unorm", 64, 36, &H273ColorVui::default(), None)
                .unwrap();
        assert_eq!(unnamed.color_space, MODULE_HOST_NO_COLOR_SPACE);
    }

    #[test]
    fn an_encoder_refuses_a_picture_in_a_linear_color_space_in_the_words_a_python_input_uses() {
        let acescg = tatolab_module_sdk::color_space_names::color_space_of_name("ACEScg").unwrap();

        let refusal =
            image_frame_an_encoder_reads(&an_8_bit_picture_naming(acescg.id)).unwrap_err();

        assert!(
            refusal.contains(
                "input port \"video\" takes 8-bit display pictures, and a frame arrived in \
                 \"ACEScg\", a linear color space"
            ),
            "{refusal}"
        );
        assert!(
            image_frame_an_encoder_reads(&an_8_bit_picture_naming(MODULE_HOST_NO_COLOR_SPACE))
                .is_ok()
        );
    }

    #[test]
    fn a_color_reads_back_through_its_code_points_with_unspecified_axes_kept_absent() {
        let color_vui = H273ColorVui {
            primaries: Some(primaries::BT709),
            transfer: None,
            matrix: Some(matrix::SMPTE170M),
            full_range: Some(false),
        };
        let color = image_frame_color_of_the_color_vui(&color_vui);
        assert_eq!(color.transfer, MODULE_HOST_H273_UNSPECIFIED);
        assert_eq!(color_vui_of_the_image_frame_color(color), color_vui);
    }

    #[test]
    fn a_color_with_no_range_stated_reads_as_unspecified() {
        let color = image_frame_color_of_the_color_vui(&H273ColorVui::default());
        assert_eq!(color.range, MODULE_HOST_H273_UNSPECIFIED);
        assert_eq!(color_vui_of_the_image_frame_color(color).full_range, None);
    }

    #[test]
    fn the_module_sdk_names_every_texture_format_as_the_engine_numbers_it() {
        use streamlib_consumer_rhi::TextureFormat;
        for repr_value in 0.. {
            let Some(texture_format) = TextureFormat::from_repr_value(repr_value) else {
                assert_eq!(
                    ModuleHostImageFrame::wire_name_of_the_texture_format(repr_value),
                    None
                );
                break;
            };
            assert_eq!(
                ModuleHostImageFrame::texture_format_of_the_wire_name(texture_format.wire_name()),
                Some(repr_value)
            );
        }
    }

    #[test]
    fn every_wire_name_round_trips_through_its_enumerant() {
        for wire_names in [PRIMARIES_WIRE_NAMES, TRANSFER_WIRE_NAMES, MATRIX_WIRE_NAMES] {
            for &(name, byte) in wire_names {
                assert_eq!(wire_name_of_byte(wire_names, byte), Some(name));
            }
        }
    }

    #[test]
    fn a_colors_wire_names_name_each_stated_axis() {
        let wire_names = H273ColorVuiWireNames::of_h273_color_vui(&H273ColorVui {
            primaries: Some(primaries::BT709),
            transfer: Some(transfer::SRGB),
            matrix: Some(matrix::BT709),
            full_range: Some(true),
        });
        assert_eq!(
            wire_names,
            H273ColorVuiWireNames {
                primaries: Some("bt709"),
                transfer: Some("srgb"),
                matrix: Some("bt709"),
                range: Some("full"),
            }
        );
    }
}
