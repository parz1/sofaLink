//! Instrumented window-only DXGI path. No unverified desktop pixels are encoded.
mod window;
use super::{
    completion,
    desktop::{Converter, Desktop},
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use sofalink_media_host::{options::Options, runtime::now_ns};
use std::{
    os::windows::io::AsRawHandle,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{HANDLE, WAIT_OBJECT_0},
        Graphics::{
            Direct3D11::*,
            Dxgi::{Common::*, *},
        },
        System::Threading::WaitForSingleObject,
    },
    core::Interface,
};

const WIDTH: u32 = 640;
const HEIGHT: u32 = 360;
const LEFT: u32 = 32;
const TOP: u32 = 64;

struct Readback(ID3D11Texture2D);
impl Readback {
    fn new(device: &ID3D11Device) -> Result<Self> {
        let mut texture = None;
        // SAFETY: staging resource has the exact format and extent of the test surface.
        unsafe {
            device.CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Width: WIDTH,
                    Height: HEIGHT,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_STAGING,
                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut texture),
            )?;
        }
        Ok(Self(texture.context("test window readback")?))
    }
    fn copy(&self, context: &ID3D11DeviceContext, source: &ID3D11Texture2D) -> Result<Vec<u32>> {
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        let mut pixels = Vec::with_capacity((WIDTH * HEIGHT) as usize);
        // SAFETY: both textures are WIDTH x HEIGHT BGRA8. Map supplies aligned rows;
        // only the RGB channels are part of the desktop compositor's output contract.
        unsafe {
            context.CopyResource(&self.0, source);
            context.Map(&self.0, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
            for y in 0..HEIGHT {
                let ptr = map
                    .pData
                    .cast::<u8>()
                    .add(y as usize * map.RowPitch as usize);
                let row = std::slice::from_raw_parts(ptr.cast::<u32>(), WIDTH as usize);
                pixels.extend(row.iter().map(|p| p & 0xffffff));
            }
            context.Unmap(&self.0, 0);
        }
        Ok(pixels)
    }
}

pub struct Probe {
    window: window::Window,
    duplication: IDXGIOutputDuplication,
    converter: Converter,
    readback: Readback,
    completion: completion::Event,
    previous: Option<window::Stamp>,
    measurement: Value,
}

impl Probe {
    pub fn new(
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        target: &ID3D11Texture2D,
        o: &Options,
    ) -> Result<Self> {
        let window = window::Window::start()?;
        let (duplication, mode) = Desktop::duplicate(device, o)?;
        ensure!(
            mode.Width >= LEFT + WIDTH && mode.Height >= TOP + HEIGHT,
            "primary display too small"
        );
        Ok(Self {
            duplication,
            converter: Converter::new(device, context, target, o, WIDTH, HEIGHT)?,
            readback: Readback::new(device)?,
            completion: completion::event()?,
            window,
            previous: None,
            measurement: Value::Null,
        })
    }
    fn acquire(&self, context: &ID3D11DeviceContext, timeout: u32) -> Result<Option<u64>> {
        let mut resource = None;
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        // SAFETY: copy only the test window rectangle, then release each acquired
        // frame, including on cast failure. This input is not yet converted.
        unsafe {
            match self
                .duplication
                .AcquireNextFrame(timeout, &mut info, &mut resource)
            {
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(None),
                result => result?,
            }
            let acquired = now_ns();
            let copy = (|| -> Result<()> {
                let frame = resource
                    .context("empty DXGI frame")?
                    .cast::<ID3D11Texture2D>()?;
                let rect = D3D11_BOX {
                    left: LEFT,
                    top: TOP,
                    right: LEFT + WIDTH,
                    bottom: TOP + HEIGHT,
                    front: 0,
                    back: 1,
                };
                context.CopySubresourceRegion(
                    &self.converter.texture,
                    0,
                    0,
                    0,
                    0,
                    &frame,
                    0,
                    Some(&rect),
                );
                Ok(())
            })();
            self.duplication.ReleaseFrame()?;
            copy?;
            Ok(Some(acquired))
        }
    }
    pub fn update(&mut self, context: &ID3D11DeviceContext) -> Result<()> {
        let start = Instant::now();
        let mut misses = 0;
        let mut reason = String::from("no DXGI updates");
        loop {
            ensure!(
                start.elapsed() < Duration::from_secs(4),
                "could not verify the test window on the primary display, misses={misses}, {reason}"
            );
            let begin = now_ns();
            let Some(acquired) = self.acquire(context, 0)? else {
                self.window.check()?;
                if let Some(stamp) = self.previous {
                    ensure!(
                        now_ns().saturating_sub(stamp.render) < 1_000_000_000,
                        "stale desktop frame"
                    );
                    self.measurement = json!({"type":"desktop_frame","id":stamp.id,"render_ns":stamp.render,
                        "present_ns":stamp.present,"capture_ns":begin,"reused":true,"acquire_ns":now_ns()-begin});
                    return Ok(());
                }
                std::thread::sleep(Duration::from_millis(4));
                continue;
            };
            let pixels = self.readback.copy(context, &self.converter.texture)?;
            let mapped = now_ns();
            let Some(stamp) = self.window.identify(&pixels)? else {
                misses += 1;
                reason = self.window.diagnostics(&pixels);
                ensure!(
                    self.previous.is_none(),
                    "test window was obscured or altered, capture stopped ({reason})"
                );
                continue;
            };
            let verified = now_ns();
            self.converter.convert()?;
            // SAFETY: this auto-reset event lives through the wait. Flush only in the
            // instrumented path to separate conversion completion from NVENC's wait.
            unsafe {
                let event = HANDLE(self.completion.as_raw_handle());
                context
                    .cast::<ID3D11DeviceContext3>()?
                    .Flush1(D3D11_CONTEXT_TYPE_ALL, Some(event));
                ensure!(
                    WaitForSingleObject(event, 2000) == WAIT_OBJECT_0,
                    "video conversion timeout"
                );
            }
            let converted = now_ns();
            self.measurement = json!({"type":"desktop_frame","id":stamp.id,"render_ns":stamp.render,
                "present_ns":stamp.present,"capture_ns":begin,"reused":false,"acquire_ns":acquired-begin,
                "copy_readback_ns":mapped-acquired,"verify_ns":verified-mapped,"convert_wait_ns":converted-verified});
            self.previous = Some(stamp);
            return Ok(());
        }
    }
    pub fn event(&self, rtp: u32) -> Value {
        let mut value = self.measurement.clone();
        value["rtp"] = rtp.into();
        value
    }
}
