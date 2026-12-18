use anyhow::{Result, ensure};
use clap::Parser;
use std::{net::Ipv4Addr, path::PathBuf};

#[derive(Parser, Debug)]
pub struct Options {
    #[arg(long)]
    pub device: Ipv4Addr,
    #[arg(long,default_value_t=5004,value_parser=clap::value_parser!(u16).range(1..))]
    pub port: u16,
    #[arg(long, default_value_t = 1920)]
    pub width: u32,
    #[arg(long, default_value_t = 1080)]
    pub height: u32,
    #[arg(long, default_value_t = 60)]
    pub fps: u32,
    #[arg(long, default_value_t = 20000)]
    pub bitrate: u32,
    #[arg(long, default_value_t = 48000)]
    pub audio_rate: u32,
    #[cfg(feature = "direct")]
    #[arg(long, default_value="pcm", value_parser=["pcm","opus5","opus10"])]
    pub audio_codec: String,
    #[arg(long,default_value="p4",value_parser=["p1","p4"])]
    pub encoder_preset: String,
    #[arg(long,default_value="high",value_parser=["high","baseline"])]
    pub encoder_profile: String,
    #[arg(long,default_value_t=-1,allow_hyphen_values=true)]
    pub gop_size: i32,
    #[arg(long, default_value_t = 1)]
    pub vbv_frames: u32,
    #[arg(long,default_value="sdr709",value_parser=["sdr709","goldfish-compat"])]
    pub color_profile: String,
    #[arg(long,default_value="tcp",value_parser=["tcp","udp"])]
    pub transport: String,
    #[cfg(feature = "direct")]
    #[arg(long, default_value_t = 8)]
    pub fec_group: u8,
    /// TCP admission limit including NVENC, queued frames and the active write. Zero runs inline.
    #[cfg(feature = "direct")]
    #[arg(long, value_parser = clap::value_parser!(u8).range(0..=3))]
    pub send_window: Option<u8>,
    #[cfg(feature = "direct")]
    #[arg(long, value_parser=["loss","burst","jitter"])]
    pub network_test: Option<String>,
    #[arg(long)]
    pub test_pattern: bool,
    #[arg(long, requires = "test_pattern")]
    pub benchmark_black: bool,
    #[arg(long, requires = "test_pattern", conflicts_with = "benchmark_black")]
    pub benchmark_nv12: Option<PathBuf>,
    #[cfg(feature = "gpu-load")]
    #[arg(long, requires = "test_pattern", conflicts_with_all = ["benchmark_black", "benchmark_nv12"])]
    pub benchmark_scene: bool,
    #[cfg(feature = "gpu-load")]
    /// Align 60 fps scene capture to the receiver's Surface request phase.
    #[arg(long, requires_all = ["benchmark_scene", "benchmark_hevc", "diagnostics", "test_tone"])]
    pub phase_lock: bool,
    #[cfg(feature = "gpu-load")]
    #[arg(long, requires_all = ["test_pattern", "test_tone", "diagnostics"], conflicts_with_all = ["benchmark_scene", "benchmark_black", "benchmark_nv12", "benchmark_hevc"])]
    pub benchmark_desktop: bool,
    #[cfg(feature = "direct")]
    /// Experimental codec for bounded synthetic loopback measurements.
    #[arg(long, requires = "test_pattern")]
    pub benchmark_hevc: bool,
    #[cfg(feature = "direct")]
    /// Send VPS/SPS/PPS on initial connection and requested refreshes only.
    #[arg(long, requires = "benchmark_hevc")]
    pub hevc_refresh_headers: bool,
    #[cfg(feature = "direct")]
    /// Benchmark larger length-prefixed RTP records on HEVC loopback.
    #[arg(long, requires = "hevc_refresh_headers")]
    pub hevc_wide_rtp: bool,
    #[cfg(feature = "direct")]
    /// Wait for NVENC completion events with at most two frames in flight.
    #[arg(long, env = "SOFALINK_NVENC_ASYNC", value_parser = clap::builder::BoolishValueParser::new())]
    pub nvenc_async: bool,
    #[cfg(feature = "direct")]
    /// Use the driver preset's pass count instead of low-latency single-pass CBR.
    #[arg(long, env = "SOFALINK_NVENC_PRESET_PASSES", value_parser = clap::builder::BoolishValueParser::new())]
    pub nvenc_preset_passes: bool,
    #[arg(long)]
    pub test_tone: bool,
    #[arg(long)]
    pub no_audio: bool,
    #[arg(long)]
    pub audio_device: Option<String>,
    #[arg(long, default_value_t = 0)]
    pub audio_include_pid: u32,
    #[arg(long, default_value_t = 0)]
    pub audio_exclude_pid: u32,
    #[arg(long, default_value_t = 0)]
    pub monitor_handle: usize,
    #[arg(long)]
    pub diagnostics: bool,
    /// Use inline diagnostic writes as a benchmark control.
    #[arg(long, requires_all = ["test_pattern", "diagnostics"])]
    pub sync_log: bool,
    #[arg(long)]
    pub control_stdin: bool,
    #[arg(long)]
    pub quiet: bool,
    #[arg(long)]
    pub check_plugins: bool,
    #[arg(long, default_value_t = 0)]
    pub seconds: u64,
    #[arg(long, default_value = "experiment")]
    pub session_id: String,
    #[arg(long, default_value = "local/stream-host.jsonl")]
    pub log: PathBuf,
}
impl Options {
    #[cfg(feature = "direct")]
    pub fn send_window(&self) -> u8 {
        self.send_window
            .unwrap_or(if self.transport == "tcp" { 2 } else { 0 })
    }

    pub fn background_log(&self) -> bool {
        cfg!(feature = "direct") && self.test_pattern && self.diagnostics && !self.sync_log
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            [self.width, self.height]
                .iter()
                .all(|n| (160..=4096).contains(n) && n % 2 == 0)
                && (1..=240).contains(&self.fps)
                && (1000..=100000).contains(&self.bitrate),
            "invalid stream format"
        );
        ensure!(
            (self.gop_size == -1 || (1..=600).contains(&self.gop_size))
                && (1..=8).contains(&self.vbv_frames),
            "invalid GOP or VBV"
        );
        ensure!(
            matches!(self.audio_rate, 44100 | 48000),
            "invalid audio rate"
        );
        #[cfg(feature = "gpu-load")]
        if self.phase_lock {
            ensure!(
                self.fps == 60 && !self.no_audio && self.audio_rate == 48000 && !self.nvenc_async,
                "phase lock requires 60 fps, 48 kHz audio and synchronous encoding"
            );
        }
        #[cfg(feature = "gpu-load")]
        if self.benchmark_scene {
            ensure!(self.device.is_loopback(), "GPU benchmark requires loopback");
        }
        #[cfg(feature = "gpu-load")]
        if self.benchmark_desktop {
            ensure!(
                self.device.is_loopback() && (1..=120).contains(&self.seconds) && self.fps == 30,
                "desktop benchmark requires a bounded 30 fps loopback session"
            );
        }
        #[cfg(feature = "direct")]
        {
            ensure!(
                self.send_window() == 0 || self.transport == "tcp",
                "send window requires TCP"
            );
            ensure!(
                matches!(self.fec_group, 0 | 4 | 8 | 16),
                "FEC group must be 0, 4, 8 or 16"
            );
            ensure!(
                self.transport != "udp" || !self.hevc_wide_rtp,
                "wide records require TCP"
            );
            ensure!(
                self.network_test.is_none()
                    || (self.transport == "udp"
                        && self.device.is_loopback()
                        && (1..=120).contains(&self.seconds)
                        && self.test_pattern),
                "network test requires bounded synthetic UDP loopback"
            );
        }
        #[cfg(feature = "direct")]
        if self.audio_codec != "pcm" {
            ensure!(
                self.audio_rate == 48000 && !self.no_audio,
                "Opus requires enabled 48 kHz stereo audio"
            );
        }
        #[cfg(feature = "direct")]
        if self.benchmark_hevc {
            ensure!(
                self.device.is_loopback()
                    && (1..=120).contains(&self.seconds)
                    && (self.test_tone || self.no_audio),
                "HEVC measurements require bounded loopback with synthetic audio or no audio"
            );
        }
        if let Some(path) = &self.benchmark_nv12 {
            let len = path.metadata()?.len();
            let size = u64::from(self.width) * u64::from(self.height) * 3 / 2;
            ensure!(
                self.width.is_multiple_of(4)
                    && len > 0
                    && len.is_multiple_of(size)
                    && self.device.is_loopback(),
                "invalid local NV12 clip"
            );
        }
        ensure!(
            self.monitor_handle == 0 || !self.test_pattern,
            "a monitor requires desktop capture"
        );
        ensure!(
            [
                self.no_audio,
                self.test_tone,
                self.audio_device.is_some(),
                self.audio_include_pid != 0,
                self.audio_exclude_pid != 0
            ]
            .into_iter()
            .filter(|x| *x)
            .count()
                <= 1,
            "select only one audio source"
        );
        ensure!(
            !self.session_id.is_empty() && self.session_id.len() <= 128,
            "invalid session id"
        );
        Ok(())
    }
    pub fn listen(&self) -> Ipv4Addr {
        if self.device.is_loopback() {
            Ipv4Addr::LOCALHOST
        } else {
            Ipv4Addr::UNSPECIFIED
        }
    }
    pub fn color(&self) -> &'static str {
        if self.color_profile == "goldfish-compat" {
            "2:4:7:1"
        } else {
            "2:3:5:1"
        }
    }
    pub fn pipeline(&self) -> String {
        let (w, h, f) = (self.width, self.height, self.fps);
        let source = if self.benchmark_nv12.is_some() {
            format!(
                "filesrc name=clip blocksize={} ! rawvideoparse format=nv12 width={w} height={h} framerate={f}/1 ! identity sync=true name=capture ! d3d11upload",
                w * h * 3 / 2
            )
        } else if self.benchmark_black {
            format!(
                "videotestsrc name=capture is-live=true pattern=black ! video/x-raw,format=NV12,width={w},height={h},framerate={f}/1 ! d3d11upload"
            )
        } else if self.test_pattern {
            format!(
                "videotestsrc name=capture is-live=true pattern=ball ! video/x-raw,width={w},height={h},framerate={f}/1 ! d3d11upload"
            )
        } else {
            format!(
                "d3d11screencapturesrc name=capture show-cursor=true ! videorate drop-only=true ! video/x-raw(memory:D3D11Memory),framerate={f}/1"
            )
        };
        let out = if self.transport == "udp" {
            format!("udpsink host={} port={}", self.device, self.port)
        } else {
            format!(
                "rtpstreampay ! tcpserversink host={} port={}",
                self.listen(),
                self.port
            )
        };
        let mut pipeline = format!(
            "{source} ! d3d11convert ! video/x-raw(memory:D3D11Memory),format=NV12,width={w},height={h},framerate={f}/1,colorimetry={} \
            ! queue max-size-buffers=1 max-size-time=0 max-size-bytes=0 leaky=downstream \
            ! nvd3d11h264enc name=encoder preset={} tune=ultra-low-latency rc-mode=cbr bitrate={} vbv-buffer-size={} gop-size={} bframes=0 rc-lookahead=0 zerolatency=true \
            ! video/x-h264,stream-format=byte-stream,alignment=au,profile={} \
            ! rtph264pay name=pay pt=96 mtu=1200 config-interval=-1 aggregate-mode=none timestamp-offset=0 ! {out} sync=true async=false",
            self.color(),
            self.encoder_preset,
            self.bitrate,
            (self.bitrate * self.vbv_frames / f).max(1),
            self.gop_size,
            self.encoder_profile
        );
        if !self.no_audio {
            let mut src = if self.test_tone {
                format!(
                    "audiotestsrc is-live=true samplesperbuffer={} volume=0.02 wave=sine",
                    self.audio_rate / 100
                )
            } else {
                "wasapi2src name=capture_audio loopback=true low-latency=true provide-clock=false slave-method=re-timestamp loopback-silence-on-device-mute=false".to_owned()
            };
            for (mode, pid) in [
                ("include", self.audio_include_pid),
                ("exclude", self.audio_exclude_pid),
            ] {
                if pid != 0 {
                    src += &format!(" loopback-mode={mode}-process-tree loopback-target-pid={pid}");
                }
            }
            pipeline += &format!(
                " {src} ! audioconvert ! audioresample ! audio/x-raw,format=S16LE,rate={},channels=2,layout=interleaved ! appsink name=pcm max-buffers=2 drop=true sync=false",
                self.audio_rate
            );
        }
        pipeline
    }
}
