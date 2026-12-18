//! Device tooling for development. Paired TV sessions use RemoteBridge.
use crate::{AVD, SERIAL, Worker, command};
use sofalink_core::Token;
use std::{
    io::Read,
    process::Stdio,
    thread,
    time::{Duration, Instant},
};
impl Worker {
    pub(super) fn adb(
        &self,
        args: &[&str],
        token: Option<Token>,
    ) -> Result<(bool, String), String> {
        let mut child = command(&self.config.adb)
            .args(["-s", &self.config.serial])
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("ADB 启动失败：{e}"))?;
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                let mut text = String::new();
                if let Some(mut out) = child.stdout.take() {
                    let _ = out.read_to_string(&mut text);
                }
                if let Some(mut out) = child.stderr.take() {
                    let _ = out.read_to_string(&mut text);
                }
                return Ok((status.success(), text));
            }
            if Instant::now() >= deadline || token.is_some_and(|t| !self.active(t)) {
                let _ = child.kill();
                let _ = child.wait();
                return Err("ADB 超时或操作已取消".into());
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
    pub(super) fn confirm_tv(&self, token: Option<Token>) -> Result<(), String> {
        if self.config.remote.is_some() {
            return Ok(());
        }
        if self.config.fire_tv {
            let (ok, manufacturer) =
                self.adb(&["shell", "getprop", "ro.product.manufacturer"], token)?;
            let (model_ok, model) = self.adb(&["shell", "getprop", "ro.product.model"], token)?;
            if !ok
                || !model_ok
                || manufacturer.trim() != "Amazon"
                || !model.trim().starts_with("AFT")
            {
                return Err(format!("{} 未确认是 Amazon Fire TV", self.config.serial));
            }
            return Ok(());
        }
        let (ok, name) = self.adb(&["emu", "avd", "name"], token)?;
        if !ok || !name.lines().any(|line| line.trim() == AVD) {
            return Err(format!("{SERIAL} 不是项目的 Android TV 模拟器"));
        }
        Ok(())
    }
}
