//! Offline only. Read back the actual NV12 scene once, then replay exactly
//! those frames through each Direct encoder. Never sample the desktop.
use super::*;
use anyhow::ensure;
use clap::Parser;
use std::{fs::File, io::Write, path::PathBuf, time::Duration};

fn scene(path: &std::path::Path, options: &Options) -> Result<()> {
    let mut video = Video::open(options)?;
    let mut file = File::create_new(path)?;
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    let mut staging = None;
    // SAFETY: The staging copy has the input texture's dimensions and format.
    unsafe {
        video.texture.GetDesc(&mut desc);
        ensure!(desc.Format == DXGI_FORMAT_NV12);
        desc.Usage = D3D11_USAGE_STAGING;
        desc.BindFlags = 0;
        desc.MiscFlags = 0;
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        video
            .texture
            .GetDevice()?
            .CreateTexture2D(&desc, None, Some(&mut staging))?;
    }
    let staging = staging.context("NV12 readback")?;
    let mut pixels = vec![0; video.width * video.height * 3 / 2];
    for i in 0..60 {
        video.prepare(i)?;
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: NV12 has H luma and H/2 chroma rows at the mapped pitch.
        // The CPU view is released before any file I/O.
        unsafe {
            video.context.CopyResource(&staging, &video.texture);
            video
                .context
                .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
            for (y, row) in pixels.chunks_exact_mut(video.width).enumerate() {
                let src = map.pData.cast::<u8>().add(y * map.RowPitch as usize);
                row.copy_from_slice(std::slice::from_raw_parts(src, video.width));
            }
            video.context.Unmap(&staging, 0);
        }
        file.write_all(&pixels)?;
    }
    Ok(())
}

#[test]
#[ignore = "requires NVIDIA GPU and an empty temporary directory from compare-quality.py"]
fn export_quality_fixture() -> Result<()> {
    let dir = PathBuf::from(std::env::var("SOFALINK_QUALITY_DIR")?);
    let raw = dir.join("scene.nv12");
    let mut o = Options::try_parse_from([
        "direct",
        "--device",
        "127.0.0.1",
        "--test-pattern",
        "--benchmark-scene",
        "--no-audio",
        "--width",
        "3840",
        "--height",
        "2160",
        "--fps",
        "60",
        "--gop-size",
        "60",
        "--seconds",
        "1",
        "--color-profile",
        "goldfish-compat",
    ])?;
    scene(&raw, &o)?;
    o.benchmark_scene = false;
    o.benchmark_nv12 = Some(raw);
    for (name, hevc, profile, kbps) in [
        ("avc-baseline-40.h264", false, "baseline", 40000),
        ("avc-high-40.h264", false, "high", 40000),
        ("hevc-main-40.hevc", true, "high", 40000),
        ("hevc-main-24.hevc", true, "high", 24000),
    ] {
        o.benchmark_hevc = hevc;
        o.bitrate = kbps;
        o.encoder_profile = profile.into();
        let mut video = Video::open(&o)?;
        let mut clip = File::create_new(dir.join(name))?;
        for i in 0..60 {
            video.prepare(i)?;
            let pts = i * 1_000_000_000 / 60;
            video.encoder.submit(
                pts,
                (i * 1500) as u32,
                sofalink_media_host::runtime::now_ns(),
                i == 0,
            )?;
            let frame = video
                .encoder
                .receive(Duration::from_secs(2))?
                .context("NVENC timeout")?;
            ensure!(frame.pts == pts);
            clip.write_all(&frame.bytes)?;
        }
    }
    Ok(())
}
