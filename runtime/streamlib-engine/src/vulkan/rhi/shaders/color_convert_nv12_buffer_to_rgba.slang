// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only
//
// NV12 / P010 buffer-source → RGBA storage-image-dest color converter.
//
// Compiled by build.rs once per variant:
//   - no macros: NV12 (one byte a sample) into an RGBA8 image.
//   - `P010_SAMPLES`: P010 (a little-endian 16-bit word a sample, its 10
//     bits in the high bits) — each sample is read as its 10-bit code
//     value, and the push constants carry the decode matrix re-expressed
//     for 10-bit codes (`ColorConverterPushConstants::
//     for_ten_bit_code_value_samples`), so the maths is the NV12 path's.
//   - `RGBA16F_OUTPUT`: into an RGBA16F image instead, keeping the
//     fractions a 10-bit source carries past 8 bits, and a code above
//     white or below black as a value above 1 or below 0.
//
// Bindings:
//   0 — `ycbcr_input`: the Y plane then the UV plane, packed in a uint32
//       array, little-endian byte order. Honors source-side row stride
//       padding via `plane0_stride_bytes` / `plane1_stride_bytes` /
//       `plane1_offset_bytes` — vivid + some UVC drivers report
//       stride > width even for the 1-byte-per-pixel NV12 Y plane.
//   1 — `rgba_output`: an RGBA8 (or RGBA16F) storage image.

import color_convert_common;

[[vk::binding(0, 0)]] StructuredBuffer<uint> ycbcr_input;
#ifdef RGBA16F_OUTPUT
[[vk::binding(1, 0)]] [format("rgba16f")] WTexture2D<float4> rgba_output;
#else
[[vk::binding(1, 0)]] [format("rgba8")] WTexture2D<float4> rgba_output;
#endif

[[vk::push_constant]] ConstantBuffer<ColorConverterPushConstants> pc;

#ifdef P010_SAMPLES
static const uint SAMPLE_BYTES = 2u;

// The 10-bit code value in the 16-bit word at `byte_offset` (even).
float read_sample(uint byte_offset) {
    uint word = (ycbcr_input[byte_offset >> 2u] >> (8u * (byte_offset & 2u))) & 0xFFFFu;
    return float(word >> 6u);
}
#else
static const uint SAMPLE_BYTES = 1u;

float read_sample(uint byte_offset) {
    return float((ycbcr_input[byte_offset >> 2u] >> (8u * (byte_offset & 3u))) & 0xFFu);
}
#endif

#ifdef RGBA16F_OUTPUT
// Each channel rounded to the nearest half float, ties to even, and kept in
// a float, so the store writes it unchanged: a storage write may convert by
// rounding towards zero, which past 1.0 — where a half float's step is 0.86
// of a 10-bit code — would cost up to that much, and `(64 + 876 v)` would no
// longer round back to the code.
float3 rounded_to_half_precision(float3 value) {
    uint3 bits = asuint(value);
    bits += 0x0FFFu + ((bits >> 13u) & 1u);
    return asfloat(bits & ~0x1FFFu);
}
#endif

[numthreads(16, 16, 1)]
void main(uint3 invocation : SV_DispatchThreadID) {
    uint2 pos = invocation.xy;
    if (pos.x >= pc.width || pos.y >= pc.height) return;

    // Y plane: stride may exceed width (V4L2 `bytesperline` padding).
    uint y_offset = pos.y * pc.plane0_stride_bytes + pos.x * SAMPLE_BYTES;
    float Y = read_sample(y_offset);

    // UV plane: interleaved (U, V) at half spatial resolution. Starts
    // at `plane1_offset_bytes` and uses `plane1_stride_bytes` row
    // stride — both come from V4L2, not derived from width.
    uint uv_offset = pc.plane1_offset_bytes
                   + (pos.y >> 1u) * pc.plane1_stride_bytes
                   + (pos.x & ~1u) * SAMPLE_BYTES;
    float U = read_sample(uv_offset);
    float V = read_sample(uv_offset + SAMPLE_BYTES);

#ifdef RGBA16F_OUTPUT
    float3 rgb = convert_color_keeping_out_of_range(float3(Y, U, V), pc);
    rgba_output.Store(pos, float4(rounded_to_half_precision(rgb), 1.0));
#else
    rgba_output.Store(pos, float4(convert_color(float3(Y, U, V), pc), 1.0));
#endif
}
