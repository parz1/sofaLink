#![forbid(unsafe_code)]
use gst::prelude::*;
use std::{
    sync::{Arc, Mutex},
    time::Instant,
};

#[derive(Default, Debug)]
struct Stats {
    packets: u32,
    markers: u32,
    max_payload: usize,
    blocks: u32,
    bytes: usize,
    nonzero: u32,
    invalid: u32,
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let before = Instant::now();
    gst::init()?;
    println!("{}", gst::version_string());
    for name in [
        "videotestsrc",
        "d3d11upload",
        "d3d11convert",
        "nvd3d11h264enc",
        "rtph264pay",
        "rtpstreampay",
        "tcpserversink",
        "audiotestsrc",
        "appsink",
        "wasapi2src",
        "d3d11screencapturesrc",
    ] {
        let f = gst::ElementFactory::find(name).ok_or(format!("missing {name}"))?;
        println!("{name}: {}", f.plugin_name().unwrap());
    }
    // Keep the current AVD encoder settings. The TCP sink is replaced with a local
    // appsink so we can inspect RFC 4571 framing without opening any sockets.
    let pipeline = gst::parse::launch(
        "
        videotestsrc name=capture num-buffers=30 is-live=true pattern=ball
        ! video/x-raw,width=1280,height=720,framerate=30/1
        ! d3d11upload
        ! d3d11convert
        ! video/x-raw(memory:D3D11Memory),format=NV12,width=1280,height=720,framerate=30/1,colorimetry=2:4:7:1
        ! queue max-size-buffers=1 max-size-time=0 max-size-bytes=0 leaky=downstream
        ! nvd3d11h264enc name=encoder preset=p4 tune=ultra-low-latency rc-mode=cbr bitrate=8000 vbv-buffer-size=266 gop-size=15 bframes=0 rc-lookahead=0 zerolatency=true
        ! video/x-h264,stream-format=byte-stream,alignment=au,profile=baseline
        ! rtph264pay name=pay pt=96 mtu=1200 config-interval=-1 aggregate-mode=none timestamp-offset=0
        ! rtpstreampay
        ! appsink name=video sync=false async=false

        audiotestsrc is-live=true num-buffers=100 samplesperbuffer=480 volume=0.02 wave=sine
        ! audioconvert
        ! audioresample
        ! audio/x-raw,format=S16LE,rate=48000,channels=2,layout=interleaved
        ! appsink name=pcm max-buffers=2 drop=true sync=false
        ",
    )?
    .downcast::<gst::Pipeline>()
    .expect("two independent media branches require a pipeline");
    pipeline.use_clock(Some(&gst::SystemClock::obtain()));
    let stats = Arc::new(Mutex::new(Stats::default()));
    for name in ["video", "pcm"] {
        let st = stats.clone();
        let sink = pipeline
            .by_name(name)
            .unwrap()
            .downcast::<gst_app::AppSink>()
            .unwrap();
        sink.set_callbacks(
            gst_app::AppSinkCallbacks::builder()
                .new_sample(move |sink| {
                    let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    let buf = sample.buffer().ok_or(gst::FlowError::Error)?;
                    let map = buf.map_readable().map_err(|_| gst::FlowError::Error)?;
                    let data = map.as_slice();
                    let mut s = st.lock().unwrap();
                    if name == "video" {
                        if data.len() < 14
                            || data.len() > 1202
                            || usize::from(u16::from_be_bytes([data[0], data[1]])) != data.len() - 2
                            || data[2] >> 6 != 2
                            || data[3] & 127 != 96
                        {
                            s.invalid += 1;
                        } else {
                            s.packets += 1;
                            s.markers += u32::from(data[3] & 128 != 0);
                            s.max_payload = s.max_payload.max(data.len() - 2);
                        }
                    } else {
                        if buf.pts().is_none() || data.len() != 1920 {
                            s.invalid += 1;
                        }
                        s.blocks += 1;
                        s.bytes += data.len();
                        s.nonzero += u32::from(data.iter().any(|x| *x != 0));
                    }
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );
    }
    let bus = pipeline.bus().unwrap();
    let mut eos = false;
    pipeline.set_state(gst::State::Playing)?;
    let (r, s, _) = pipeline.state(gst::ClockTime::from_seconds(5));
    println!(
        "state={r:?} {s:?} setup_ms={}",
        before.elapsed().as_millis()
    );
    let pad = pipeline
        .by_name("encoder")
        .unwrap()
        .static_pad("sink")
        .unwrap();
    let mut force = None;
    while before.elapsed().as_secs() < 10 {
        if force.is_none() && stats.lock().unwrap().markers >= 5 {
            force = Some(
                pad.send_event(
                    gst_video::video_event::DownstreamForceKeyUnitEvent::builder()
                        .all_headers(true)
                        .count(1)
                        .build(),
                ),
            );
        }
        if let Some(msg) = bus.timed_pop(gst::ClockTime::from_mseconds(100)) {
            match msg.view() {
                gst::MessageView::Eos(..) => {
                    eos = true;
                    break;
                }
                gst::MessageView::Error(e) => {
                    eprintln!("Error {} {:?}", e.error(), e.debug());
                    break;
                }
                _ => {}
            }
        }
    }
    let caps = pad.current_caps();
    println!("caps={caps:?} force_accepted={force:?}, eos={eos}");
    pipeline.set_state(gst::State::Null)?;
    let st = stats.lock().unwrap();
    println!("{:?} final={:?}", st, pipeline.current_state());
    assert!(
        r.is_ok()
            && s == gst::State::Playing
            && pipeline.current_state() == gst::State::Null
            && eos
            && caps.unwrap().to_string().contains("D3D11Memory")
            && force == Some(true)
            && st.markers >= 20
            && st.nonzero >= 90
            && st.invalid == 0
    );
    Ok(())
}
