//! Check the requested mode using synthetic video before opening a real display.
use anyhow::{Context, Result, ensure};
use gst::prelude::*;
use sofalink_core::{
    AudioCapability, DeviceCapabilities, MEDIA_SCHEMA_VERSION, StreamRequest, VideoCapability,
};
use std::path::Path;

fn supported(description: &str, audio: bool) -> Result<bool> {
    let pipeline = gst::parse::launch(description)?;
    let bus = pipeline.bus().context("missing probe bus")?;
    let ok = if pipeline.set_state(gst::State::Playing).is_err() {
        false
    } else if audio {
        let (result, state, _) = pipeline.state(gst::ClockTime::from_seconds(2));
        result.is_ok()
            && state == gst::State::Playing
            && bus
                .timed_pop_filtered(gst::ClockTime::ZERO, &[gst::MessageType::Error])
                .is_none()
    } else {
        bus.timed_pop_filtered(
            gst::ClockTime::from_seconds(5),
            &[gst::MessageType::Error, gst::MessageType::Eos],
        )
        .is_some_and(|m| m.type_() == gst::MessageType::Eos)
    };
    pipeline.set_state(gst::State::Null)?;
    Ok(ok)
}

pub fn check(path: &Path) -> Result<DeviceCapabilities> {
    let raw = std::fs::read_to_string(path)?;
    let request: StreamRequest = serde_json::from_str(raw.trim_start_matches('\u{feff}'))?;
    request.validate().map_err(anyhow::Error::msg)?;
    let mode = request.video;
    let rate = request.bitrate_kbit;
    let encoder = gst::ElementFactory::make("nvd3d11h264enc").build()?;
    let limit = encoder
        .find_property("bitrate")
        .context("missing bitrate property")?
        .downcast::<gst::glib::ParamSpecUInt>()
        .ok()
        .context("unsupported encoder bitrate type")?
        .maximum();
    ensure!(rate <= limit, "requested bitrate exceeds encoder capacity");
    drop(encoder);
    let profile = |name: &str| {
        supported(
            &format!(
                "videotestsrc num-buffers=3 ! video/x-raw,width={},height={},framerate={}/1 \
        ! d3d11upload ! d3d11convert ! video/x-raw(memory:D3D11Memory),format=NV12,colorimetry=2:3:5:1 \
        ! nvd3d11h264enc preset=p4 tune=ultra-low-latency rc-mode=cbr bitrate={rate} vbv-buffer-size={} gop-size=-1 bframes=0 rc-lookahead=0 zerolatency=true \
        ! video/x-h264,profile={name},stream-format=byte-stream,alignment=au ! fakesink sync=false",
                mode.width,
                mode.height,
                mode.fps,
                (rate / mode.fps).max(1)
            ),
            false,
        )
    };
    let high = profile("high")?;
    let baseline = profile("baseline")?;
    ensure!(
        high || baseline,
        "NVENC does not support the requested mode"
    );
    let mut audio = Vec::new();
    let format = request.audio;
    if format.channels == 2
        && matches!(format.sample_rate, 44100 | 48000)
        && supported(
            &format!(
                "wasapi2src loopback=true low-latency=true provide-clock=false loopback-silence-on-device-mute=false \
           ! audioconvert ! audioresample ! audio/x-raw,format=S16LE,rate={},channels=2,layout=interleaved \
           ! appsink max-buffers=2 drop=true sync=false",
                format.sample_rate
            ),
            true,
        )?
    {
        audio.push(AudioCapability {
            format,
            low_latency_output: None,
        });
    }
    Ok(DeviceCapabilities {
        version: MEDIA_SCHEMA_VERSION,
        audio,
        display: None,
        video: vec![VideoCapability {
            implementation: "nvd3d11h264enc".into(),
            codec: request.codec,
            mode,
            high,
            baseline,
            hardware: true,
            on_demand_idr: true,
            color: request.color,
            max_bitrate_kbit: limit.min(100000),
        }],
    })
}
