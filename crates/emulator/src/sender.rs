use crate::Worker;
use sofalink_core::{Event, EventKind, HostPerformance, Token};
use sofalink_media::telemetry;
use std::time::{Duration, Instant};
impl Worker {
    pub(super) fn host_start(&mut self, token: Token, session: &str) -> Result<(), String> {
        if self.host.is_some() {
            return Err("旧媒体主机尚未释放".into());
        }
        if !self.active(token) {
            return Err("操作已取消".into());
        }
        if self.config.steam_big_picture {
            if let (Some(window), Some(owner)) = (self.steam_window, self.steam_window_owner) {
                if !sofalink_input::window_exists(window, owner) {
                    return Err("Steam 大屏幕已退出，无法恢复原会话".into());
                }
            } else {
                self.start_steam(token)?;
            }
        }
        let events = self.events.clone();
        let current = self.current.clone();
        self.input = Some(sofalink_input::InputServer::start_on(
            if self.config.fire_tv {
                &self.config.host_ip
            } else {
                "127.0.0.1"
            },
            session.into(),
            self.config.input_target,
            move || *current.lock().expect("token lock") == token,
            move |input| {
                let _ = events.send(Event {
                    token,
                    kind: EventKind::Input(input),
                });
            },
        )?);
        std::fs::create_dir_all(self.config.root.join("local/sessions"))
            .map_err(|e| e.to_string())?;
        let log = self
            .config
            .root
            .join(format!("local/sessions/{session}.jsonl"));
        let request = self
            .media_plan
            .as_ref()
            .map(|plan| &plan.request)
            .unwrap_or(&self.config.stream_request);
        let mut cmd = self.config.media_command()?;
        sofalink_media::configure_host(
            cmd.current_dir(&self.config.root),
            self.config.delivery(request.audio.sample_rate)?,
            &self.config.device_ip,
            session,
            request,
            &log,
        )?;
        cmd.args([
            "--color-profile",
            if self.config.fire_tv {
                "sdr709"
            } else {
                "goldfish-compat"
            },
        ]);
        if self.config.test_source {
            cmd.args(["--test-pattern", "--test-tone"]);
        } else if self.config.test_audio {
            cmd.arg("--test-tone");
        } else if let Some(pid) = self.config.exclude_audio_pid {
            cmd.arg("--audio-exclude-pid").arg(pid.to_string());
        } else {
            return Err(
                "请先运行 scripts/tv-emulator.ps1，确认模拟器音频排除进程，避免回采客户端声音"
                    .into(),
            );
        }
        if self.config.reference_video && !self.config.test_source {
            cmd.arg("--test-pattern");
        }
        if self.config.diagnostics {
            cmd.arg("--diagnostics");
        }
        if self.config.fire_tv {
            let policy = self
                .media_plan
                .as_ref()
                .ok_or("Video capabilities have not been checked")?;
            cmd.args(["--encoder-profile", &policy.profile, "--gop-size"])
                .arg(
                    self.config
                        .encoder_gop_override
                        .unwrap_or(policy.gop_frames)
                        .to_string(),
                )
                .arg("--vbv-frames")
                .arg(self.config.encoder_vbv_override.unwrap_or(1).to_string());
        } else {
            // Keep the independently verified software emulator unchanged.
            cmd.args([
                "--encoder-profile",
                "baseline",
                "--gop-size",
                "15",
                "--vbv-frames",
                "1",
            ]);
        }
        let current = self.current.clone();
        let latest = self.latest.clone();
        let event_tx = self.events.clone();
        let id = session.to_owned();
        self.host = Some(sofalink_media::MediaHost::start(
            cmd,
            session,
            Duration::from_secs(15),
            || !self.active(token),
            move |value| {
                if *current.lock().expect("token lock") != token {
                    return;
                }
                if let Ok(Some(metrics)) = telemetry::parse(&value, &id) {
                    if let Some(mut performance) = metrics.performance.clone() {
                        performance.sequence = metrics.sequence;
                        let _ = event_tx.send(Event {
                            token,
                            kind: EventKind::ClientPerformance(performance),
                        });
                    }
                    *latest.lock().expect("media lock") = Some((
                        Instant::now(),
                        Event {
                            token,
                            kind: EventKind::Media(metrics.sample()),
                        },
                    ));
                }
                if value["type"] == "host"
                    && let (Some(sequence), Some(encoded_fps)) = (
                        value["host_monotonic_ns"].as_u64(),
                        value["encoded_fps"].as_f64(),
                    )
                {
                    let _ = event_tx.send(Event {
                        token,
                        kind: EventKind::HostPerformance(HostPerformance {
                            sequence,
                            encoded_fps,
                            encoder_p95_ms: value["encoder_ms_p95"].as_f64(),
                        }),
                    });
                }
            },
        )?);
        Ok(())
    }
}
