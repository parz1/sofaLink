use sofalink_core::{Runtime, Timeouts};
use sofalink_emulator::{Config, EmulatorBackend, HostPackage, remote::RemoteBridge};
use std::{net::Ipv4Addr, path::PathBuf};

pub struct HostOptions {
    pub root: PathBuf,
    pub package: Option<HostPackage>,
    pub bind: String,
    pub python: Option<PathBuf>,
    pub diagnostics: bool,
    pub reset: bool,
    pub emulator_test: bool,
}
impl HostOptions {
    pub fn installed(emulator_test: bool) -> Result<Self, String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let package = HostPackage::open(
            exe.parent()
                .ok_or("Missing executable directory")?
                .to_owned(),
        )?;
        let profile =
            PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA unavailable")?);
        if !profile.is_absolute() {
            return Err("LOCALAPPDATA must be absolute".into());
        }
        let root = profile.join(if emulator_test {
            "sofaLink-emulator"
        } else {
            "sofaLink"
        });
        Ok(Self {
            package: Some(package),
            ..Self::development(root, emulator_test)
        })
    }
    pub fn development(root: PathBuf, emulator_test: bool) -> Self {
        Self {
            root,
            package: None,
            bind: if emulator_test {
                "127.0.0.1:0"
            } else {
                "0.0.0.0:47990"
            }
            .into(),
            python: None,
            diagnostics: false,
            reset: false,
            emulator_test,
        }
    }
    pub(crate) fn runtime(
        &self,
        ip: Ipv4Addr,
        bridge: RemoteBridge,
    ) -> Result<Runtime<EmulatorBackend>, String> {
        let mut config = match &self.package {
            Some(package) => {
                package.remote(self.root.clone(), (!self.emulator_test).then_some(ip))?
            }
            None if self.emulator_test => Config::emulator_test(self.root.clone())?,
            None => Config::fire_tv(self.root.clone(), &ip.to_string(), false)?,
        };
        config.remote = Some(bridge);
        config.steam_big_picture = !self.emulator_test;
        config.diagnostics = self.diagnostics;
        if let Some(path) = &self.python {
            config.python = path.clone();
        }
        let backend = EmulatorBackend::new(config)?;
        let timeouts = Timeouts {
            startup_ms: 60_000,
            feedback_ms: 2_000,
            recovery_ms: 90_000,
            cleanup_ms: 25_000,
        };

        Ok(Runtime::with_host_mute(
            backend,
            timeouts,
            !self.emulator_test,
        ))
    }
}
