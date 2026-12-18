"""Video formats shared by the sender, the TV activity and the analyzer."""
from typing import NamedTuple


class Playout(NamedTuple):
    selection: str
    buffer_ms: int
    presentation: str = "vsync"


# This AVD uses 48 kHz PCM and 20 ms AAudio bursts. Verify the negotiated
# frame count as well as the selection to catch clamped buffer requests.
PLAYOUT = {
    "compact": Playout("aaudio-compact", 20),
    "balanced": Playout("aaudio-30", 30),
    "phase": Playout("aaudio", 40, "phase"),
    "track": Playout("audiotrack", 20),
    "push": Playout("audiotrack-40", 40),
    "deep": Playout("audiotrack-60", 60),
    "live": Playout("audiotrack-live", 40),
    "prime": Playout("audiotrack-prime", 60),
    "pace": Playout("audiotrack-prime", 60, "pace"),
    "coordinated": Playout("audiotrack-interactive", 60, "interactive"),
    "interactive": Playout("audiotrack-interactive", 60, "interactive"),
    "coupled": Playout("audiotrack-coupled", 60, "pace"),
    "tuned": Playout("audiotrack-tuned", 60, "pace"),
    "game": Playout("audiotrack-game", 60, "pace"),
    "slot": Playout("audiotrack-live-60", 60, "pace"),
    "reserve": Playout("audiotrack-live-60", 60),
}


def audio_selection(mode):
    if mode in PLAYOUT:
        return PLAYOUT[mode].selection
    return "aaudio-fixed" if mode == "fixed" else "aaudio"


def playout_profile(name, mode, request_delay_ns=None, bridge=None, policy="fixed"):
    if mode not in PLAYOUT:
        return name
    if mode == "coordinated":
        if request_delay_ns is None:
            raise ValueError("Missing coordinated request target")
        suffix = f"-bridge{bridge}" if bridge else ""
        target = "audio82-85" if policy == "audio" else str(request_delay_ns // 1_000_000)
        name = name.replace("-aaudio-vsync-", f"-phase{target}{suffix}-aaudio-vsync-")
    return name.replace("-aaudio-vsync-", f"-{audio_selection(mode)}-{presentation_mode(mode)}-")


def audio_backend(mode):
    return "AudioTrack" if audio_selection(mode).startswith("audiotrack") else "AAudio"


def uses_audio_clock(mode):
    return mode not in ("immediate", "now", "decode")


def presentation_mode(mode):
    if mode in PLAYOUT:
        return PLAYOUT[mode].presentation
    return mode if mode in ("timed", "decode", "now") else "vsync"


class Profile(NamedTuple):
    width: int
    height: int
    kbps: int
    source: str
    name: str
    fps: int = 30
    codec: str = "avc"
    refresh_headers: bool = False
    wide_rtp: bool = False

    @property
    def expected(self):
        return self.fps * 10

    @property
    def rtp_step(self):
        return 90000 // self.fps


PROFILES = {
    "4k60-hevc-refresh": Profile(3840, 2160, 40000, "--benchmark-scene", "direct-scene-avd36-2160p60-hevc-main-40M-refresh-aaudio-vsync-v1", 60, "hevc", True),
    "4k60": Profile(3840, 2160, 40000, "--benchmark-scene", "direct-scene-avd36-2160p60-avc-baseline-40M-aaudio-vsync-v1", 60),
    "4k60-hevc": Profile(3840, 2160, 40000, "--benchmark-scene", "direct-scene-avd36-2160p60-hevc-main-40M-aaudio-vsync-v1", 60, "hevc"),
    "4k60-hevc24": Profile(3840, 2160, 24000, "--benchmark-scene", "direct-scene-avd36-2160p60-hevc-main-24M-aaudio-vsync-v1", 60, "hevc"),
    "4k": Profile(3840, 2160, 40000, "--benchmark-scene", "direct-scene-avd36-2160p30-baseline-40M-aaudio-vsync-v1"),
    "1440p": Profile(2560, 1440, 24000, "--benchmark-scene", "direct-scene-avd36-1440p30-baseline-24M-aaudio-vsync-v1"),
    "720p": Profile(1280, 720, 8000, "--benchmark-desktop", "direct-dxgi640x360-avd36-720p30-baseline-8M-aaudio-vsync-v1"),
}


_refresh = PROFILES["4k60-hevc-refresh"]
PROFILES["4k60-hevc-wide"] = _refresh._replace(
    wide_rtp=True, name=_refresh.name.replace("-refresh-", "-refresh-rtp16k-"))
