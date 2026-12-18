use crate::{Worker, powershell};
use std::{
    process::Stdio,
    thread,
    time::{Duration, Instant},
};
impl Worker {
    pub(super) fn audio_route(&self, action: &str, session: &str) -> Result<(), String> {
        self.audio_control("audio-route.ps1", action, session)
            .map(|_| ())
    }
    pub(super) fn audio_control(
        &self,
        script_name: &str,
        action: &str,
        session: &str,
    ) -> Result<String, String> {
        // Rust canonicalize adds a verbatim prefix; Windows PowerShell 5 cannot
        // resolve $PSScriptRoot / Join-Path reliably for that spelling.
        let script = self.config.resources().join("scripts").join(script_name);
        let script = script.to_string_lossy();
        let script = if let Some(unc) = script.strip_prefix(r"\\?\UNC\") {
            format!(r"\\{unc}")
        } else {
            script.strip_prefix(r"\\?\").unwrap_or(&script).to_owned()
        };
        // The recovery guardian outlives this helper and can inherit pipe handles.
        // Files avoid waiting for EOF from that guardian after the helper exits.
        let log_path = self.config.root.join("local").join(format!(
            "audio-control-{script_name}-{session}-{action}.log"
        ));
        let log = std::fs::File::create(&log_path)
            .map_err(|e| format!("无法创建电脑声音操作日志：{e}"))?;
        let mut child = powershell()?
            .env("SOFALINK_STATE_ROOT", &self.config.root)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ])
            .arg(script)
            .args([
                "-Action",
                action,
                "-OwnerPid",
                &std::process::id().to_string(),
                "-Session",
                session,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::from(log))
            .spawn()
            .map_err(|e| format!("音频设备切换工具启动失败：{e}"))?;
        let deadline = Instant::now() + Duration::from_secs(6);
        loop {
            if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                let output = std::fs::read(&log_path).unwrap_or_default();
                let output = String::from_utf8_lossy(&output).into_owned();
                return if status.success() {
                    Ok(output)
                } else {
                    Err(format!("电脑声音操作失败（{status}）：{output}"))
                };
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                return Err("电脑声音操作超时；请检查 local 中的恢复记录".into());
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
}
