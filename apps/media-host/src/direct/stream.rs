use crate::{
    sender::{Job, Peer, Pipeline},
    sound,
    video::Video,
};
use anyhow::{Context, Result};
use serde_json::json;
use sofalink_media_host::{
    audio::Audio,
    feedback,
    options::Options,
    phase::FramePacer,
    rtp::Packetizer,
    runtime::{Events, Log, now_ns},
};
use std::{
    io,
    net::{TcpListener, UdpSocket},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

pub fn run(o: &Options, log: &mut Log, stop: Arc<AtomicBool>) -> Result<()> {
    let mut video = Video::open(o)?;
    let mut datagrams = None;
    let listener = if o.transport == "udp" {
        datagrams = Some(crate::datagrams::Datagrams::open(o)?);
        None
    } else {
        let listener = TcpListener::bind((o.listen(), o.port))?;
        listener.set_nonblocking(true)?;
        Some(listener)
    };
    let udp = UdpSocket::bind((o.listen(), 5005))?;
    let audio = Audio::for_codec(&o.audio_codec);
    let stats = Arc::new(sound::Stats::default());
    let (tx, rx) = mpsc::sync_channel(256);
    let events = Events {
        tx,
        drops: Default::default(),
    };
    let codec = if o.benchmark_hevc { "hevc" } else { "avc" };
    let profile = if o.benchmark_hevc {
        "main"
    } else {
        &o.encoder_profile
    };
    #[cfg(feature = "gpu-load")]
    let phase_lock = o.phase_lock;
    #[cfg(not(feature = "gpu-load"))]
    let phase_lock = false;
    let config = json!({"type":"configuration","backend":"direct","send_window":o.send_window(),"log_mode":if o.background_log() {"background"} else {"inline"},"nvenc_async":o.nvenc_async,"nvenc_multipass":video.encoder.passes,"benchmark_clip":o.benchmark_nv12.is_some(),"codec":codec,"fec_group":if datagrams.is_some(){o.fec_group}else{0},"network_test":o.network_test,"pipeline":if datagrams.is_some(){"D3D11 NV12 -> NVENC -> RTP/SLF1/UDP"}else if o.benchmark_hevc {"D3D11 NV12 -> NVENC -> HEVC RTP/TCP"} else {"D3D11 NV12 -> NVENC -> H264 RTP/TCP"},
        "test_pattern":o.test_pattern,"test_tone":o.test_tone,"monitor_handle":o.monitor_handle,
        "width":o.width,"height":o.height,"fps":o.fps,"audioRate":o.audio_rate, "audio_codec_requested":o.audio_codec,"audio":!o.no_audio,
        "encoder_profile":profile,"encoder_preset":o.encoder_preset,"gop_size":o.gop_size,
        "hevc_refresh_headers":o.hevc_refresh_headers,"hevc_wide_rtp":o.hevc_wide_rtp,
        "bitrate":o.bitrate,"color_profile":o.color_profile,"diagnostics":o.diagnostics,"transport":o.transport,
        "encoder_frames_columns":["index","encoded_pts_ns","bytes","keyframe"]});
    #[cfg(feature = "gpu-load")]
    let config = {
        let mut config = config;
        if phase_lock {
            config["phase_request_delay_ns"] = sofalink_media_host::phase::REQUEST_DELAY_NS.into();
        }
        config["benchmark_desktop"] = o.benchmark_desktop.into();
        if let Some(adapter) = video.scene_adapter() {
            config["scene_adapter"] = adapter.into();
        }
        config
    };
    log.emit(config)?;
    let feedback = feedback::start(udp, o, events.clone(), stop.clone())?;
    let mut sender = None;
    let mut max_scan_ns = 0;
    let mut sender_stats = serde_json::Value::Null;
    let result = thread::scope(|scope| -> Result<()> {
        let epoch = now_ns();
        let start = Instant::now();
        let mut pacer = FramePacer::default();
        let mut reader = None;
        let result = (|| -> Result<()> {
            if !o.no_audio {
                sender = Some(audio.listen(
                    TcpListener::bind((o.listen(), 5006))?,
                    o.device,
                    o.diagnostics,
                )?);
                let (a, s, count) = (audio.clone(), stop.clone(), stats.clone());
                let (ready, started) = mpsc::channel();
                reader = Some(scope.spawn(move || sound::record(o, a, start, s, count, ready)));
                started
                    .recv_timeout(Duration::from_secs(6))
                    .context("audio startup")?;
            }
            let ssrc = (now_ns() as u32) ^ std::process::id();
            let wire = if o.hevc_wide_rtp {
                Packetizer::hevc_tcp(ssrc, 0)
            } else if o.benchmark_hevc {
                Packetizer::hevc(ssrc, 0)
            } else {
                Packetizer::new(ssrc, 0)
            };
            let mut pipeline = Pipeline::new(scope, o, wire)?;
            let mut socket: Option<Arc<Peer>> = None;
            let mut frame = 0;
            let mut refresh = true;
            let mut first_peer_pts = 0;
            let mut report = start;
            let mut timings = Vec::new();
            let mut total = 0u64;
            while !stop.load(Ordering::Acquire)
                && (o.seconds == 0 || start.elapsed().as_secs() < o.seconds)
            {
                if reader.as_ref().is_some_and(|h| h.is_finished()) {
                    break;
                }
                pipeline.tick(log)?;
                if socket.as_ref().is_some_and(|peer| peer.failed()) {
                    socket = None;
                }
                for mut ev in rx.try_iter().take(256) {
                    if phase_lock && ev["type"] == "client" {
                        pacer.observe(&ev["metrics"], now_ns(), epoch);
                    }
                    if ev["type"] == "keyframe_request" {
                        refresh = true;
                        ev = json!({"type":"keyframe_requested","sequence":ev["sequence"],"accepted":true});
                    }
                    log.emit(ev)?;
                }
                if let Some(net) = &mut datagrams
                    && net.subscribe(o)?
                {
                    first_peer_pts = pacer.timing(frame, u64::from(o.fps)).0;
                    refresh = true;
                }
                if let Some(listener) = &listener
                    && socket.is_none()
                {
                    match listener.accept() {
                        Ok((peer, addr)) if addr.ip() == o.device => {
                            peer.set_nonblocking(false)?;
                            peer.set_nodelay(true)?;
                            // Absorb short TCP scheduling stalls without an unbounded frame queue.
                            // A single 40 Mbps / 60 Hz access unit exceeds 64 KiB on average.
                            if o.fps >= 60 && o.bitrate >= 32_000 {
                                socket2::SockRef::from(&peer).set_send_buffer_size(256 * 1024)?;
                            }
                            peer.set_write_timeout(Some(Duration::from_millis(200)))?;
                            // A frame submitted for the previous connection may still
                            // be pending. Start the new peer on its own forced IDR.
                            first_peer_pts = pacer.timing(frame, u64::from(o.fps)).0;
                            socket = Some(Peer::new(peer));
                            refresh = true;
                        }
                        Ok(_) => (),
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => (),
                        Err(e) => return Err(e.into()),
                    }
                }
                let fps = o.fps as u64;
                let elapsed = start.elapsed().as_nanos() as u64;
                let deadline = pacer.timing(frame, fps).0;
                if elapsed >= deadline && !video.encoder.full() {
                    frame = frame.max(pacer.frame_due(elapsed, fps));
                    if pipeline.admit(video.encoder.depth()) {
                        let (pts, stamp) = pacer.timing(frame, fps);
                        let capture = now_ns();
                        video.prepare(frame)?;
                        video.encoder.submit(pts, stamp, capture, refresh)?;
                        #[cfg(feature = "gpu-load")]
                        if let Some(event) = video.capture_event(stamp) {
                            log.emit(event)?;
                        }
                        refresh = false;
                    }
                    frame += 1;
                }
                let until_next = pacer.timing(frame, fps).0;
                let remaining = until_next.saturating_sub(start.elapsed().as_nanos() as u64);
                let sleep = Duration::from_nanos(remaining.min(5_000_000));
                if !video.encoder.pending() {
                    pipeline.wait(sleep, log)?;
                    continue;
                }
                let timeout = if video.encoder.full() {
                    Duration::from_millis(5)
                } else {
                    sleep
                };
                let Some(encoded) = video.encoder.receive(timeout)? else {
                    continue;
                };
                timings.push((encoded.end - encoded.begin) as f64 / 1e6);
                total += 1;
                if total == 1 {
                    log.emit(json!({"type":"media_clock","video_rtp_offset_ns":0}))?;
                    log.emit(json!({"type":"host_ready","capture_caps":"D3D11","encoder_input_caps":"D3D11Memory NV12"}))?;
                }
                let phase = phase_lock.then(|| {
                    json!({"rtp":encoded.stamp, "source_id":frame - 1,
                    "shift_ns":pacer.shift_ns(), "active":pacer.active(),
                    "audio_delay_ns":pacer.audio_delay_ns(),
                    "deadline_ns":epoch + encoded.pts})
                });
                let eligible = encoded.pts >= first_peer_pts;
                let job = Job {
                    frame: encoded,
                    index: total,
                    phase,
                    peer: if eligible { socket.clone() } else { None },
                };
                pipeline.submit(job, if eligible { datagrams.as_mut() } else { None }, log)?;

                if phase_lock {
                    pacer.advance(now_ns());
                }
                if report.elapsed() >= Duration::from_secs(1) {
                    timings.sort_by(f64::total_cmp);
                    let n = timings.len();
                    let mut host = json!({"type":"host","encoded_fps":n as f64/report.elapsed().as_secs_f64(),
                        "encoder_ms_p50":timings[n/2],"encoder_ms_p95":timings[n*95/100],
                        "audio_capture_buffers":stats.count.load(Ordering::Relaxed),
                        "audio_nonzero_buffers":stats.nonzero.load(Ordering::Relaxed),
                        "audio_media_pts_ns":stats.pts.load(Ordering::Relaxed),"audio_capture_running_ns":stats.pts.load(Ordering::Relaxed)});
                    let mut diag = json!({"type":"host_diagnostics","capture_frames":total,"trace_drops":events.drops.load(Ordering::Relaxed)});
                    if let Some(net) = &datagrams {
                        host["udp"] = json!({"sent":net.sent,"errors":net.errors,"injected":net.injected,"delayed":net.delayed});
                    }
                    audio.report(&mut host, &mut diag);
                    log.emit(host)?;
                    if o.diagnostics {
                        log.emit(diag)?;
                    }
                    report = Instant::now();
                    timings.clear();
                }
            }
            sender_stats = pipeline.finish(log)?;
            max_scan_ns = pipeline.max_scan_ns;
            Ok(())
        })();
        stop.store(true, Ordering::Release);
        audio.stop();
        if let Some(h) = reader {
            h.join().ok().context("audio worker panicked")??;
        }
        result
    });
    let _ = feedback.join();
    if let Some(h) = sender {
        let _ = h.join();
    }
    result?;
    drop(video);
    let mut stopped = json!({"type":"host_stopped"});
    if o.diagnostics && o.test_pattern {
        stopped["sender"] = sender_stats;
        stopped["max_scan_ns"] = max_scan_ns.into();
        stopped["trace_drops"] = events.drops.load(Ordering::Relaxed).into();
    }
    log.emit(stopped)
}
