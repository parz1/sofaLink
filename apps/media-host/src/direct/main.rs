mod completion;
mod datagrams;
mod desktop;
mod encoder;
#[cfg(feature = "gpu-load")]
mod latency;
mod sender;
mod sound;
mod stream;
mod video;
mod wasapi;
use anyhow::{Result, ensure};
use clap::Parser;
use sofalink_core::{DeviceCapabilities, MEDIA_SCHEMA_VERSION, StreamRequest, VideoCapability};
use sofalink_media_host::{options::Options, runtime};
use video::Video;

fn sample(o: &Options) -> Result<()> {
    let mut video = Video::open(o)?;
    // Exercise the full submission window even on a GPU faster than the frame clock.
    let mut next = 0;
    for i in 0..3 {
        while next < 3 && !video.encoder.full() {
            video.prepare(next)?;
            video
                .encoder
                .submit(next, next as u32, runtime::now_ns(), next != 1)?;
            next += 1;
        }
        let frame = video
            .encoder
            .receive(std::time::Duration::from_secs(4))?
            .ok_or_else(|| anyhow::anyhow!("timeout probing NVENC"))?;
        ensure!(frame.pts == i, "unexpected NVENC completion order");
        let types: Vec<_> = frame
            .bytes
            .windows(4)
            .filter(|b| b[..3] == [0, 0, 1])
            .map(|b| b[3] & 31)
            .collect();
        if i != 1 {
            ensure!(
                [7, 8, 5].iter().all(|k| types.contains(k)),
                "missing SPS/PPS/IDR: {types:?}"
            );
        }
    }
    Ok(())
}
fn synthetic() -> Options {
    Options::parse_from([
        "direct",
        "--device",
        "127.0.0.1",
        "--test-pattern",
        "--test-tone",
        "--width",
        "1280",
        "--height",
        "720",
        "--fps",
        "30",
    ])
}
fn probe(path: &std::path::Path) -> Result<DeviceCapabilities> {
    let raw = std::fs::read_to_string(path)?;
    let r: StreamRequest = serde_json::from_str(raw.trim_start_matches('\u{feff}'))?;
    r.validate().map_err(anyhow::Error::msg)?;
    let mut o = synthetic();
    o.width = r.video.width;
    o.height = r.video.height;
    o.fps = r.video.fps;
    o.bitrate = r.bitrate_kbit;
    let high = sample(&o);
    o.encoder_profile = "baseline".into();
    let baseline = sample(&o);
    ensure!(
        high.is_ok() || baseline.is_ok(),
        "direct encoder unavailable: {high:?}, {baseline:?}"
    );
    Ok(DeviceCapabilities {
        version: MEDIA_SCHEMA_VERSION,
        audio: if r.audio.channels == 2
            && matches!(r.audio.sample_rate, 44100 | 48000)
            && wasapi::available(r.audio.sample_rate).is_ok()
        {
            vec![sofalink_core::AudioCapability {
                format: r.audio,
                low_latency_output: None,
            }]
        } else {
            vec![]
        },
        display: None,
        video: vec![VideoCapability {
            implementation: "D3D11 NVENC".into(),
            codec: r.codec,
            mode: r.video,
            high: high.is_ok(),
            baseline: baseline.is_ok(),
            hardware: true,
            on_demand_idr: true,
            color: r.color,
            max_bitrate_kbit: o.bitrate,
        }],
    })
}
fn main() -> Result<()> {
    runtime::entry(
        |o| {
            sample(&Options {
                nvenc_async: o.nvenc_async,
                nvenc_preset_passes: o.nvenc_preset_passes,
                ..synthetic()
            })?;
            Ok("Direct D3D11 NVENC OK".into())
        },
        probe,
        stream::run,
    )
}
