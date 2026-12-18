#![cfg(windows)]
use sofalink_media::SessionLease;

#[test]
fn unconfirmed_media_requires_explicit_desktop_recovery() {
    let root = std::env::temp_dir().join(format!("sofalink-recovery-{}", std::process::id()));
    let dir = root.join("local/game-space");
    std::fs::create_dir_all(&dir).unwrap();
    let record = dir.join("focus-media.json");
    std::fs::write(&record, "{}").unwrap();
    assert!(SessionLease::acquire(&root).is_err());
    let recovery = SessionLease::recover(&root).unwrap();
    assert!(SessionLease::recover(&root).is_err());
    std::fs::remove_file(record).unwrap();
    drop(recovery);
    drop(SessionLease::acquire(&root).unwrap());
}

#[test]
fn a_surviving_runner_blocks_new_sessions_after_desktop_crash() {
    use std::os::windows::fs::OpenOptionsExt;
    let root = std::env::temp_dir().join(format!("sofalink-runner-{}", std::process::id()));
    let desktop = SessionLease::acquire(&root).unwrap();
    let runner = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .open(root.join("local/focus-runner.lock"))
        .unwrap();
    drop(desktop);
    assert!(SessionLease::acquire(&root).is_err());
    drop(runner);
    drop(SessionLease::acquire(&root).unwrap());
}

#[test]
fn desktop_and_tv_exclude_each_other_until_cleanup_finishes() {
    let root = std::env::temp_dir().join(format!("sofalink-lease-{}", std::process::id()));
    let tv = SessionLease::acquire(&root).unwrap();
    assert!(SessionLease::acquire(&root).is_err());
    drop(tv);
    let desktop = SessionLease::acquire(&root).unwrap();
    assert!(SessionLease::acquire(&root).is_err());
    drop(desktop);
    // The persistent lock file is not proof of ownership after exit.
    drop(SessionLease::acquire(&root).unwrap());
}
