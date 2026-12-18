use crate::{
    desktop::{Converter, Desktop},
    encoder::Encoder,
};

enum Source {
    Screen(Desktop),
    #[cfg(feature = "gpu-load")]
    Benchmark(Box<crate::latency::Probe>),
    #[cfg(feature = "gpu-load")]
    Scene(Converter, sofalink_media_host::scene::Scene),
    Pattern(Converter, Vec<u8>),
    Raw(Vec<u8>, Option<std::fs::File>),
}

#[cfg(all(test, feature = "gpu-load"))]
#[path = "quality.rs"]
mod quality;
use anyhow::{Context, Result};
use sofalink_media_host::options::Options;
use std::io::{Read, Seek, SeekFrom};
use windows::Win32::{
    Foundation::HMODULE,
    Graphics::{Direct3D::D3D_DRIVER_TYPE_HARDWARE, Direct3D11::*, Dxgi::Common::*},
};

pub struct Video {
    pub encoder: Encoder,
    context: ID3D11DeviceContext,
    texture: ID3D11Texture2D,
    width: usize,
    height: usize,
    source: Source,
}
impl Video {
    pub fn open(o: &Options) -> Result<Self> {
        o.validate()?;
        let mut device = None;
        let mut context = None;
        let mut input = None;
        // SAFETY: COM objects are returned into owned windows-rs handles. All
        // calls on the immediate context stay on the video thread.
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            let device = device.context("D3D11 device")?;
            let desc = D3D11_TEXTURE2D_DESC {
                Width: o.width,
                Height: o.height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_NV12,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                ..Default::default()
            };
            device.CreateTexture2D(&desc, None, Some(&mut input))?;
            let texture = input.context("NV12 texture")?;
            let encoder = Encoder::new(&device, &texture, o)?;
            let (width, height) = (o.width as usize, o.height as usize);
            let context = context.context("D3D11 context")?;
            let source = if !o.test_pattern {
                Source::Screen(Desktop::new(&device, &context, &texture, o)?)
            } else if let Some(path) = &o.benchmark_nv12 {
                Source::Raw(
                    vec![0; width * height * 3 / 2],
                    Some(std::fs::File::open(path)?),
                )
            } else if o.benchmark_black {
                let mut pixels = vec![128; width * height * 3 / 2];
                pixels[..width * height].fill(16);
                Source::Raw(pixels, None)
            } else {
                Self::synthetic(&device, &context, &texture, o)?
            };
            Ok(Self {
                encoder,
                texture,
                context,
                source,
                width,
                height,
            })
        }
    }
    fn synthetic(
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        target: &ID3D11Texture2D,
        o: &Options,
    ) -> Result<Source> {
        #[cfg(feature = "gpu-load")]
        if o.benchmark_desktop {
            return Ok(Source::Benchmark(Box::new(crate::latency::Probe::new(
                device, context, target, o,
            )?)));
        }
        let converter = Converter::new(device, context, target, o, o.width, o.height)?;
        #[cfg(feature = "gpu-load")]
        if o.benchmark_scene {
            let scene = sofalink_media_host::scene::Scene::new(device, &converter.texture)?;
            return Ok(Source::Scene(converter, scene));
        }
        Ok(Source::Pattern(
            converter,
            vec![0; o.width as usize * o.height as usize * 4],
        ))
    }
    #[cfg(feature = "gpu-load")]
    pub fn capture_event(&self, stamp: u32) -> Option<serde_json::Value> {
        match &self.source {
            Source::Benchmark(probe) => Some(probe.event(stamp)),
            _ => None,
        }
    }
    #[cfg(feature = "gpu-load")]
    pub fn scene_adapter(&self) -> Option<u64> {
        match &self.source {
            Source::Scene(_, scene) => Some(scene.adapter),
            _ => None,
        }
    }
    pub fn prepare(&mut self, index: u64) -> Result<()> {
        let (w, h) = (self.width, self.height);
        match &mut self.source {
            #[cfg(feature = "gpu-load")]
            Source::Benchmark(probe) => probe.update(&self.context),
            Source::Screen(desktop) => desktop.update(&self.context),
            #[cfg(feature = "gpu-load")]
            Source::Scene(converter, scene) => {
                scene.draw(&self.context, index, 1);
                converter.convert()
            }
            Source::Pattern(converter, pixels) => {
                // Exercise the real desktop BGRA -> NV12 conversion on every AVD run.
                pixels.fill(0);
                let x = (index as usize * 7) % (w - 64);
                let y = (index as usize * 5) % (h - 64);
                for row in y..y + 64 {
                    let offset = (row * w + x) * 4;
                    pixels[offset..offset + 256].fill(255);
                }
                converter.upload(&self.context, pixels)
            }
            Source::Raw(pixels, file) => {
                if let Some(file) = file {
                    let offset = index * pixels.len() as u64;
                    if file.stream_position()? != offset {
                        file.seek(SeekFrom::Start(offset))?;
                    }
                    file.read_exact(pixels).context("NV12 clip too short")?;
                }
                // SAFETY: tightly packed Y and interleaved UV with the same row pitch.
                unsafe {
                    self.context.UpdateSubresource(
                        self.encoder.input(),
                        0,
                        None,
                        pixels.as_ptr().cast(),
                        w as u32,
                        0,
                    );
                }
                return Ok(());
            }
        }?;
        if self.encoder.input() != &self.texture {
            // SAFETY: same device, shape and format. Never overwrite an in-flight NVENC surface.
            unsafe {
                self.context
                    .CopyResource(self.encoder.input(), &self.texture);
            }
        }
        Ok(())
    }
}
