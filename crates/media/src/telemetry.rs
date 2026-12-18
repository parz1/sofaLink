use serde::Deserialize;
use sofalink_core::{ClientPerformance, MediaSample};

/// Counters are reported by Surface/AAudio playback, never inferred from connection.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientMetrics {
    pub session_id: String,
    pub sequence: u64,
    pub rendered: u64,
    pub audio_played_frames: u64,
    pub fps: f64,
    pub receive_to_render_p50_ms: f64,
    pub audio_buffered_ms: f64,
    pub video_healthy: bool,
    pub audio_healthy: bool,
    #[serde(default)]
    pub performance: Option<ClientPerformance>,
}
impl ClientMetrics {
    pub fn sample(&self) -> MediaSample {
        MediaSample {
            sequence: self.sequence,
            rendered_frames: self.rendered,
            audio_played_frames: if self.audio_healthy {
                self.audio_played_frames
            } else {
                0
            },
            video_fps: if self.video_healthy { self.fps } else { 0.0 },
            receive_to_render_ms: self.receive_to_render_p50_ms,
            audio_buffer_ms: self.audio_buffered_ms,
        }
    }
}
pub fn parse(
    value: &serde_json::Value,
    session: &str,
) -> Result<Option<ClientMetrics>, serde_json::Error> {
    if value["type"] != "client" || value["session_id"].as_str() != Some(session) {
        return Ok(None);
    }
    let metrics: ClientMetrics = serde_json::from_value(value["metrics"].clone())?;
    if metrics.session_id != session || !metrics.sample().valid() {
        return Ok(None);
    }
    Ok(Some(metrics))
}

/// A focus session also requires the exact negotiated Surface and A/V sync.
#[derive(Default)]
pub struct PlaybackProgress {
    previous: Option<MediaSample>,
}
impl PlaybackProgress {
    pub fn advance(
        &mut self,
        event: &serde_json::Value,
        session: &str,
        mode: sofalink_core::VideoMode,
    ) -> bool {
        let Ok(Some(metrics)) = parse(event, session) else {
            return false;
        };
        let m = &event["metrics"];
        if !metrics.video_healthy
            || !metrics.audio_healthy
            || metrics.fps <= 0.0
            || m["audioVideoSyncEnabled"] != true
            || m["videoWidth"] != mode.width
            || m["videoHeight"] != mode.height
            || m["surfaceWidth"] != mode.width
            || m["surfaceHeight"] != mode.height
        {
            return false;
        }
        let sample = metrics.sample();
        if self
            .previous
            .as_ref()
            .is_some_and(|p| sample.sequence <= p.sequence)
        {
            return false;
        }
        let advanced = self.previous.as_ref().is_some_and(|p| {
            sample.rendered_frames > p.rendered_frames
                && sample.audio_played_frames > p.audio_played_frames
        });
        self.previous = Some(sample);
        advanced
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn focus_playback_needs_both_counters_to_advance_on_the_selected_surface() {
        let mut progress = PlaybackProgress::default();
        let mode = sofalink_core::StreamRequest::default().video;
        let mut value = report();
        let m = value["metrics"].as_object_mut().unwrap();
        for (key, n) in [
            ("videoWidth", 1920),
            ("surfaceWidth", 1920),
            ("videoHeight", 1080),
            ("surfaceHeight", 1080),
        ] {
            m.insert(key.into(), n.into());
        }
        m.insert("audioVideoSyncEnabled".into(), true.into());
        assert!(!progress.advance(&value, "current", mode));
        value["metrics"]["sequence"] = 5.into();
        value["metrics"]["rendered"] = 190.into();
        assert!(!progress.advance(&value, "current", mode));
        value["metrics"]["sequence"] = 6.into();
        value["metrics"]["rendered"] = 210.into();
        value["metrics"]["audioPlayedFrames"] = 160000.into();
        value["metrics"]["surfaceWidth"] = 1280.into();
        assert!(!progress.advance(&value, "current", mode));
        value["metrics"]["surfaceWidth"] = 1920.into();
        assert!(!progress.advance(&value, "other", mode));
        assert!(progress.advance(&value, "current", mode));
        assert!(!progress.advance(&value, "current", mode));
    }
    fn report() -> serde_json::Value {
        serde_json::json!({"type":"client","session_id":"current","metrics":{
            "sessionId":"current","sequence":4,"rendered":180,"audioPlayedFrames":144000,
            "fps":60.0,"receiveToRenderP50Ms":140.0,"audioBufferedMs":150.0,
            "videoHealthy":true,"audioHealthy":true}})
    }
    #[test]
    fn accepts_matching_session_and_actual_playback_counters() {
        let sample = parse(&report(), "current").unwrap().unwrap().sample();
        assert_eq!(sample.rendered_frames, 180);
        assert_eq!(sample.audio_played_frames, 144000);
    }
    #[test]
    fn rejects_old_outer_or_inner_session_and_missing_sequence() {
        let mut value = report();
        value["session_id"] = "old".into();
        assert!(parse(&value, "current").unwrap().is_none());
        value = report();
        value["metrics"]["sessionId"] = "old".into();
        assert!(parse(&value, "current").unwrap().is_none());
        value = report();
        value["metrics"].as_object_mut().unwrap().remove("sequence");
        assert!(parse(&value, "current").is_err());
    }
    #[test]
    fn invalid_metrics_or_failed_output_cannot_prove_playback() {
        let mut value = report();
        value["metrics"]["audioBufferedMs"] = (-1.0).into();
        assert!(parse(&value, "current").unwrap().is_none());
        value = report();
        value["metrics"]["audioHealthy"] = false.into();
        value["metrics"]["videoHealthy"] = false.into();
        let sample = parse(&value, "current").unwrap().unwrap().sample();
        assert_eq!(sample.audio_played_frames, 0);
        assert_eq!(sample.video_fps, 0.0);
    }
}
