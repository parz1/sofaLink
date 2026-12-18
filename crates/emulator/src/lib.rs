//! Windows Android TV backend. Device I/O stays on a worker, outside core/UI.
mod adb;
mod audio;
mod client;
mod config;
mod media_adapter;
mod package;
mod sender;
pub use config::Config;
pub use package::HostPackage;
pub mod remote;
mod steam;
use sofalink_core::*;
pub use sofalink_media::telemetry::ClientMetrics;
use std::{
    path::PathBuf,
    process::Command as ProcessCommand,
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, Sender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub const SERIAL: &str = "emulator-5580";
const AVD: &str = "Livingroom_TV_API_36";
const PACKAGE: &str = "dev.livingroom.streamlab";

enum Work {
    Effect(Effect),
    TerminateHost(Token),
    Shutdown,
}
pub struct EmulatorBackend {
    application_target: ApplicationTarget,
    request: StreamRequest,
    pub serial: String,
    tx: Sender<Work>,
    events: Receiver<Event>,
    latest: Arc<Mutex<Option<(Instant, Event)>>>,
    current: Arc<Mutex<Token>>,
    worker: Option<JoinHandle<()>>,
}
impl EmulatorBackend {
    /// Diagnostic fault injection terminates the owned child; core observes its real exit.
    pub fn terminate_owned_host(&self) -> Result<(), String> {
        let token = *self.current.lock().expect("token lock");
        self.tx
            .send(Work::TerminateHost(token))
            .map_err(|e| e.to_string())
    }
    pub fn new(config: Config) -> Result<Self, String> {
        config.stream_request.validate().map_err(str::to_owned)?;
        if !config.fire_tv
            && config.stream_request != StreamRequest::default()
            && !(config.test_source && config.stream_request == Config::test_request())
        {
            return Err("模拟器兼容适配器暂时只验证了默认请求；非默认参数请用真实设备".into());
        }
        let request = config.stream_request.clone();
        let application_target = if config.steam_big_picture {
            ApplicationTarget::SteamBigPicture
        } else {
            ApplicationTarget::Desktop
        };
        let serial = config.serial.clone();
        if !cfg!(windows) {
            return Err("Android TV backend currently requires Windows".into());
        }
        let (tx, rx) = mpsc::channel();
        let (event_tx, events) = mpsc::channel();
        let latest = Arc::new(Mutex::new(None));
        let current = Arc::new(Mutex::new(Token::default()));
        let mut worker = Worker {
            config,
            rx,
            events: event_tx,
            latest: latest.clone(),
            current: current.clone(),
            host: None,
            input: None,
            client_owned: false,
            probe_client_owned: false,
            ownership: None,
            client_missing: false,
            next_client_check: Instant::now(),
            nonce: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|e| e.to_string())?
                .as_nanos()
                .to_string(),
            audio_session: None,
            mute_session: None,
            media_plan: None,
            steam_window: None,
            steam_window_owner: None,
        };
        let handle = thread::spawn(move || worker.run());
        Ok(Self {
            application_target,
            serial,
            request,
            tx,
            events,
            latest,
            current,
            worker: Some(handle),
        })
    }
}
impl Backend for EmulatorBackend {
    fn application_target(&self) -> ApplicationTarget {
        self.application_target
    }
    fn stream_request(&self) -> StreamRequest {
        self.request.clone()
    }
    fn execute(&mut self, effect: Effect, _: TimeMs) {
        *self.current.lock().expect("token lock") = effect.token;
        self.latest.lock().expect("media lock").take();
        let _ = self.tx.send(Work::Effect(effect));
    }
    fn poll(&mut self, _: TimeMs) -> Vec<Event> {
        let token = *self.current.lock().expect("token lock");
        let mut events: Vec<_> = self
            .events
            .try_iter()
            .filter(|e| e.token == token)
            .collect();
        if let Some((received, event)) = self.latest.lock().expect("media lock").take()
            && event.token == token
            && received.elapsed() < Duration::from_millis(Config::timeouts().feedback_ms)
        {
            events.push(event);
        }
        events
    }
}
impl Drop for EmulatorBackend {
    fn drop(&mut self) {
        // Invalidate readers and any in-progress ADB command before final cleanup.
        self.current.lock().expect("token lock").generation += 1;
        let _ = self.tx.send(Work::Shutdown);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
fn command(exe: impl AsRef<std::ffi::OsStr>) -> ProcessCommand {
    let mut cmd = ProcessCommand::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd
}
fn powershell() -> Result<ProcessCommand, String> {
    let windows = std::env::var_os("SystemRoot").ok_or("Missing Windows SystemRoot")?;
    Ok(command(
        PathBuf::from(windows).join("System32/WindowsPowerShell/v1.0/powershell.exe"),
    ))
}
struct Worker {
    config: Config,
    rx: Receiver<Work>,
    events: Sender<Event>,
    latest: Arc<Mutex<Option<(Instant, Event)>>>,
    current: Arc<Mutex<Token>>,
    host: Option<sofalink_media::MediaHost>,
    input: Option<sofalink_input::InputServer>,
    client_owned: bool,
    probe_client_owned: bool,
    ownership: Option<sofalink_media::SessionLease>,
    client_missing: bool,
    next_client_check: Instant,
    nonce: String,
    audio_session: Option<String>,
    mute_session: Option<String>,
    media_plan: Option<MediaPlan>,
    steam_window: Option<isize>,
    steam_window_owner: Option<u32>,
}
impl Worker {
    fn active(&self, token: Token) -> bool {
        *self.current.lock().expect("token lock") == token
    }
    fn emit(&self, token: Token, kind: EventKind) {
        if self.active(token) {
            let _ = self.events.send(Event { token, kind });
        }
    }
    fn run(&mut self) {
        loop {
            match self.rx.recv_timeout(Duration::from_millis(20)) {
                Ok(Work::Shutdown) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Ok(Work::TerminateHost(token)) => {
                    if self.active(token)
                        && let Some(host) = self.host.as_mut()
                    {
                        let _ = host.interrupt();
                    }
                }
                Ok(Work::Effect(effect)) => {
                    if !self.active(effect.token) {
                        continue;
                    }
                    if let Err(error) = self.effect(effect) {
                        let code = if effect.kind == EffectKind::RestartMedia {
                            IssueCode::RecoveryFailed
                        } else {
                            IssueCode::StartupFailed
                        };
                        self.emit(effect.token, EventKind::Failed(Issue::new(code, error)));
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            if let Some(host) = self.host.as_mut()
                && matches!(host.exited(), Ok(true))
            {
                self.host.take();
                if let Some(mut input) = self.input.take() {
                    let _ = input.shutdown();
                }
                let token = *self.current.lock().expect("token lock");
                self.latest.lock().expect("media lock").take();
                self.emit(token, EventKind::HostExited);
            }
            if Instant::now() >= self.next_client_check {
                self.next_client_check = Instant::now() + Duration::from_secs(1);
                let token = *self.current.lock().expect("token lock");
                if let (Some(window), Some(owner)) = (self.steam_window, self.steam_window_owner)
                    && !sofalink_input::window_exists(window, owner)
                {
                    self.emit(
                        token,
                        EventKind::Application(ApplicationState {
                            target: ApplicationTarget::SteamBigPicture,
                            status: ApplicationStatus::Inactive,
                            message: "Steam 大屏幕窗口已退出".into(),
                        }),
                    );
                }
                let missing = self.client_owned
                    && !self.client_missing
                    && if let Some(remote) = &self.config.remote {
                        !remote.running(&self.session(token))
                    } else {
                        matches!(self.adb(&["shell","pidof",PACKAGE],Some(token)),Ok((false,pid)) if pid.trim().is_empty())
                    };
                if missing {
                    self.client_missing = true;
                    if let Some(mut input) = self.input.take() {
                        let _ = input.shutdown();
                    }
                    self.latest.lock().expect("media lock").take();
                    self.emit(token, EventKind::ClientExited);
                }
            }
        }
        let _ = self.cleanup(None);
    }
    fn session(&self, token: Token) -> String {
        format!("{}-{}-{}", self.nonce, token.session, token.generation)
    }
    fn cleanup(&mut self, token: Option<Token>) -> Result<(bool, bool), String> {
        let mute = self.restore_host_mute();
        let media = self.cleanup_media(token);
        let steam = self.stop_steam(token);
        // Restore even when device cleanup fails. Never report complete cleanup
        // while an owned audio route has not been released.
        if let Some(session) = self.audio_session.as_ref() {
            self.audio_route("Release", session)?;
            self.audio_session = None;
        }
        mute?;
        steam?;
        media
    }
    fn restore_host_mute(&mut self) -> Result<(), String> {
        if let Some(session) = self.mute_session.as_ref() {
            self.audio_control("audio-mute.ps1", "Release", session)?;
            self.mute_session = None;
        }
        Ok(())
    }
    fn cleanup_media(&mut self, token: Option<Token>) -> Result<(bool, bool), String> {
        if let Some(input) = self.input.as_mut() {
            input.shutdown()?;
        }
        self.input.take();
        if let Some(host) = self.host.as_mut() {
            host.stop().map_err(|e| e.to_string())?;
            self.host.take();
        }
        self.latest.lock().expect("media lock").take();
        if !self.client_owned && !self.probe_client_owned {
            return Ok((true, true));
        }
        if let Some(remote) = self.config.remote.clone() {
            let session = match remote.action() {
                Some(remote::RemoteAction::Probe { id, .. }) => {
                    let deadline = Instant::now() + Duration::from_secs(5);
                    while !remote.probe_finished(&id) {
                        if Instant::now() >= deadline {
                            return Ok((true, false));
                        }
                        thread::sleep(Duration::from_millis(20));
                    }
                    self.client_owned = false;
                    self.probe_client_owned = false;
                    return Ok((true, true));
                }
                Some(remote::RemoteAction::Start { session, .. })
                | Some(remote::RemoteAction::Stop { session }) => session,
                _ => {
                    self.client_owned = false;
                    self.probe_client_owned = false;
                    return Ok((true, true));
                }
            };
            remote.publish(remote::RemoteAction::Stop {
                session: session.clone(),
            });
            let deadline = Instant::now() + Duration::from_secs(5);
            while !remote.stopped(&session) {
                if Instant::now() >= deadline {
                    return Ok((true, false));
                }
                thread::sleep(Duration::from_millis(20));
            }
            self.client_owned = false;
            self.probe_client_owned = false;
            return Ok((true, true));
        }
        // The AVD identity check also prevents cleaning up an unrelated emulator.
        if self.confirm_tv(token).is_err() {
            return Ok((true, false));
        }
        let (stopped, _) = self.adb(&["shell", "am", "force-stop", PACKAGE], token)?;
        let (has_pid, pid) = self.adb(&["shell", "pidof", PACKAGE], token)?;
        let client_stopped = stopped && !has_pid && pid.trim().is_empty();
        if client_stopped {
            self.client_owned = false;
            self.probe_client_owned = false;
        }
        Ok((true, client_stopped))
    }
    fn effect(&mut self, effect: Effect) -> Result<(), String> {
        let token = effect.token;
        let session = self.session(token);
        match effect.kind {
            EffectKind::HostAudio { mute, request } => {
                let result = if mute {
                    if self.mute_session.is_some() {
                        Ok(())
                    } else {
                        self.mute_session = Some(session.clone());
                        self.audio_control("audio-mute.ps1", "Acquire", &session)
                            .map(|_| ())
                    }
                } else {
                    self.restore_host_mute()
                };
                let (status, message) = match result {
                    Ok(()) => (
                        if mute {
                            HostAudioStatus::Muted
                        } else {
                            HostAudioStatus::Original
                        },
                        if mute {
                            "电脑已静音，电视继续播放".into()
                        } else {
                            "已恢复电脑原静音状态".into()
                        },
                    ),
                    Err(error) => (HostAudioStatus::Error, error),
                };
                self.emit(
                    token,
                    EventKind::HostAudio {
                        request,
                        status,
                        message,
                    },
                );
            }
            EffectKind::Check => {
                if self.ownership.is_none() {
                    self.ownership =
                        Some(sofalink_media::SessionLease::acquire(&self.config.root)?);
                }
                if self.config.mute_host {
                    self.audio_control("audio-mute.ps1", "Recover", &session)?;
                }
                if self.config.steam_big_picture {
                    self.recover_steam(token)?;
                }
                if self.config.remote.is_none() {
                    self.confirm_tv(Some(token))?;
                    let (ok, boot) =
                        self.adb(&["shell", "getprop", "sys.boot_completed"], Some(token))?;
                    if !ok || boot.trim() != "1" {
                        return Err("Android TV 设备尚未启动完成".into());
                    }
                    let (ok, apk) = self.adb(&["shell", "pm", "path", PACKAGE], Some(token))?;
                    if !ok || !apk.contains("package:") {
                        return Err("请先安装实验客户端".into());
                    }
                }
                let negotiation = if self.config.fire_tv {
                    let result = self.probe_media(token)?;
                    self.media_plan = Some(result.plan.clone());
                    Some(result)
                } else {
                    None
                };
                self.config.media_command()?;
                if let Some(result) = negotiation {
                    self.emit(token, EventKind::Negotiated(result));
                } else {
                    self.emit(token, EventKind::Checked);
                }
            }
            EffectKind::StartHost => {
                if self.config.virtual_audio && !self.config.test_source {
                    self.audio_session = Some(session.clone());
                    self.audio_route("Acquire", &session)?;
                }
                self.host_start(token, &session)?;
                self.emit(token, EventKind::HostReady);
            }
            EffectKind::StartClient => {
                self.client_start(token, &session)?;
                self.emit(token, EventKind::ClientReady);
            }
            EffectKind::RestartMedia => {
                // Replace the media generation without closing or refocusing Steam.
                // Final cleanup retains ownership of the application and audio route.
                self.restore_host_mute()?;
                let (host, client) = self.cleanup_media(Some(token))?;
                if !host || !client {
                    return Err("旧媒体资源尚未确认释放".into());
                }
                if self.config.fire_tv {
                    self.media_plan = None;
                    let result = self.probe_media(token)?;
                    self.media_plan = Some(result.plan.clone());
                    self.emit(token, EventKind::Negotiated(result));
                }
                self.host_start(token, &session)?;
                self.client_start(token, &session)?;
                self.emit(token, EventKind::Recovered);
            }
            EffectKind::Cleanup => {
                let result = self.cleanup(Some(token));
                let (host_stopped, client_stopped) = result.unwrap_or((false, false));
                if host_stopped && client_stopped {
                    self.ownership.take();
                }
                self.emit(
                    token,
                    EventKind::CleanupResult {
                        host_stopped,
                        client_stopped,
                    },
                );
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn media_contract_roundtrips_for_frontends_and_adapters() {
        let request = StreamRequest {
            video: VideoMode {
                width: 1280,
                height: 720,
                fps: 30,
            },
            ..Default::default()
        };
        let encoded = serde_json::to_string(&request).unwrap();
        assert!(encoded.contains("pcm_s16_le"));
        assert_eq!(
            serde_json::from_str::<StreamRequest>(&encoded).unwrap(),
            request
        );
        let mut malformed = serde_json::to_value(&request).unwrap();
        malformed["unknown"] = true.into();
        assert!(serde_json::from_value::<StreamRequest>(malformed).is_err());
    }
    #[test]
    fn poll_rejects_stale_generation_and_expired_feedback() {
        let (tx, _rx) = mpsc::channel();
        let (events_tx, events) = mpsc::channel();
        let current = Token {
            session: 1,
            generation: 2,
        };
        let latest = Arc::new(Mutex::new(Some((
            Instant::now() - Duration::from_secs(3),
            Event {
                token: current,
                kind: EventKind::ClientReady,
            },
        ))));
        let mut backend = EmulatorBackend {
            application_target: ApplicationTarget::Desktop,
            request: StreamRequest::default(),
            serial: SERIAL.into(),
            tx,
            events,
            latest: latest.clone(),
            current: Arc::new(Mutex::new(current)),
            worker: None,
        };
        events_tx
            .send(Event {
                token: Token {
                    session: 1,
                    generation: 1,
                },
                kind: EventKind::HostReady,
            })
            .unwrap();
        assert!(backend.poll(0).is_empty());
        events_tx
            .send(Event {
                token: current,
                kind: EventKind::ClientReady,
            })
            .unwrap();
        assert_eq!(backend.poll(1).len(), 1);
    }
}
