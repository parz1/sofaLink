//! Bounded desktop stimulus. Frame IDs and Windows QPC only, no pixel capture.
use anyhow::{Result, ensure};
use sofalink_media_host::scene_display::SceneDisplay;
use std::{
    thread,
    time::{Duration, Instant},
};
use windows::Win32::{
    System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency},
    UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext},
    UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN},
};

fn main() -> Result<()> {
    let mut hz = 0;
    // SAFETY: local counter and primary monitor metrics, no display reconfiguration.
    let (w, h) = unsafe {
        QueryPerformanceFrequency(&mut hz)?;
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        (
            GetSystemMetrics(SM_CXSCREEN) as u32,
            GetSystemMetrics(SM_CYSCREEN) as u32,
        )
    };
    ensure!(
        (1280..=7680).contains(&w) && w * 9 == h * 16 && hz > 0,
        "expected a 16:9 primary desktop"
    );
    let display = SceneDisplay::new(0, 0, w, h)?;
    println!("source {w} {h} {hz}");
    let rows = h / 32;
    let mut tiles = vec![0; (rows * w) as usize];
    let start = Instant::now();
    for id in 1..=3600u32 {
        if start.elapsed() >= Duration::from_secs(60) {
            break;
        }
        display.pump(id)?;
        let mut ticks = 0;
        // SAFETY: Windows writes a single counter value.
        unsafe { QueryPerformanceCounter(&mut ticks)? };
        display.draw(id);
        let code = 0xa5u64 | (u64::from(id) << 8) | (u64::from(id ^ 65535) << 24);
        for (x, p) in tiles[..w as usize].iter_mut().enumerate() {
            *p = if code & (1 << (x * 40 / w as usize)) == 0 {
                0xff000000
            } else {
                0xffffffff
            };
        }
        for y in 1..rows as usize {
            tiles.copy_within(0..w as usize, y * w as usize);
        }
        display.stamp(w, rows, &tiles);
        display.present()?;
        println!("{id} {ticks}");
        let due = Duration::from_nanos(u64::from(id) * 1_000_000_000 / 60);
        thread::sleep(due.saturating_sub(start.elapsed()));
    }
    Ok(())
}
