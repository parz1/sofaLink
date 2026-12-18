//! DXGI duplication and D3D11 video processing on the encoder's adapter.
//! A missing requested output must never silently switch to another display.
use anyhow::{Context, Result, bail, ensure};
use sofalink_media_host::options::Options;
use std::mem::ManuallyDrop;
use windows::{
    Win32::Graphics::{
        Direct3D11::*,
        Dxgi::{Common::*, *},
    },
    core::Interface,
};

pub struct Desktop {
    duplication: IDXGIOutputDuplication,
    converter: Converter,
    initialized: bool,
}
pub(super) struct Converter {
    pub(super) texture: ID3D11Texture2D,
    context: ID3D11VideoContext1,
    processor: ID3D11VideoProcessor,
    input: ID3D11VideoProcessorInputView,
    output: ID3D11VideoProcessorOutputView,
}

impl Desktop {
    pub fn new(
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        target: &ID3D11Texture2D,
        o: &Options,
    ) -> Result<Self> {
        let (duplication, mode) = Self::duplicate(device, o)?;
        let converter = Converter::new(device, context, target, o, mode.Width, mode.Height)?;
        Ok(Self {
            duplication,
            converter,
            initialized: false,
        })
    }
    pub(super) fn duplicate(
        device: &ID3D11Device,
        o: &Options,
    ) -> Result<(IDXGIOutputDuplication, DXGI_MODE_DESC)> {
        // SAFETY: enumerate outputs of this D3D device, keeping each COM
        // reference alive through creation of the duplication object.
        unsafe {
            let adapter = device.cast::<IDXGIDevice>()?.GetAdapter()?;
            for i in 0..32 {
                let output = match adapter.EnumOutputs(i) {
                    Ok(out) => out,
                    Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
                    Err(e) => return Err(e.into()),
                };
                let desc = output.GetDesc()?;
                let selected = if o.monitor_handle == 0 {
                    desc.DesktopCoordinates.left == 0 && desc.DesktopCoordinates.top == 0
                } else {
                    desc.Monitor.0 as usize == o.monitor_handle
                };
                if !selected || !desc.AttachedToDesktop.as_bool() {
                    continue;
                }
                let duplication = output.cast::<IDXGIOutput1>()?.DuplicateOutput(device)?;
                let source = duplication.GetDesc();
                ensure!(
                    source.Rotation == DXGI_MODE_ROTATION_IDENTITY,
                    "rotated displays unsupported"
                );
                let mode = source.ModeDesc;
                ensure!(
                    mode.Format == DXGI_FORMAT_B8G8R8A8_UNORM,
                    "unexpected desktop format"
                );
                return Ok((duplication, mode));
            }
        }
        bail!("requested monitor not on encoder adapter")
    }
    pub fn update(&mut self, context: &ID3D11DeviceContext) -> Result<()> {
        // SAFETY: copy the borrowed DXGI resource to a same-size BGRA texture
        // before ReleaseFrame. A timeout reuses the previous NV12 image.
        unsafe {
            let mut resource = None;
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            match self.duplication.AcquireNextFrame(
                if self.initialized { 0 } else { 2000 },
                &mut info,
                &mut resource,
            ) {
                Err(e) if self.initialized && e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(()),
                other => other?,
            }
            let copy = (|| -> Result<()> {
                let desktop = resource
                    .context("missing desktop")?
                    .cast::<ID3D11Texture2D>()?;
                context.CopyResource(&self.converter.texture, &desktop);
                Ok(())
            })();
            self.duplication.ReleaseFrame()?;
            copy?;
            self.converter.convert()?;
            self.initialized = true;
            Ok(())
        }
    }
}
impl Converter {
    pub(super) fn upload(&self, context: &ID3D11DeviceContext, bgra: &[u8]) -> Result<()> {
        // SAFETY: the source rows cover the entire synthetic BGRA input.
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe {
            self.texture.GetDesc(&mut desc);
            ensure!(
                bgra.len() == (desc.Width * desc.Height * 4) as usize,
                "invalid BGRA input"
            );
            context.UpdateSubresource(
                &self.texture,
                0,
                None,
                bgra.as_ptr().cast(),
                desc.Width * 4,
                0,
            );
        }
        self.convert()
    }
    pub(super) fn new(
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        target: &ID3D11Texture2D,
        o: &Options,
        width: u32,
        height: u32,
    ) -> Result<Self> {
        // SAFETY: all views use single-slice textures on the same device.
        // The output is the texture registered with NVENC, not a CPU readback.
        unsafe {
            let video = device.cast::<ID3D11VideoDevice>()?;
            let context = context.cast::<ID3D11VideoContext1>()?;
            let fps = DXGI_RATIONAL {
                Numerator: o.fps,
                Denominator: 1,
            };
            let en = video.CreateVideoProcessorEnumerator(&D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
                InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
                InputFrameRate: fps,
                InputWidth: width,
                InputHeight: height,
                OutputFrameRate: fps,
                OutputWidth: o.width,
                OutputHeight: o.height,
                Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
            })?;
            let processor = video.CreateVideoProcessor(&en, 0)?;
            let mut texture = None;
            device.CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Width: width,
                    Height: height,
                    ArraySize: 1,
                    MipLevels: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut texture),
            )?;
            let texture = texture.context("BGRA texture")?;
            let mut input = None;
            video
                .CreateVideoProcessorInputView(
                    &texture,
                    &en,
                    &D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                        ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                        ..Default::default()
                    },
                    Some(&mut input),
                )
                .context("create BGRA processor input")?;
            let mut output = None;
            video
                .CreateVideoProcessorOutputView(
                    target,
                    &en,
                    &D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                        ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                        ..Default::default()
                    },
                    Some(&mut output),
                )
                .context("create NV12 processor output")?;
            context.VideoProcessorSetStreamFrameFormat(
                &processor,
                0,
                D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            );
            context.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
            context.VideoProcessorSetStreamColorSpace1(
                &processor,
                0,
                DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
            );
            context.VideoProcessorSetOutputColorSpace1(
                &processor,
                if o.color_profile == "sdr709" {
                    DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709
                } else {
                    DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P601
                },
            );
            Ok(Self {
                texture,
                context,
                processor,
                input: input.context("video input")?,
                output: output.context("video output")?,
            })
        }
    }
    pub(super) fn convert(&self) -> Result<()> {
        let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: true.into(),
            pInputSurface: ManuallyDrop::new(Some(self.input.clone())),
            ..Default::default()
        };
        // SAFETY: Blt borrows stream for the call. The bindings use
        // ManuallyDrop, so release the extra COM reference on either result.
        unsafe {
            let result = self.context.VideoProcessorBlt(
                &self.processor,
                &self.output,
                0,
                std::slice::from_ref(&stream),
            );
            ManuallyDrop::drop(&mut stream.pInputSurface);
            result?;
        }
        Ok(())
    }
}
