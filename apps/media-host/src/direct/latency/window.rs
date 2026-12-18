//! Present a known frame without taking focus. Keep a small set of RGB references
//! so nothing composited over the test window can reach the encoder.
use super::{HEIGHT, LEFT, Readback, TOP, WIDTH};
use anyhow::{Context, Result, ensure};
use sofalink_media_host::{runtime::now_ns, scene_display::SceneDisplay};
use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
#[derive(Clone, Copy)]
pub(super) struct Stamp {
    pub id: u32,
    pub render: u64,
    pub present: u64,
}
type History = Arc<Mutex<VecDeque<(Stamp, Vec<u32>)>>>;

pub(super) struct Window {
    history: History,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<Result<()>>>,
}

impl Window {
    pub fn start() -> Result<Self> {
        let history = History::default();
        let stop = Arc::new(AtomicBool::new(false));
        let (frames, cancel) = (history.clone(), stop.clone());
        let thread = thread::Builder::new()
            .name("latency-window".into())
            .spawn(move || run(frames, cancel))?;
        let mut window = Self {
            history,
            stop,
            thread: Some(thread),
        };
        let start = Instant::now();
        while window.history.lock().unwrap().is_empty() {
            window.check()?;
            ensure!(
                start.elapsed() < Duration::from_secs(6),
                "timed out starting D3D11 render thread"
            );
            thread::sleep(Duration::from_millis(5));
        }
        Ok(window)
    }

    pub fn diagnostics(&self, pixels: &[u32]) -> String {
        let frames = self.history.lock().unwrap();
        let id = read_number(pixels);
        let different = frames
            .iter()
            .find(|(s, _)| s.id == id)
            .map(|(_, reference)| reference.iter().zip(pixels).filter(|(a, b)| a != b).count());
        format!(
            "history={}, differing pixels for matched stamp={different:?}",
            frames.len()
        )
    }
    pub fn check(&mut self) -> Result<()> {
        if self.thread.as_ref().is_some_and(|t| t.is_finished()) {
            self.thread
                .take()
                .unwrap()
                .join()
                .ok()
                .context("render thread panicked")??;
            anyhow::bail!("render window closed");
        }
        Ok(())
    }
    pub fn identify(&mut self, pixels: &[u32]) -> Result<Option<Stamp>> {
        self.check()?;
        let id = read_number(pixels);
        let frames = self.history.lock().unwrap();
        Ok(frames
            .iter()
            .rev()
            .find(|(s, reference)| s.id == id && reference == pixels)
            .map(|(s, _)| *s))
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

// A row of sixteen 8x8 black/white tiles. IDs do not wrap in a bounded test.
fn number(id: u32) -> [u32; 128 * 8] {
    std::array::from_fn(|i| {
        if id & (1 << ((i % 128) / 8)) != 0 {
            0xffff_ffff
        } else {
            0xff00_0000
        }
    })
}
fn read_number(pixels: &[u32]) -> u32 {
    (0..16).fold(0, |id, bit| {
        id | (((pixels[bit * 8 + 4] & 255) >> 7) << bit)
    })
}

fn run(history: History, stop: Arc<AtomicBool>) -> Result<()> {
    let display = SceneDisplay::new(LEFT, TOP, WIDTH, HEIGHT)?;
    let reference = Readback::new(&display.device)?;
    let start = Instant::now();
    for id in 1.. {
        if stop.load(Ordering::Acquire) {
            return Ok(());
        }
        display.pump(id)?;
        let render = now_ns();
        display.draw(id);
        display.stamp(128, 8, &number(id));
        let pixels = reference.copy(&display.context, &display.target)?;
        let present = now_ns();
        let mut frames = history.lock().unwrap();
        frames.push_back((
            Stamp {
                id,
                render,
                present,
            },
            pixels,
        ));
        if frames.len() > 12 {
            frames.pop_front();
        }
        drop(frames);
        display.present()?;
        let due = Duration::from_nanos(u64::from(id) * 1_000_000_000 / 30);
        thread::sleep(due.saturating_sub(start.elapsed()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn marker_alone_cannot_authorize_occluded_pixels() {
        let mut window = Window {
            history: History::default(),
            stop: Arc::new(AtomicBool::new(true)),
            thread: None,
        };
        let mut pixels = number(3519).to_vec();
        let stamp = Stamp {
            id: 3519,
            render: 1,
            present: 2,
        };
        window
            .history
            .lock()
            .unwrap()
            .push_back((stamp, pixels.clone()));
        assert_eq!(window.identify(&pixels).unwrap().unwrap().id, stamp.id);
        pixels[700] ^= 1;
        assert!(window.identify(&pixels).unwrap().is_none());
    }
}
