use crate::runtime::{Events, now_ns};
use crate::wire::Assembler;
use serde_json::{Value, json};
use std::{
    io,
    net::{Ipv4Addr, UdpSocket},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

pub fn start(
    socket: UdpSocket,
    options: &crate::options::Options,
    events: Events,
    stop: Arc<AtomicBool>,
) -> io::Result<JoinHandle<()>> {
    let ip = options.device;
    let session = options.session_id.clone();
    let cooldown = Duration::from_millis(if options.transport == "udp" { 150 } else { 500 });
    socket.set_read_timeout(Some(Duration::from_millis(100)))?;
    thread::Builder::new()
        .name("feedback".into())
        .spawn(move || receive(socket, ip, session, events, stop, cooldown))
}

fn receive(
    socket: UdpSocket,
    ip: Ipv4Addr,
    session: String,
    events: Events,
    stop: Arc<AtomicBool>,
    cooldown: Duration,
) {
    let mut fragments = Assembler::default();
    let mut data = [0u8; 65535];
    let mut sequence = 0;
    let mut last = None::<Instant>;
    let mut errors = 0;
    while !stop.load(Ordering::Acquire) {
        let (size, peer) = match socket.recv_from(&mut data) {
            Ok(pair) => pair,
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                ) =>
            {
                continue;
            }
            Err(e) => {
                if errors < 5 {
                    events.send(json!({"type":"feedback_error","message":e.to_string()}));
                    errors += 1;
                }
                thread::sleep(Duration::from_millis(20));
                continue;
            }
        };
        let received = now_ns();
        if peer.ip() != ip {
            continue;
        }
        let Some(bytes) = fragments.accept(peer, &data[..size], Instant::now()) else {
            continue;
        };
        let Ok(msg) = serde_json::from_slice::<Value>(&bytes) else {
            continue;
        };
        if !msg.is_object() || msg["sessionId"].as_str().unwrap_or("experiment") != session {
            continue;
        }
        match msg["type"].as_str() {
            Some("clock_ping") => {
                let pong = json!({"type":"clock_pong","sessionId":session,"sequence":msg["sequence"],
                        "clientNs":msg["clientNs"],"hostReceiveNs":received,"hostSendNs":now_ns()});
                let _ = socket.send_to(pong.to_string().as_bytes(), peer);
            }
            Some("keyframe_request") => {
                let Some(n) = msg["sequence"].as_u64() else {
                    continue;
                };
                if n <= sequence
                    || n > 9007199254740991
                    || last.is_some_and(|t| t.elapsed() < cooldown)
                {
                    continue;
                }
                last = Some(Instant::now());
                sequence = n;
                events.send(json!({"type":"keyframe_request","sequence":n}));
            }
            Some("client_frames") => events.send(json!({"type":"client_frames","trace":msg})),
            _ => events.send(json!({"type":"client","metrics":msg})),
        }
    }
}
