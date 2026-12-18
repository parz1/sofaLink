//! Line protocol for run-focus.ps1. Stdin closure means the owner disappeared.
use serde::Deserialize;
use sofalink_core::{StreamRequest, VideoMode};
use sofalink_media::{MediaHost, host_command, telemetry::PlaybackProgress};
use std::{
    io::{self, Write},
    net::Ipv4Addr,
    path::PathBuf,
    sync::mpsc,
    thread,
    time::Duration,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Start {
    python: PathBuf,
    device: Ipv4Addr,
    session: String,
    monitor: u64,
    game_pid: u32,
    width: u32,
    height: u32,
    bitrate: u32,
    seconds: u32,
}

fn main() -> Result<(), String> {
    let mut line = String::new();
    io::stdin()
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    let start: Start = serde_json::from_str(&line).map_err(|e| e.to_string())?;
    if start.monitor == 0
        || start.game_pid == 0
        || !(30..=86400).contains(&start.seconds)
        || !start.session.strip_prefix("focus-").is_some_and(|s| {
            !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
    {
        return Err("Invalid capture target or session".into());
    }
    let root = std::env::current_dir().map_err(|e| e.to_string())?;
    let log = root
        .join("local/game-space")
        .join(format!("{}.jsonl", start.session));
    let request = StreamRequest {
        video: VideoMode {
            width: start.width,
            height: start.height,
            fps: 60,
        },
        bitrate_kbit: start.bitrate,
        ..Default::default()
    };
    let mut cmd = host_command(
        &root,
        &start.python,
        &start.device.to_string(),
        &start.session,
        &request,
        &log,
    )?;
    cmd.arg("--monitor-handle")
        .arg(start.monitor.to_string())
        .arg("--audio-include-pid")
        .arg(start.game_pid.to_string())
        .arg("--diagnostics")
        .arg("--seconds")
        .arg(start.seconds.to_string());

    // Only one further message is valid: stop. EOF and a broken pipe cancel too.
    let (tx, stop) = mpsc::channel();
    thread::spawn(move || {
        let _ = io::stdin().read_line(&mut String::new());
        let _ = tx.send(());
    });
    let (playing, progress) = mpsc::sync_channel(1);
    let session = start.session.clone();
    let mut evidence = PlaybackProgress::default();
    let mut host = MediaHost::start(
        cmd,
        &start.session,
        Duration::from_secs(20),
        || !matches!(stop.try_recv(), Err(mpsc::TryRecvError::Empty)),
        move |value| {
            if evidence.advance(&value, &session, request.video) {
                let _ = playing.try_send(());
            }
        },
    )?;
    let mut output = io::stdout().lock();
    if writeln!(output, "ready {}", host.id()).is_ok() {
        while matches!(
            stop.recv_timeout(Duration::from_millis(50)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ) {
            if host.exited()? {
                return Err("媒体主机意外退出".into());
            }
            if progress.try_recv().is_ok() && writeln!(output, "playing").is_err() {
                break;
            }
        }
    }
    let status = host.stop().map_err(|e| e.to_string())?;
    let _ = writeln!(output, "stopped");
    if !status.success() {
        return Err(format!("媒体主机异常退出：{status}"));
    }
    Ok(())
}
