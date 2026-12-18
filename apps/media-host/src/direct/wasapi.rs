//! WASAPI loopback. COM and every audio handle stay on one MTA thread.
//! Only a completion notification crosses threads during process activation.
use crate::sound::Stats;
use anyhow::{Context, Result, ensure};
use sofalink_media_host::{audio::Audio, options::Options};
use std::{
    mem::ManuallyDrop,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Media::Audio::*,
        System::{
            Com::{StructuredStorage::*, *},
            Performance::{QueryPerformanceCounter, QueryPerformanceFrequency},
            Variant::VT_BLOB,
        },
    },
    core::{Interface, PCWSTR, implement},
};

struct Apartment;
impl Apartment {
    fn start() -> Result<Self> {
        // SAFETY: this guard balances successful initialization on this thread.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        }
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}

#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Completion(mpsc::Sender<()>);
impl IActivateAudioInterfaceCompletionHandler_Impl for Completion_Impl {
    fn ActivateCompleted(
        &self,
        _: windows::core::Ref<IActivateAudioInterfaceAsyncOperation>,
    ) -> windows::core::Result<()> {
        let _ = self.0.send(());
        Ok(())
    }
}
fn process(pid: u32, include: bool) -> Result<IAudioClient> {
    let mut params = AUDIOCLIENT_ACTIVATION_PARAMS {
        ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
            ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                TargetProcessId: pid,
                ProcessLoopbackMode: if include {
                    PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE
                } else {
                    PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE
                },
            },
        },
    };
    let blob = BLOB {
        cbSize: size_of_val(&params) as u32,
        pBlobData: std::ptr::addr_of_mut!(params).cast(),
    };
    let variant = ManuallyDrop::new(PROPVARIANT {
        Anonymous: PROPVARIANT_0 {
            Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
                vt: VT_BLOB,
                Anonymous: PROPVARIANT_0_0_0 { blob },
                ..Default::default()
            }),
        },
    });
    let (tx, rx) = mpsc::channel();
    let completion: IActivateAudioInterfaceCompletionHandler = Completion(tx).into();
    // SAFETY: activation copies the PROPVARIANT. The blob points to borrowed
    // stack storage, not a CoTaskMem allocation. Do not PropVariantClear it.
    unsafe {
        let task = ActivateAudioInterfaceAsync(
            VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
            &IAudioClient::IID,
            Some(&*variant),
            &completion,
        )?;
        rx.recv_timeout(Duration::from_secs(4))
            .context("process audio activation")?;
        let mut status = windows::core::HRESULT::default();
        let mut result = None;
        task.GetActivateResult(&mut status, &mut result)?;
        status.ok()?;
        Ok(result.context("process audio interface")?.cast()?)
    }
}
fn open(rate: u32, device: Option<&str>, include: u32, exclude: u32) -> Result<IAudioClient> {
    // SAFETY: endpoint IDs are NUL terminated. No fallback from an explicit
    // device or PID to the system mix. The caller owns the COM apartment.
    unsafe {
        let client = if include != 0 || exclude != 0 {
            process(include.max(exclude), include != 0)?
        } else {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let endpoint = if let Some(id) = device {
                let wide: Vec<u16> = id.encode_utf16().chain([0]).collect();
                enumerator.GetDevice(PCWSTR(wide.as_ptr()))?
            } else {
                enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?
            };
            endpoint.Activate::<IAudioClient>(CLSCTX_ALL, None)?
        };
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: 2,
            nSamplesPerSec: rate,
            nAvgBytesPerSec: rate * 4,
            nBlockAlign: 4,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK
                | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
            300_000,
            0,
            &format,
            None,
        )?;
        Ok(client)
    }
}
pub fn available(rate: u32) -> Result<()> {
    let _com = Apartment::start()?;
    drop(open(rate, None, 0, 0)?);
    Ok(())
}
pub fn capture(
    o: &Options,
    audio: &Audio,
    start: Instant,
    stop: &AtomicBool,
    stats: &Stats,
    ready: mpsc::Sender<()>,
) -> Result<()> {
    let _com = Apartment::start()?;
    let client = open(
        o.audio_rate,
        o.audio_device.as_deref(),
        o.audio_include_pid,
        o.audio_exclude_pid,
    )?;
    // SAFETY: shared PCM format was accepted by Initialize. Copy exactly the
    // returned frames before releasing each packet. Silent packets may be null.
    unsafe {
        let reader: IAudioCaptureClient = client.GetService()?;
        let (mut now, mut frequency) = (0, 0);
        QueryPerformanceFrequency(&mut frequency)?;
        QueryPerformanceCounter(&mut now)?;
        let epoch = (now as u128 * 1_000_000_000 / frequency as u128)
            .saturating_sub(start.elapsed().as_nanos()) as u64;
        client.Start()?;
        ready.send(())?;
        let mut next = start.elapsed().as_nanos() as u64;
        let silence = vec![0u8; o.audio_rate as usize / 100 * 4];
        while !stop.load(Ordering::Acquire) {
            let elapsed = start.elapsed().as_nanos() as u64;
            if reader.GetNextPacketSize()? == 0 {
                if elapsed >= next + 25_000_000 {
                    next = next.max(elapsed.saturating_sub(30_000_000));
                    stats.offer(audio, &silence, next);
                    next += 10_000_000;
                } else {
                    thread::sleep(Duration::from_millis(1));
                }
                continue;
            }
            let (mut data, mut frames, mut flags, mut qpc) = (std::ptr::null_mut(), 0, 0, 0);
            reader.GetBuffer(&mut data, &mut frames, &mut flags, None, Some(&mut qpc))?;
            let bytes = frames as usize * 4;
            let valid = frames > 0 && bytes <= 65536;
            let pcm =
                if !valid || data.is_null() || flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
                    vec![0; bytes.min(65536)]
                } else {
                    std::slice::from_raw_parts(data, bytes).to_vec()
                };
            reader.ReleaseBuffer(frames)?;
            ensure!(valid, "invalid WASAPI buffer size");
            let timestamp = qpc.saturating_mul(100).saturating_sub(epoch);
            let pts = if flags & AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32 != 0
                || timestamp > elapsed + 5_000_000
            {
                next
            } else {
                timestamp.max(next)
            };
            stats.offer(audio, &pcm, pts);
            next = pts + frames as u64 * 1_000_000_000 / o.audio_rate as u64;
        }
        client.Stop()?;
    }
    Ok(())
}
