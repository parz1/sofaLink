//! One restricted-low-delay libopus encoder per negotiated TCP connection.
use opus::{Application, Bitrate, Channels, Encoder};
use std::io::{self, Write};

pub struct PacketEncoder {
    encoder: Encoder,
    samples: Vec<i16>,
    ms: usize,
    lookahead: u64,
    start: u64,
}

impl PacketEncoder {
    pub fn new(ms: usize) -> io::Result<Self> {
        if !matches!(ms, 5 | 10) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "Opus duration"));
        }
        let mut encoder = Encoder::new(48000, Channels::Stereo, Application::LowDelay)
            .map_err(io::Error::other)?;
        encoder
            .set_bitrate(Bitrate::Bits(96000))
            .map_err(io::Error::other)?;
        encoder.set_vbr(false).map_err(io::Error::other)?;
        let lookahead =
            encoder.get_lookahead().map_err(io::Error::other)? as u64 * 1_000_000_000 / 48000;
        Ok(Self {
            encoder,
            ms,
            samples: Vec::with_capacity(ms * 96),
            lookahead,
            start: 0,
        })
    }

    pub fn write(&mut self, packet: &[u8], out: &mut impl Write) -> io::Result<usize> {
        if packet.len() < 24 || !packet.len().is_multiple_of(4) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid capture buffer",
            ));
        }
        let pts = u64::from_be_bytes(packet[8..16].try_into().unwrap());
        let pending = self.samples.len() as u64 * 1_000_000_000 / 96000;
        if self.samples.is_empty() || (self.start + pending).abs_diff(pts) > 1_000_000 {
            self.samples.clear();
            self.start = pts;
        }
        let mut sent = 0;
        let mut record = [0u8; 144];
        record[..4].copy_from_slice(if self.ms == 5 { b"LHO5" } else { b"LHOA" });
        record[16..24].copy_from_slice(&packet[16..24]);
        for pair in packet[24..].chunks_exact(2) {
            self.samples.push(i16::from_le_bytes([pair[0], pair[1]]));
            if self.samples.len() != self.ms * 96 {
                continue;
            }
            let size = self
                .encoder
                .encode(&self.samples, &mut record[24..])
                .map_err(io::Error::other)?;
            record[4..8].copy_from_slice(&(size as u32).to_be_bytes());
            record[8..16].copy_from_slice(&self.start.saturating_sub(self.lookahead).to_be_bytes());
            out.write_all(&record[..24 + size])?;
            self.samples.clear();
            self.start += self.ms as u64 * 1_000_000;
            sent += size;
        }
        Ok(sent)
    }
}
