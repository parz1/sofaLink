//! Audio capture never waits on the TV. Backpressure discards the oldest unsent packet.
use crate::wire::pcm_packet;
use serde_json::{Value, json};
use socket2::SockRef;
use std::{
    collections::VecDeque,
    io::{self, Write},
    net::{Ipv4Addr, Shutdown, TcpListener, TcpStream},
    sync::{Arc, Condvar, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

#[derive(Default)]
struct State {
    pending: VecDeque<(Instant, Vec<u8>)>,
    client: Option<TcpStream>,
    stopped: bool,
    drops: u64,
    bytes: u64,
    opus_ms: usize,
    error: String,
    queue_ms: VecDeque<f64>,
    send_ms: VecDeque<f64>,
}
#[derive(Clone, Default)]
pub struct Audio(
    Arc<(Mutex<State>, Condvar)>,
    #[cfg(feature = "direct")] usize,
);

impl Audio {
    #[cfg(feature = "direct")]
    pub fn for_codec(codec: &str) -> Self {
        Self(
            Default::default(),
            match codec {
                "opus5" => 5,
                "opus10" => 10,
                _ => 0,
            },
        )
    }

    pub fn offer(&self, pcm: &[u8], pts: u64, offset: i64) {
        let data = pcm_packet(pcm, pts, offset);
        let mut s = self.0.0.lock().unwrap();
        if s.pending.len() == 4 {
            s.pending.pop_front();
            s.drops += 1;
        }
        s.pending.push_back((Instant::now(), data));
        self.0.1.notify_one();
    }
    fn send(&self, mut stream: TcpStream, diagnostics: bool) -> io::Result<()> {
        stream.set_nodelay(true)?;
        #[cfg(feature = "direct")]
        let mut encoder = if self.1 != 0 {
            use std::io::Read;
            // Older clients send nothing. Negotiate anew on every connection.
            stream.set_read_timeout(Some(Duration::from_millis(300)))?;
            let mut request = [0u8; 4];
            if stream.read_exact(&mut request).is_ok() && &request == b"SLO1" {
                Some(crate::opus_audio::PacketEncoder::new(self.1)?)
            } else {
                None
            }
        } else {
            None
        };
        stream.set_write_timeout(Some(Duration::from_secs(1)))?;
        SockRef::from(&stream).set_send_buffer_size(32768)?;
        {
            let mut s = self.0.0.lock().unwrap();
            s.pending.clear();
            #[cfg(feature = "direct")]
            {
                s.opus_ms = if encoder.is_some() { self.1 } else { 0 };
            }
            s.client = Some(stream.try_clone()?);
            s.error.clear();
        }
        loop {
            let (queued, packet) = {
                let s = self.0.0.lock().unwrap();
                let mut s = self
                    .0
                    .1
                    .wait_while(s, |s| !s.stopped && s.pending.is_empty())
                    .unwrap();
                if s.stopped {
                    return Ok(());
                }
                s.pending.pop_front().unwrap()
            };
            let begin = Instant::now();
            #[cfg(feature = "direct")]
            let bytes = if let Some(enc) = &mut encoder {
                enc.write(&packet, &mut stream)?
            } else {
                stream.write_all(&packet)?;
                packet.len() - 24
            };
            #[cfg(not(feature = "direct"))]
            let bytes = {
                stream.write_all(&packet)?;
                packet.len() - 24
            };
            let end = Instant::now();
            let mut s = self.0.0.lock().unwrap();
            s.bytes += bytes as u64;
            if diagnostics {
                if s.queue_ms.len() >= 512 {
                    s.queue_ms.pop_front();
                    s.send_ms.pop_front();
                }
                s.queue_ms.push_back((begin - queued).as_secs_f64() * 1000.);
                s.send_ms.push_back((end - begin).as_secs_f64() * 1000.);
            }
        }
    }

    pub fn listen(
        &self,
        listener: TcpListener,
        device: Ipv4Addr,
        diagnostics: bool,
    ) -> io::Result<JoinHandle<()>> {
        listener.set_nonblocking(true)?;
        let audio = self.clone();
        thread::Builder::new()
            .name("pcm-send".into())
            .spawn(move || {
                while !audio.0.0.lock().unwrap().stopped {
                    match listener.accept() {
                        Ok((client, addr)) if addr.ip() == device => {
                            let result = client
                                .set_nonblocking(false)
                                .and_then(|_| audio.send(client, diagnostics));
                            let mut s = audio.0.0.lock().unwrap();
                            s.client = None;
                            if let Err(e) = result {
                                s.error = e.to_string();
                            }
                        }
                        Ok(_) => (),
                        Err(e) => {
                            if e.kind() != io::ErrorKind::WouldBlock {
                                audio.0.0.lock().unwrap().error = e.to_string();
                            }
                            thread::sleep(Duration::from_millis(20));
                        }
                    }
                }
            })
    }
    pub fn stop(&self) {
        let mut s = self.0.0.lock().unwrap();
        s.stopped = true;
        if let Some(stream) = &s.client {
            let _ = stream.shutdown(Shutdown::Both);
        }
        self.0.1.notify_all();
    }
    pub fn report(&self, host: &mut Value, diagnostics: &mut Value) {
        let (q, t) = {
            let mut s = self.0.0.lock().unwrap();
            host["audio_connected"] = json!(s.client.is_some());
            host["audio_codec"] = json!(match s.opus_ms {
                5 => "opus5",
                10 => "opus10",
                _ => "pcm",
            });
            host["audio_sent_bytes"] = json!(s.bytes);
            host["audio_send_drops"] = json!(s.drops);
            host["audio_transport_error"] = json!(s.error);
            (
                std::mem::take(&mut s.queue_ms),
                std::mem::take(&mut s.send_ms),
            )
        };
        for (name, values) in [("audio_queue_ms", q), ("audio_send_ms", t)] {
            let mut sorted = Vec::from(values);
            sorted.sort_by(f64::total_cmp);
            diagnostics[format!("{name}_p95")] = json!(sorted.get(sorted.len() * 95 / 100));
            diagnostics[format!("{name}_max")] = json!(sorted.last());
        }
    }
}
