use super::*;
use crate::core::TestDir;
use std::time::{Duration, SystemTime};

#[test]
fn cleanup_only_deletes_expired_application_logs() {
    assert_eq!(LOG_PREFIX, "xilink_");
    let dir = TestDir::new();
    let expired = SystemTime::now() - Duration::from_secs(8 * 86400);
    let recent = dir
        .0
        .join(format!("{LOG_PREFIX}20250403_121212_123_42.log"));
    fs::write(&recent, b"recent").unwrap();
    let old_log = format!("{LOG_PREFIX}20250403_121212_123_10.log");
    let keep = [
        "other.log",
        "XiLink_20250403_121212_123_48.log",
        "000001.log",
        "20261220_143052_137.log",
        "20261220_143052_137_1.log",
        "xilink_20250431_121212_123_10.log",
        "xilink_20250403_121212_123_backup.log",
        "xilink_20250403_121212_123_10.log.partial",
    ];
    for name in keep.into_iter().chain([old_log.as_str()]) {
        fs::File::create(dir.0.join(name))
            .unwrap()
            .set_modified(expired)
            .unwrap();
    }
    cleanup_old_logs(&dir.0, 7);
    assert!(!dir.0.join(old_log).exists());
    assert!(recent.exists());
    assert!(keep.iter().all(|name| dir.0.join(name).exists()));
}
