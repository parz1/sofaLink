use crate::{HostPackage, SERIAL, command, remote};
use sofalink_core::{StreamRequest, Timeouts, VideoMode};
use std::{path::PathBuf, process::Command as ProcessCommand};
#[derive(Clone)]
pub struct Config {
    pub remote: Option<remote::RemoteBridge>,
    pub steam_big_picture: bool,
    pub reference_video: bool,
    pub presentation_mode_override: Option<String>,
    pub stream_request: StreamRequest,
    pub serial: String,
    pub device_ip: String,
    pub host_ip: String,
    pub fire_tv: bool,
    /// Writable state, independent from installed resources.
    pub root: PathBuf,
    pub(super) package: Option<HostPackage>,
    pub adb: PathBuf,
    pub python: PathBuf,
    pub test_source: bool,
    pub test_audio: bool,
    pub exclude_audio_pid: Option<u32>,
    pub input_target: Option<isize>,
    pub diagnostics: bool,
    pub sync_video: bool,
    pub texture_video: bool,
    pub encoder_gop_override: Option<i32>,
    pub encoder_vbv_override: Option<u32>,
    pub audio_backend_override: Option<String>,
    pub virtual_audio: bool,
    pub mute_host: bool,
}
impl Config {
    // A bounded workload for the virtual decoder. Never substitute this
    // profile for a user request or for a hardware capability probe.
    pub(super) fn test_request() -> StreamRequest {
        StreamRequest {
            video: VideoMode {
                width: 1280,
                height: 720,
                fps: 30,
            },
            bitrate_kbit: 8000,
            require_low_latency_audio: false,
            ..StreamRequest::default()
        }
    }
    pub fn emulator_test(root: PathBuf) -> Result<Self, String> {
        Ok(Self::local(root, true)?.for_emulator())
    }
    pub(super) fn for_emulator(mut self) -> Self {
        self.stream_request = Self::test_request();
        self.audio_backend_override = Some("aaudio".into());
        self.input_target = None;
        self.virtual_audio = false;
        self.texture_video = false;
        self
    }
    pub fn local(root: PathBuf, test_source: bool) -> Result<Self, String> {
        let sdk = std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA unavailable")?;
        let runtime_file = root.join("local/emulator-runtime.json");
        let mut exclude_audio_pid = None;
        let local_python = if runtime_file.is_file() {
            let value: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&runtime_file).map_err(|e| e.to_string())?)
                    .map_err(|e| format!("Invalid emulator runtime config: {e}"))?;
            exclude_audio_pid = value["emulatorPid"]
                .as_u64()
                .and_then(|pid| u32::try_from(pid).ok())
                .filter(|pid| *pid > 0);
            value["python"].as_str().map(PathBuf::from)
        } else {
            None
        };
        Ok(Self {
            adb: PathBuf::from(sdk).join("Android/Sdk/platform-tools/adb.exe"),
            python: std::env::var_os("LIVINGROOM_PYTHON")
                .map(PathBuf::from)
                .or(local_python)
                .unwrap_or_else(|| "python.exe".into()),
            test_source,
            test_audio: false,
            exclude_audio_pid,
            input_target: std::env::var("LIVINGROOM_INPUT_WINDOW")
                .ok()
                .map(|v| v.parse::<isize>())
                .transpose()
                .map_err(|e| format!("Invalid input target: {e}"))?,
            // Physical display A/B only; direct SurfaceView remains the default.
            texture_video: match std::env::var("LIVINGROOM_TEXTURE_VIDEO").as_deref() {
                Ok("1") => true,
                Ok("0") | Err(_) => false,
                _ => return Err("LIVINGROOM_TEXTURE_VIDEO must be 0 or 1".into()),
            },
            virtual_audio: match std::env::var("LIVINGROOM_VIRTUAL_AUDIO").as_deref() {
                Ok("1") => true,
                Ok("0") | Err(_) => false,
                _ => return Err("LIVINGROOM_VIRTUAL_AUDIO must be 0 or 1".into()),
            },
            mute_host: !test_source
                && std::env::var("LIVINGROOM_HOST_MUTE").as_deref() != Ok("0")
                && std::env::var("LIVINGROOM_VIRTUAL_AUDIO").as_deref() != Ok("1"),
            ..Self::defaults(root, test_source)
        })
    }
    pub(super) fn defaults(root: PathBuf, test_source: bool) -> Self {
        Self {
            remote: None,
            steam_big_picture: false,
            stream_request: StreamRequest::default(),
            reference_video: false,
            presentation_mode_override: None,
            serial: SERIAL.into(),
            device_ip: "127.0.0.1".into(),
            host_ip: "10.0.2.2".into(),
            fire_tv: false,
            root,
            package: None,
            adb: PathBuf::new(),
            python: PathBuf::new(),
            test_source,
            test_audio: false,
            exclude_audio_pid: None,
            input_target: None,
            diagnostics: false,
            sync_video: true,
            encoder_gop_override: None,
            encoder_vbv_override: None,
            audio_backend_override: None,
            texture_video: false,
            virtual_audio: false,
            mute_host: !test_source,
        }
    }
    pub fn fire_tv(root: PathBuf, device: &str, test_source: bool) -> Result<Self, String> {
        let ip: std::net::Ipv4Addr = device
            .strip_suffix(":5555")
            .unwrap_or(device)
            .parse()
            .map_err(|_| "Fire TV requires an IPv4 address")?;
        Self::local(root, test_source)?.for_device(ip)
    }
    pub(super) fn for_device(self, ip: std::net::Ipv4Addr) -> Result<Self, String> {
        let socket = std::net::UdpSocket::bind("0.0.0.0:0").map_err(|e| e.to_string())?;
        socket.connect((ip, 5004)).map_err(|e| e.to_string())?;
        let mut config = self;
        config.serial = format!("{ip}:5555");
        config.device_ip = ip.to_string();
        config.host_ip = socket
            .local_addr()
            .map_err(|e| e.to_string())?
            .ip()
            .to_string();
        config.fire_tv = true;
        // Process loopback avoids driver-dependent endpoint loopback. Exclude
        // our controller when there is no emulator process to exclude.
        config.exclude_audio_pid.get_or_insert(std::process::id());
        Ok(config)
    }
    pub fn timeouts() -> Timeouts {
        Timeouts {
            startup_ms: 20_000,
            feedback_ms: 2_000,
            recovery_ms: 20_000,
            cleanup_ms: 8_000,
        }
    }

    pub(super) fn resources(&self) -> &std::path::Path {
        self.package.as_ref().map_or(&self.root, |p| &p.directory)
    }
    pub(super) fn native_host(&self) -> Result<Option<PathBuf>, String> {
        match &self.package {
            Some(p) => p.direct().map(Some),
            None => sofalink_media::rust_host(&self.root),
        }
    }
    pub(super) fn media_command(&self) -> Result<ProcessCommand, String> {
        match &self.package {
            Some(p) => Ok(command(p.direct()?)),
            None => sofalink_media::media_program(&self.root, &self.python),
        }
    }
    pub(super) fn delivery(&self, rate: u32) -> Result<sofalink_media::Delivery, String> {
        match self.package {
            Some(_) => Ok(sofalink_media::Delivery::direct_default()),
            None => sofalink_media::Delivery::current(rate),
        }
    }
}
