"""Measure Direct's 4K60 codecs against identical NV12 frames from the GPU scene."""
import json
import os
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def measure(clip):
    # Force the same timebase on the elementary stream and on raw input. Check
    # both filters actually received all 60 pairs, without repeating an EOF.
    graph = ("[0:v]format=yuv420p,settb=1/60,setpts=N,split[d1][d2];"
             "[1:v]format=yuv420p,settb=1/60,setpts=N,split[r1][r2];"
             "[d1][r1]psnr=shortest=1:stats_file=psnr.log[p];"
             "[d2][r2]ssim=shortest=1:stats_file=ssim.log[s]")
    run = subprocess.run([
        "ffmpeg", "-hide_banner", "-nostdin", "-nostats", "-xerror",
        "-r", "60", "-i", clip.name, "-f", "rawvideo", "-pixel_format", "nv12",
        "-video_size", "3840x2160", "-framerate", "60", "-i", "scene.nv12",
        "-filter_complex", graph, "-map", "[p]", "-map", "[s]", "-f", "null", "-"
    ], cwd=clip.parent, text=True, stderr=subprocess.PIPE, errors="replace")
    if run.returncode:
        raise RuntimeError(run.stderr)
    for log in ("psnr.log", "ssim.log"):
        if len((clip.parent / log).read_bytes().splitlines()) != 60:
            raise ValueError(f"Expected 60 comparable frames for {clip.name}")
    return dict(mbps=round(clip.stat().st_size * 8 / 1e6, 3),
                psnr_db=float(re.search(r"average:([0-9.]+)", run.stderr)[1]),
                ssim=float(re.search(r"All:([0-9.]+)", run.stderr)[1]))


def main():
    out = ROOT / "local" / "quality"
    out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=out) as temp:
        env = dict(os.environ, SOFALINK_QUALITY_DIR=temp)
        env.pop("SOFALINK_NVENC_ASYNC", None)
        env.pop("SOFALINK_NVENC_PRESET_PASSES", None)
        subprocess.run(["cargo", "test", "--manifest-path", "apps/media-host/Cargo.toml",
                        "--locked", "--release", "--no-default-features", "--features", "gpu-load",
                        "--bin", "sofalink-direct", "export_quality_fixture", "--", "--ignored"],
                       check=True, cwd=ROOT, env=env)
        clips = sorted(c for c in Path(temp).iterdir() if c.suffix in (".h264", ".hevc"))
        if len(clips) != 4:
            raise ValueError("Missing Direct samples")
        results = {c.name: measure(c) for c in clips}
    report = json.dumps(dict(width=3840, height=2160, frames=60, fps=60, results=results), indent=2)
    (out / "4k60.json").write_text(report + "\n", encoding="utf8")
    print(report)


if __name__ == "__main__":
    main()
