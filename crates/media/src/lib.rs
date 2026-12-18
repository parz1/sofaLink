//! Shared session reservation and media child lifecycle for the Windows entry points.
mod host;
pub mod telemetry;
pub use host::{MediaHost, configure_host, host_command, media_program, rust_host};
use std::{
    fs::{File, OpenOptions},
    path::Path,
};

/// Held from preflight until confirmed cleanup, including media restarts.
/// Ownership is a live file handle. A previous process may have left the file on disk.
#[must_use]
pub struct SessionLease {
    _owner: File,
}

impl SessionLease {
    pub fn acquire(root: &Path) -> Result<Self, String> {
        let lease = Self::recover(root)?;
        if root
            .join("local/game-space/focus-media.json")
            .try_exists()
            .map_err(|e| e.to_string())?
        {
            return Err("上次游戏空间尚未确认停止，请先在桌面浮窗恢复".into());
        }
        Ok(lease)
    }

    /// Only the game-space cleanup path may reconcile a previous interrupted run.
    pub fn recover(root: &Path) -> Result<Self, String> {
        let local = root.join("local");
        std::fs::create_dir_all(&local).map_err(|e| e.to_string())?;
        let open = |name: &str| {
            let mut options = OpenOptions::new();
            options.read(true).write(true).create(true).truncate(false);
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                options.share_mode(0);
            }
            options
                .open(local.join(name))
                .map_err(|e| format!("无法取得串流控制权，请确认其他会话已结束：{e}"))
        };
        let owner = open("emulator-session.lock")?;
        // The detached runner outlives a crashed overlay until its own cleanup finishes.
        drop(open("focus-runner.lock")?);
        Ok(Self { _owner: owner })
    }
}

/// Both ends use one policy, including PCM fallback for non-48 kHz devices.
pub struct Delivery {
    udp: bool,
    pub audio: &'static str,
}
impl Delivery {
    pub fn direct_default() -> Self {
        Self {
            udp: false,
            audio: "pcm",
        }
    }
    pub fn current(rate: u32) -> Result<Self, String> {
        let var = |key| std::env::var(key).unwrap_or_default();
        Self::select(
            &var("SOFALINK_MEDIA_BACKEND"),
            &var("SOFALINK_VIDEO_TRANSPORT"),
            &var("SOFALINK_AUDIO_CODEC"),
            rate,
        )
    }
    fn select(backend: &str, wire: &str, codec: &str, rate: u32) -> Result<Self, String> {
        let udp = match wire {
            "" | "tcp" => false,
            "udp" => true,
            _ => return Err("SOFALINK_VIDEO_TRANSPORT expects tcp or udp".into()),
        };
        let requested = match codec {
            "" | "pcm" => "pcm",
            "opus5" => "opus5",
            "opus10" => "opus10",
            _ => return Err("SOFALINK_AUDIO_CODEC expects pcm, opus5 or opus10".into()),
        };
        if !matches!(backend, "" | "Direct") && (udp || requested != "pcm") {
            return Err("UDP FEC and Opus require Direct".into());
        }
        Ok(Self {
            udp,
            audio: if rate == 48000 { requested } else { "pcm" },
        })
    }
    pub fn host_transport(&self) -> &'static str {
        if self.udp { "udp" } else { "tcp" }
    }
    pub fn tv_transport(&self) -> &'static str {
        if self.udp { "udp-fec" } else { "tcp" }
    }
}

#[cfg(test)]
mod delivery_tests {
    use super::*;
    #[test]
    fn negotiated_delivery_is_shared_by_emulator_and_tv() {
        let x = Delivery::select("Direct", "udp", "opus5", 48000).unwrap();
        assert_eq!(x.host_transport(), "udp");
        assert_eq!(x.tv_transport(), "udp-fec");
        assert_eq!(x.audio, "opus5");
        assert_eq!(
            Delivery::select("Direct", "tcp", "opus10", 44100)
                .unwrap()
                .audio,
            "pcm"
        );
        assert_eq!(
            Delivery::select("Direct", "", "", 48000)
                .unwrap()
                .host_transport(),
            "tcp"
        );
        assert!(Delivery::select("Python", "udp", "opus5", 48000).is_err());
        assert!(Delivery::select("Direct", "bogus", "", 48000).is_err());
    }
}
