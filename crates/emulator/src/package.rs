use crate::{Config, command};
use std::path::PathBuf;
/// Validated, read-only resources for the installed Windows runtime.
/// Never select a program from cwd, the profile or development overrides.
#[derive(Clone)]
pub struct HostPackage {
    pub(super) directory: PathBuf,
}
impl HostPackage {
    pub fn open(directory: PathBuf) -> Result<Self, String> {
        if !directory.is_absolute() {
            return Err("Package path must be absolute".into());
        }
        let package = Self { directory };
        package.direct()?;
        for file in [
            "scripts/steam-session.ps1",
            "scripts/audio-mute.ps1",
            "scripts/audio-route.ps1",
            "scripts/windows-audio.cs",
        ] {
            package.require(file)?;
        }
        Ok(package)
    }
    fn require(&self, name: &str) -> Result<PathBuf, String> {
        let path = self.directory.join(name);
        if path.is_file() {
            Ok(path)
        } else {
            Err(format!(
                "Missing {}. Extract the complete sofaLink ZIP into one directory.",
                path.display()
            ))
        }
    }
    pub(super) fn direct(&self) -> Result<PathBuf, String> {
        self.require("sofalink-direct.exe")
    }
    pub fn check(&self) -> Result<(), String> {
        let status = command(self.direct()?)
            .args(["--device", "127.0.0.1", "--check-plugins"])
            .current_dir(&self.directory)
            .status()
            .map_err(|e| format!("Cannot launch Direct: {e}"))?;
        if !status.success() {
            return Err(format!(
                "Direct check failed ({status}). Check the NVIDIA driver and NVENC support."
            ));
        }
        Ok(())
    }
    pub fn remote(
        &self,
        root: PathBuf,
        device: Option<std::net::Ipv4Addr>,
    ) -> Result<Config, String> {
        let mut config = Config::defaults(root, device.is_none());
        config.package = Some(self.clone());
        match device {
            Some(ip) => config.for_device(ip),
            None => Ok(config.for_emulator()),
        }
    }
}
