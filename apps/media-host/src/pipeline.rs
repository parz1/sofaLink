use crate::{Events, now_ns};
use anyhow::{Context, Result, ensure};
use gst::prelude::*;
use serde_json::{Value, json};
use sofalink_media_host::{audio::Audio, options::Options};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Instant,
};

#[cfg(windows)]
#[allow(unsafe_code)]
pub fn monitor(handle: usize) -> Result<Value> {
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITORINFO};
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: HMONITOR is an opaque Windows identifier. The OS validates it and writes
    // to this live, correctly sized MONITORINFO only for the duration of the call.
    ensure!(
        unsafe { GetMonitorInfoW(handle as _, &mut info) } != 0,
        "selected monitor is unavailable"
    );
    let rect = info.rcMonitor;
    Ok(
        json!({"handle":handle,"x":rect.left,"y":rect.top,"width":rect.right-rect.left,
        "height":rect.bottom-rect.top,"primary":info.dwFlags&1!=0}),
    )
}
#[cfg(not(windows))]
pub fn monitor(_: usize) -> Result<Value> {
    anyhow::bail!("monitor selection requires Windows")
}

#[derive(Default)]
pub struct Timing {
    captures: BTreeMap<u64, u64>,
    submitted: BTreeMap<u64, (Option<u64>, u64)>,
    encoded: BTreeMap<u64, (Option<u64>, u64, u64)>,
    encoder_shift: Option<i64>,
    video_offset: Option<i64>,
    last_pts: Option<u64>,
    format: Option<String>,
    captured: u64,
    frames: u64,
    last_frames: u64,
    encode_ms: Vec<f64>,
    audio_buffers: u64,
    nonzero: u64,
    audio_pts: u64,
    audio_running: u64,
}

impl Timing {
    pub fn report(&mut self, started: &mut Instant) -> (Value, Value) {
        let fps = (self.frames - self.last_frames) as f64 / started.elapsed().as_secs_f64();
        *started = Instant::now();
        self.last_frames = self.frames;
        self.encode_ms.sort_by(f64::total_cmp);
        let n = self.encode_ms.len();
        let host = json!({"type":"host","encoded_fps":fps,
            "encoder_ms_p50":self.encode_ms.get(n/2),"encoder_ms_p95":self.encode_ms.get(n*95/100),
            "audio_capture_buffers":self.audio_buffers,"audio_nonzero_buffers":self.nonzero,
            "audio_media_pts_ns":self.audio_pts,"audio_capture_running_ns":self.audio_running});
        self.encode_ms.clear();
        (
            host,
            json!({"type":"host_diagnostics","capture_frames":self.captured}),
        )
    }
    fn output(&mut self, pad: &gst::Pad, buf: &gst::BufferRef, diag: bool, events: &Events) {
        let end = now_ns();
        self.frames += 1;
        let Some(pts) = buf.pts().map(|t| t.nseconds()) else {
            return;
        };
        if self.encoder_shift.is_none()
            && let Some((&first, _)) = self.submitted.first_key_value()
        {
            self.encoder_shift = Some(pts as i64 - first as i64);
            events.send(json!({"type":"encoder_timestamp_offset","ns":self.encoder_shift}));
        }
        let input = pts.wrapping_sub(self.encoder_shift.unwrap_or(0) as u64);
        if let Some((capture, begin)) = self.submitted.remove(&input) {
            if self.encode_ms.len() < 1024 {
                self.encode_ms.push((end - begin) as f64 / 1e6);
            }
            if diag {
                self.encoded.insert(pts, (capture, begin, end));
                if self.encoded.len() > 240 {
                    self.encoded.pop_first();
                }
            }
        }
        if diag {
            let caps = pad.current_caps().map(|c| c.to_string());
            if caps != self.format {
                events.send(json!({"type":"encoder_format","caps":caps}));
                self.format = caps;
            }
            let idr = u8::from(!buf.flags().contains(gst::BufferFlags::DELTA_UNIT));
            events.send(json!({"type":"encoder_frames","rows":[[self.frames,pts,buf.size(),idr]]}));
        }
    }

    fn rtp(&mut self, pad: &gst::Pad, buf: &gst::BufferRef, diag: bool, events: &Events) {
        let Some(pts) = buf.pts() else { return };
        if self.video_offset.is_some() && (!diag || self.last_pts == Some(pts.nseconds())) {
            return;
        }
        let mut bytes = [0; 4];
        if buf.size() < 12 || buf.copy_to_slice(4, &mut bytes).is_err() {
            return;
        }
        let stamp = u32::from_be_bytes(bytes);
        self.last_pts = Some(pts.nseconds());
        if diag && let Some((capture, begin, end)) = self.encoded.remove(&pts.nseconds()) {
            events.send(json!({"type":"host_frames","rows":[[stamp,capture,begin,end,now_ns()]]}));
        }
        // NVENC can shift output PTS by hours. Compare the segment's running time,
        // never the raw encoder PTS, with the first 90 kHz RTP timestamp.
        if self.video_offset.is_none()
            && let Some(event) = pad.sticky_event::<gst::event::Segment>(0)
            && let Some(time) = running(event.segment(), pts)
        {
            self.video_offset = Some(time as i64 - (stamp as i64 * 1_000_000_000 / 90_000));
            events.send(json!({"type":"media_clock","video_rtp_offset_ns":self.video_offset}));
        }
    }
}

fn running(segment: &gst::Segment, pts: gst::ClockTime) -> Option<u64> {
    Some(
        segment
            .downcast_ref::<gst::ClockTime>()?
            .to_running_time(pts)?
            .nseconds(),
    )
}
fn pad(p: &gst::Pipeline, element: &str, name: &str) -> Result<gst::Pad> {
    p.by_name(element)
        .and_then(|e| e.static_pad(name))
        .with_context(|| format!("missing {element}.{name}"))
}
pub fn caps(p: &gst::Pipeline, name: &str, direction: &str) -> Option<String> {
    pad(p, name, direction)
        .ok()?
        .current_caps()
        .map(|caps| caps.to_string())
}

pub fn configure(
    p: &gst::Pipeline,
    o: &Options,
    state: Arc<Mutex<Timing>>,
    audio: Audio,
    events: Events,
) -> Result<gst::Pad> {
    if let Some(path) = &o.benchmark_nv12 {
        p.by_name("clip")
            .context("missing benchmark source")?
            .set_property("location", path.to_str().context("invalid clip path")?);
    }
    p.use_clock(Some(&gst::SystemClock::obtain()));
    if o.monitor_handle != 0 {
        let capture = p.by_name("capture").context("missing capture")?;
        ensure!(
            capture.has_property("monitor-handle"),
            "monitor selection not supported"
        );
        capture.set_property_from_str("monitor-handle", &o.monitor_handle.to_string());
        ensure!(
            capture.property::<u64>("monitor-handle") == o.monitor_handle as u64,
            "monitor selection failed"
        );
    }
    if let Some(device) = &o.audio_device {
        p.by_name("capture_audio")
            .context("missing WASAPI capture")?
            .set_property("device", device);
    }
    let diag = o.diagnostics;
    if diag {
        let timing = state.clone();
        pad(p, "capture", "src")?.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
            if let Some(pts) = info.buffer().and_then(|b| b.pts()) {
                let mut t = timing.lock().unwrap();
                t.captured += 1;
                t.captures.insert(pts.nseconds(), now_ns());
                if t.captures.len() > 240 {
                    t.captures.pop_first();
                }
            }
            gst::PadProbeReturn::Ok
        });
    }
    let input = pad(p, "encoder", "sink")?;
    let timing = state.clone();
    input.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
        if let Some(pts) = info.buffer().and_then(|b| b.pts()) {
            let mut t = timing.lock().unwrap();
            let capture = t.captures.remove(&pts.nseconds());
            t.submitted.insert(pts.nseconds(), (capture, now_ns()));
            if t.submitted.len() > 240 {
                t.submitted.pop_first();
            }
        }
        gst::PadProbeReturn::Ok
    });
    let timing = state.clone();
    let output = events.clone();
    pad(p, "encoder", "src")?.add_probe(gst::PadProbeType::BUFFER, move |pad, info| {
        if let Some(buf) = info.buffer() {
            timing.lock().unwrap().output(pad, buf, diag, &output);
        }
        gst::PadProbeReturn::Ok
    });
    let timing = state.clone();
    pad(p, "pay", "src")?.add_probe(
        gst::PadProbeType::BUFFER | gst::PadProbeType::BUFFER_LIST,
        move |pad, info| {
            let first = info
                .buffer()
                .map(|b| b.as_ref())
                .or_else(|| info.buffer_list()?.get(0));
            if let Some(buf) = first {
                timing.lock().unwrap().rtp(pad, buf, diag, &events);
            }
            gst::PadProbeReturn::Ok
        },
    );
    if !o.no_audio {
        let sink = p
            .by_name("pcm")
            .context("missing audio sink")?
            .downcast::<gst_app::AppSink>()
            .ok()
            .context("invalid appsink")?;
        sink.set_callbacks(
            gst_app::AppSinkCallbacks::builder()
                .new_sample(move |sink| {
                    let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    let buf = sample.buffer().ok_or(gst::FlowError::Error)?;
                    let map = buf.map_readable().map_err(|_| gst::FlowError::Error)?;
                    let Some(pts) = sample.segment().and_then(|seg| running(seg, buf.pts()?))
                    else {
                        return Ok(gst::FlowSuccess::Ok);
                    };
                    let nonzero = map.as_slice().iter().any(|&b| b != 0);
                    let offset = {
                        let mut t = state.lock().unwrap();
                        t.audio_buffers += 1;
                        t.nonzero += u64::from(nonzero);
                        t.audio_pts = pts;
                        if diag {
                            t.audio_running =
                                sink.current_running_time().map_or(0, |t| t.nseconds());
                        }
                        t.video_offset
                    };
                    if let Some(offset) = offset {
                        audio.offer(map.as_slice(), pts, offset);
                    }
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );
    }
    Ok(input)
}
