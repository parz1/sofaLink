use crate::{PACKAGE, Worker, remote};
use sofalink_core::Token;
use std::{
    thread,
    time::{Duration, Instant},
};
impl Worker {
    pub(super) fn client_start(&mut self, token: Token, session: &str) -> Result<(), String> {
        if !self.active(token) {
            return Err("操作已取消".into());
        }
        let config = &self.config;
        let (request, decoder) = if config.fire_tv {
            let plan = self
                .media_plan
                .as_ref()
                .ok_or("Media negotiation missing")?;
            (&plan.request, plan.decoder.as_str())
        } else {
            (&config.stream_request, "c2.goldfish.h264.decoder")
        };
        let input = self.input.as_ref().ok_or("Input server unavailable")?;
        let audio_backend = config.audio_backend_override.as_deref().unwrap_or("auto");
        let presentation = config
            .presentation_mode_override
            .as_deref()
            .unwrap_or("vsync");
        let delivery = self.config.delivery(request.audio.sample_rate)?;
        let queue = if config.fire_tv { 4 } else { 16 };
        let low_latency = config.fire_tv
            && request.require_low_latency_audio
            && config.audio_backend_override.is_none();
        if let Some(remote) = config.remote.clone() {
            let extras = serde_json::json!({
                "host": config.host_ip, "transport": delivery.tv_transport(), "allowOpus": delivery.audio!="pcm", "managed": true,
                "audioBackend": audio_backend, "presentationMode": presentation,
                "syncVideo": config.sync_video, "diagnostics": config.diagnostics,
                "videoQueueFrames": queue, "decoder": decoder,
                "videoWidth": request.video.width, "videoHeight": request.video.height,
                "videoFps": request.video.fps, "audioRate": request.audio.sample_rate,
                "requireLowLatencyAudio": low_latency, "sessionId": session,
                "inputPort": input.port, "inputKey": input.key
            });
            self.client_owned = true;
            self.client_missing = false;
            remote.publish(remote::RemoteAction::Start {
                session: session.into(),
                extras,
            });
            let deadline = Instant::now() + Duration::from_secs(8);
            while !remote.running(session) {
                if !self.active(token) || Instant::now() >= deadline {
                    return Err("电视未确认播放器启动".into());
                }
                thread::sleep(Duration::from_millis(20));
            }
            self.next_client_check = Instant::now() + Duration::from_secs(1);
            return Ok(());
        }
        self.client_owned = true;
        self.client_missing = false;
        let (ok, error) = self.adb(&["shell", "am", "force-stop", PACKAGE], Some(token))?;
        if !ok {
            return Err(error);
        }
        let (ok, error) = self.adb(
            &[
                "shell",
                "am",
                "start",
                "-W",
                "-n",
                "dev.livingroom.streamlab/.MainActivity",
                "--es",
                "host",
                &self.config.host_ip,
                "--es",
                "transport",
                delivery.tv_transport(),
                "--ez",
                "allowOpus",
                if delivery.audio != "pcm" {
                    "true"
                } else {
                    "false"
                },
                "--es",
                "audioBackend",
                audio_backend,
                "--es",
                "presentationMode",
                presentation,
                "--es",
                "deviceMode",
                if config.fire_tv {
                    "fire-tv"
                } else {
                    "emulator"
                },
                "--ez",
                "syncVideo",
                if self.config.sync_video {
                    "true"
                } else {
                    "false"
                },
                "--ez",
                "diagnostics",
                if self.config.diagnostics {
                    "true"
                } else {
                    "false"
                },
                "--ei",
                "videoQueueFrames",
                &queue.to_string(),
                "--es",
                "decoder",
                decoder,
                "--ez",
                "textureVideo",
                if self.config.texture_video {
                    "true"
                } else {
                    "false"
                },
                "--ei",
                "videoWidth",
                &request.video.width.to_string(),
                "--ei",
                "videoHeight",
                &request.video.height.to_string(),
                "--ei",
                "videoFps",
                &request.video.fps.to_string(),
                "--ei",
                "audioRate",
                &request.audio.sample_rate.to_string(),
                "--ez",
                "requireLowLatencyAudio",
                if low_latency { "true" } else { "false" },
                "--es",
                "sessionId",
                session,
                "--ei",
                "inputPort",
                &input.port.to_string(),
                "--es",
                "inputKey",
                &input.key,
            ],
            Some(token),
        )?;
        if !ok || !error.contains("Status: ok") {
            return Err(format!("客户端启动失败：{error}"));
        }
        let (ok, pid) = self.adb(&["shell", "pidof", PACKAGE], Some(token))?;
        if !ok || pid.trim().is_empty() {
            return Err("客户端进程未确认".into());
        }
        self.next_client_check = Instant::now() + Duration::from_secs(1);
        Ok(())
    }
}
