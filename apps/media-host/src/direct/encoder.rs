//! Four driver slots in event mode, at most two submitted frames. All
//! NVENC/D3D calls stay on the device thread. Retire in submission order.
use crate::completion::{self, Event, Waiter};
use anyhow::{Context, Result, ensure};
use libloading::os::windows::{LOAD_LIBRARY_SEARCH_SYSTEM32, Library};
use nvidia_video_codec_sdk::sys::nvEncodeAPI::*;
use serde_json::{Value, json};
use sofalink_media_host::options::Options;
use sofalink_media_host::runtime::now_ns;
use std::{collections::VecDeque, os::windows::io::AsRawHandle, time::Duration};
use std::{ffi::c_void, mem::MaybeUninit, ptr::null_mut};
use windows::{Win32::Graphics::Direct3D11::*, core::Interface};

type Handle = *mut c_void;
const H264: GUID = NV_ENC_CODEC_H264_GUID;
const TUNE: NV_ENC_TUNING_INFO = NV_ENC_TUNING_INFO::NV_ENC_TUNING_INFO_ULTRA_LOW_LATENCY;
const NV12: NV_ENC_BUFFER_FORMAT = NV_ENC_BUFFER_FORMAT::NV_ENC_BUFFER_FORMAT_NV12;
fn status(value: NVENCSTATUS, step: &str) -> Result<()> {
    ensure!(value == NVENCSTATUS::NV_ENC_SUCCESS, "{step}: {value:?}");
    Ok(())
}

struct Slot {
    registered: Handle,
    output: Handle,
    mapped: Handle,
    event: Option<Event>,
    input: ID3D11Texture2D,
}
struct Pending {
    slot: usize,
    pts: u64,
    stamp: u32,
    capture: u64,
    begin: u64,
    mapped: u64,
    submitted: u64,
    depth: usize,
}
pub struct Frame {
    pub pts: u64,
    pub stamp: u32,
    pub capture: u64,
    pub begin: u64,
    pub end: u64,
    pub bytes: Vec<u8>,
    pub timing: Option<Value>,
}
pub struct Encoder {
    api: Box<NV_ENCODE_API_FUNCTION_LIST>,
    session: Handle,
    slots: Vec<Slot>,
    next: usize,
    pending: VecDeque<Pending>,
    waiter: Option<Waiter>,
    diagnostics: bool,
    pub passes: i32,
    width: u32,
    height: u32,
    _device: ID3D11Device,
    _dll: Library,
}
impl Encoder {
    pub fn new(device: &ID3D11Device, input: &ID3D11Texture2D, o: &Options) -> Result<Self> {
        // SAFETY: load only the system driver. The table is filled using the
        // matching Windows SDK ABI and remains backed by _dll through Drop.
        unsafe {
            let dll = Library::load_with_flags("nvEncodeAPI64.dll", LOAD_LIBRARY_SEARCH_SYSTEM32)?;
            let create = dll.get::<unsafe extern "system" fn(
                *mut NV_ENCODE_API_FUNCTION_LIST,
            ) -> NVENCSTATUS>(b"NvEncodeAPICreateInstance\0")?;
            let mut api = Box::new(NV_ENCODE_API_FUNCTION_LIST {
                version: NV_ENCODE_API_FUNCTION_LIST_VER,
                ..Default::default()
            });
            status(create(&mut *api), "NVENC driver API")?;
            let mut open = NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS {
                version: NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS_VER,
                apiVersion: NVENCAPI_VERSION,
                deviceType: NV_ENC_DEVICE_TYPE::NV_ENC_DEVICE_TYPE_DIRECTX,
                device: device.as_raw(),
                ..Default::default()
            };
            let mut session = null_mut();
            status(
                api.nvEncOpenEncodeSessionEx.context("missing NVENC")?(&mut open, &mut session),
                "open D3D11 encoder",
            )?;
            let mut enc = Self {
                api,
                session,
                slots: Vec::new(),
                next: 0,
                pending: VecDeque::new(),
                waiter: None,
                diagnostics: o.diagnostics,
                passes: 0,
                width: o.width,
                height: o.height,
                _device: device.clone(),
                _dll: dll,
            };
            enc.configure(o, input)?;
            Ok(enc)
        }
    }
    fn configure(&mut self, o: &Options, input: &ID3D11Texture2D) -> Result<()> {
        let a = &self.api;
        let s = self.session;
        let preset = if o.encoder_preset == "p1" {
            NV_ENC_PRESET_P1_GUID
        } else {
            NV_ENC_PRESET_P4_GUID
        };
        let codec = if o.benchmark_hevc {
            NV_ENC_CODEC_HEVC_GUID
        } else {
            H264
        };
        // SAFETY: keep zero-filled driver output untyped until successful.
        // frameFieldMode is a C enum with no valid zero discriminant.
        unsafe {
            let mut raw = MaybeUninit::<NV_ENC_PRESET_CONFIG>::zeroed();
            let p = raw.as_mut_ptr();
            (*p).version = NV_ENC_PRESET_CONFIG_VER;
            (*p).presetCfg.version = NV_ENC_CONFIG_VER;
            status(
                a.nvEncGetEncodePresetConfigEx.context("preset API")?(s, codec, preset, TUNE, p),
                "get preset",
            )?;
            let mut config = raw.assume_init().presetCfg;
            let baseline = o.encoder_profile == "baseline";
            config.profileGUID = if o.benchmark_hevc {
                NV_ENC_HEVC_PROFILE_MAIN_GUID
            } else if baseline {
                NV_ENC_H264_PROFILE_BASELINE_GUID
            } else {
                NV_ENC_H264_PROFILE_HIGH_GUID
            };
            config.gopLength = o.gop_size as u32;
            config.frameIntervalP = 1;
            let rc = &mut config.rcParams;
            rc.rateControlMode = NV_ENC_PARAMS_RC_MODE::NV_ENC_PARAMS_RC_CBR;
            rc.averageBitRate = o.bitrate * 1000;
            rc.maxBitRate = rc.averageBitRate;
            rc.vbvBufferSize = (o.bitrate * o.vbv_frames / o.fps).max(1) * 1000;
            rc.vbvInitialDelay = rc.vbvBufferSize;
            // P4 ultra-low-latency may inherit a quarter-res first pass.
            // Match nvd3d11h264enc's single-pass default unless explicitly testing the preset.
            if !o.nvenc_preset_passes {
                rc.multiPass = NV_ENC_MULTI_PASS::NV_ENC_MULTI_PASS_DISABLED;
            }
            self.passes = rc.multiPass as i32;
            rc.set_enableLookahead(0);
            rc.lookaheadDepth = 0;
            rc.set_zeroReorderDelay(1);
            let vui = if o.benchmark_hevc {
                let h = &mut config.encodeCodecConfig.hevcConfig;
                h.idrPeriod = config.gopLength;
                // Explicit refreshes still use OUTPUT_SPSPPS in submit().
                h.set_repeatSPSPPS(u32::from(!o.hevc_refresh_headers));
                &mut h.hevcVUIParameters
            } else {
                let h = &mut config.encodeCodecConfig.h264Config;
                h.idrPeriod = config.gopLength;
                h.set_repeatSPSPPS(1);
                if baseline {
                    h.entropyCodingMode =
                        NV_ENC_H264_ENTROPY_CODING_MODE::NV_ENC_H264_ENTROPY_CODING_MODE_CAVLC;
                }
                &mut h.h264VUIParameters
            };
            vui.videoSignalTypePresentFlag = 1;
            vui.colourDescriptionPresentFlag = 1;
            vui.colourPrimaries = NV_ENC_VUI_COLOR_PRIMARIES::NV_ENC_VUI_COLOR_PRIMARIES_BT709;
            vui.transferCharacteristics =
                NV_ENC_VUI_TRANSFER_CHARACTERISTIC::NV_ENC_VUI_TRANSFER_CHARACTERISTIC_BT709;
            vui.colourMatrix = if o.color_profile == "sdr709" {
                NV_ENC_VUI_MATRIX_COEFFS::NV_ENC_VUI_MATRIX_COEFFS_BT709
            } else {
                NV_ENC_VUI_MATRIX_COEFFS::NV_ENC_VUI_MATRIX_COEFFS_SMPTE170M
            };
            let mut init = NV_ENC_INITIALIZE_PARAMS {
                version: NV_ENC_INITIALIZE_PARAMS_VER,
                encodeGUID: codec,
                presetGUID: preset,
                tuningInfo: TUNE,
                encodeWidth: o.width,
                encodeHeight: o.height,
                darWidth: o.width,
                darHeight: o.height,
                frameRateNum: o.fps,
                frameRateDen: 1,
                enablePTD: 1,
                enableEncodeAsync: u32::from(o.nvenc_async),
                encodeConfig: &mut config,
                ..Default::default()
            };
            status(
                a.nvEncInitializeEncoder.context("initialize API")?(s, &mut init),
                "initialize",
            )?;

            if o.nvenc_async {
                self.waiter = Some(Waiter::start()?);
            }
            for _ in 0..if o.nvenc_async { 4 } else { 1 } {
                let texture = if o.nvenc_async {
                    let mut desc = D3D11_TEXTURE2D_DESC::default();
                    input.GetDesc(&mut desc);
                    let mut extra = None;
                    self._device
                        .CreateTexture2D(&desc, None, Some(&mut extra))?;
                    extra.context("NV12 slot")?
                } else {
                    input.clone()
                };
                self.slots.push(Slot {
                    input: texture,
                    event: None,
                    registered: null_mut(),
                    output: null_mut(),
                    mapped: null_mut(),
                });
                let slot = self.slots.last_mut().unwrap();
                let mut reg = NV_ENC_REGISTER_RESOURCE {
                    version: NV_ENC_REGISTER_RESOURCE_VER,
                    resourceType: NV_ENC_INPUT_RESOURCE_TYPE::NV_ENC_INPUT_RESOURCE_TYPE_DIRECTX,
                    width: o.width,
                    height: o.height,
                    bufferFormat: NV12,
                    resourceToRegister: slot.input.as_raw(),
                    ..Default::default()
                };
                status(
                    a.nvEncRegisterResource.context("register API")?(s, &mut reg),
                    "register NV12 texture",
                )?;
                slot.registered = reg.registeredResource;
                let mut out = NV_ENC_CREATE_BITSTREAM_BUFFER {
                    version: NV_ENC_CREATE_BITSTREAM_BUFFER_VER,
                    ..Default::default()
                };
                status(
                    a.nvEncCreateBitstreamBuffer.context("output API")?(s, &mut out),
                    "create output",
                )?;
                slot.output = out.bitstreamBuffer;
                if o.nvenc_async {
                    let event = completion::event()?;
                    let mut params = event_params(&event);
                    status(
                        a.nvEncRegisterAsyncEvent.context("event API")?(s, &mut params),
                        "register NVENC event",
                    )?;
                    slot.event = Some(event);
                }
            }
        }
        Ok(())
    }
    pub fn input(&self) -> &ID3D11Texture2D {
        &self.slots[self.next].input
    }
    pub fn depth(&self) -> usize {
        self.pending.len()
    }
    pub fn full(&self) -> bool {
        self.pending.len() >= self.slots.len().min(2)
    }
    pub fn pending(&self) -> bool {
        !self.pending.is_empty()
    }
    pub fn submit(&mut self, pts: u64, stamp: u32, capture: u64, idr: bool) -> Result<()> {
        ensure!(!self.full(), "NVENC queue full");
        let a = &self.api;
        let s = self.session;
        let slot = &mut self.slots[self.next];
        ensure!(slot.mapped.is_null(), "attempted to reuse mapped texture");
        let begin = now_ns();
        let mut map = NV_ENC_MAP_INPUT_RESOURCE {
            version: NV_ENC_MAP_INPUT_RESOURCE_VER,
            registeredResource: slot.registered,
            ..Default::default()
        };
        // SAFETY: each submitted picture has a distinct registered input,
        // bitstream and event. No input reuse before the corresponding unmap.
        unsafe {
            status(
                a.nvEncMapInputResource.context("map API")?(s, &mut map),
                "map",
            )?;
            slot.mapped = map.mappedResource;
            let mapped = now_ns();
            let mut pic = MaybeUninit::<NV_ENC_PIC_PARAMS>::zeroed();
            let p = pic.as_mut_ptr();
            (*p).version = NV_ENC_PIC_PARAMS_VER;
            (*p).inputWidth = self.width;
            (*p).inputHeight = self.height;
            (*p).inputTimeStamp = pts;
            (*p).inputBuffer = slot.mapped;
            (*p).bufferFmt = NV12;
            (*p).pictureStruct = NV_ENC_PIC_STRUCT::NV_ENC_PIC_STRUCT_FRAME;
            (*p).outputBitstream = slot.output;
            if let Some(event) = &slot.event {
                (*p).completionEvent = event.as_raw_handle();
            }
            if idr {
                (*p).encodePicFlags = NV_ENC_PIC_FLAGS::NV_ENC_PIC_FLAG_FORCEIDR as u32
                    | NV_ENC_PIC_FLAGS::NV_ENC_PIC_FLAG_OUTPUT_SPSPPS as u32;
            }
            status(
                a.nvEncEncodePicture.context("encode API")?(s, p),
                "encode picture",
            )?;

            let submitted = now_ns();
            self.pending.push_back(Pending {
                slot: self.next,
                pts,
                stamp,
                capture,
                begin,
                mapped,
                submitted,
                depth: self.pending.len() + 1,
            });

            if let (Some(waiter), Some(event)) = (&self.waiter, &slot.event) {
                waiter.queue(event)?;
            }
            self.next = (self.next + 1) % self.slots.len();
        }
        Ok(())
    }
    pub fn receive(&mut self, timeout: Duration) -> Result<Option<Frame>> {
        if !self.pending() {
            return Ok(None);
        }
        let ready = if let Some(waiter) = &self.waiter {
            let Some(time) = waiter.next(timeout)? else {
                return Ok(None);
            };
            time
        } else {
            self.pending[0].submitted
        };
        let p = self.pending.pop_front().unwrap();
        let a = &self.api;
        let s = self.session;
        let slot = &mut self.slots[p.slot];
        let unlock = a.nvEncUnlockBitstream.context("unlock API")?;
        // SAFETY: lock only after completion in async mode. For sync mode
        // LockBitstream itself waits. Keep the copy inside the lock.
        unsafe {
            let mut lock = MaybeUninit::<NV_ENC_LOCK_BITSTREAM>::zeroed();
            let l = lock.as_mut_ptr();
            (*l).version = NV_ENC_LOCK_BITSTREAM_VER;
            (*l).pictureStruct = NV_ENC_PIC_STRUCT::NV_ENC_PIC_STRUCT_FRAME;
            (*l).outputBitstream = slot.output;
            (*l).set_doNotWait(u32::from(slot.event.is_some()));
            let before_lock = now_ns();
            status(
                a.nvEncLockBitstream.context("lock API")?(s, l),
                "lock bitstream",
            )?;
            let locked = now_ns();
            let data = (*l).bitstreamBufferPtr as *const u8;
            let size = (*l).bitstreamSizeInBytes as usize;
            let stamp = (*l).outputTimeStamp;
            let bytes = if data.is_null() || size == 0 {
                None
            } else {
                Some(std::slice::from_raw_parts(data, size).to_vec())
            };
            let copied = now_ns();
            status(unlock(s, slot.output), "unlock")?;
            let unlocked = now_ns();
            status(
                a.nvEncUnmapInputResource.context("unmap API")?(s, slot.mapped),
                "unmap",
            )?;
            slot.mapped = null_mut();
            let end = now_ns();
            ensure!(stamp == p.pts, "NVENC returned a different frame timestamp");
            let timing=self.diagnostics.then(||json!({"type":"nvenc_timing","pts_ns":p.pts,"in_flight":p.depth,
                "begin_ns":p.begin,"prepare_ns":p.begin-p.capture,"map_ns":p.mapped-p.begin,
                "submit_ns":p.submitted-p.mapped,"wait_ns":ready-p.submitted,"dispatch_ns":before_lock-ready,
                "lock_ns":locked-before_lock,"copy_ns":copied-locked,"unlock_ns":unlocked-copied,
                "unmap_ns":end-unlocked,"total_ns":end-p.begin}));
            Ok(Some(Frame {
                pts: p.pts,
                stamp: p.stamp,
                capture: p.capture,
                begin: p.begin,
                end,
                bytes: bytes.context("empty NVENC output")?,
                timing,
            }))
        }
    }
}
fn event_params(event: &Event) -> NV_ENC_EVENT_PARAMS {
    NV_ENC_EVENT_PARAMS {
        version: NV_ENC_EVENT_PARAMS_VER,
        completionEvent: event.as_raw_handle(),
        ..Default::default()
    }
}
impl Drop for Encoder {
    fn drop(&mut self) {
        // Drain signalled work before unregistering events or releasing textures.
        while self.pending() {
            if !matches!(self.receive(Duration::from_secs(4)), Ok(Some(_))) {
                break;
            }
        }
        self.waiter.take();
        let a = &self.api;
        let s = self.session;
        // SAFETY: DLL and input textures are still owned. Release only handles
        // returned by successful setup calls, including partially built pools.
        unsafe {
            for slot in &self.slots {
                if !slot.mapped.is_null()
                    && let Some(f) = a.nvEncUnmapInputResource
                {
                    f(s, slot.mapped);
                }
                if let Some(event) = &slot.event
                    && let Some(f) = a.nvEncUnregisterAsyncEvent
                {
                    f(s, &mut event_params(event));
                }
                if !slot.output.is_null()
                    && let Some(f) = a.nvEncDestroyBitstreamBuffer
                {
                    f(s, slot.output);
                }
                if !slot.registered.is_null()
                    && let Some(f) = a.nvEncUnregisterResource
                {
                    f(s, slot.registered);
                }
            }
            if let Some(f) = a.nvEncDestroyEncoder {
                f(s);
            }
        }
    }
}
