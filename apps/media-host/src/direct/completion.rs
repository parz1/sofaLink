//! Only kernel events cross threads. Lock/unlock and DXGI calls stay on the
//! device thread because DirectX NVENC can use the immediate context internally.
use anyhow::{Context, Result, bail};
use sofalink_media_host::runtime::now_ns;
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    sync::{Arc, mpsc},
    thread,
    time::Duration,
};
use windows::Win32::{
    Foundation::{HANDLE, WAIT_OBJECT_0},
    System::Threading::{CreateEventW, WaitForSingleObject},
};

pub type Event = Arc<OwnedHandle>;
pub fn event() -> Result<Event> {
    // SAFETY: CreateEventW returns a new owned auto-reset event.
    unsafe {
        Ok(Arc::new(OwnedHandle::from_raw_handle(
            CreateEventW(None, false, false, None)?.0,
        )))
    }
}

pub struct Waiter {
    requests: Option<mpsc::Sender<Event>>,
    responses: mpsc::Receiver<Result<u64>>,
    worker: Option<thread::JoinHandle<()>>,
}
impl Waiter {
    pub fn start() -> Result<Self> {
        let (requests, work) = mpsc::channel::<Event>();
        let (done, responses) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("nvenc-completion".into())
            .spawn(move || {
                for event in work {
                    // SAFETY: the Arc keeps this event alive until the wait returns.
                    let state = unsafe { WaitForSingleObject(HANDLE(event.as_raw_handle()), 3000) };
                    if state != WAIT_OBJECT_0 {
                        let _ = done.send(Err(anyhow::anyhow!(
                            "NVENC completion wait failed: {state:?}"
                        )));
                        break;
                    }
                    if done.send(Ok(now_ns())).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self {
            requests: Some(requests),
            responses,
            worker: Some(worker),
        })
    }
    pub fn queue(&self, event: &Event) -> Result<()> {
        self.requests
            .as_ref()
            .context("completion worker closed")?
            .send(event.clone())
            .context("queue completion")
    }
    pub fn next(&self, timeout: Duration) -> Result<Option<u64>> {
        match self.responses.recv_timeout(timeout) {
            Ok(result) => result.map(Some),
            Err(mpsc::RecvTimeoutError::Timeout) => Ok(None),
            Err(_) => bail!("NVENC completion worker closed"),
        }
    }
}
impl Drop for Waiter {
    fn drop(&mut self) {
        self.requests.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
