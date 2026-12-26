// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A surface-share `check_out` answer, read into typed fields: which handles are
//! plane memory and which are timeline semaphores, what resource the surface
//! is, and its extent, layout facts and the handle type its memory crossed
//! as.

use crate::check_out_answer::{
    current_image_layout_of_a_texture_check_out, format_wire_name_of_a_check_out,
    layout_publish_answered, registration_states, release_check_out_answered,
    required_positive_u32_check_out_metadata_field, vk_image_usage_of_a_texture_check_out,
    whether_the_process_asking_acquired_it_to_write,
};
use crate::{
    MAX_SURFACE_SHARE_HANDLES, OwnedSurfaceShareHandle, SurfaceShareConnection,
    refusal_the_surface_share_service_answered, resource_type_of_a_check_out,
    send_request_with_handles,
};

/// The handles a `check_out` answer delivered, split into plane memory and the
/// trailing timeline semaphores the registration states it carries.
pub struct SurfaceShareCheckOutHandles {
    pub plane_handles: Vec<OwnedSurfaceShareHandle>,
    pub produce_done_handle: Option<OwnedSurfaceShareHandle>,
    pub consume_done_handle: Option<OwnedSurfaceShareHandle>,
}

/// The handle type a checked-out pixel buffer's memory crossed as.
pub enum CheckedOutPixelBufferMemory {
    /// DMA-BUF planes, one fd per plane.
    #[cfg(target_os = "linux")]
    DmaBuf {
        plane_fds: Vec<OwnedSurfaceShareHandle>,
    },
    /// One OPAQUE_FD allocation, imported at the memory type index the
    /// exporter allocated from, on the GPU the exporter named.
    OpaqueHandle {
        memory_handle: OwnedSurfaceShareHandle,
        vk_memory_type_index: u32,
        exporting_device_uuid: [u8; 16],
    },
}

/// A checked-out pixel buffer: its layout facts and its memory's handles.
pub struct CheckedOutPixelBuffer {
    pub width: u32,
    pub height: u32,
    /// The wire name of the pixel format (`"rgba32"`, `"bgra32"`, …).
    pub format_wire_name: String,
    pub plane_sizes: Vec<u64>,
    /// The allocation's row pitch, padding included.
    pub bytes_per_row: u64,
    pub memory: CheckedOutPixelBufferMemory,
}

/// The surface-share field a registration states its pixel planes' row
/// pitches in, first plane first.
pub const SURFACE_SHARE_PIXEL_PLANE_STRIDES_FIELD: &str = "pixel_plane_strides";

/// The first plane's row pitch a registration states, padding included;
/// `None` when it states no plane layout.
fn first_pixel_plane_stride_a_registration_states(response: &serde_json::Value) -> Option<u64> {
    response
        .get(SURFACE_SHARE_PIXEL_PLANE_STRIDES_FIELD)?
        .as_array()?
        .first()?
        .as_u64()
        .filter(|&stride| stride > 0)
}

impl SurfaceShareCheckOutHandles {
    /// Split `received_handles` into plane handles and the trailing timeline handles the
    /// `has_produce_done_fd` / `has_consume_done_fd` of the message they came with state, a
    /// check-out's answer or a registration.
    pub fn split_off_the_timeline_handles(
        response: &serde_json::Value,
        received_handles: Vec<OwnedSurfaceShareHandle>,
    ) -> Result<Self, String> {
        let has_produce_done_fd = registration_states(response, "has_produce_done_fd");
        let has_consume_done_fd = registration_states(response, "has_consume_done_fd");
        let trailing_timeline_handle_count =
            usize::from(has_produce_done_fd) + usize::from(has_consume_done_fd);
        if received_handles.len() < trailing_timeline_handle_count + 1 {
            return Err(format!(
                "the message carried {} handles, fewer than the {} its metadata promises",
                received_handles.len(),
                trailing_timeline_handle_count + 1,
            ));
        }
        let mut plane_handles = received_handles;
        let mut trailing_timeline_handles = plane_handles
            .split_off(plane_handles.len() - trailing_timeline_handle_count)
            .into_iter();
        let produce_done_handle = has_produce_done_fd
            .then(|| trailing_timeline_handles.next())
            .flatten();
        let consume_done_handle = has_consume_done_fd
            .then(|| trailing_timeline_handles.next())
            .flatten();
        Ok(Self {
            plane_handles,
            produce_done_handle,
            consume_done_handle,
        })
    }
}

impl CheckedOutPixelBuffer {
    /// Read a pixel buffer's `check_out` answer and its plane handles.
    pub fn from_check_out(
        surface_id: &str,
        response: &serde_json::Value,
        plane_handles: Vec<OwnedSurfaceShareHandle>,
    ) -> Result<Self, String> {
        let delivered_plane_handle_count = plane_handles.len();
        let memory = match response
            .get("handle_type")
            .and_then(|value| value.as_str())
            .unwrap_or("dma_buf")
        {
            #[cfg(target_os = "linux")]
            "dma_buf" => CheckedOutPixelBufferMemory::DmaBuf {
                plane_fds: plane_handles,
            },
            "opaque_fd" => {
                let [memory_handle] = <[OwnedSurfaceShareHandle; 1]>::try_from(plane_handles)
                    .map_err(|delivered: Vec<OwnedSurfaceShareHandle>| {
                        format!(
                            "pixel buffer {surface_id:?} is registered as opaque_fd with {} \
                             planes; an OPAQUE_FD pixel buffer imports as one allocation at its \
                             stated memory type index, so only a single-plane one is accepted",
                            delivered.len()
                        )
                    })?;
                let registered_subject = format!("opaque_fd pixel buffer {surface_id:?}");
                CheckedOutPixelBufferMemory::OpaqueHandle {
                    memory_handle,
                    vk_memory_type_index:
                        memory_type_index_stated_by_an_opaque_handle_registration(
                            &registered_subject,
                            response,
                        )?,
                    exporting_device_uuid: exporting_device_uuid_stated_by_a_registration(
                        &registered_subject,
                        response,
                    )?,
                }
            }
            other => {
                return Err(format!(
                    "pixel buffer {surface_id:?} is registered with handle type {other:?}, \
                     which this consumer does not know; a pixel buffer crosses as dma_buf or \
                     opaque_fd"
                ));
            }
        };
        let width = required_positive_u32_check_out_metadata_field(response, surface_id, "width")?;
        let height =
            required_positive_u32_check_out_metadata_field(response, surface_id, "height")?;
        let format_wire_name = response
            .get("format")
            .and_then(|value| value.as_str())
            .unwrap_or("unknown")
            .to_string();
        let plane_sizes = plane_u64_array_check_out_metadata_field(response, "plane_sizes");
        if plane_sizes.len() != delivered_plane_handle_count {
            return Err(format!(
                "check_out of {surface_id:?} returned {delivered_plane_handle_count} plane handles but {} \
                 plane sizes",
                plane_sizes.len(),
            ));
        }
        let plane0_size = plane_sizes.first().copied().unwrap_or(0);
        let bytes_per_row = match first_pixel_plane_stride_a_registration_states(response) {
            Some(stated_first_plane_stride) => stated_first_plane_stride,
            None => {
                if plane0_size == 0 || !plane0_size.is_multiple_of(u64::from(height)) {
                    return Err(format!(
                        "surface {surface_id:?} reports plane size {plane0_size}, not a whole \
                         number of {height} rows"
                    ));
                }
                plane0_size / u64::from(height)
            }
        };
        Ok(Self {
            width,
            height,
            format_wire_name,
            bytes_per_row,
            plane_sizes,
            memory,
        })
    }
}

/// The handle type a checked-out texture's memory crossed as. Either way the
/// whole image travels as one memory fd.
pub enum CheckedOutTextureMemory {
    /// A DMA-BUF with an explicit DRM format modifier, its planes at the
    /// stated offsets and row pitches.
    #[cfg(target_os = "linux")]
    DmaBuf {
        memory_fd: OwnedSurfaceShareHandle,
        drm_format_modifier: u64,
        plane_offsets: Vec<u64>,
        plane_strides: Vec<u64>,
    },
    /// One OPAQUE_FD allocation, imported at the memory type index the
    /// exporter allocated from, on the GPU the exporter named.
    OpaqueHandle {
        memory_handle: OwnedSurfaceShareHandle,
        vk_memory_type_index: u32,
        exporting_device_uuid: [u8; 16],
    },
    /// A shared Direct3D 11 texture, which a window on the graphics card the
    /// exporter named opens. No Vulkan timeline guards it: the exporter
    /// answers once its writes have completed.
    #[cfg(target_os = "windows")]
    D3d11Texture {
        texture_handle: OwnedSurfaceShareHandle,
        exporting_device_uuid: [u8; 16],
    },
}

/// A checked-out texture: the image its registration describes and its
/// memory's handle.
pub struct CheckedOutTexture {
    pub width: u32,
    pub height: u32,
    /// The wire name of the texture format (`"rgba8_unorm"`, …).
    pub format_wire_name: String,
    pub allocation_byte_size: u64,
    /// The `VkImageLayout` its last user published, `UNDEFINED` (0) when
    /// none has.
    pub current_image_layout: i32,
    pub vk_image_usage_flags: u32,
    /// Whether the process that checked it out acquired the texture to write
    /// it, so that it may be drawn into here; `None` where the answer does not
    /// state it.
    pub the_process_asking_acquired_it_to_write: Option<bool>,
    pub memory: CheckedOutTextureMemory,
    /// The producer's produce-done timeline, when the registration carries one.
    pub produce_done_timeline_handle: Option<OwnedSurfaceShareHandle>,
    /// The consumers' consume-done timeline, when the registration carries one.
    pub consume_done_timeline_handle: Option<OwnedSurfaceShareHandle>,
}

impl CheckedOutTexture {
    /// Read a texture's `check_out` answer and its plane handles.
    pub fn from_check_out(
        surface_id: &str,
        response: &serde_json::Value,
        plane_handles: Vec<OwnedSurfaceShareHandle>,
    ) -> Result<Self, String> {
        let width = required_positive_u32_check_out_metadata_field(response, surface_id, "width")?;
        let height =
            required_positive_u32_check_out_metadata_field(response, surface_id, "height")?;
        let format_wire_name = format_wire_name_of_a_check_out(response);
        let allocation_byte_size = response
            .get("vk_image_allocation_size")
            .and_then(|value| value.as_u64())
            .filter(|size| *size > 0)
            .ok_or_else(|| {
                format!(
                    "texture {surface_id:?} was registered without its allocation byte size; \
                     binding imported memory of unknown extent reads past the allocation \
                     instead of failing here"
                )
            })?;
        let current_image_layout =
            current_image_layout_of_a_texture_check_out(surface_id, response)?;
        let vk_image_usage_flags = vk_image_usage_of_a_texture_check_out(response);
        let [memory_handle] =
            <[OwnedSurfaceShareHandle; 1]>::try_from(plane_handles).map_err(|delivered: Vec<OwnedSurfaceShareHandle>| {
                format!(
                    "texture {surface_id:?} arrived with {} handles; a texture checkout carries its \
                 memory as exactly one",
                    delivered.len()
                )
            })?;
        let memory = match response
            .get("handle_type")
            .and_then(|value| value.as_str())
            .unwrap_or("dma_buf")
        {
            #[cfg(target_os = "linux")]
            "dma_buf" => {
                let drm_format_modifier = response
                    .get("drm_format_modifier")
                    .and_then(|value| value.as_u64())
                    .unwrap_or(0);
                if drm_format_modifier == 0 {
                    return Err(format!(
                        "texture {surface_id:?} was registered without an explicit DRM \
                         modifier: its image layout is driver-opaque and no other process can \
                         reconstruct it"
                    ));
                }
                CheckedOutTextureMemory::DmaBuf {
                    memory_fd: memory_handle,
                    drm_format_modifier,
                    plane_offsets: plane_u64_array_check_out_metadata_field(
                        response,
                        "plane_offsets",
                    ),
                    plane_strides: plane_u64_array_check_out_metadata_field(
                        response,
                        "plane_strides",
                    ),
                }
            }
            "opaque_fd" => {
                let registered_subject = format!("opaque_fd texture {surface_id:?}");
                CheckedOutTextureMemory::OpaqueHandle {
                    memory_handle,
                    vk_memory_type_index:
                        memory_type_index_stated_by_an_opaque_handle_registration(
                            &registered_subject,
                            response,
                        )?,
                    exporting_device_uuid: exporting_device_uuid_stated_by_a_registration(
                        &registered_subject,
                        response,
                    )?,
                }
            }
            #[cfg(target_os = "windows")]
            "d3d11_texture" => CheckedOutTextureMemory::D3d11Texture {
                texture_handle: memory_handle,
                exporting_device_uuid: exporting_device_uuid_stated_by_a_registration(
                    &format!("Direct3D 11 texture {surface_id:?}"),
                    response,
                )?,
            },
            other => {
                return Err(format!(
                    "texture {surface_id:?} is registered with handle type {other:?}, which \
                     this consumer does not know"
                ));
            }
        };
        Ok(Self {
            width,
            height,
            format_wire_name,
            allocation_byte_size,
            current_image_layout,
            vk_image_usage_flags,
            the_process_asking_acquired_it_to_write:
                whether_the_process_asking_acquired_it_to_write(response),
            memory,
            produce_done_timeline_handle: None,
            consume_done_timeline_handle: None,
        })
    }
}

/// A checked-out surface, read as the resource its registration names.
pub enum CheckedOutSurface {
    PixelBuffer(CheckedOutPixelBuffer),
    Texture(CheckedOutTexture),
}

/// Claim `surface_id` against producer reuse and read it as the pixel buffer
/// or texture it is registered as. The claim holds until
/// [`release_check_out_on_surface_share`] on the same connection, or until the
/// connection closes.
pub fn check_out_surface_on_surface_share(
    surface_share_connection: &SurfaceShareConnection,
    surface_id: &str,
) -> Result<CheckedOutSurface, String> {
    let (response, received_handles) = send_request_with_handles(
        surface_share_connection,
        &serde_json::json!({"op": "check_out", "surface_id": surface_id}),
        &[],
        MAX_SURFACE_SHARE_HANDLES,
    )
    .map_err(|request_failure| format!("check_out of {surface_id:?}: {request_failure}"))?;
    if let Some(refusal) = refusal_the_surface_share_service_answered(&response) {
        return Err(format!(
            "the surface-share service refused check_out of {surface_id:?}: {refusal}"
        ));
    }
    let check_out_handles =
        SurfaceShareCheckOutHandles::split_off_the_timeline_handles(&response, received_handles)
            .map_err(|refusal| format!("check_out of {surface_id:?}: {refusal}"))?;
    match resource_type_of_a_check_out(&response) {
        "pixel_buffer" => CheckedOutPixelBuffer::from_check_out(
            surface_id,
            &response,
            check_out_handles.plane_handles,
        )
        .map(CheckedOutSurface::PixelBuffer),
        "texture" => {
            let mut texture = CheckedOutTexture::from_check_out(
                surface_id,
                &response,
                check_out_handles.plane_handles,
            )?;
            texture.produce_done_timeline_handle = check_out_handles.produce_done_handle;
            texture.consume_done_timeline_handle = check_out_handles.consume_done_handle;
            Ok(CheckedOutSurface::Texture(texture))
        }
        other => Err(format!(
            "surface {surface_id:?} is registered as resource type {other:?}; a pixel buffer or \
             a texture is read here"
        )),
    }
}

/// Check out `surface_id`, refusing one registered as anything but a texture.
pub fn check_out_texture_on_surface_share(
    surface_share_connection: &SurfaceShareConnection,
    surface_id: &str,
) -> Result<CheckedOutTexture, String> {
    match check_out_surface_on_surface_share(surface_share_connection, surface_id)? {
        CheckedOutSurface::Texture(checked_out) => Ok(checked_out),
        CheckedOutSurface::PixelBuffer(_) => Err(format!(
            "surface {surface_id:?} checked out as a pixel buffer, not a texture"
        )),
    }
}

/// Publish the `VkImageLayout` a checked-out texture was left in, so its next
/// reader's acquire barrier names the right source layout.
pub fn publish_image_layout_on_surface_share(
    surface_share_connection: &SurfaceShareConnection,
    surface_id: &str,
    current_image_layout: i32,
) -> Result<(), String> {
    let (response, _no_handles) = send_request_with_handles(
        surface_share_connection,
        &serde_json::json!({
            "op": "update_layout",
            "surface_id": surface_id,
            "current_image_layout": current_image_layout,
        }),
        &[],
        0,
    )
    .map_err(|request_failure| format!("update_layout of {surface_id:?}: {request_failure}"))?;
    layout_publish_answered(surface_id, &response)
}

/// Let go of one claim on `surface_id`, freeing its slot for its producer.
pub fn release_check_out_on_surface_share(
    surface_share_connection: &SurfaceShareConnection,
    surface_id: &str,
) -> Result<(), String> {
    let (response, _no_handles) = send_request_with_handles(
        surface_share_connection,
        &serde_json::json!({"op": "release_check_out", "surface_id": surface_id}),
        &[],
        0,
    )
    .map_err(|request_failure| format!("release_check_out of {surface_id:?}: {request_failure}"))?;
    release_check_out_answered(surface_id, &response)
}

fn plane_u64_array_check_out_metadata_field(response: &serde_json::Value, field: &str) -> Vec<u64> {
    response
        .get(field)
        .and_then(|value| value.as_array())
        .map(|entries| entries.iter().filter_map(|entry| entry.as_u64()).collect())
        .unwrap_or_default()
}

/// An OPAQUE_FD import must bind the memory type index the exporter
/// allocated from; a guess binds the wrong memory instead of failing.
fn memory_type_index_stated_by_an_opaque_handle_registration(
    registered_subject: &str,
    registration: &serde_json::Value,
) -> Result<u32, String> {
    registration
        .get("vk_memory_type_index")
        .and_then(serde_json::Value::as_u64)
        .and_then(|index| u32::try_from(index).ok())
        .ok_or_else(|| {
            format!(
                "{registered_subject} was registered without a usable vk_memory_type_index; an \
                 OPAQUE_FD import must bind the memory type index the exporter allocated from, \
                 and guessing one binds the wrong memory instead of failing"
            )
        })
}

fn exporting_device_uuid_stated_by_a_registration(
    registered_subject: &str,
    registration: &serde_json::Value,
) -> Result<[u8; 16], String> {
    let as_hex = registration
        .get("exporting_device_uuid")
        .and_then(|value| value.as_str())
        .ok_or_else(|| {
            format!(
                "{registered_subject} was registered without its exporting device UUID; \
                 importing onto the wrong GPU of a multi-GPU rig reads the wrong memory \
                 instead of failing here"
            )
        })?;
    device_uuid_of_its_hex_spelling(as_hex)
        .ok_or_else(|| format!("{registered_subject} names a malformed device UUID {as_hex:?}"))
}

/// A 16-byte device UUID spelled as 32 hex digits.
pub fn device_uuid_of_its_hex_spelling(as_hex: &str) -> Option<[u8; 16]> {
    if as_hex.len() != 32 {
        return None;
    }
    let mut device_uuid = [0u8; 16];
    for (byte_index, byte) in device_uuid.iter_mut().enumerate() {
        *byte = u8::from_str_radix(as_hex.get(byte_index * 2..byte_index * 2 + 2)?, 16).ok()?;
    }
    Some(device_uuid)
}

#[cfg(test)]
mod tests;
