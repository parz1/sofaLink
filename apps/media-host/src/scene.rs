//! Deterministic offscreen renderer shared by Direct and the independent load process.
use anyhow::{Context, Result};
use windows::{
    Win32::Graphics::{
        Direct3D::{D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, Fxc::D3DCompile},
        Direct3D11::*,
        Dxgi::IDXGIDevice,
    },
    core::{Interface, PCSTR, s},
};

const SOURCE: &[u8] = include_bytes!("scene.hlsl");
fn compile(entry: PCSTR, profile: PCSTR) -> Result<Vec<u8>> {
    let (mut code, mut errors) = (None, None);
    // SAFETY: the source is embedded and the entry/profile strings are static.
    // Copy the compiler-owned data before dropping its COM blob.
    unsafe {
        D3DCompile(
            SOURCE.as_ptr().cast(),
            SOURCE.len(),
            PCSTR::null(),
            None,
            None,
            entry,
            profile,
            0,
            0,
            &mut code,
            Some(&mut errors),
        )
        .with_context(|| {
            errors.map_or_else(
                || "shader compilation failed".to_owned(),
                |e| {
                    String::from_utf8_lossy(std::slice::from_raw_parts(
                        e.GetBufferPointer().cast(),
                        e.GetBufferSize(),
                    ))
                    .into_owned()
                },
            )
        })?;
        let code = code.context("empty D3D compiler output")?;
        Ok(
            std::slice::from_raw_parts(code.GetBufferPointer().cast(), code.GetBufferSize())
                .to_vec(),
        )
    }
}

pub struct Scene {
    pub adapter: u64,
    target: ID3D11RenderTargetView,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    clock: ID3D11Buffer,
    viewport: D3D11_VIEWPORT,
}

#[test]
fn embedded_scene_compiles_without_a_gpu() {
    compile(s!("vertex"), s!("vs_5_0")).unwrap();
    compile(s!("pixel"), s!("ps_5_0")).unwrap();
}

impl Scene {
    pub fn new(device: &ID3D11Device, target: &ID3D11Texture2D) -> Result<Self> {
        let (mut vs, mut ps, mut clock, mut view) = (None, None, None, None);
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: the texture belongs to this device, and the view retains the texture.
        unsafe {
            let luid = device
                .cast::<IDXGIDevice>()?
                .GetAdapter()?
                .GetDesc()?
                .AdapterLuid;
            target.GetDesc(&mut desc);
            device.CreateRenderTargetView(target, None, Some(&mut view))?;
            device.CreateVertexShader(
                &compile(s!("vertex"), s!("vs_5_0"))?,
                None,
                Some(&mut vs),
            )?;
            device.CreatePixelShader(&compile(s!("pixel"), s!("ps_5_0"))?, None, Some(&mut ps))?;
            device.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: 16,
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut clock),
            )?;
            Ok(Self {
                adapter: ((luid.HighPart as u64) << 32) | u64::from(luid.LowPart),
                vs: vs.context("vertex shader")?,
                ps: ps.context("pixel shader")?,
                target: view.context("BGRA view")?,
                clock: clock.context("scene constants")?,
                viewport: D3D11_VIEWPORT {
                    Width: desc.Width as f32,
                    Height: desc.Height as f32,
                    MaxDepth: 1.0,
                    ..Default::default()
                },
            })
        }
    }

    pub fn draw(&self, context: &ID3D11DeviceContext, frame: u64, count: u32) {
        // SAFETY: the constants are exactly 16 bytes. Release the output binding
        // before the video processor uses the same resource for input.
        unsafe {
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.RSSetViewports(Some(&[self.viewport]));
            context.OMSetRenderTargets(Some(&[Some(self.target.clone())]), None);
            context.VSSetShader(&self.vs, None);
            context.PSSetShader(&self.ps, None);
            context.PSSetConstantBuffers(0, Some(&[Some(self.clock.clone())]));
            for i in 0..count {
                let time = ((frame + u64::from(i)) % 600) as f32 / 60.0;
                let constants = [time, self.viewport.Width, self.viewport.Height, 0.0];
                context.UpdateSubresource(&self.clock, 0, None, constants.as_ptr().cast(), 0, 0);
                context.Draw(3, 0);
            }
            context.OMSetRenderTargets(None, None);
        }
    }
}
