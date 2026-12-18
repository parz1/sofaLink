//! SLF1: fragment a complete access unit (length-prefixed RTP records).
//! Bit 15 marks parity, with the group's first index in the low bits.
use std::io;

const SHARD: usize = 1184;
pub fn encode(
    id: u32,
    frame: &[u8],
    group: u8,
    mut send: impl FnMut(&[u8]) -> io::Result<()>,
) -> io::Result<()> {
    if frame.is_empty() || frame.len() > 3 * 1024 * 1024 || !matches!(group, 0 | 4 | 8 | 16) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid SLF1 frame",
        ));
    }
    let mut data = [0u8; 1200];
    data[..4].copy_from_slice(b"SLF1");
    data[4..8].copy_from_slice(&id.to_be_bytes());
    data[8..12].copy_from_slice(&(frame.len() as u32).to_be_bytes());
    data[14] = group;
    // Keep the parity seed independent of the previous stripe's last data shard.
    let empty = data;
    let span = usize::from(group.max(1));
    // Send across groups first. Consecutive losses then hit different parity
    // equations. Only eight XOR accumulators are live, even for a large IDR.
    for (stripe, bytes) in frame.chunks(SHARD * span * 8).enumerate() {
        let mut parity = [empty; 8];
        let groups = bytes.len().div_ceil(SHARD * span);
        for j in 0..span {
            for (i, check) in parity.iter_mut().enumerate().take(groups) {
                let offset = (i * span + j) * SHARD;
                if offset >= bytes.len() {
                    continue;
                }
                let shard = &bytes[offset..bytes.len().min(offset + SHARD)];
                let index = ((stripe * 8 + i) * span + j) as u16;
                data[12..14].copy_from_slice(&index.to_be_bytes());
                data[16..16 + shard.len()].copy_from_slice(shard);
                send(&data[..16 + shard.len()])?;
                if group != 0 {
                    for (dst, src) in check[16..].iter_mut().zip(shard) {
                        *dst ^= src;
                    }
                }
            }
        }
        if group != 0 {
            for (i, check) in parity.iter_mut().enumerate().take(groups) {
                let index = 0x8000 | ((stripe * 8 + i) * span) as u16;
                check[12..14].copy_from_slice(&index.to_be_bytes());
                send(check)?;
            }
        }
    }
    Ok(())
}
