//! Phase discipline for a synthetic 60 fps source. All times are host monotonic ns.
use serde_json::Value;

const PERIOD: i64 = 16_666_667;
// The AVD usually presents 6–12 ms before the requested Surface time.
// Aim for the request grid, not a codec callback or a fabricated audio target.
// Fixed policy and fallback: a 97 ms audio target requires at least
// 84.5 ms to avoid pushing video to the next refresh.
pub const REQUEST_DELAY_NS: i64 = 85_000_000;

#[derive(Default)]
pub struct FramePacer {
    shift: i64,
    target: i64,
    last_origin: u64,
    audio_delay: Option<i64>,
    active: bool,
}

impl FramePacer {
    pub fn observe(&mut self, metrics: &Value, now: u64, epoch: u64) {
        let Some(origin) = metrics["requestOriginHostNs"].as_u64() else {
            return;
        };
        if origin <= self.last_origin
            || origin > now
            || now - origin > 150_000_000
            || metrics["presentationMode"] != "interactive"
            || metrics["phaseUncertaintyNs"]
                .as_u64()
                .is_none_or(|v| v > 1_000_000)
            || metrics["displayRefreshHz"]
                .as_f64()
                .is_none_or(|v| !(59.99..=60.01).contains(&v))
        {
            return;
        }
        self.last_origin = origin;
        // Audio and video share media zero on the synthetic host. Reserve 2 ms
        // inside the TV's 12.5 ms lead limit for clock and scheduling jitter.
        self.audio_delay = metrics["audioOriginHostNs"]
            .as_u64()
            .filter(|_| metrics["audioPhase"] == true)
            .and_then(|t| t.checked_sub(epoch))
            .filter(|delay| (50_000_000..=150_000_000).contains(delay))
            .map(|delay| (delay as i64 - 10_500_000).clamp(82_000_000, REQUEST_DELAY_NS));
        // Take the nearest equivalent phase, including across the period boundary.
        let delay = self.audio_delay.unwrap_or(REQUEST_DELAY_NS);
        let reference = origin as i64 - epoch as i64 - delay;
        let delta = (reference - self.shift + PERIOD / 2).rem_euclid(PERIOD) - PERIOD / 2;
        self.target = (self.shift + delta).clamp(-PERIOD, PERIOD);
    }

    // Advance exactly once per submitted frame. On loss of feedback coast
    // at nominal frequency, preserving phase and avoiding a timestamp jump.
    pub fn advance(&mut self, now: u64) {
        self.active = self.last_origin != 0 && now.saturating_sub(self.last_origin) <= 750_000_000;
        if self.active {
            self.shift += (self.target - self.shift).clamp(-200_000, 200_000);
        }
    }

    pub fn frame_due(&self, elapsed_ns: u64, fps: u64) -> u64 {
        let elapsed = elapsed_ns.saturating_add_signed(-self.shift);
        elapsed / 1_000_000_000 * fps + elapsed % 1_000_000_000 * fps / 1_000_000_000
    }

    // Move the RTP clock with the draw deadline. Leaving RTP on its old
    // grid would change A/V alignment merely by moving the capture.
    pub fn timing(&self, frame: u64, fps: u64) -> (u64, u32) {
        let pts = (frame * 1_000_000_000 / fps).saturating_add_signed(self.shift);
        let ticks = (self.shift * 90_000 + 500_000_000).div_euclid(1_000_000_000);
        (
            pts,
            (frame * 90_000 / fps).saturating_add_signed(ticks) as u32,
        )
    }

    pub fn shift_ns(&self) -> i64 {
        self.shift
    }

    pub fn audio_delay_ns(&self) -> Option<i64> {
        self.audio_delay
    }

    pub fn active(&self) -> bool {
        self.active
    }
}
