//! One owner for the control listener, TV session and bounded shutdown.
mod options;
mod pairing;
mod protocol;
mod session;
mod transport;

pub use options::HostOptions;
use pairing::Pairing;
use serde_json::json;
use session::Session;
use sofalink_core::{Snapshot, TimeMs};
use std::{
    fs::{File, OpenOptions},
    io::Write,
    net::SocketAddr,
    path::Path,
    time::{Duration, Instant},
};
use transport::Listener;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn claim(local: &Path) -> Result<File> {
    let mut lock = OpenOptions::new();
    lock.read(true).write(true).create(true).truncate(false);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        lock.share_mode(0);
    }
    match lock.open(local.join("host.lock")) {
        Ok(file) => Ok(file),
        Err(e) if cfg!(windows) && e.raw_os_error() == Some(32) => {
            Err("sofaLink host already running for this profile. Use the existing host.".into())
        }
        Err(e) => Err(format!("Cannot open host data at {}: {e}", local.display()).into()),
    }
}

pub struct Host {
    listener: Listener,
    session: Session,
    clock: Instant,
    evidence: std::io::BufWriter<File>,
    recorded: Option<u64>,
    next_record: Instant,
    stopping: Option<Instant>,
    failure: Option<String>,
    // Release ownership after the runtime and its worker.
    _owner: File,
}
impl Host {
    pub fn start(options: HostOptions) -> Result<Self> {
        if options.emulator_test && (options.reset || options.bind != "127.0.0.1:0") {
            return Err("--emulator-test owns its listener and pairing".into());
        }
        let local = options.root.join("local");
        std::fs::create_dir_all(&local)?;
        let owner = claim(&local)?;
        let listener = Listener::bind(&options.bind)
            .map_err(|e| format!("Cannot listen on {}: {e}", options.bind))?;
        let instance = sofalink_input::random_secret()?;
        let evidence =
            File::create(local.join(format!("host-state-{}.jsonl", std::process::id())))?;
        let auth = if options.emulator_test {
            Pairing::ephemeral()?
        } else {
            Pairing::load(local.join("host-pairing.json"), options.reset)?
        };
        let clock = Instant::now();
        Ok(Self {
            listener,
            session: Session::new(auth, options, instance),
            clock,
            evidence: std::io::BufWriter::new(evidence),
            recorded: None,
            next_record: clock,
            stopping: None,
            failure: None,
            _owner: owner,
        })
    }
    pub fn address(&self) -> SocketAddr {
        self.listener.address
    }
    pub fn pairing_code(&self) -> Option<&str> {
        self.session
            .auth
            .is_unpaired()
            .then(|| self.session.auth.code())
    }
    /// Local presentation only. No renewal operation exists on the wire.
    pub fn renew_pairing(&mut self) -> Result<&str> {
        Ok(self.session.auth.renew()?)
    }
    pub fn pairing_remaining(&self) -> Option<Duration> {
        self.session
            .auth
            .is_unpaired()
            .then(|| self.session.auth.remaining())
    }
    pub fn forget_tv(&mut self) -> Result<()> {
        self.session.forget()?;
        self.recorded = None;
        Ok(())
    }
    pub fn local_command(
        &mut self,
        expected: sofalink_core::Token,
        command: sofalink_core::Command,
    ) -> Result<()> {
        self.session.local_command(
            expected,
            command,
            self.clock.elapsed().as_millis() as TimeMs,
        )?;
        Ok(())
    }
    pub fn snapshot(&self) -> Option<&Snapshot> {
        self.session.snapshot()
    }
    pub fn shutdown(&mut self) {
        self.stopping.get_or_insert_with(Instant::now);
    }
    /// Pump from one owner until false. Errors are returned after cleanup.
    pub fn tick(&mut self) -> Result<bool> {
        let now = self.clock.elapsed().as_millis() as TimeMs;
        self.session.advance(now);
        if let Some(state) = self.session.snapshot()
            && self.recorded != Some(state.revision)
            && Instant::now() >= self.next_record
        {
            let record = json!({"host_uptime_ms":now,"snapshot":state});
            if let Err(e) = writeln!(self.evidence, "{record}").and_then(|_| self.evidence.flush())
            {
                self.failure
                    .get_or_insert_with(|| format!("Cannot write host evidence: {e}"));
            }
            self.recorded = Some(state.revision);
            self.next_record = Instant::now() + Duration::from_millis(250);
        }
        if self.listener.failed() {
            self.failure
                .get_or_insert_with(|| "Control listener stopped".into());
        }
        if self.failure.is_some() {
            self.shutdown();
        }
        for call in self.listener.calls.try_iter().take(16) {
            let response=self.session.respond(&call,now,self.stopping.is_some()).unwrap_or_else(|error|
                json!({"version":1,"pairing_required":error=="Pairing required","error":error}));
            let _ = call.reply.try_send(response);
        }
        if let Some(since) = self.stopping {
            if self.session.stop(now) {
                if let Some(message) = self.failure.take() {
                    return Err(message.into());
                }
                return Ok(false);
            }
            if since.elapsed() > Duration::from_secs(27) {
                return Err(
                    "Host cleanup not confirmed. Inspect local logs and restart to recover.".into(),
                );
            }
        }
        Ok(true)
    }
}
