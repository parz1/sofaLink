pub fn pcm_packet(pcm: &[u8], pts: u64, offset: i64) -> Vec<u8> {
    let mut out = Vec::with_capacity(24 + pcm.len());
    out.extend_from_slice(b"LHPA");
    out.extend_from_slice(&(pcm.len() as u32).to_be_bytes());
    out.extend_from_slice(&pts.to_be_bytes());
    out.extend_from_slice(&offset.to_be_bytes());
    out.extend_from_slice(pcm);
    out
}

use std::{
    collections::VecDeque,
    net::SocketAddr,
    time::{Duration, Instant},
};

struct Partial {
    peer: SocketAddr,
    id: u64,
    started: Instant,
    total: usize,
    fragments: Vec<Option<Vec<u8>>>,
}

/// SLT1 uses a 20-byte big-endian header. Keep at most 64 incomplete messages.
#[derive(Default)]
pub struct Assembler(VecDeque<Partial>);
impl Assembler {
    pub fn accept(&mut self, peer: SocketAddr, data: &[u8], now: Instant) -> Option<Vec<u8>> {
        const CHUNK: usize = 1180;
        self.0
            .retain(|p| now.duration_since(p.started) <= Duration::from_secs(2));
        if !data.starts_with(b"SLT1") {
            return (data.len() <= 16384).then(|| data.to_vec());
        }
        if !(21..=1200).contains(&data.len()) {
            return None;
        }
        let id = u64::from_be_bytes(data[4..12].try_into().ok()?);
        let index = u16::from_be_bytes(data[12..14].try_into().ok()?) as usize;
        let count = u16::from_be_bytes(data[14..16].try_into().ok()?) as usize;
        let total = u32::from_be_bytes(data[16..20].try_into().ok()?) as usize;
        if !(1..=16384).contains(&total)
            || count != total.div_ceil(CHUNK)
            || index >= count
            || data.len() - 20 != CHUNK.min(total - index * CHUNK)
        {
            return None;
        }
        let pos = self
            .0
            .iter()
            .position(|p| p.peer == peer && p.id == id)
            .unwrap_or_else(|| {
                if self.0.len() == 64 {
                    self.0.pop_front();
                }
                self.0.push_back(Partial {
                    peer,
                    id,
                    started: now,
                    total,
                    fragments: vec![None; count],
                });
                self.0.len() - 1
            });
        let p = &mut self.0[pos];
        if p.total != total
            || p.fragments[index]
                .as_ref()
                .is_some_and(|v| v != &data[20..])
        {
            self.0.remove(pos);
            return None;
        }
        p.fragments[index] = Some(data[20..].to_vec());
        if p.fragments.iter().any(Option::is_none) {
            return None;
        }
        Some(
            self.0
                .remove(pos)?
                .fragments
                .into_iter()
                .flatten()
                .flatten()
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reassembly_tracks_peer_expiry_reordering_and_bounds() {
        let mut r = Assembler::default();
        let t = std::time::Instant::now();
        let peer = "127.0.0.1:1234".parse().unwrap();
        let other = "127.0.0.1:1235".parse().unwrap();
        let mut first = b"SLT1\0\0\0\0\0\0\0\x01\0\0\0\x02\0\0\x04\x9d".to_vec();
        let mut last = first.clone();
        first.resize(1200, 42);
        last[13] = 1;
        last.push(43);
        assert_eq!(r.accept(peer, b"{}", t).unwrap(), b"{}");
        assert!(r.accept(peer, b"SLT1", t).is_none());
        assert!(r.accept(peer, &[0; 16385], t).is_none());
        assert!(r.accept(peer, &first, t).is_none());
        assert!(r.accept(other, &last, t).is_none());
        let later = t + std::time::Duration::from_secs(3);
        assert!(r.accept(peer, &last, later).is_none());
        assert!(r.accept(peer, &last, later).is_none());
        let data = r.accept(peer, &first, later).unwrap();
        assert_eq!(&data[..1180], &[42; 1180]);
        assert_eq!(data[1180], 43);
    }

    #[test]
    fn jvm_packets_when_requested() {
        let Some(dir) = std::env::var_os("SOFALINK_TELEMETRY_FIXTURES") else {
            return;
        };
        let mut r = Assembler::default();
        let mut data = None;
        for i in (0..4).rev() {
            let packet =
                std::fs::read(std::path::Path::new(&dir).join(format!("telemetry-{i}.bin")))
                    .unwrap();
            data = r.accept(
                "127.0.0.1:5005".parse().unwrap(),
                &packet,
                std::time::Instant::now(),
            );
        }
        assert_eq!(data.unwrap(), vec![b'{'; 4097]);
    }
    #[test]
    fn pcm_header_is_big_endian_with_signed_video_offset() {
        let data = pcm_packet(&[1, 2, 3, 4], 0x1234, -2);
        assert_eq!(
            data,
            b"LHPA\0\0\0\x04\0\0\0\0\0\0\x12\x34\xff\xff\xff\xff\xff\xff\xff\xfe\x01\x02\x03\x04"
        );
    }
}
