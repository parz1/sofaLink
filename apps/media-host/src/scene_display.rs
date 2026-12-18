//! Non-activating D3D11 window shared by both desktop benchmarks.
use crate::scene::Scene;
use anyhow::{Context, Result, ensure};
use windows::{
    Win32::{
        Foundation::{HMODULE, HWND, LPARAM, WPARAM},
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_HARDWARE,
            Direct3D11::*,
            Dxgi::{Common::*, *},
        },
        System::Power::{ES_CONTINUOUS, ES_DISPLAY_REQUIRED, SetThreadExecutionState},
        UI::{HiDpi::*, WindowsAndMessaging::*},
    },
    core::{Interface, w},
};

struct Popup(HWND);
impl Drop for Popup {
    fn drop(&mut self) {
        // SAFETY: window lifetime and messages belong to this thread.
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

pub struct SceneDisplay {
    pub device: ID3D11Device,
    pub context: ID3D11DeviceContext,
    pub target: ID3D11Texture2D,
    scene: Scene,
    swap: IDXGISwapChain,
    _popup: Popup,
}

impl SceneDisplay {
    pub fn new(left: u32, top: u32, width: u32, height: u32) -> Result<Self> {
        // SAFETY: all window and D3D objects stay on this thread. Only copied pixels
        // and timestamps cross to the capture thread. The STATIC class is system-owned.
        unsafe {
            // The request expires with this short-lived render thread.
            let _ = SetThreadExecutionState(ES_CONTINUOUS | ES_DISPLAY_REQUIRED);
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let popup = Popup(CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                w!("STATIC"),
                w!("SofaLink latency"),
                WS_POPUP,
                left as i32,
                top as i32,
                width as i32,
                height as i32,
                None,
                None,
                None,
                None,
            )?);
            let (mut device, mut context, mut swap) = (None, None, None);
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
            let device = device.context("render device")?;
            let context = context.context("render context")?;
            let factory: IDXGIFactory = device.cast::<IDXGIDevice>()?.GetAdapter()?.GetParent()?;
            factory
                .CreateSwapChain(
                    &device,
                    &DXGI_SWAP_CHAIN_DESC {
                        BufferDesc: DXGI_MODE_DESC {
                            Width: width,
                            Height: height,
                            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                            ..Default::default()
                        },
                        SampleDesc: DXGI_SAMPLE_DESC {
                            Count: 1,
                            Quality: 0,
                        },
                        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                        BufferCount: 2,
                        OutputWindow: popup.0,
                        Windowed: true.into(),
                        SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                        Flags: 0,
                    },
                    &mut swap,
                )
                .ok()?;
            let swap = swap.context("scene swap chain")?;
            let target: ID3D11Texture2D = swap.GetBuffer(0)?;
            let scene = Scene::new(&device, &target)?;
            SetWindowPos(
                popup.0,
                Some(HWND_TOPMOST),
                left as i32,
                top as i32,
                width as i32,
                height as i32,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )?;
            ensure!(
                IsWindowVisible(popup.0).as_bool(),
                "test window not visible"
            );

            Ok(Self {
                device,
                context,
                target,
                scene,
                swap,
                _popup: popup,
            })
        }
    }

    pub fn pump(&self, id: u32) -> Result<()> {
        let mut msg = MSG::default();
        // SAFETY: the window was created on this thread and remains live.
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
            ensure!(
                IsWindow(Some(self._popup.0)).as_bool(),
                "test window closed"
            );
            // An idle display can stop DXGI notifications even when Present succeeds.
            // Direct the wake request to our own window only, never broadcast it.
            if id == 1 {
                let _ = SendMessageW(
                    self._popup.0,
                    WM_SYSCOMMAND,
                    Some(WPARAM(SC_MONITORPOWER as usize)),
                    Some(LPARAM(-1)),
                );
            }
            if id.is_multiple_of(15) {
                let _ = SetThreadExecutionState(ES_DISPLAY_REQUIRED);
            }
        }
        Ok(())
    }

    pub fn draw(&self, id: u32) {
        self.scene.draw(&self.context, u64::from(id), 1);
    }

    pub fn stamp(&self, width: u32, height: u32, tiles: &[u32]) {
        assert_eq!(tiles.len(), width as usize * height as usize);
        let area = D3D11_BOX {
            right: width,
            bottom: height,
            back: 1,
            ..Default::default()
        };
        // SAFETY: one tightly packed BGRA row per marker row.
        unsafe {
            self.context.UpdateSubresource(
                &self.target,
                0,
                Some(&area),
                tiles.as_ptr().cast(),
                width * 4,
                0,
            );
        }
    }

    pub fn present(&self) -> Result<()> {
        // SAFETY: the window and its swap chain outlive this call.
        let status = unsafe { self.swap.Present(0, DXGI_PRESENT(0)) };
        status.ok()?;
        ensure!(status.0 == 0, "window not presented: {status:?}");
        Ok(())
    }
}
