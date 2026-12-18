use crate::protocol::Request;
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

pub(crate) struct Call {
    pub request: Request,
    pub peer: SocketAddr,
    pub reply: mpsc::SyncSender<Value>,
}
fn read_deadline(
    stream: &mut TcpStream,
    mut bytes: &mut [u8],
    deadline: Instant,
) -> Result<(), String> {
    while !bytes.is_empty() {
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or("Control read deadline expired")?;
        stream
            .set_read_timeout(Some(remaining))
            .map_err(|e| e.to_string())?;
        let count = stream.read(bytes).map_err(|e| e.to_string())?;
        if count == 0 {
            return Err("Control connection closed".into());
        }
        bytes = &mut bytes[count..];
    }
    Ok(())
}
fn socket(mut stream: TcpStream, peer: SocketAddr, tx: mpsc::SyncSender<Call>) {
    // Windows accepts inherit the listener's nonblocking mode. A connected
    // peer need not have sent its header by the time the worker starts.
    if stream.set_nonblocking(false).is_err() {
        return;
    }
    let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
    let _ = stream.set_nodelay(true);
    let response = (|| -> Result<Value, String> {
        let mut header = [0; 4];
        let deadline = Instant::now() + Duration::from_secs(1);
        read_deadline(&mut stream, &mut header, deadline)?;
        let length = u32::from_be_bytes(header) as usize;
        if length == 0 || length > 65536 {
            return Err("Invalid request size".into());
        }
        let mut bytes = vec![0; length];
        read_deadline(&mut stream, &mut bytes, deadline)?;
        let request =
            serde_json::from_slice(&bytes).map_err(|e| format!("Invalid request: {e}"))?;
        let (reply, rx) = mpsc::sync_channel(1);
        tx.try_send(Call {
            request,
            peer,
            reply,
        })
        .map_err(|_| "Host busy".to_owned())?;
        rx.recv_timeout(Duration::from_secs(2))
            .map_err(|_| "Host unavailable".into())
    })()
    .unwrap_or_else(|e| json!({"version":1,"error":e}));
    if let Ok(bytes) = serde_json::to_vec(&response) {
        let _ = stream.write_all(&(bytes.len() as u32).to_be_bytes());
        let _ = stream.write_all(&bytes);
    }
}

pub(crate) struct Listener {
    pub address: SocketAddr,
    pub calls: mpsc::Receiver<Call>,
    done: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}
impl Listener {
    pub fn bind(bind: &str) -> std::io::Result<Self> {
        let listener = TcpListener::bind(bind)?;
        listener.set_nonblocking(true)?;
        let address = listener.local_addr()?;
        let (tx, rx) = mpsc::sync_channel::<Call>(16);

        let accepting = Arc::new(AtomicBool::new(false));
        let accept_done = accepting.clone();
        let active = Arc::new(AtomicUsize::new(0));
        let acceptor = thread::spawn(move || {
            while !accepting.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((stream, peer)) => {
                        if active.load(Ordering::Acquire) >= 8 {
                            drop(stream);
                            continue;
                        }
                        active.fetch_add(1, Ordering::AcqRel);
                        let active = active.clone();
                        let tx = tx.clone();
                        thread::spawn(move || {
                            socket(stream, peer, tx);
                            active.fetch_sub(1, Ordering::AcqRel);
                        });
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10))
                    }
                    Err(_) => break,
                }
            }
        });

        Ok(Self {
            address,
            calls: rx,
            done: accept_done,
            thread: Some(acceptor),
        })
    }
    pub fn failed(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| t.is_finished())
    }
}
impl Drop for Listener {
    fn drop(&mut self) {
        self.done.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drip_feed_cannot_extend_absolute_socket_deadline() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let (go, wait) = mpsc::sync_channel(0);
        let writer = thread::spawn(move || {
            let mut s = TcpStream::connect(address).unwrap();
            wait.recv().unwrap();
            for _ in 0..5 {
                let _ = s.write_all(&[1]);
                thread::sleep(Duration::from_millis(80));
            }
        });
        let (mut s, _) = listener.accept().unwrap();
        let start = Instant::now();
        let mut bytes = [0; 5];
        let deadline = Instant::now() + Duration::from_millis(180);
        go.send(()).unwrap();
        assert!(read_deadline(&mut s, &mut bytes, deadline).is_err());
        assert!(start.elapsed() < Duration::from_secs(1));
        drop(s);
        writer.join().unwrap();
    }
}
