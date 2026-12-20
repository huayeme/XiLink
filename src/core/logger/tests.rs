use super::*;
use crate::core::TestDir;
use std::fs;
use std::time::{Duration, SystemTime};

#[test]
fn file_safety_runtime_logging_keeps_expired_application_logs() {
    let dir = TestDir::new();
    let root = dir.0.clone();
    let expired = SystemTime::now() - Duration::from_secs(8 * 86400);
    let keep = [
        "xilink_20250403_121212_123_10.log",
        "other.log",
        "000001.log",
        "20261220_143052_137.log",
        "20261220_143052_137_1.log",
        "xilink_20250403_121212_123_10.log.partial",
    ];
    for name in keep {
        let path = root.join(name);
        fs::write(&path, b"keep").unwrap();
        File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(expired)
            .unwrap();
    }
    let (mut log, subscriber) = RuntimeLog::new(move || Ok(root.clone()));
    tracing::subscriber::with_default(subscriber, || {
        log.set_enabled(true).unwrap();
        log.set_enabled(true).unwrap();
        log.set_enabled(false).unwrap();
    });
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), keep.len() + 1);
    for name in keep {
        assert_eq!(fs::read(dir.0.join(name)).unwrap(), b"keep");
    }
}

#[test]
fn file_safety_runtime_logging_writes_only_between_enable_and_disable() {
    let dir = TestDir::new();
    let root = dir.0.join("logs");
    let (mut log, subscriber) = RuntimeLog::new(move || {
        fs::create_dir_all(&root)?;
        Ok(root.clone())
    });
    tracing::subscriber::with_default(subscriber, || {
        log.set_enabled(false).unwrap();
        tracing::info!("before-enable");
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 0);
        log.set_enabled(true).unwrap();
        tracing::info!("while-enabled");
        log.set_enabled(false).unwrap();
        tracing::info!("after-disable");
        log.set_enabled(false).unwrap();
    });
    let saved = dir.capture_log();
    assert!(saved.contains("while-enabled"));
    assert!(!saved.contains("before-enable"));
    assert!(!saved.contains("after-disable"));
}

#[test]
fn failed_runtime_logging_can_be_enabled_after_recovery() {
    let dir = TestDir::new();
    let root = dir.0.clone();
    let fail = std::cell::Cell::new(true);
    let (mut log, subscriber) = RuntimeLog::new(move || {
        if fail.replace(false) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(root.clone())
    });
    tracing::subscriber::with_default(subscriber, || {
        assert_eq!(
            log.set_enabled(true).unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 0);
        log.set_enabled(true).unwrap();
        tracing::info!("recovered");
        log.set_enabled(false).unwrap();
    });
    assert!(fs::read_to_string(dir.only_child())
        .unwrap()
        .contains("recovered"));
}
