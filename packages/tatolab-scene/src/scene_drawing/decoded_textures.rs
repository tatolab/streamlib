// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A texture file decoded to the texels a drawing holds: eight bits a channel from a PNG or
//! JPEG, 16-bit floats from an OpenEXR or Radiance HDR image, or why it cannot be.

use super::{DrawnTexture, TextureTexels};

/// The largest finite 16-bit float; a brighter value is held as it.
const BRIGHTEST_HALF: f32 = 65504.0;

/// The texture at `resolved` decoded, or why it cannot be read or decoded.
pub(super) fn decoded_texture(resolved: &str) -> Result<DrawnTexture, String> {
    let bytes = texture_bytes(resolved)?;
    let (width, height, texels) =
        if matches!(image::guess_format(&bytes), Ok(image::ImageFormat::OpenExr)) {
            let (width, height, rgba) = openexr_rgba(&bytes)?;
            (width, height, TextureTexels::Rgba16Float(halves_of(rgba)))
        } else {
            let image = image::load_from_memory(&bytes)
                .map_err(|error| format!("its image cannot be decoded: {error}"))?;
            let (width, height) = (image.width(), image.height());
            let texels = match image {
                image::DynamicImage::ImageRgb32F(_) | image::DynamicImage::ImageRgba32F(_) => {
                    TextureTexels::Rgba16Float(halves_of(image.into_rgba32f().into_raw()))
                }
                _ => TextureTexels::Rgba8(image.into_rgba8().into_raw().into()),
            };
            (width, height, texels)
        };
    Ok(DrawnTexture {
        path: resolved.to_owned(),
        width,
        height,
        is_opaque: texels.are_opaque(),
        texels,
    })
}

/// `floats` as the bits of 16-bit floats, a value past the largest one held as it and a NaN,
/// which would spread through every filter that reads it, as 0.
fn halves_of(floats: Vec<f32>) -> std::sync::Arc<[u16]> {
    floats
        .into_iter()
        .map(|channel| {
            let finite = if channel.is_nan() { 0.0 } else { channel };
            half::f16::from_f32(finite.clamp(-BRIGHTEST_HALF, BRIGHTEST_HALF)).to_bits()
        })
        .collect()
}

/// The first flat layer of an OpenEXR image at its largest level, as RGBA floats: its R, G and
/// B channels, or its luminance channel `Y` in all three, with its `A` channel or opaque. It is
/// decoded on the calling thread alone.
fn openexr_rgba(bytes: &[u8]) -> Result<(u32, u32, Vec<f32>), String> {
    use exr::prelude::{ReadChannels as _, ReadLayers as _};
    let image = exr::prelude::read()
        .no_deep_data()
        .largest_resolution_level()
        .all_channels()
        .first_valid_layer()
        .all_attributes()
        .non_parallel()
        .from_buffered(std::io::Cursor::new(bytes))
        .map_err(|error| format!("its image cannot be decoded: {error}"))?;
    let layer = image.layer_data;
    let (width, height) = (layer.size.width(), layer.size.height());
    let texel_count = width * height;
    let channels = &layer.channel_data.list;
    let channel = |name: &str| {
        channels
            .iter()
            .find(|channel| channel.name.eq(name))
            .map(|channel| &channel.sample_data)
    };
    let color = match (channel("R"), channel("G"), channel("B")) {
        (Some(red), Some(green), Some(blue)) => [red, green, blue],
        _ => match channel("Y") {
            Some(gray) => [gray; 3],
            None => {
                let names: Vec<String> = channels
                    .iter()
                    .map(|channel| channel.name.to_string())
                    .collect();
                return Err(format!(
                    "its OpenEXR image holds the channels {names:?}, and a texture reads R, G \
                     and B, or one luminance channel Y"
                ));
            }
        },
    };
    let alpha = channel("A");
    if color
        .iter()
        .chain(alpha.iter())
        .any(|samples| samples.len() != texel_count)
    {
        return Err(
            "its OpenEXR image subsamples a channel, and a texture reads one sample of each \
             channel per texel"
                .to_owned(),
        );
    }
    let [red, green, blue] = color.map(|samples| samples.values_as_f32().collect::<Vec<_>>());
    let alpha: Vec<f32> = alpha.map_or_else(
        || vec![1.0; texel_count],
        |samples| samples.values_as_f32().collect(),
    );
    let mut rgba = Vec::with_capacity(texel_count * 4);
    for texel in 0..texel_count {
        rgba.extend([red[texel], green[texel], blue[texel], alpha[texel]]);
    }
    Ok((width as u32, height as u32, rgba))
}

/// The bytes of the texture at `resolved`: a file, or `package.usdz[inner/path.png]` for one
/// inside a package; or why they cannot be read.
fn texture_bytes(resolved: &str) -> Result<Vec<u8>, String> {
    if let Some(inside) = resolved.strip_suffix(']')
        && let Some((package, inner)) = inside.split_once('[')
    {
        let mut archive = openusd::usdz::Archive::open(package)
            .map_err(|error| format!("its package cannot be opened: {error}"))?;
        return archive
            .entry(inner)
            .map(|buffer| buffer.to_vec())
            .map_err(|error| format!("its package holds no readable {inner}: {error}"));
    }
    std::fs::read(resolved).map_err(|error| format!("its file cannot be read: {error}"))
}
