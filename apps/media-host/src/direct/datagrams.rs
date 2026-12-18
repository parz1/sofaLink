use sofalink_media_host::{fec, options::Options};
use std::{
    io,
    net::{SocketAddr, UdpSocket},
    thread,
    time::{Duration, Instant},
};

/// Learn the return port across emulator NAT, only from the configured client.
/// An expired receiver stops traffic even if the session controller is still alive.
pub struct Datagrams {
    socket: UdpSocket,
    hello: Vec<u8>,
    peer: Option<(SocketAddr, Instant)>,
    id: u32,
    pub injected: u64,
    pub delayed: u64,
    pub errors: u64,
    pub sent: u64,
}

impl Datagrams {
    pub fn open(o: &Options) -> io::Result<Self> {
        let socket = UdpSocket::bind((o.listen(), o.port))?;
        socket.set_nonblocking(true)?;
        socket2::SockRef::from(&socket).set_send_buffer_size(1024 * 1024)?;
        Ok(Self {
            socket,
            hello: format!("SLH1{}", o.session_id).into_bytes(),
            peer: None,
            id: 0,
            injected: 0,
            delayed: 0,
            errors: 0,
            sent: 0,
        })
    }
    pub fn subscribe(&mut self, o: &Options) -> io::Result<bool> {
        if self
            .peer
            .is_some_and(|(_, t)| t.elapsed() > Duration::from_secs(3))
        {
            self.peer = None;
        }
        let mut refresh = false;
        let mut buf = [0u8; 256];
        for _ in 0..8 {
            match self.socket.recv_from(&mut buf) {
                Ok((n, addr)) if addr.ip() == o.device && buf[..n] == self.hello => {
                    refresh |= self.peer.is_none_or(|(p, _)| p != addr);
                    self.peer = Some((addr, Instant::now()));
                }
                Ok(_) => (),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e)
                    if e.kind() == io::ErrorKind::ConnectionReset
                        || e.raw_os_error() == Some(10040) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(refresh)
    }

    pub fn send(&mut self, o: &Options, bytes: &[u8]) -> io::Result<bool> {
        let Some((peer, _)) = self.peer else {
            return Ok(false);
        };
        let id = self.id;
        self.id = id.wrapping_add(1);
        let test = o.network_test.as_deref();
        let mut held = None;
        // Avoid overflowing small Wi-Fi / emulator NAT receive queues with
        // an entire IDR in one burst. Pace relative to the preceding burst,
        // so waking up late never triggers a catch-up flood.
        let mut last = Instant::now();
        let mut batch = 0;
        let mut transmit = |packet: &[u8]| {
            if batch == 8 {
                thread::sleep(Duration::from_micros(250).saturating_sub(last.elapsed()));
                last = Instant::now();
                batch = 0;
            }
            batch += 1;
            if self.socket.send_to(packet, peer).is_ok() {
                self.sent += 1;
            } else {
                self.errors += 1;
            }
        };
        fec::encode(id, bytes, o.fec_group, |packet| {
            let i = u16::from_be_bytes([packet[12], packet[13]]);
            if (test == Some("loss") && id % 5 == 2 && i == 0)
                || (test == Some("burst") && id % 60 == 20 && i < 2)
            {
                self.injected += 1;
                return Ok(());
            }
            if test == Some("jitter") && id % 7 == 3 && i == 0 {
                self.delayed += 1;
                held = Some(packet.to_vec());
                return Ok(());
            }
            transmit(packet);
            if let Some(first) = held.take() {
                thread::sleep(Duration::from_millis(2));
                transmit(&first);
            }
            Ok(())
        })?;
        if let Some(first) = held {
            transmit(&first);
        }
        Ok(true)
    }
}
