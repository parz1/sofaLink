//! Common command line, control, event timestamps and feedback for both media executables.
use crate::options::Options;
use anyhow::{Context, Result, anyhow};
use clap::Parser;
use serde_json::{Value, json};
use std::{
    fs::{File, OpenOptions},
    io::{self, BufRead, Write},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::Instant,
};
pub fn now_ns() -> u64 {
    static CLOCK: OnceLock<Instant> = OnceLock::new();
    CLOCK.get_or_init(Instant::now).elapsed().as_nanos() as u64
}

#[derive(Clone)]
pub struct Events {
    pub tx: mpsc::SyncSender<Value>,
    pub drops: Arc<AtomicU64>,
}
impl Events {
    pub fn send(&self, mut event: Value) {
        event["host_monotonic_ns"] = json!(now_ns());
        if self.tx.try_send(event).is_err() {
            self.drops.fetch_add(1, Ordering::Relaxed);
        }
    }
}

// Keep original event timestamps and FIFO order even when the sink stalls.
// A saturated benchmark fails explicitly instead of losing timing samples.
const LOG_CAPACITY: usize = 512;

#[derive(Default)]
struct WriteStats {
    count: u64,
    max_serialize_ns: u64,
    max_output_ns: u64,
    slowest_event_ns: u64,
}

struct Writer {
    stats: Option<WriteStats>,
    file: File,
    quiet: bool,
    session_id: String,
}

impl Writer {
    fn write(&mut self, mut event: Value) -> Result<()> {
        event["session_id"] = json!(self.session_id);
        let started = now_ns();
        if let Some(stats) = &self.stats
            && event["type"] == "host_stopped"
        {
            event["log_stats"] = json!({
                "written_before_stop": stats.count,
                "max_serialize_ns": stats.max_serialize_ns,
                "max_output_ns": stats.max_output_ns,
                "slowest_event_ns": stats.slowest_event_ns,
            });
        }
        let line = serde_json::to_string(&event)?;
        let serialized = now_ns();
        writeln!(self.file, "{line}")?;
        if !self.quiet {
            writeln!(io::stdout().lock(), "{line}")?;
        }
        if let Some(stats) = &mut self.stats {
            let output_ns = now_ns() - serialized;
            stats.count += 1;
            stats.max_serialize_ns = stats.max_serialize_ns.max(serialized - started);
            if output_ns > stats.max_output_ns {
                stats.max_output_ns = output_ns;
                stats.slowest_event_ns = event["host_monotonic_ns"].as_u64().unwrap_or_default();
            }
        }
        Ok(())
    }
}

pub struct Log(Sink);

enum Sink {
    Inline(Writer),
    Background(mpsc::SyncSender<Value>, thread::JoinHandle<Result<()>>),
}

impl Log {
    fn open(options: &Options, file: File) -> Result<Self> {
        let mut writer = Writer {
            stats: (options.diagnostics && options.test_pattern).then(WriteStats::default),
            file,
            quiet: options.quiet,
            session_id: options.session_id.clone(),
        };
        if !options.background_log() {
            return Ok(Self(Sink::Inline(writer)));
        }
        let (tx, rx) = mpsc::sync_channel(LOG_CAPACITY);
        let worker = thread::Builder::new()
            .name("direct-diagnostics".into())
            .spawn(move || {
                for event in rx {
                    writer.write(event)?;
                }
                Ok(())
            })?;
        Ok(Self(Sink::Background(tx, worker)))
    }

    pub fn emit(&mut self, mut event: Value) -> Result<()> {
        if event["host_monotonic_ns"].is_null() {
            event["host_monotonic_ns"] = json!(now_ns());
        }
        match &mut self.0 {
            Sink::Inline(writer) => writer.write(event),
            Sink::Background(tx, _) => tx.try_send(event).map_err(|err| match err {
                mpsc::TrySendError::Full(_) => anyhow!("benchmark log queue full"),
                mpsc::TrySendError::Disconnected(_) => anyhow!("benchmark writer disconnected"),
            }),
        }
    }

    fn finish(self) -> Result<()> {
        if let Sink::Background(tx, worker) = self.0 {
            drop(tx);
            worker
                .join()
                .map_err(|_| anyhow!("benchmark writer panicked"))??;
        }
        Ok(())
    }
}

pub fn entry(
    check: fn(&Options) -> Result<String>,
    probe: fn(&std::path::Path) -> Result<sofalink_core::DeviceCapabilities>,
    run: fn(&Options, &mut Log, Arc<AtomicBool>) -> Result<()>,
) -> Result<()> {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--probe-request")
    {
        #[derive(Parser)]
        struct Probe {
            #[arg(long)]
            probe_request: std::path::PathBuf,
        }
        let args = Probe::parse();
        println!("{}", serde_json::to_string(&probe(&args.probe_request)?)?);
        return Ok(());
    }
    let o = Options::parse();
    o.validate()?;
    let stop = Arc::new(AtomicBool::new(false));
    let ctrl = stop.clone();
    ctrlc::set_handler(move || ctrl.store(true, Ordering::Release))?;
    if o.control_stdin {
        let cancel = stop.clone();
        thread::spawn(move || {
            for line in io::stdin().lock().lines().map_while(Result::ok) {
                if line.trim() == "stop" {
                    break;
                }
            }
            cancel.store(true, Ordering::Release);
        });
    }
    if o.check_plugins {
        println!("{}", check(&o)?);
        return Ok(());
    }
    if let Some(dir) = o.log.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let file = OpenOptions::new().append(true).create(true).open(&o.log)?;
    let mut log = Log::open(&o, file)?;
    let result = run(&o, &mut log, stop);
    if let Err(e) = &result {
        let _ = log.emit(json!({"type":"error","message":e.to_string()}));
    }
    log.finish().context("draining media log")?;
    result
}
