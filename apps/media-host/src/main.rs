#![deny(unsafe_code)]
use sofalink_media_host::{
    feedback,
    runtime::{self, Events, Log, now_ns},
};
mod pipeline;
mod probe;

use anyhow::{Context, Result, bail, ensure};

use gst::prelude::*;
use serde_json::{Value, json};
use sofalink_media_host::{audio::Audio, options::Options};
use std::{
    net::{TcpListener, UdpSocket},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    time::Instant,
};

fn run(o: &Options, log: &mut Log, stop: Arc<AtomicBool>) -> Result<()> {
    let monitor = if o.monitor_handle != 0 {
        pipeline::monitor(o.monitor_handle)?
    } else {
        Value::Null
    };
    let description = o.pipeline();
    let p = gst::parse::launch(&description)?
        .downcast::<gst::Pipeline>()
        .ok()
        .context("expected a pipeline")?;
    let timing = Arc::new(Mutex::new(pipeline::Timing::default()));
    let audio = Audio::default();
    let (tx, rx) = mpsc::sync_channel(256);
    let events = Events {
        tx,
        drops: Arc::new(AtomicU64::new(0)),
    };
    let input = pipeline::configure(&p, o, timing.clone(), audio.clone(), events.clone())?;
    let bus = p.bus().context("missing pipeline bus")?;
    let feedback = UdpSocket::bind((o.listen(), 5005))?;
    let listener = if o.no_audio {
        None
    } else {
        Some(TcpListener::bind((o.listen(), 5006))?)
    };
    let feedback = feedback::start(feedback, o, events.clone(), stop.clone())?;
    let mut sender = None;
    let result = (|| -> Result<()> {
        if let Some(listener) = listener {
            sender = Some(audio.listen(listener, o.device, o.diagnostics)?);
        }
        log.emit(json!({"type":"configuration","backend":"rust","pipeline":description,
            "width":o.width,"height":o.height,"fps":o.fps,"audioRate":o.audio_rate,"audio":!o.no_audio,
            "color_profile":o.color_profile,"colorimetry":o.color(),"encoder_preset":o.encoder_preset,
            "encoder_profile":o.encoder_profile,"audio_device":o.audio_device,"monitor":monitor,
            "gop_size":o.gop_size,"vbv_frames":o.vbv_frames,"bitrate":o.bitrate,"transport":o.transport,
            "audio_include_pid":o.audio_include_pid,"diagnostics":o.diagnostics,
            "encoder_frames_columns":["index","encoded_pts_ns","bytes","keyframe"],
            "latency_scope":"encoder input->encoded output; client first packet->Surface callback; neither is glass-to-glass"}))?;
        if stop.load(Ordering::Acquire) {
            return Ok(());
        }
        let start = Instant::now();
        let mut last = start;
        p.set_state(gst::State::Playing)?;
        let (result, current, _) = p.state(gst::ClockTime::from_seconds(5));
        result?;
        ensure!(
            current == gst::State::Playing,
            "GStreamer Playing state was not confirmed"
        );
        if stop.load(Ordering::Acquire) {
            return Ok(());
        }
        log.emit(
            json!({"type":"host_ready","capture_caps":pipeline::caps(&p,"capture","src"),
            "encoder_input_caps":pipeline::caps(&p,"encoder","sink")}),
        )?;
        let mut keys = 0;
        while !stop.load(Ordering::Acquire)
            && (o.seconds == 0 || start.elapsed().as_secs() < o.seconds)
        {
            if let Some(msg) = bus.timed_pop(gst::ClockTime::from_mseconds(10)) {
                match msg.view() {
                    gst::MessageView::Error(e) => bail!("{} {:?}", e.error(), e.debug()),
                    gst::MessageView::Eos(_) => break,
                    _ => {}
                }
            }
            for mut event in rx.try_iter().take(256) {
                if event["type"] == "keyframe_request" {
                    keys += 1;
                    let accepted = input.send_event(
                        gst_video::video_event::DownstreamForceKeyUnitEvent::builder()
                            .all_headers(true)
                            .count(keys)
                            .build(),
                    );
                    event = json!({"type":"keyframe_requested","accepted":accepted,"sequence":event["sequence"]});
                }
                log.emit(event)?;
            }
            if last.elapsed().as_secs() >= 1 {
                let (mut host, mut diag) = timing.lock().unwrap().report(&mut last);
                audio.report(&mut host, &mut diag);
                log.emit(host)?;
                if o.diagnostics {
                    diag["trace_drops"] = json!(events.drops.load(Ordering::Relaxed));
                    log.emit(diag)?;
                }
            }
        }
        Ok(())
    })();
    stop.store(true, Ordering::Release);
    audio.stop();
    let shutdown = p.set_state(gst::State::Null);
    let _ = feedback.join();
    if let Some(sender) = sender {
        let _ = sender.join();
    }
    shutdown?;
    result?;
    log.emit(json!({"type":"host_stopped"}))
}

fn check_plugins() -> Result<()> {
    for name in [
        "d3d11screencapturesrc",
        "d3d11upload",
        "nvd3d11h264enc",
        "d3d11convert",
        "rtph264pay",
        "rtpstreampay",
        "tcpserversink",
        "udpsink",
        "videotestsrc",
        "audiotestsrc",
        "audioconvert",
        "audioresample",
        "wasapi2src",
        "appsink",
        "videorate",
        "queue",
        "fakesink",
    ] {
        ensure!(
            gst::ElementFactory::find(name).is_some(),
            "missing GStreamer plugin {name}"
        );
    }
    Ok(())
}

fn main() -> Result<()> {
    gst::init()?;
    runtime::entry(
        |_| {
            check_plugins()?;
            Ok(format!(
                "Rust media host: {} plugins available",
                gst::version_string()
            ))
        },
        |path| {
            check_plugins()?;
            probe::check(path)
        },
        run,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn windows_graphs_parse_without_starting_capture() {
        gst::init().unwrap();
        check_plugins().unwrap();
        for args in [
            "--audio-include-pid 123 --monitor-handle 1 --gop-size -1",
            "--audio-exclude-pid 456 --audio-rate 44100",
            "--audio-device endpoint",
            "--no-audio --transport udp",
        ] {
            let o = Options::try_parse_from(
                ["media", "--device", "127.0.0.1"]
                    .into_iter()
                    .chain(args.split_whitespace()),
            )
            .unwrap();
            o.validate().unwrap();
            let p = gst::parse::launch(&o.pipeline())
                .unwrap()
                .downcast::<gst::Pipeline>()
                .unwrap();
            // Only configure properties on the unstarted graph. No device, port or audio endpoint opens.
            let (tx, _) = mpsc::sync_channel(1);
            let events = Events {
                tx,
                drops: Arc::new(AtomicU64::new(0)),
            };
            pipeline::configure(&p, &o, Default::default(), Audio::default(), events).unwrap();
            assert_eq!(p.current_state(), gst::State::Null);
        }
    }
}
