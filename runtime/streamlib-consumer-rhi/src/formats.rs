// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! RHI format primitives shared between host and consumer sides.
//!
//! `streamlib::sdk::rhi::{TextureFormat, TextureUsages}` re-export
//! these so existing host-side call sites compile unchanged.

/// Texture pixel formats supported by the RHI.
///
/// Platform backends map these to native format constants.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum TextureFormat {
    /// 8-bit RGBA, unsigned normalized.
    Rgba8Unorm = 0,
    /// 8-bit RGBA, sRGB.
    Rgba8UnormSrgb = 1,
    /// 8-bit BGRA, unsigned normalized.
    Bgra8Unorm = 2,
    /// 8-bit BGRA, sRGB.
    Bgra8UnormSrgb = 3,
    /// 16-bit float RGBA.
    Rgba16Float = 4,
    /// 32-bit float RGBA.
    Rgba32Float = 5,
    /// NV12 YUV (for video decode).
    Nv12 = 6,
    /// One 8-bit channel, unsigned normalized.
    R8Unorm = 7,
    /// One 16-bit float channel.
    R16Float = 8,
    /// One 32-bit float channel.
    R32Float = 9,
    /// Two 16-bit float channels.
    Rg16Float = 10,
    /// One 32-bit float depth value, for a render pass's depth attachment.
    Depth32Float = 11,
    /// RGBA in BC7 blocks of 4x4 pixels, 16 bytes a block, unsigned
    /// normalized.
    Bc7Unorm = 12,
    /// Two channels in BC5 blocks of 4x4 pixels, 16 bytes a block, unsigned
    /// normalized, such as a normal map's X and Y.
    Bc5Unorm = 13,
}

/// How many pixels each way one block of a block-compressed format covers.
pub const PIXELS_ACROSS_A_BLOCK: u32 = 4;

impl TextureFormat {
    /// Every format, in discriminant order.
    pub const EVERY_FORMAT: [Self; 14] = [
        Self::Rgba8Unorm,
        Self::Rgba8UnormSrgb,
        Self::Bgra8Unorm,
        Self::Bgra8UnormSrgb,
        Self::Rgba16Float,
        Self::Rgba32Float,
        Self::Nv12,
        Self::R8Unorm,
        Self::R16Float,
        Self::R32Float,
        Self::Rg16Float,
        Self::Depth32Float,
        Self::Bc7Unorm,
        Self::Bc5Unorm,
    ];

    /// Bytes per pixel for this format: of a block-compressed one, a block's
    /// bytes shared among its pixels, which says a texture's size only where its
    /// sides are whole blocks.
    pub fn bytes_per_pixel(&self) -> u32 {
        match self {
            Self::Rgba8Unorm | Self::Rgba8UnormSrgb | Self::Bgra8Unorm | Self::Bgra8UnormSrgb => 4,
            Self::Rgba16Float => 8,
            Self::Rgba32Float => 16,
            Self::Nv12 => 1, // Planar format, varies per plane
            Self::R8Unorm | Self::Bc7Unorm | Self::Bc5Unorm => 1,
            Self::R16Float => 2,
            Self::R32Float | Self::Rg16Float | Self::Depth32Float => 4,
        }
    }

    /// How many color channels one pixel holds; `None` for a planar format
    /// or a depth format, which holds no color.
    pub fn channel_count(&self) -> Option<u32> {
        match self {
            Self::Rgba8Unorm
            | Self::Rgba8UnormSrgb
            | Self::Bgra8Unorm
            | Self::Bgra8UnormSrgb
            | Self::Rgba16Float
            | Self::Rgba32Float
            | Self::Bc7Unorm => Some(4),
            Self::Rg16Float | Self::Bc5Unorm => Some(2),
            Self::R8Unorm | Self::R16Float | Self::R32Float => Some(1),
            Self::Nv12 | Self::Depth32Float => None,
        }
    }

    /// Whether this format holds 8 bits a channel, as display color does.
    pub fn is_8_bit_per_channel(&self) -> bool {
        matches!(
            self,
            Self::Rgba8Unorm
                | Self::Rgba8UnormSrgb
                | Self::Bgra8Unorm
                | Self::Bgra8UnormSrgb
                | Self::R8Unorm
                | Self::Nv12
        )
    }

    /// Whether this format holds depth for a render pass's depth attachment
    /// rather than color.
    pub fn is_depth(&self) -> bool {
        matches!(self, Self::Depth32Float)
    }

    /// Whether this format holds its pixels in compressed blocks, which a
    /// kernel samples and a copy fills, and nothing draws into.
    pub fn is_block_compressed(&self) -> bool {
        matches!(self, Self::Bc7Unorm | Self::Bc5Unorm)
    }

    /// Whether this format has an sRGB transfer function.
    pub fn is_srgb(&self) -> bool {
        matches!(self, Self::Rgba8UnormSrgb | Self::Bgra8UnormSrgb)
    }

    /// The format of the same texels read with no sRGB transfer function: this
    /// one where it has none.
    pub fn without_its_srgb_encoding(self) -> Self {
        match self {
            Self::Rgba8UnormSrgb => Self::Rgba8Unorm,
            Self::Bgra8UnormSrgb => Self::Bgra8Unorm,
            other => other,
        }
    }

    /// Memory planes this format occupies — what a DMA-BUF crossing must
    /// carry one fd (or one offset/stride entry) per.
    pub fn plane_count(&self) -> u32 {
        match self {
            Self::Nv12 => 2,
            Self::Rgba8Unorm
            | Self::Rgba8UnormSrgb
            | Self::Bgra8Unorm
            | Self::Bgra8UnormSrgb
            | Self::Rgba16Float
            | Self::Rgba32Float
            | Self::R8Unorm
            | Self::R16Float
            | Self::R32Float
            | Self::Rg16Float
            | Self::Depth32Float
            | Self::Bc7Unorm
            | Self::Bc5Unorm => 1,
        }
    }

    /// Whether `cudaExternalMemoryGetMappedMipmappedArray` maps an image of
    /// this format — one, two or four channels of 8-bit unorm or 16/32-bit
    /// float, never sRGB, BGR channel order or multi-plane.
    pub fn is_cuda_mappable(&self) -> bool {
        matches!(
            self,
            Self::Rgba8Unorm
                | Self::Rgba16Float
                | Self::Rgba32Float
                | Self::R8Unorm
                | Self::R16Float
                | Self::R32Float
                | Self::Rg16Float
        )
    }

    /// Parse the wire spelling — the inverse of [`Self::wire_name`], and the
    /// one vocabulary the escalate wire, the surface-share registration and
    /// the Python surface all speak.
    pub fn from_wire_name(name: &str) -> Option<Self> {
        Self::EVERY_FORMAT
            .into_iter()
            .find(|format| format.wire_name() == name)
    }

    /// The pixel format a host view of this texture's bytes reads them as — one
    /// strided buffer — or `None` for a planar format, which one buffer cannot
    /// hold, and for a block-compressed one, whose bytes are no pixels. BGRA
    /// stays BGRA and the float formats stay float, so no view relabels the
    /// bytes it spans.
    pub fn host_view_pixel_format(&self) -> Option<crate::PixelFormat> {
        match self {
            Self::Rgba8Unorm | Self::Rgba8UnormSrgb => Some(crate::PixelFormat::Rgba32),
            Self::Bgra8Unorm | Self::Bgra8UnormSrgb => Some(crate::PixelFormat::Bgra32),
            Self::Rgba16Float => Some(crate::PixelFormat::Rgba16Float),
            Self::Rgba32Float => Some(crate::PixelFormat::Rgba32Float),
            Self::R8Unorm => Some(crate::PixelFormat::Gray8),
            Self::R16Float => Some(crate::PixelFormat::R16Float),
            Self::R32Float => Some(crate::PixelFormat::R32Float),
            Self::Rg16Float => Some(crate::PixelFormat::Rg16Float),
            Self::Nv12 | Self::Depth32Float | Self::Bc7Unorm | Self::Bc5Unorm => None,
        }
    }

    /// The format a `repr(u32)` value names, as a descriptor carries it.
    pub fn from_repr_value(repr_value: u32) -> Option<Self> {
        Self::EVERY_FORMAT
            .into_iter()
            .find(|format| *format as u32 == repr_value)
    }

    /// The format a handle cached as its `repr(u32)` discriminant at construction. Only a
    /// discriminant this enum wrote is ever cached, so the `Rgba8Unorm` fallback is never
    /// reached.
    pub fn from_cached_repr_value(repr_value: u32) -> Self {
        Self::from_repr_value(repr_value).unwrap_or(Self::Rgba8Unorm)
    }

    /// The lowercase snake-case name the escalate wire and the Python
    /// surface spell this format as.
    pub fn wire_name(&self) -> &'static str {
        match self {
            Self::Rgba8Unorm => "rgba8_unorm",
            Self::Rgba8UnormSrgb => "rgba8_unorm_srgb",
            Self::Bgra8Unorm => "bgra8_unorm",
            Self::Bgra8UnormSrgb => "bgra8_unorm_srgb",
            Self::Rgba16Float => "rgba16_float",
            Self::Rgba32Float => "rgba32_float",
            Self::Nv12 => "nv12",
            Self::R8Unorm => "r8_unorm",
            Self::R16Float => "r16_float",
            Self::R32Float => "r32_float",
            Self::Rg16Float => "rg16_float",
            Self::Depth32Float => "depth32_float",
            Self::Bc7Unorm => "bc7_unorm",
            Self::Bc5Unorm => "bc5_unorm",
        }
    }
}

/// Texture usage flags.
///
/// `#[repr(transparent)]` so the newtype is byte-equivalent to its
/// inner `u32` across the plugin FFI boundary — adapter vtables
/// frequently carry `usage_bits: u32` arguments that get reconstituted
/// via [`Self::from_bits_truncate`] on the receiving side. Pinning the
/// repr means a cdylib compiled with a different rustc/dep-graph than
/// the host still reads / writes the bit pattern at the same byte
/// offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(transparent)]
pub struct TextureUsages(u32);

impl TextureUsages {
    pub const NONE: Self = Self(0);
    /// Can be copied from.
    pub const COPY_SRC: Self = Self(1 << 0);
    /// Can be copied to.
    pub const COPY_DST: Self = Self(1 << 1);
    /// Can be bound as a texture (sampled).
    pub const TEXTURE_BINDING: Self = Self(1 << 2);
    /// Can be bound as a storage texture (compute read/write).
    pub const STORAGE_BINDING: Self = Self(1 << 3);
    /// Can be used as a render target.
    pub const RENDER_ATTACHMENT: Self = Self(1 << 4);
    /// Can be used as a render pass's depth attachment.
    pub const DEPTH_ATTACHMENT: Self = Self(1 << 5);
    /// Can hold the rate a draw shades each tile of its picture at.
    pub const SHADING_RATE: Self = Self(1 << 6);
    /// What an image CUDA maps always carries: the copies that fill and
    /// read it back, and the texture- and surface-object bindings.
    pub const EVERY_USAGE_A_CUDA_MAPPED_IMAGE_CARRIES: Self = Self(
        Self::COPY_SRC.0 | Self::COPY_DST.0 | Self::TEXTURE_BINDING.0 | Self::STORAGE_BINDING.0,
    );
    /// Every usage a depth texture may carry: its pass's attachment and the
    /// copies every texture rides.
    pub const EVERY_USAGE_A_DEPTH_TEXTURE_MAY_CARRY: Self =
        Self(Self::DEPTH_ATTACHMENT.0 | Self::COPY_SRC.0 | Self::COPY_DST.0);
    /// Every usage a block-compressed texture may carry: kernels sampling it
    /// and the copies every texture rides.
    pub const EVERY_USAGE_A_BLOCK_COMPRESSED_TEXTURE_MAY_CARRY: Self =
        Self(Self::TEXTURE_BINDING.0 | Self::COPY_SRC.0 | Self::COPY_DST.0);

    pub fn contains(&self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    /// Raw bits for ABI crossings (vtable wire payloads). Pair with
    /// [`Self::from_bits_truncate`] to round-trip across a cdylib
    /// boundary.
    pub fn bits(&self) -> u32 {
        self.0
    }

    /// Reconstruct from a raw bit pattern. Bits outside the defined
    /// constants are silently dropped so unknown future flags don't
    /// trip the receiver.
    pub fn from_bits_truncate(bits: u32) -> Self {
        const ALL: u32 = TextureUsages::COPY_SRC.0
            | TextureUsages::COPY_DST.0
            | TextureUsages::TEXTURE_BINDING.0
            | TextureUsages::STORAGE_BINDING.0
            | TextureUsages::RENDER_ATTACHMENT.0
            | TextureUsages::DEPTH_ATTACHMENT.0
            | TextureUsages::SHADING_RATE.0;
        Self(bits & ALL)
    }
}

impl std::ops::BitOr for TextureUsages {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self::Output {
        Self(self.0 | rhs.0)
    }
}

impl std::ops::BitOrAssign for TextureUsages {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

#[cfg(test)]
mod cuda_mappable_format_tests {
    use super::TextureFormat;

    #[test]
    fn the_one_two_and_four_channel_unorm_and_float_formats_are_cuda_mappable() {
        for format in [
            TextureFormat::Rgba8Unorm,
            TextureFormat::Rgba16Float,
            TextureFormat::Rgba32Float,
            TextureFormat::R8Unorm,
            TextureFormat::R16Float,
            TextureFormat::R32Float,
            TextureFormat::Rg16Float,
        ] {
            assert!(format.is_cuda_mappable(), "{format:?}");
        }
    }

    #[test]
    fn srgb_bgr_and_multi_plane_formats_are_not_cuda_mappable() {
        assert!(!TextureFormat::Rgba8UnormSrgb.is_cuda_mappable());
        assert!(!TextureFormat::Bgra8Unorm.is_cuda_mappable());
        assert!(!TextureFormat::Bgra8UnormSrgb.is_cuda_mappable());
        assert!(!TextureFormat::Nv12.is_cuda_mappable());
        assert!(!TextureFormat::Depth32Float.is_cuda_mappable());
    }
}

#[cfg(test)]
mod layout_tests {
    //! Layout regression tests for the FFI-crossing format primitives.
    //!
    //! Mirrors the pattern in `streamlib-plugin-abi`'s `layout_tests`
    //! module: every byte offset, size, and alignment is asserted so a
    //! silent rustc / dep-graph drift fails CI loudly. The discriminant
    //! values for [`TextureFormat`] are part of the wire contract —
    //! adapter vtables in `streamlib-adapter-*` pass them as bare
    //! `u32` ([`crate::TextureFormat`] then reconstitutes via an `as`
    //! cast). Changing a discriminant silently re-maps existing
    //! cdylibs' format payloads onto the wrong host-side variant; the
    //! discriminant pins below are the regression lock for that.
    use super::*;
    use core::mem::{align_of, size_of};

    #[test]
    fn texture_format_layout() {
        assert_eq!(size_of::<TextureFormat>(), 4);
        assert_eq!(align_of::<TextureFormat>(), 4);
    }

    #[test]
    fn texture_format_discriminants_are_pinned() {
        // Every variant's discriminant value IS the wire contract.
        assert_eq!(TextureFormat::Rgba8Unorm as u32, 0);
        assert_eq!(TextureFormat::Rgba8UnormSrgb as u32, 1);
        assert_eq!(TextureFormat::Bgra8Unorm as u32, 2);
        assert_eq!(TextureFormat::Bgra8UnormSrgb as u32, 3);
        assert_eq!(TextureFormat::Rgba16Float as u32, 4);
        assert_eq!(TextureFormat::Rgba32Float as u32, 5);
        assert_eq!(TextureFormat::Nv12 as u32, 6);
        assert_eq!(TextureFormat::R8Unorm as u32, 7);
        assert_eq!(TextureFormat::R16Float as u32, 8);
        assert_eq!(TextureFormat::R32Float as u32, 9);
        assert_eq!(TextureFormat::Rg16Float as u32, 10);
        assert_eq!(TextureFormat::Depth32Float as u32, 11);
        assert_eq!(TextureFormat::Bc7Unorm as u32, 12);
        assert_eq!(TextureFormat::Bc5Unorm as u32, 13);
    }

    #[test]
    fn texture_usages_layout() {
        // `#[repr(transparent)]` over `u32` — byte-equivalent to its
        // single inner field so adapter vtables can pass a bare
        // `u32` and the receiver can `TextureUsages::from_bits_truncate`
        // it back without copying. Size + align alone would also hold
        // under Rust's default single-field tuple layout, so these
        // asserts mostly lock against a future "second field added"
        // drift; the missing-`#[repr(transparent)]` regression itself
        // is caught at the workspace level by `cargo xtask
        // check-consumer-rhi-repr`. The bit-pattern test below is the
        // load-bearing wire-contract lock.
        assert_eq!(size_of::<TextureUsages>(), size_of::<u32>());
        assert_eq!(align_of::<TextureUsages>(), align_of::<u32>());
    }

    #[test]
    fn texture_usages_bit_pattern_is_pinned() {
        // The bit pattern IS the wire contract.
        assert_eq!(TextureUsages::NONE.bits(), 0);
        assert_eq!(TextureUsages::COPY_SRC.bits(), 1 << 0);
        assert_eq!(TextureUsages::COPY_DST.bits(), 1 << 1);
        assert_eq!(TextureUsages::TEXTURE_BINDING.bits(), 1 << 2);
        assert_eq!(TextureUsages::STORAGE_BINDING.bits(), 1 << 3);
        assert_eq!(TextureUsages::RENDER_ATTACHMENT.bits(), 1 << 4);
        assert_eq!(TextureUsages::DEPTH_ATTACHMENT.bits(), 1 << 5);
    }

    #[test]
    fn texture_usages_from_bits_truncate_drops_unknown_bits() {
        let known = TextureUsages::COPY_SRC | TextureUsages::COPY_DST;
        let with_unknown = TextureUsages::from_bits_truncate(known.bits() | 0xFFFF_0000);
        assert_eq!(with_unknown, known);
    }
}

#[cfg(test)]
mod texture_format_wire_name_tests {
    use super::TextureFormat;

    /// Every variant round-trips through the one wire spelling, so the
    /// engine's producer and every consumer parse cannot drift apart.
    #[test]
    fn every_texture_format_round_trips_through_its_wire_name() {
        for format in TextureFormat::EVERY_FORMAT {
            assert_eq!(
                TextureFormat::from_wire_name(format.wire_name()),
                Some(format)
            );
        }
        assert_eq!(TextureFormat::from_wire_name("Rgba8Unorm"), None);
    }

    /// The list every lookup walks names each format once, at its own
    /// discriminant, so no format is missing from a lookup.
    #[test]
    fn every_format_is_listed_once_at_its_discriminant() {
        for (index, format) in TextureFormat::EVERY_FORMAT.into_iter().enumerate() {
            assert_eq!(format as usize, index);
            assert_eq!(TextureFormat::from_repr_value(format as u32), Some(format));
        }
        assert_eq!(
            TextureFormat::from_repr_value(TextureFormat::EVERY_FORMAT.len() as u32),
            None
        );
    }

    /// Each one- and two-channel format has a host view of its own width,
    /// so its bytes are read as the channels it holds.
    #[test]
    fn the_one_and_two_channel_formats_have_host_views_of_their_width() {
        for format in [
            TextureFormat::R8Unorm,
            TextureFormat::R16Float,
            TextureFormat::R32Float,
            TextureFormat::Rg16Float,
        ] {
            let host_view = format.host_view_pixel_format().expect("a host view");
            assert_eq!(host_view.bits_per_pixel(), format.bytes_per_pixel() * 8);
        }
    }

    /// Only the transfer function goes: the same channels in the same order,
    /// and a format without one stays itself.
    #[test]
    fn a_format_without_its_srgb_encoding_keeps_its_channels_and_their_order() {
        for (format, expected) in [
            (TextureFormat::Rgba8UnormSrgb, TextureFormat::Rgba8Unorm),
            (TextureFormat::Bgra8UnormSrgb, TextureFormat::Bgra8Unorm),
            (TextureFormat::Rgba8Unorm, TextureFormat::Rgba8Unorm),
            (TextureFormat::Rgba16Float, TextureFormat::Rgba16Float),
        ] {
            assert_eq!(format.without_its_srgb_encoding(), expected);
        }
    }
}
