use anyhow::Result;
use sofalink_media_host::{audio::Audio, options::Options};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

#[derive(Default)]
pub struct Stats {
    pub count: AtomicU64,
    pub pts: AtomicU64,
    pub nonzero: AtomicU64,
}

impl Stats {
    pub fn offer(&self, audio: &Audio, bytes: &[u8], pts: u64) {
        audio.offer(bytes, pts, 0);
        self.count.fetch_add(1, Ordering::Relaxed);
        if bytes.iter().any(|v| *v != 0) {
            self.nonzero.fetch_add(1, Ordering::Relaxed);
        }
        self.pts.store(pts, Ordering::Relaxed);
    }
}

pub fn record(
    o: &Options,
    audio: Audio,
    start: Instant,
    stop: Arc<AtomicBool>,
    stats: Arc<Stats>,
    ready: std::sync::mpsc::Sender<()>,
) -> Result<()> {
    if !o.test_tone {
        return crate::wasapi::capture(o, &audio, start, &stop, &stats, ready);
    }
    ready.send(())?;
    let rate = o.audio_rate;
    let mut data = vec![0u8; rate as usize / 100 * 4];
    let mut next = 0;
    while !stop.load(Ordering::Acquire) {
        let tick = (start.elapsed().as_millis() / 10) as u64;
        if tick < next {
            thread::sleep(Duration::from_millis(1));
            continue;
        }
        next = tick + 1;
        for (i, frame) in data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let pos = (tick % 100) * (rate / 100) as u64 + i as u64;
            let s = ((pos as f64 * std::f64::consts::TAU * 440. / rate as f64).sin() * 655.) as i16;
            frame[..2].copy_from_slice(&s.to_le_bytes());
            frame[2..].copy_from_slice(&s.to_le_bytes());
        }
        let pts = tick * 10_000_000;
        stats.offer(&audio, &data, pts);
    }
    Ok(())
}
