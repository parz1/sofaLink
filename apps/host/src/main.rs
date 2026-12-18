//! Console frontend. Session logic lives in the host library.
mod panel;
use sofalink_host::{Host, HostOptions};
use std::{
    io::IsTerminal,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("sofaLink: {error}");
            if std::env::args_os().len() == 1
                && std::io::stdin().is_terminal()
                && std::io::stderr().is_terminal()
            {
                eprintln!("Press Enter to close.");
                let _ = std::io::stdin().read_line(&mut String::new());
            }
            std::process::ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut root = None;
    let mut check = false;
    let mut panel = false;
    let mut bind = None;
    let mut python = None;
    let mut duration = None;
    let mut diagnostics = false;
    let mut reset = false;
    let mut emulator_test = false;
    let args: Vec<_> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                root = Some(std::path::absolute(args.get(i).ok_or("Missing root")?)?);
            }
            "--bind" => {
                i += 1;
                bind = Some(args.get(i).ok_or("Missing bind")?.clone());
            }
            "--python" => {
                i += 1;
                python = Some(PathBuf::from(args.get(i).ok_or("Missing python")?));
            }
            "--run-seconds" => {
                i += 1;
                duration = Some(args.get(i).ok_or("Missing seconds")?.parse::<u64>()?);
            }
            "--panel" => panel = true,
            "--version" => {
                println!("sofaLink {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "--check" => check = true,
            "--diagnostics" => diagnostics = true,
            "--emulator-test" => emulator_test = true,
            "--reset-pairing" => reset = true,
            "--help" => {
                println!(
                    "--emulator-test: loopback only, temporary pairing, 720p30 test source, exits on stdin EOF."
                );
                println!(
                    "sofaLink host · run in logged-in Windows user session\n--check | --bind IPv4:47990 --diagnostics --reset-pairing\nDevelopment: --root directory [--python path]\nTV pairs using the displayed code. Ctrl+C ends the session and restores PC state."
                );
                return Ok(());
            }
            _ => return Err(format!("Unknown argument {}", args[i]).into()),
        }
        i += 1;
    }

    if emulator_test && (reset || bind.is_some()) {
        return Err("--emulator-test owns its listener and pairing".into());
    }
    if python.is_some() && root.is_none() {
        return Err("--python requires a development --root".into());
    }
    let mut options = match root {
        Some(root) => HostOptions::development(root, emulator_test),
        None => HostOptions::installed(emulator_test)?,
    };
    if check {
        options
            .package
            .as_ref()
            .ok_or("--check requires the installed host")?
            .check()?;
        println!("sofaLink Direct package OK");
        return Ok(());
    }
    if let Some(bind) = bind {
        options.bind = bind;
    }
    options.python = python;
    options.diagnostics = diagnostics;
    options.reset = reset;
    if emulator_test {
        duration = Some(duration.unwrap_or(120).min(120));
    }
    let stop = Arc::new(AtomicBool::new(false));
    let handler = stop.clone();
    ctrlc::set_handler(move || handler.store(true, Ordering::Release))?;
    let mut host = Host::start(options)?;
    if panel {
        return panel::serve(host, stop, duration);
    }
    let interactive = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    let renew = Arc::new(AtomicBool::new(false));
    if emulator_test || interactive {
        let shutdown = stop.clone();
        let request = renew.clone();
        thread::spawn(move || {
            loop {
                let mut line = String::new();
                if matches!(std::io::stdin().read_line(&mut line),Ok(n) if n>0)
                    && line.trim() == "renew"
                {
                    request.store(true, Ordering::Release);
                } else if emulator_test {
                    shutdown.store(true, Ordering::Release);
                    break;
                } else if line.is_empty() {
                    break;
                }
            }
        });
    }
    if let Some(code) = host.pairing_code() {
        println!("sofaLink pairing code: {code} (expires in 5 minutes)");
    } else {
        println!("sofaLink: paired TV loaded");
    }
    println!("sofaLink host listening on {}", host.address());
    if interactive && !emulator_test {
        println!(
            "Ctrl+C ends the session and restores PC state. Type renew for a new code before pairing."
        );
        if host.address().ip().is_unspecified() {
            println!("Enter this PC's LAN IPv4 address on the TV. Run ipconfig to find it.");
        }
    }
    let clock = Instant::now();
    loop {
        if renew.swap(false, Ordering::AcqRel) {
            match host.renew_pairing() {
                Ok(code) => println!("sofaLink pairing code: {code} (expires in 5 minutes)"),
                Err(error) => eprintln!("{error}"),
            }
        }
        if stop.load(Ordering::Acquire)
            || duration.is_some_and(|s| clock.elapsed() >= Duration::from_secs(s))
        {
            host.shutdown();
        }
        if !host.tick()? {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}
