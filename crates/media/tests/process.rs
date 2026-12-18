use sofalink_media::MediaHost;
use std::{process::Command, time::Duration};

// The test executable doubles as a real, isolated stdin/stdout media process.
#[test]
fn child() {
    let Ok(id) = std::env::var("SOFALINK_TEST_CHILD") else {
        return;
    };
    println!();
    println!(r#"{{"type":"host_ready","session_id":"old"}}"#);
    if id == "old" {
        println!(r#"{{"type":"configuration","session_id":"mine"}}"#);
    } else {
        println!(r#"{{"type":"host_ready","session_id":"{id}"}}"#);
    }
    let mut line = String::new();
    std::io::stdin().read_line(&mut line).unwrap();
    assert_eq!(line.trim(), "stop");
}

#[test]
fn default_media_requires_direct_and_python_is_explicit() {
    // Exercise the real process environment without mutating parallel tests.
    if let Some(root) = std::env::var_os("SOFALINK_BACKEND_FIXTURE") {
        let root = std::path::PathBuf::from(root);
        let program = || sofalink_media::media_program(&root, std::path::Path::new("test-python"));
        match std::env::var("SOFALINK_MEDIA_BACKEND").as_deref() {
            Ok("Python") => assert_eq!(program().unwrap().get_program(), "test-python"),
            Ok(_) => assert!(program().is_err()),
            Err(_) => {
                assert!(program().unwrap_err().contains("sofalink-direct"));
                let direct = root.join("apps/media-host/target/release/sofalink-direct.exe");
                std::fs::create_dir_all(direct.parent().unwrap()).unwrap();
                std::fs::write(&direct, []).unwrap();
                assert_eq!(program().unwrap().get_program(), direct.as_os_str());
            }
        }
        return;
    }
    let root = std::env::temp_dir().join(format!(
        "sofalink-default-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let script = root.join("experiments/stream/host.py");
    std::fs::create_dir_all(script.parent().unwrap()).unwrap();
    std::fs::write(&script, []).unwrap();
    for backend in [None, Some("Python"), Some("invalid")] {
        let mut child = Command::new(std::env::current_exe().unwrap());
        child
            .args([
                "--exact",
                "default_media_requires_direct_and_python_is_explicit",
            ])
            .env("SOFALINK_BACKEND_FIXTURE", &root)
            .env_remove("SOFALINK_RUST_HOST")
            .env_remove("SOFALINK_MEDIA_BACKEND");
        if let Some(name) = backend {
            child.env("SOFALINK_MEDIA_BACKEND", name);
        }
        let result = child.output().unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stdout)
        );
    }
    std::fs::remove_dir_all(root).unwrap();
}

fn fixture(id: &str) -> Command {
    let mut cmd = Command::new(std::env::current_exe().unwrap());
    cmd.args(["--exact", "child", "--nocapture"])
        .env("SOFALINK_TEST_CHILD", id);
    cmd
}

#[test]
fn stale_readiness_times_out_and_startup_can_be_cancelled() {
    let timeout = MediaHost::start(
        fixture("old"),
        "mine",
        Duration::from_millis(300),
        || false,
        |_| {},
    );
    assert!(timeout.err().unwrap().contains("超时"));
    let (tx, rx) = std::sync::mpsc::channel();
    let cancelled = MediaHost::start(
        fixture("old"),
        "mine",
        Duration::from_secs(3),
        || rx.try_recv().is_ok(),
        move |_| {
            let _ = tx.send(());
        },
    );
    assert!(cancelled.err().unwrap().contains("取消"));
}

#[test]
fn readiness_and_stdout_are_scoped_to_the_requested_session_and_stop_reaps_the_child() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut host = MediaHost::start(
        fixture("mine"),
        "mine",
        Duration::from_secs(3),
        || false,
        move |event| {
            tx.send(event).unwrap();
        },
    )
    .unwrap();
    assert!(!host.exited().unwrap());
    assert!(host.stop().unwrap().success());
    let events: Vec<_> = rx.try_iter().collect();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["session_id"], "mine");
}
