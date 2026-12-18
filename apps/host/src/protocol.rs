use serde::Deserialize;
use sofalink_core::{Command, DeviceCapabilities, Token};
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub version: u8,
    pub op: String,
    #[serde(default)]
    pub device_id: String,
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub pair_code: String,
    #[serde(default)]
    pub client_session: String,
    #[serde(default)]
    pub client_running: bool,
    #[serde(default)]
    pub client_stopped_session: String,
    #[serde(default)]
    pub probe: Option<(String, DeviceCapabilities)>,
    #[serde(default)]
    pub probe_complete: String,
    #[serde(default)]
    pub probe_error: String,
    #[serde(default)]
    pub command: Option<Command>,
    #[serde(default)]
    pub expected_token: Option<Token>,
    #[serde(default)]
    pub expected_instance: String,
}
impl Request {
    pub fn validate(&self) -> Result<(), String> {
        if self.version != 1
            || !matches!(self.op.as_str(), "pair" | "poll" | "command")
            || self.device_id.is_empty()
            || self.device_id.len() > 64
            || self.key.len() > 64
            || self.client_session.len() > 128
        {
            return Err("Invalid control request".into());
        }
        Ok(())
    }
}
