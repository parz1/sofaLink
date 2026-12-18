//! One Annex B access unit per call. RFC 6184 AVC or RFC 7798 HEVC (no DONL),
//! with an RFC 4571 two-byte length prefix on each TCP packet.
use anyhow::{Result, ensure};
const DEFAULT_PACKET: usize = 1200;
const TCP_PACKET: usize = 16 * 1024;

pub struct Packetizer {
    ssrc: u32,
    seq: u16,
    bytes: Vec<u8>,
    hevc: bool,
    payload: usize,
}
impl Packetizer {
    pub fn new(ssrc: u32, seq: u16) -> Self {
        Self {
            ssrc,
            seq,
            bytes: Vec::new(),
            hevc: false,
            payload: DEFAULT_PACKET - 12,
        }
    }
    pub fn hevc(ssrc: u32, seq: u16) -> Self {
        Self {
            hevc: true,
            ..Self::new(ssrc, seq)
        }
    }
    /// Larger RFC 4571 records for the TCP-only HEVC experiment. TCP still
    /// controls segmentation. Never use this packet size for UDP datagrams.
    pub fn hevc_tcp(ssrc: u32, seq: u16) -> Self {
        Self {
            payload: TCP_PACKET - 12,
            ..Self::hevc(ssrc, seq)
        }
    }
    fn packet(&mut self, stamp: u32, marker: bool, prefix: &[u8], data: &[u8]) {
        let size = 12 + prefix.len() + data.len();
        self.bytes.extend_from_slice(&(size as u16).to_be_bytes());
        self.bytes
            .extend_from_slice(&[0x80, 96 | if marker { 128 } else { 0 }]);
        self.bytes.extend_from_slice(&self.seq.to_be_bytes());
        self.seq = self.seq.wrapping_add(1);
        self.bytes.extend_from_slice(&stamp.to_be_bytes());
        self.bytes.extend_from_slice(&self.ssrc.to_be_bytes());
        self.bytes.extend_from_slice(prefix);
        self.bytes.extend_from_slice(data);
    }
    pub fn frame(&mut self, au: &[u8], stamp: u32) -> Result<&[u8]> {
        self.bytes.clear();
        let mut starts = au
            .windows(3)
            .enumerate()
            .filter_map(|(i, b)| (b == [0, 0, 1]).then_some(i))
            .peekable();
        while let Some(start) = starts.next() {
            let mut nal = &au[start + 3..starts.peek().copied().unwrap_or(au.len())];
            while let Some(rest) = nal.strip_suffix(&[0]) {
                nal = rest;
            }
            ensure!(!nal.is_empty(), "empty NAL");
            if self.hevc {
                ensure!(nal.len() > 2 && nal[1] & 7 != 0, "invalid HEVC NAL");
            }
            let last = starts.peek().is_none();
            if nal.len() <= self.payload {
                self.packet(stamp, last, &[], nal);
                continue;
            }
            if self.hevc {
                // FU type 49 carries the original layer ID, temporal ID and NAL type.
                let chunks = nal[2..].chunks(self.payload - 3);
                let count = chunks.len();
                for (i, chunk) in chunks.enumerate() {
                    let end = i + 1 == count;
                    let flags = if i == 0 {
                        128
                    } else if end {
                        64
                    } else {
                        0
                    };
                    let fu = [
                        (nal[0] & 0x81) | (49 << 1),
                        nal[1],
                        ((nal[0] >> 1) & 63) | flags,
                    ];
                    self.packet(stamp, end && last, &fu, chunk);
                }
                continue;
            }
            let chunks = nal[1..].chunks(self.payload - 2);
            let count = chunks.len();
            for (i, chunk) in chunks.enumerate() {
                let end = i + 1 == count;
                let fu = [
                    (nal[0] & 0xe0) | 28,
                    (nal[0] & 31)
                        | if i == 0 {
                            128
                        } else if end {
                            64
                        } else {
                            0
                        },
                ];
                self.packet(stamp, end && last, &fu, chunk);
            }
        }
        ensure!(!self.bytes.is_empty(), "expected Annex B access unit");
        Ok(&self.bytes)
    }
}
