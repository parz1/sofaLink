//! Independent offscreen game-like GPU contention. No desktop or media endpoints.
use anyhow::{Context, Result, ensure};
use clap::Parser;
use serde_json::json;
use sofalink_media_host::scene::Scene;
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{HANDLE, HMODULE, WAIT_OBJECT_0},
        Graphics::{Direct3D::D3D_DRIVER_TYPE_HARDWARE, Direct3D11::*, Dxgi::Common::*},
        System::Threading::{CreateEventW, WaitForSingleObject},
    },
    core::Interface,
};

#[derive(Parser)]
struct Args {
    /// Requested wall-time duty cycle. The benchmark measures GPU utilization separately.
    #[arg(long, default_value_t=60, value_parser=clap::value_parser!(u32).range(0..=100))]
    duty: u32,
    #[arg(long, default_value_t=15, value_parser=clap::value_parser!(u64).range(1..=900))]
    seconds: u64,
    /// Also exit when the parent closes the command pipe.
    #[arg(long)]
    control_stdin: bool,
}

struct Renderer {
    context: ID3D11DeviceContext4,
    scene: Scene,
    fence: ID3D11Fence,
    event: OwnedHandle,
}

impl Renderer {
    fn new() -> Result<Self> {
        let (mut device, mut context, mut target, mut fence) = (None, None, None, None);
        // SAFETY: the render thread owns the device and all references until exit.
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_FLAG(0),
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            let device = device.context("D3D11 unavailable")?;
            device.CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Width: 1920,
                    Height: 1080,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut target),
            )?;
            let scene = Scene::new(&device, &target.context("offscreen target")?)?;
            device
                .cast::<ID3D11Device5>()?
                .CreateFence(0, D3D11_FENCE_FLAG_NONE, &mut fence)?;
            Ok(Self {
                context: context.context("D3D11 context")?.cast()?,
                scene,
                fence: fence.context("GPU fence")?,
                event: OwnedHandle::from_raw_handle(CreateEventW(None, false, false, None)?.0),
            })
        }
    }

    fn batch(&self, first: u64, count: u32) -> Result<()> {
        self.scene.draw(&self.context, first, count);
        let value = first + u64::from(count);
        // SAFETY: exactly one outstanding fence. Its event stays live while waiting.
        unsafe {
            let handle = HANDLE(self.event.as_raw_handle());
            self.context.Signal(&self.fence, value)?;
            self.context.Flush();
            self.fence.SetEventOnCompletion(value, handle)?;
            ensure!(
                WaitForSingleObject(handle, 3000) == WAIT_OBJECT_0,
                "GPU fence timeout"
            );
            ensure!(self.fence.GetCompletedValue() == value, "GPU device lost");
        }
        Ok(())
    }
}

// Aim for one short burst per 10 ms, adjusting for clock changes. Never
// enqueue an unbounded number of frames on a slower card.
fn schedule(duty: u32, draws: u32, cost: Duration) -> (u32, Duration) {
    let active = cost.as_secs_f64().max(0.000001);
    let fraction = f64::from(duty) / 100.0;
    let estimate = f64::from(draws) * 0.010 * fraction / active;
    let next = estimate.round().clamp(1.0, f64::from((draws * 2).min(128))) as u32;
    (
        next,
        Duration::from_secs_f64((active * (1.0 - fraction) / fraction).min(0.1)),
    )
}

fn main() -> Result<()> {
    let args = Args::parse();
    let stop = Arc::new(AtomicBool::new(false));
    let cancelled = stop.clone();
    ctrlc::set_handler(move || cancelled.store(true, Ordering::Release))?;
    if args.control_stdin {
        let parent = stop.clone();
        thread::spawn(move || {
            let _ = std::io::stdin().read_line(&mut String::new());
            parent.store(true, Ordering::Release);
        });
    }
    let renderer = Renderer::new()?;
    renderer.batch(0, 1)?;
    println!(
        "{}",
        json!({"type":"ready","duty":args.duty,"adapter":renderer.scene.adapter})
    );
    let start = Instant::now();
    let mut frame = 1;
    let mut count = 1;
    while start.elapsed().as_secs() < args.seconds && !stop.load(Ordering::Acquire) {
        if args.duty == 0 {
            thread::sleep(Duration::from_millis(25));
            continue;
        }
        let before = Instant::now();
        renderer.batch(frame, count)?;
        frame += u64::from(count);
        let (next, pause) = schedule(args.duty, count, before.elapsed());
        count = next;
        if !pause.is_zero() {
            thread::sleep(pause);
        }
    }
    println!(
        "{}",
        json!({"type":"stopped","draws":frame-1,"elapsed":start.elapsed().as_secs_f64()})
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn duty_cycle_adapts_and_bounds_the_queue() {
        assert_eq!(
            schedule(50, 4, Duration::from_millis(5)),
            (4, Duration::from_millis(5))
        );
        assert_eq!(
            schedule(100, 1, Duration::from_micros(50)),
            (2, Duration::ZERO)
        );
        assert_eq!(schedule(100, 128, Duration::ZERO).0, 128);
        assert_eq!(schedule(5, 8, Duration::from_millis(100)).0, 1);
    }
}
