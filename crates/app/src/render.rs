//! Draws the remote desktop with Direct3D 11.
//!
//! The desktop lives in one GPU texture. Only the changed regions are uploaded, and the swap chain
//! hands whole buffers to the compositor, so a frame costs no copy through the window's surface.

use windows::Win32::Foundation::{CloseHandle, HANDLE, HMODULE, HWND, WAIT_OBJECT_0};
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCOMPILE_OPTIMIZATION_LEVEL3, D3DCompile};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP,
    D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, ID3DBlob,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_SHADER_RESOURCE, D3D11_BOX, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_FILTER,
    D3D11_FILTER_MIN_MAG_MIP_LINEAR, D3D11_FILTER_MIN_MAG_MIP_POINT, D3D11_FLOAT32_MAX,
    D3D11_SAMPLER_DESC, D3D11_SDK_VERSION, D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT, D3D11_VIEWPORT, D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext,
    ID3D11PixelShader, ID3D11RenderTargetView, ID3D11SamplerState, ID3D11ShaderResourceView,
    ID3D11Texture2D, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_IGNORE, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET, DXGI_MWA_NO_ALT_ENTER, DXGI_PRESENT,
    DXGI_SCALING_NONE, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT,
    DXGI_SWAP_EFFECT_FLIP_DISCARD, DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIDevice, IDXGIFactory2,
    IDXGISwapChain2,
};
use windows::Win32::System::Threading::WaitForSingleObject;
use windows::core::{Interface, PCSTR, Result, s};

use crate::view::View;

/// One triangle that covers the viewport, which is set to where the desktop goes.
const SHADERS: &str = "
Texture2D desktop : register(t0);
SamplerState pixels : register(s0);
struct Corner { float4 position : SV_Position; float2 place : TEXCOORD; };
Corner vertex_main(uint index : SV_VertexID) {
    Corner corner;
    corner.place = float2((index << 1) & 2, index & 2);
    corner.position = float4(corner.place * float2(2, -2) + float2(-1, 1), 0, 1);
    return corner;
}
float4 pixel_main(Corner corner) : SV_Target {
    return float4(desktop.Sample(pixels, corner.place).rgb, 1);
}";

struct Desktop {
    texture: ID3D11Texture2D,
    view: ID3D11ShaderResourceView,
    size: (u16, u16),
}

/// The rectangle of an update, with exclusive right and bottom edges.
#[derive(Clone, Copy, Debug)]
pub struct Region {
    pub left: u16,
    pub top: u16,
    pub right: u16,
    pub bottom: u16,
}

pub struct Renderer {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    swap_chain: IDXGISwapChain2,
    /// Signaled when the swap chain can take another frame.
    ready: HANDLE,
    target: Option<ID3D11RenderTargetView>,
    vertex: ID3D11VertexShader,
    pixel: ID3D11PixelShader,
    sharp: ID3D11SamplerState,
    smooth: ID3D11SamplerState,
    desktop: Option<Desktop>,
    size: (u32, u32),
}

impl Renderer {
    pub fn new(window: HWND, size: (u32, u32)) -> Result<Self> {
        let (device, context) = create_device(D3D_DRIVER_TYPE_HARDWARE)
            .or_else(|_| create_device(D3D_DRIVER_TYPE_WARP))?;
        // SAFETY: plain calls on objects that were just created, with descriptions that outlive them.
        unsafe {
            let factory: IDXGIFactory2 = device.cast::<IDXGIDevice>()?.GetAdapter()?.GetParent()?;
            let description = DXGI_SWAP_CHAIN_DESC1 {
                Width: size.0.max(1),
                Height: size.1.max(1),
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_NONE,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                Flags: DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT.0 as u32,
                ..Default::default()
            };
            let swap_chain: IDXGISwapChain2 = factory
                .CreateSwapChainForHwnd(&device, window, &description, None, None)?
                .cast()?;
            factory.MakeWindowAssociation(window, DXGI_MWA_NO_ALT_ENTER)?;
            swap_chain.SetMaximumFrameLatency(1)?;
            let ready = swap_chain.GetFrameLatencyWaitableObject();

            let (code, mut vertex) = (compile(s!("vertex_main"), s!("vs_4_0"))?, None);
            device.CreateVertexShader(bytes(&code), None, Some(&mut vertex))?;
            let (code, mut pixel) = (compile(s!("pixel_main"), s!("ps_4_0"))?, None);
            device.CreatePixelShader(bytes(&code), None, Some(&mut pixel))?;
            Ok(Self {
                sharp: create_sampler(&device, D3D11_FILTER_MIN_MAG_MIP_POINT)?,
                smooth: create_sampler(&device, D3D11_FILTER_MIN_MAG_MIP_LINEAR)?,
                vertex: vertex.expect("created above"),
                pixel: pixel.expect("created above"),
                device,
                context,
                swap_chain,
                ready,
                target: None,
                desktop: None,
                size,
            })
        }
    }

    pub fn desktop_size(&self) -> Option<(u16, u16)> {
        self.desktop.as_ref().map(|desktop| desktop.size)
    }

    /// The handle to wait on before drawing. A successful wait must be followed by a frame.
    pub fn frame_handle(&self) -> HANDLE {
        self.ready
    }

    pub fn can_draw(&self) -> bool {
        // SAFETY: the handle is open as long as `self` is.
        unsafe { WaitForSingleObject(self.ready, 0) == WAIT_OBJECT_0 }
    }

    /// Replaces a region of the desktop with `0x00RRGGBB` pixels and the source row stride.
    pub fn update(
        &mut self,
        desktop_size: (u16, u16),
        region: Region,
        pixels: &[u32],
        stride: usize,
    ) -> Result<()> {
        let width = usize::from(region.right.saturating_sub(region.left));
        let height = usize::from(region.bottom.saturating_sub(region.top));
        let inside = region.right <= desktop_size.0 && region.bottom <= desktop_size.1;
        if !inside
            || width == 0
            || height == 0
            || stride < width
            || pixels.len() < (height - 1) * stride + width
        {
            tracing::warn!(
                ?region,
                ?desktop_size,
                pixels = pixels.len(),
                "Ignored an update that does not fit"
            );
            return Ok(());
        }
        if self.desktop_size() != Some(desktop_size) {
            self.desktop = Some(create_desktop(&self.device, desktop_size)?);
        }
        let desktop = self.desktop.as_ref().expect("created above");
        let area = D3D11_BOX {
            left: region.left.into(),
            top: region.top.into(),
            front: 0,
            right: region.right.into(),
            bottom: region.bottom.into(),
            back: 1,
        };
        let row = stride as u32 * 4;
        // SAFETY: the area is inside the texture and `pixels` covers it; both were checked above.
        unsafe {
            self.context.UpdateSubresource(
                &desktop.texture,
                0,
                Some(&area),
                pixels.as_ptr().cast(),
                row,
                0,
            );
        }
        Ok(())
    }

    pub fn resize(&mut self, size: (u32, u32)) -> Result<()> {
        if size == self.size || size.0 == 0 || size.1 == 0 {
            return Ok(());
        }
        self.target = None;
        // SAFETY: the only reference to the buffers was dropped above, and the flush lets go of the
        // ones the context still holds.
        unsafe {
            self.context.ClearState();
            self.context.Flush();
            self.swap_chain.ResizeBuffers(
                0,
                size.0,
                size.1,
                DXGI_FORMAT_UNKNOWN,
                DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT,
            )?;
        }
        self.size = size;
        Ok(())
    }

    pub fn draw(&mut self, view: &View) -> Result<()> {
        // SAFETY: every object belongs to this device, and the descriptions outlive the calls.
        unsafe {
            if self.target.is_none() {
                let buffer: ID3D11Texture2D = self.swap_chain.GetBuffer(0)?;
                self.device
                    .CreateRenderTargetView(&buffer, None, Some(&mut self.target))?;
            }
            let target = self.target.as_ref().expect("created above");
            let context = &self.context;
            context.ClearRenderTargetView(target, &[0.0, 0.0, 0.0, 1.0]);
            if let Some(desktop) = &self.desktop {
                context.OMSetRenderTargets(Some(&[Some(target.clone())]), None);
                context.RSSetViewports(Some(&[D3D11_VIEWPORT {
                    TopLeftX: view.left,
                    TopLeftY: view.top,
                    Width: view.width,
                    Height: view.height,
                    MinDepth: 0.0,
                    MaxDepth: 1.0,
                }]));
                context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                context.VSSetShader(&self.vertex, None);
                context.PSSetShader(&self.pixel, None);
                context.PSSetShaderResources(0, Some(&[Some(desktop.view.clone())]));
                let sampler = if view.is_scaled() {
                    &self.smooth
                } else {
                    &self.sharp
                };
                context.PSSetSamplers(0, Some(&[Some(sampler.clone())]));
                context.Draw(3, 0);
            }
            self.swap_chain.Present(0, DXGI_PRESENT(0)).ok()
        }
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        // SAFETY: the swap chain gave this handle to its caller to close.
        let _ = unsafe { CloseHandle(self.ready) };
    }
}

/// Whether the GPU went away, for example because its driver was updated.
pub fn is_device_lost(error: &windows::core::Error) -> bool {
    [DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET].contains(&error.code())
}

fn create_device(kind: D3D_DRIVER_TYPE) -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let (mut device, mut context) = (None, None);
    // SAFETY: both results outlive the call.
    unsafe {
        D3D11CreateDevice(
            None,
            kind,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )?;
    }
    Ok((
        device.expect("created above"),
        context.expect("created above"),
    ))
}

fn create_sampler(device: &ID3D11Device, filter: D3D11_FILTER) -> Result<ID3D11SamplerState> {
    let description = D3D11_SAMPLER_DESC {
        Filter: filter,
        AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
        AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
        AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
        MaxLOD: D3D11_FLOAT32_MAX,
        ..Default::default()
    };
    let mut sampler = None;
    // SAFETY: the description and the result outlive the call.
    unsafe { device.CreateSamplerState(&description, Some(&mut sampler))? };
    Ok(sampler.expect("created above"))
}

fn create_desktop(device: &ID3D11Device, size: (u16, u16)) -> Result<Desktop> {
    let description = D3D11_TEXTURE2D_DESC {
        Width: size.0.into(),
        Height: size.1.into(),
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        ..Default::default()
    };
    let (mut texture, mut view) = (None, None);
    // SAFETY: the description and the results outlive the calls.
    unsafe {
        device.CreateTexture2D(&description, None, Some(&mut texture))?;
        let texture = texture.expect("created above");
        device.CreateShaderResourceView(&texture, None, Some(&mut view))?;
        Ok(Desktop {
            texture,
            view: view.expect("created above"),
            size,
        })
    }
}

fn compile(entry: PCSTR, profile: PCSTR) -> Result<ID3DBlob> {
    let (mut code, mut messages) = (None, None);
    // SAFETY: the source and the results outlive the call.
    let result = unsafe {
        D3DCompile(
            SHADERS.as_ptr().cast(),
            SHADERS.len(),
            None,
            None,
            None,
            entry,
            profile,
            D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut code,
            Some(&mut messages),
        )
    };
    if let Some(messages) = messages {
        tracing::warn!(messages = %String::from_utf8_lossy(bytes(&messages)), "Shader compiler");
    }
    result?;
    Ok(code.expect("compiled above"))
}

fn bytes(blob: &ID3DBlob) -> &[u8] {
    // SAFETY: the blob owns this memory and never changes it.
    unsafe { std::slice::from_raw_parts(blob.GetBufferPointer().cast(), blob.GetBufferSize()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shaders_compile() {
        compile(s!("vertex_main"), s!("vs_4_0")).unwrap();
        compile(s!("pixel_main"), s!("ps_4_0")).unwrap();
    }
}
