use serde_json::Value;
use sofalink_core::StreamRequest;
use std::{
    fs::File,
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
    sync::mpsc,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

/// The launcher scopes this override to the process tree. A broken deployment must
/// fail before starting capture, never silently change backends during recovery.
pub fn rust_host(root: &Path) -> Result<Option<std::path::PathBuf>, String> {
    let backend = std::env::var("SOFALINK_MEDIA_BACKEND").unwrap_or_default();
    let custom = std::env::var_os("SOFALINK_RUST_HOST");
    let path = match (backend.as_str(), custom) {
        ("Python", None) => return Ok(None),
        ("Python", Some(_)) => {
            return Err("Python backend conflicts with SOFALINK_RUST_HOST".into());
        }
        ("Rust" | "Direct" | "", Some(path)) => std::path::PathBuf::from(path),
        ("" | "Direct", None) => root.join("apps/media-host/target/release/sofalink-direct.exe"),
        ("Rust", None) => return Err("Use -MediaBackend Rust to prepare GStreamer".into()),
        _ => return Err(format!("Unknown SOFALINK_MEDIA_BACKEND: {backend}")),
    };
    if !path.is_absolute() || !path.is_file() {
        return Err(format!(
            "媒体主机不存在或非绝对路径 {}。默认 Direct 可用 ./scripts/rust-media.ps1 -Direct 构建。",
            path.display()
        ));
    }
    Ok(Some(path))
}

pub fn media_program(root: &Path, python: &Path) -> Result<Command, String> {
    if let Some(path) = rust_host(root)? {
        return Ok(Command::new(path));
    }
    let script = root.join("experiments/stream/host.py");
    if !script.is_file() {
        return Err("Python 媒体主机路径不存在".into());
    }
    let mut cmd = Command::new(python);
    cmd.env("PYTHONIOENCODING", "utf-8").arg("-u").arg(script);
    Ok(cmd)
}

/// Build the common wire format. Capture, encoder and audio policy belong to each adapter.
pub fn host_command(
    root: &Path,
    python: &Path,
    device: &str,
    session: &str,
    request: &StreamRequest,
    log: &Path,
) -> Result<Command, String> {
    let mut cmd = media_program(root, python)?;
    configure_host(
        cmd.current_dir(root),
        crate::Delivery::current(request.audio.sample_rate)?,
        device,
        session,
        request,
        log,
    )?;
    Ok(cmd)
}

pub fn configure_host(
    cmd: &mut Command,
    delivery: crate::Delivery,
    device: &str,
    session: &str,
    request: &StreamRequest,
    log: &Path,
) -> Result<(), String> {
    request.validate().map_err(str::to_owned)?;
    if delivery.audio != "pcm" {
        cmd.args(["--audio-codec", delivery.audio]);
    }
    let stderr = File::create(log.with_extension("stderr")).map_err(|e| e.to_string())?;
    cmd.args([
        "--device",
        device,
        "--transport",
        delivery.host_transport(),
        "--session-id",
        session,
        "--control-stdin",
        "--log",
    ])
    .arg(log)
    .arg("--width")
    .arg(request.video.width.to_string())
    .arg("--height")
    .arg(request.video.height.to_string())
    .arg("--fps")
    .arg(request.video.fps.to_string())
    .arg("--bitrate")
    .arg(request.bitrate_kbit.to_string())
    .arg("--audio-rate")
    .arg(request.audio.sample_rate.to_string())
    .stderr(stderr);
    Ok(())
}

/// One owned child and one continuously drained stdout pipe. No lookup or kill by PID.
pub struct MediaHost {
    child: Child,
    reader: Option<JoinHandle<()>>,
}

impl MediaHost {
    pub fn start(
        mut cmd: Command,
        session: &str,
        timeout: Duration,
        cancelled: impl Fn() -> bool,
        mut publish: impl FnMut(Value) + Send + 'static,
    ) -> Result<Self, String> {
        if cancelled() {
            return Err("媒体启动已取消".into());
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        let child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| format!("媒体主机启动失败：{e}"))?;
        let mut host = Self {
            child,
            reader: None,
        };
        let output = host.child.stdout.take().ok_or("主机输出不可用")?;
        let (tx, ready) = mpsc::sync_channel(1);
        let id = session.to_owned();
        host.reader = Some(
            thread::Builder::new()
                .name("media-events".into())
                .spawn(move || {
                    for line in BufReader::new(output).lines().map_while(Result::ok) {
                        let Ok(value) = serde_json::from_str::<Value>(&line) else {
                            continue;
                        };
                        if value["session_id"].as_str() != Some(&id) {
                            continue;
                        }
                        if value["type"] == "host_ready" {
                            let _ = tx.try_send(());
                        }
                        publish(value);
                    }
                })
                .map_err(|e| e.to_string())?,
        );
        let deadline = Instant::now() + timeout;
        loop {
            if cancelled() {
                return Err("媒体启动已取消".into());
            }
            if host.exited()? {
                return Err("媒体主机未就绪便退出，请查看会话日志".into());
            }
            if Instant::now() >= deadline {
                return Err("媒体主机就绪超时".into());
            }
            match ready.recv_timeout(Duration::from_millis(20)) {
                Ok(()) if !cancelled() && !host.exited()? => return Ok(host),
                Ok(()) | Err(mpsc::RecvTimeoutError::Timeout) => (),
                Err(_) => return Err("媒体主机就绪前关闭了输出".into()),
            }
        }
    }

    pub fn id(&self) -> u32 {
        self.child.id()
    }

    pub fn exited(&mut self) -> Result<bool, String> {
        self.child
            .try_wait()
            .map(|s| s.is_some())
            .map_err(|e| e.to_string())
    }

    /// Fault injection only. Normal shutdown always attempts graceful completion.
    pub fn interrupt(&mut self) -> std::io::Result<()> {
        self.child.kill()
    }

    pub fn stop(&mut self) -> std::io::Result<ExitStatus> {
        if let Some(mut input) = self.child.stdin.take() {
            let _ = writeln!(input, "stop");
        }
        let deadline = Instant::now() + Duration::from_secs(2);
        let status = loop {
            if let Some(status) = self.child.try_wait()? {
                break status;
            }
            if Instant::now() >= deadline {
                self.child.kill()?;
                break self.child.wait()?;
            }
            thread::sleep(Duration::from_millis(20));
        };
        if let Some(reader) = self.reader.take() {
            reader
                .join()
                .map_err(|_| std::io::Error::other("媒体事件读取线程异常退出"))?;
        }
        Ok(status)
    }
}

impl Drop for MediaHost {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}
