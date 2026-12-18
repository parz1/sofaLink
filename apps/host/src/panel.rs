//! Local child-process protocol. Only explicit presentation requests include a code.
//! Output backpressure must never block the session owner or its shutdown path.
use serde::Deserialize;
use serde_json::{Value, json};
use sofalink_core::{Command, Phase, Token};
use sofalink_host::Host;
use std::{
    io::{self, BufRead, Write},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Action {
    Show,
    Renew,
    Forget,
    Stop { token: Token },
    Restore { token: Token },
    Exit,
}
fn status(host: &Host, show: bool, stopping: bool, err: Option<&str>) -> Value {
    let s = host.snapshot();
    let phase = s.map_or(Phase::Idle, |s| s.phase);
    let remaining = host.pairing_remaining();
    let code = if show && remaining.is_some_and(|t| !t.is_zero()) {
        host.pairing_code()
    } else {
        None
    };
    let video = s.map(|s| {
        &s.media_negotiation
            .as_ref()
            .map_or(&s.stream_request, |m| &m.plan.request)
            .video
    });
    let metrics = s
        .filter(|_| phase == Phase::Playing)
        .and_then(|s| s.metrics.as_ref());
    json!({
        "port":host.address().port(),"paired":remaining.is_none(),"code":code,
        "seconds":remaining.map(|t|t.as_millis().div_ceil(1000)),
        "phase":phase,"token":s.map(|s|s.token),"closing":stopping,
        "message":s.map(|s|&s.message),"error":err,
        "stop":s.is_some_and(|s|s.can(Command::Stop)),
        "restore":s.is_some_and(|s|s.phase==Phase::Faulted && s.can(Command::Recover)),
        "forget":remaining.is_none() && s.is_none_or(|s|!s.phase.active() && s.resources.clear()),
        "video":video,"fps":metrics.map(|m|m.video_fps),"delay":metrics.map(|m|m.receive_to_render_ms)
    })
}
pub fn serve(
    mut host: Host,
    stop: Arc<AtomicBool>,
    duration: Option<u64>,
) -> Result<(), Box<dyn std::error::Error>> {
    let (tx, rx) = mpsc::sync_channel(8);
    let eof = stop.clone();
    thread::spawn(move || {
        for line in io::stdin().lock().lines().map_while(Result::ok) {
            if tx.send(serde_json::from_str::<Action>(&line)).is_err() {
                return;
            }
        }
        eof.store(true, Ordering::Release);
    });
    let (updates, stream) = mpsc::sync_channel::<Value>(2);
    let broken = stop.clone();
    thread::spawn(move || {
        let mut out = io::stdout().lock();
        for value in stream {
            if writeln!(out, "{value}").and_then(|_| out.flush()).is_err() {
                broken.store(true, Ordering::Release);
                break;
            }
        }
    });
    let clock = Instant::now();
    let mut due = clock;
    let mut show = false;
    let mut error = None;
    loop {
        if duration.is_some_and(|s| clock.elapsed() >= Duration::from_secs(s)) {
            stop.store(true, Ordering::Release);
        }
        for action in rx.try_iter().take(8) {
            if stop.load(Ordering::Acquire) {
                break;
            }
            let result = match action {
                Ok(Action::Show) => {
                    show = true;
                    Ok(())
                }
                Ok(Action::Renew) => host.renew_pairing().map(|_| show = true),
                Ok(Action::Forget) => host.forget_tv().map(|_| show = true),
                Ok(Action::Stop { token }) => host.local_command(token, Command::Stop),
                Ok(Action::Restore { token }) => host.local_command(token, Command::Recover),
                Ok(Action::Exit) => {
                    stop.store(true, Ordering::Release);
                    Ok(())
                }
                Err(_) => Err("无效的主机操作".into()),
            };
            error = result.err().map(|e| e.to_string());
            due = Instant::now();
        }
        let closing = stop.load(Ordering::Acquire);
        if closing {
            host.shutdown();
        }
        if !host.tick()? {
            break;
        }
        if Instant::now() >= due {
            match updates.try_send(status(&host, show, closing, error.as_deref())) {
                Ok(()) => {
                    show = false;
                    error = None;
                    due = Instant::now() + Duration::from_millis(300);
                }
                Err(mpsc::TrySendError::Disconnected(_)) => stop.store(true, Ordering::Release),
                Err(mpsc::TrySendError::Full(_)) => {
                    due = Instant::now() + Duration::from_millis(80)
                }
            }
        }
        thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}
