// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The host's own copies of the textures CEF paints pages into. CEF takes its texture back as the
//! paint call returns and asks that no handle to one be kept, so each paint is copied, on the
//! graphics card, into a texture of the tab's that its node keeps open.

use std::cell::RefCell;
use std::os::windows::io::AsRawHandle as _;
use std::os::windows::io::{AsHandle as _, BorrowedHandle, FromRawHandle as _, OwnedHandle};
use std::time::Duration;

use windows::Win32::Foundation::{HANDLE, HMODULE, WAIT_OBJECT_0};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_BOX,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_FENCE_FLAG_NONE, D3D11_RESOURCE_MISC_SHARED,
    D3D11_RESOURCE_MISC_SHARED_NTHANDLE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT, D3D11CreateDevice, ID3D11Device5, ID3D11DeviceContext4, ID3D11Fence,
    ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_SHARED_RESOURCE_READ, DXGI_SHARED_RESOURCE_WRITE, IDXGIAdapter1,
    IDXGIFactory1, IDXGIResource1,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::{Interface as _, PCWSTR};

/// How long the graphics card has to copy one paint before the paint is dropped.
const PAINT_COPY_BUDGET: Duration = Duration::from_millis(100);

thread_local! {
    /// The graphics card CEF paints on, found at the first paint and again after it is lost. CEF
    /// paints every page on one thread, the only one a Direct3D 11 context is used from.
    static GRAPHICS_CARD_CEF_PAINTS_ON: RefCell<Option<GraphicsCardCefPaintsOn>> =
        const { RefCell::new(None) };
}

/// A Direct3D 11 device of the host's own on the graphics card CEF's textures open on.
struct GraphicsCardCefPaintsOn {
    device: ID3D11Device5,
    context: ID3D11DeviceContext4,
    copies_completed: ID3D11Fence,
    a_copy_completed: OwnedHandle,
    last_copy_submitted: u64,
}

impl GraphicsCardCefPaintsOn {
    /// The first graphics card `painted_texture` opens on, with the texture opened there.
    fn found_by(painted_texture: HANDLE) -> Result<(Self, ID3D11Texture2D), String> {
        // SAFETY: plain COM calls.
        let graphics_cards = unsafe {
            let factory: IDXGIFactory1 = CreateDXGIFactory1()
                .map_err(|failure| format!("the graphics cards cannot be listed: {failure}"))?;
            (0..).map_while(move |index| factory.EnumAdapters1(index).ok())
        };
        let mut refusals = Vec::new();
        for graphics_card in graphics_cards {
            let opened = Self::on(&graphics_card)
                .and_then(|this| this.open(painted_texture).map(|texture| (this, texture)));
            match opened {
                Ok(found) => return Ok(found),
                Err(refusal) => refusals.push(refusal.to_string()),
            }
        }
        Err(format!(
            "the texture CEF painted opens on none of this machine's {} graphics cards: {}",
            refusals.len(),
            refusals.join("; ")
        ))
    }

    fn on(graphics_card: &IDXGIAdapter1) -> windows::core::Result<Self> {
        let mut device = None;
        let mut context = None;
        // SAFETY: plain COM and event calls, whose out pointers live past them; the event is this
        // function's to close.
        unsafe {
            D3D11CreateDevice(
                graphics_card,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            let device: ID3D11Device5 = device.ok_or_else(windows::core::Error::empty)?.cast()?;
            let mut copies_completed = None;
            device.CreateFence(0, D3D11_FENCE_FLAG_NONE, &mut copies_completed)?;
            Ok(Self {
                device,
                context: context.ok_or_else(windows::core::Error::empty)?.cast()?,
                copies_completed: copies_completed.ok_or_else(windows::core::Error::empty)?,
                a_copy_completed: OwnedHandle::from_raw_handle(
                    CreateEventW(None, false, false, PCWSTR::null())?.0,
                ),
                last_copy_submitted: 0,
            })
        }
    }

    fn open(&self, painted_texture: HANDLE) -> windows::core::Result<ID3D11Texture2D> {
        // SAFETY: a plain COM call, which refuses a handle to anything but a shared texture.
        unsafe { self.device.OpenSharedResource1(painted_texture) }
    }

    /// Copy the top left `width` by `height` texels of `painted` over the whole of `copy`, and
    /// return once the graphics card has.
    fn copy_and_wait(
        &mut self,
        painted: &ID3D11Texture2D,
        copy: &ID3D11Texture2D,
        (width, height): (u32, u32),
    ) -> Result<(), String> {
        self.last_copy_submitted += 1;
        let this_copy = self.last_copy_submitted;
        let the_extent = D3D11_BOX {
            left: 0,
            top: 0,
            front: 0,
            right: width,
            bottom: height,
            back: 1,
        };
        // SAFETY: both textures are this device's and hold the extent, and the event outlives the
        // fence that sets it.
        unsafe {
            self.context
                .CopySubresourceRegion(copy, 0, 0, 0, 0, painted, 0, Some(&the_extent));
            self.context
                .Signal(&self.copies_completed, this_copy)
                .map_err(|failure| format!("a paint's copy was not submitted: {failure}"))?;
            self.context.Flush();
            self.device
                .GetDeviceRemovedReason()
                .map_err(|reason| format!("the graphics card was lost: {reason}"))?;
            let a_copy_completed = HANDLE(self.a_copy_completed.as_raw_handle());
            while self.copies_completed.GetCompletedValue() < this_copy {
                self.copies_completed
                    .SetEventOnCompletion(this_copy, a_copy_completed)
                    .map_err(|failure| format!("a paint's copy cannot be waited for: {failure}"))?;
                if WaitForSingleObject(a_copy_completed, PAINT_COPY_BUDGET.as_millis() as u32)
                    != WAIT_OBJECT_0
                {
                    return Err(format!(
                        "the graphics card did not copy a paint within {PAINT_COPY_BUDGET:?}"
                    ));
                }
            }
        }
        Ok(())
    }
}

/// One texture a tab's paints are copied into.
struct CopyOfAPaintedTexture {
    shared_texture_number: u64,
    texture: ID3D11Texture2D,
    handle: OwnedHandle,
    /// The paint it holds, until the node has read it.
    held_for_painted_texture_number: Option<u64>,
}

/// A paint, copied and ready for the node to read.
pub struct PaintedTextureCopied<'copies> {
    pub shared_texture_number: u64,
    /// Opens the copy in any process on the same graphics card.
    pub handle: BorrowedHandle<'copies>,
    /// A pixel format wire name.
    pub pixel_format: &'static str,
}

/// Why a paint was not copied.
#[derive(Debug)]
pub enum PaintNotCopied {
    /// What CEF painted cannot be copied, and the graphics card is as it was.
    ThePaintIsUnusable(String),
    /// The graphics card is looked for again at the next paint.
    TheGraphicsCardFailed(String),
}

impl std::fmt::Display for PaintNotCopied {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ThePaintIsUnusable(refusal) | Self::TheGraphicsCardFailed(refusal) => {
                formatter.write_str(refusal)
            }
        }
    }
}

/// The copies made on one graphics card in one format; they are let go when either is another.
struct CopiesInOneFormat {
    device: ID3D11Device5,
    format: DXGI_FORMAT,
    copies: Vec<CopyOfAPaintedTexture>,
}

/// The textures one tab's paints are copied into in turn, made as they are first needed.
pub struct CopiesOfPaintedTextures {
    width: u32,
    height: u32,
    most_copies: usize,
    made: Option<CopiesInOneFormat>,
    next_shared_texture_number: u64,
}

impl CopiesOfPaintedTextures {
    /// At most `most_copies` textures of `width` by `height`.
    pub fn of_a_tab(width: u32, height: u32, most_copies: usize) -> Self {
        Self {
            width,
            height,
            most_copies,
            made: None,
            next_shared_texture_number: 1,
        }
    }

    /// Copy what CEF painted into `painted_texture` as `painted_texture_number`, into a texture the
    /// node is not reading. `None` while it reads every one.
    pub fn copy(
        &mut self,
        painted_texture: HANDLE,
        painted_texture_number: u64,
    ) -> Result<Option<PaintedTextureCopied<'_>>, PaintNotCopied> {
        GRAPHICS_CARD_CEF_PAINTS_ON.with_borrow_mut(|graphics_card| {
            let copied = self.copy_on(graphics_card, painted_texture, painted_texture_number);
            if matches!(copied, Err(PaintNotCopied::TheGraphicsCardFailed(_))) {
                *graphics_card = None;
            }
            copied
        })
    }

    fn copy_on(
        &mut self,
        known_graphics_card: &mut Option<GraphicsCardCefPaintsOn>,
        painted_texture: HANDLE,
        painted_texture_number: u64,
    ) -> Result<Option<PaintedTextureCopied<'_>>, PaintNotCopied> {
        let opened_on_the_known_card = known_graphics_card
            .as_ref()
            .and_then(|known| known.open(painted_texture).ok());
        let (graphics_card, painted) = match (known_graphics_card, opened_on_the_known_card) {
            (Some(known), Some(painted)) => (known, painted),
            (known_graphics_card, _) => {
                let (found, painted) = GraphicsCardCefPaintsOn::found_by(painted_texture)
                    .map_err(PaintNotCopied::ThePaintIsUnusable)?;
                (known_graphics_card.insert(found), painted)
            }
        };
        let mut painted_description = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: a plain COM call, whose out pointer lives past it.
        unsafe { painted.GetDesc(&mut painted_description) };
        let format = painted_description.Format;
        let pixel_format = match format {
            DXGI_FORMAT_B8G8R8A8_UNORM => "bgra32",
            DXGI_FORMAT_R8G8B8A8_UNORM => "rgba32",
            other => {
                return Err(PaintNotCopied::ThePaintIsUnusable(format!(
                    "CEF painted a texture of DXGI format {}",
                    other.0
                )));
            }
        };
        if painted_description.Width < self.width || painted_description.Height < self.height {
            return Err(PaintNotCopied::ThePaintIsUnusable(format!(
                "CEF painted a {}x{} texture for a {}x{} page",
                painted_description.Width, painted_description.Height, self.width, self.height
            )));
        }
        let extent = (self.width, self.height);
        let Some(copy) = self
            .one_the_node_is_not_reading(&graphics_card.device, format)
            .map_err(PaintNotCopied::TheGraphicsCardFailed)?
        else {
            return Ok(None);
        };
        graphics_card
            .copy_and_wait(&painted, &copy.texture, extent)
            .map_err(PaintNotCopied::TheGraphicsCardFailed)?;
        copy.held_for_painted_texture_number = Some(painted_texture_number);
        Ok(Some(PaintedTextureCopied {
            shared_texture_number: copy.shared_texture_number,
            handle: copy.handle.as_handle(),
            pixel_format,
        }))
    }

    fn one_the_node_is_not_reading(
        &mut self,
        device: &ID3D11Device5,
        format: DXGI_FORMAT,
    ) -> Result<Option<&mut CopyOfAPaintedTexture>, String> {
        let made = self
            .made
            .take_if(|made| made.device == *device && made.format == format)
            .unwrap_or_else(|| CopiesInOneFormat {
                device: device.clone(),
                format,
                copies: Vec::new(),
            });
        let copies = &mut self.made.insert(made).copies;
        let free = copies
            .iter()
            .position(|copy| copy.held_for_painted_texture_number.is_none());
        if let Some(index) = free {
            return Ok(copies.get_mut(index));
        }
        if copies.len() == self.most_copies {
            return Ok(None);
        }
        let (texture, handle) = a_texture_the_node_opens(device, (self.width, self.height), format)
            .map_err(|failure| {
                format!(
                    "no {}x{} texture was made for a paint: {failure}",
                    self.width, self.height
                )
            })?;
        copies.push(CopyOfAPaintedTexture {
            shared_texture_number: self.next_shared_texture_number,
            texture,
            handle,
            held_for_painted_texture_number: None,
        });
        self.next_shared_texture_number += 1;
        Ok(copies.last_mut())
    }

    /// The node has read `painted_texture_number`, or was never told of it.
    pub fn let_go_of(&mut self, painted_texture_number: u64) {
        for copy in self.made.iter_mut().flat_map(|made| &mut made.copies) {
            if copy.held_for_painted_texture_number == Some(painted_texture_number) {
                copy.held_for_painted_texture_number = None;
            }
        }
    }
}

/// A new texture on `device` with the NT handle another process opens it by. It has no keyed mutex,
/// so the node is told of a paint only once its copy completed.
fn a_texture_the_node_opens(
    device: &ID3D11Device5,
    (width, height): (u32, u32),
    format: DXGI_FORMAT,
) -> windows::core::Result<(ID3D11Texture2D, OwnedHandle)> {
    let description = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0).cast_unsigned(),
        CPUAccessFlags: 0,
        MiscFlags: (D3D11_RESOURCE_MISC_SHARED.0 | D3D11_RESOURCE_MISC_SHARED_NTHANDLE.0)
            .cast_unsigned(),
    };
    // SAFETY: the description and the out pointer live past the calls, and the NT handle returned
    // is this function's to close.
    unsafe {
        let mut texture = None;
        device.CreateTexture2D(&description, None, Some(&mut texture))?;
        let texture = texture.ok_or_else(windows::core::Error::empty)?;
        let handle = texture.cast::<IDXGIResource1>()?.CreateSharedHandle(
            None,
            (DXGI_SHARED_RESOURCE_READ | DXGI_SHARED_RESOURCE_WRITE).0,
            PCWSTR::null(),
        )?;
        Ok((texture, OwnedHandle::from_raw_handle(handle.0)))
    }
}

#[cfg(test)]
mod tests;
