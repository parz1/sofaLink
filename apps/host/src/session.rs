use crate::{HostOptions, pairing::Pairing, transport::Call};
use serde_json::{Value, json};
use sofalink_core::*;
use sofalink_emulator::{EmulatorBackend, remote::RemoteBridge};
use std::net::Ipv4Addr;

pub(crate) struct Session {
    pub auth: Pairing,
    options: HostOptions,
    instance: String,
    last_playing: Option<(Token, TimeMs)>,
    bridge: RemoteBridge,
    runtime: Option<(Ipv4Addr, Runtime<EmulatorBackend>)>,
}
impl Session {
    pub fn new(auth: Pairing, options: HostOptions, instance: String) -> Self {
        Self {
            auth,
            options,
            instance,
            last_playing: None,
            bridge: RemoteBridge::default(),
            runtime: None,
        }
    }
    pub fn snapshot(&self) -> Option<&Snapshot> {
        self.runtime.as_ref().map(|(_, rt)| rt.snapshot())
    }
    pub fn forget(&mut self) -> Result<(), String> {
        if self
            .snapshot()
            .is_some_and(|s| s.phase.active() || !s.resources.clear())
        {
            return Err("请先结束会话并确认恢复完成".into());
        }
        let instance = sofalink_input::random_secret()?;
        self.auth.revoke()?;
        self.runtime = None;
        self.last_playing = None;
        self.bridge = RemoteBridge::default();
        self.instance = instance;
        Ok(())
    }
    pub fn local_command(
        &mut self,
        expected: Token,
        command: Command,
        now: TimeMs,
    ) -> Result<(), String> {
        let (_, rt) = self.runtime.as_mut().ok_or("当前没有会话")?;
        let state = rt.snapshot();
        if state.token != expected
            || !state.can(command)
            || !(command == Command::Stop
                || (command == Command::Recover && state.phase == Phase::Faulted))
        {
            return Err("会话状态已变化，请重试".into());
        }
        rt.command(command, now).map_err(|e| e.to_string())
    }
    pub fn advance(&mut self, now: TimeMs) {
        if let Some((_, rt)) = &mut self.runtime {
            rt.advance(now);
            let state = rt.snapshot();
            if state.phase == Phase::Playing {
                self.last_playing = Some((state.token, now));
            }
        }
    }
    // Continue serving feedback while the TV acknowledges Stop.
    pub fn stop(&mut self, now: TimeMs) -> bool {
        let Some((_, rt)) = &mut self.runtime else {
            return true;
        };
        if rt.snapshot().can(Command::Stop) {
            let _ = rt.command(Command::Stop, now);
        }
        let snapshot = rt.snapshot();
        snapshot.phase == Phase::Idle
            || (snapshot.phase == Phase::Faulted && snapshot.resources.clear())
    }
    pub fn respond(&mut self, call: &Call, now: TimeMs, stopping: bool) -> Result<Value, String> {
        let request = &call.request;
        request.validate()?;
        let std::net::IpAddr::V4(ip) = call.peer.ip() else {
            return Err("LAN IPv4 client required".into());
        };
        if !(ip.is_private() || ip.is_loopback() || ip.is_link_local()) {
            return Err("LAN IPv4 client required".into());
        }
        if stopping && request.op == "pair" {
            return Err("Host stopping".into());
        }
        if request.op == "pair" {
            let key = self.auth.pair(request, &ip.to_string())?;
            return Ok(json!({"version":1,"paired_key":key}));
        }
        self.auth.authorize(request)?;
        if stopping && request.op == "command" {
            return Err("Host stopping".into());
        }
        if self.runtime.is_none() {
            self.runtime = Some((ip, self.options.runtime(ip, self.bridge.clone())?));
        }
        let (owner, rt) = self.runtime.as_mut().expect("initialized runtime");
        if *owner != ip {
            return Err("This host session belongs to another TV address".into());
        }
        let command = if request.op == "command" {
            if request.expected_instance != self.instance {
                return Err("Stale host command".into());
            }
            let expected = request.expected_token.ok_or("Session token required")?;
            if expected != rt.snapshot().token {
                return Err("Stale session command".into());
            }
            Some(request.command.ok_or("Command required")?)
        } else {
            None
        };
        // Only a current request can update remote playback evidence.
        self.bridge.report(
            &request.client_session,
            request.client_running,
            &request.client_stopped_session,
            &request.probe_complete,
            &request.probe_error,
            request.probe.clone(),
        );
        let error = command
            .and_then(|c| rt.command(c, now).err())
            .map(|e| e.to_string());
        // Only offer a first recovery for a recently playing, authenticated session.
        // The TV still submits a normal command with instance and generation checks.
        let state = rt.snapshot();
        let resume_available = !stopping
            && state.phase == Phase::Degraded
            && state.token.generation == 0
            && state.can(Command::Recover)
            && state.issue.as_ref().is_some_and(|i| {
                matches!(
                    i.code,
                    IssueCode::ClientExited | IssueCode::HostExited | IssueCode::FeedbackExpired
                )
            })
            && self.last_playing.is_some_and(|(token, last)| {
                token == state.token && now.saturating_sub(last) < 30_000
            });
        Ok(json!({
            "resume_available": resume_available,
            "version": 1, "instance": self.instance, "snapshot": rt.snapshot(),
            "action": self.bridge.action(), "error": error
        }))
    }
}
