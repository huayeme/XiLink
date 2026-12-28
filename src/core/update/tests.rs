use super::*;
use crate::core::TestDir;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Cursor, Write},
    sync::atomic::AtomicUsize,
};
use zip::{write::SimpleFileOptions, ZipWriter};

impl Updates {
    pub(crate) fn sample(ready: bool, notes: Vec<String>) -> Self {
        Self {
            release: Some(Release {
                tag: "v0.0.2".into(),
                notes,
                ..release_for(b"sample")
            }),
            ready,
            ..Self::default()
        }
    }
}

fn metadata(tag: &str, archive: &[u8]) -> serde_json::Value {
    json!({
        "tag_name":tag,"draft":false,"prerelease":false,"body":"- first\r\n\n* second",
        "assets":[{"name":format!("XiLink-V{}-Windows-x86_64.zip",&tag[1..]),
         "size":archive.len(),"state":"uploaded","digest":format!("sha256:{:x}",Sha256::digest(archive))}]
    })
}

fn release_for(archive: &[u8]) -> Release {
    github::parse(
        &serde_json::to_vec(&metadata("V999.10.0", archive)).unwrap(),
        VERSION,
    )
    .unwrap()
    .unwrap()
}

fn archive(name: &str, exe: &[u8]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file(
        name,
        SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated),
    )
    .unwrap();
    zip.write_all(exe).unwrap();
    zip.start_file("xilink.json", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"not configuration").unwrap();
    zip.finish().unwrap().into_inner()
}

fn image() -> Vec<u8> {
    let mut bytes = vec![0; 8129];
    bytes[..2].copy_from_slice(b"MZ");
    bytes[60] = 128;
    bytes[128..134].copy_from_slice(b"PE\0\0\x64\x86");
    bytes
}

#[test]
fn only_newer_stable_matching_assets_with_digests() {
    let parse = |v: serde_json::Value| github::parse(&serde_json::to_vec(&v).unwrap(), "1.9.2");
    let candidate = metadata("v1.10.0", b"archive");
    let release = parse(candidate.clone()).unwrap().unwrap();
    assert_eq!(release.version(), "1.10.0");
    assert_eq!(release.notes(), ["first", "second"]);
    for tag in ["v1.9.2", "V1.8.99"] {
        assert!(parse(metadata(tag, b"a")).unwrap().is_none());
    }
    for tag in ["v1.20.0-rc.1", "v1.10.0+local", "../v2", "v1.2", "v01.2.3"] {
        assert!(parse(metadata(tag, b"a")).is_err());
    }
    for (ptr, bad) in [
        ("/draft", json!(true)),
        ("/prerelease", json!(true)),
        ("/assets/0/size", json!(MAX_PACKAGE + 1)),
        ("/assets/0/name", json!("XiLink-V1.10.0-Windows-arm64.zip")),
        ("/assets/0/digest", json!(null)),
        ("/assets/0/digest", json!("sha256:abc")),
        ("/assets/0/state", json!("open")),
    ] {
        let mut v = candidate.clone();
        *v.pointer_mut(ptr).unwrap() = bad;
        assert!(parse(v).is_err(), "{ptr}");
    }
}

#[test]
fn verified_package_survives_restart_and_extracts_only_the_executable() {
    let root = TestDir::new();
    let cache = Cache::new(&root.0);
    let exe = image();
    let bytes = archive("XiLink.exe", &exe);
    let r = release_for(&bytes);
    let mut progress = Vec::new();
    cache
        .download(&r, &bytes[..], |p| {
            progress.push(p);
            true
        })
        .unwrap();
    assert_eq!(progress.last(), Some(&99));
    let saved = root.snapshot();
    let (restored, ready) = Cache::new(&root.0).load().unwrap();
    assert!(ready);
    assert_eq!(restored.sha, r.sha);
    let Output::Prepared(stage) = cache.prepare(&restored).unwrap() else {
        panic!()
    };
    assert_eq!(fs::read(stage.path()).unwrap(), exe);
    assert!(!root.0.join("xilink.json").exists());
    drop(stage);
    assert_eq!(root.snapshot(), saved);
    let mut corrupt = bytes.clone();
    corrupt[10] ^= 1;
    assert!(cache.download(&r, &corrupt[..], |_| true).is_err());
    assert!(cache.valid(&r));
    fs::write(root.0.join(".xilink-update/package.zip"), corrupt).unwrap();
    assert!(matches!(cache.prepare(&r).unwrap(), Output::InvalidPackage));
    assert!(!cache.load().unwrap().1);
    fs::write(
        root.0.join(".xilink-update/release.dat"),
        serde_json::to_vec(&r).unwrap(),
    )
    .unwrap();
    #[cfg(windows)]
    assert!(cache.load().is_none());
}

#[test]
fn rejects_missing_corrupt_truncated_or_wrong_architecture_payloads() {
    let root = TestDir::new();
    let cache = Cache::new(&root.0);
    for bytes in [
        archive("../XiLink.exe", &image()),
        archive("XiLink.exe", &[0; 400]),
        vec![0; 500],
    ] {
        let release = release_for(&bytes);
        cache.remember(&release).unwrap();
        assert!(cache.download(&release, &bytes[..], |_| true).is_err());
    }
    let bytes = archive("XiLink.exe", &image());
    let r = release_for(&bytes);
    cache.remember(&r).unwrap();
    assert!(cache.download(&r, &bytes[..50], |_| true).is_err());
    assert!(cache.download(&r, &bytes[..], |_| false).is_err());
    assert!(!root.0.join(".xilink-update/package.zip").exists());
    assert!(!root.0.join("XiLink.exe").exists());
}

#[test]
fn file_safety_unrecognized_cache_is_not_adopted_or_replaced() {
    for filename in ["package.zip", "previous.exe", "release.dat"] {
        let root = TestDir::new();
        let dir = root.0.join(".xilink-update");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join(filename), b"existing file").unwrap();
        let before = root.snapshot();
        let cache = Cache::new(&root.0);
        let bytes = archive("XiLink.exe", &image());
        let r = release_for(&bytes);
        assert!(cache.download(&r, &bytes[..], |_| true).is_err());
        assert!(cache.withdraw(&r).is_err());
        assert_eq!(root.snapshot(), before);
    }
}

#[test]
fn failed_launch_restores_old_program_and_keeps_download() {
    let root = TestDir::new();
    let cache = Cache::new(&root.0);
    let target = root.0.join("XiLink.exe");
    fs::write(&target, b"original").unwrap();
    let bytes = archive("XiLink.exe", &image());
    let r = release_for(&bytes);
    cache.download(&r, &bytes[..], |_| true).unwrap();
    let Output::Prepared(staged) = cache.prepare(&r).unwrap() else {
        panic!()
    };
    let result = cache.install(&target, staged, |path| {
        assert_eq!(fs::read(path).unwrap(), image());
        Err(std::io::ErrorKind::PermissionDenied.into())
    });
    assert!(result.is_err());
    assert_eq!(fs::read(&target).unwrap(), b"original");
    assert!(cache.valid(&r));
    let Output::Prepared(staged) = cache.prepare(&r).unwrap() else {
        panic!()
    };
    cache.install(&target, staged, |_| Ok(())).unwrap();
    assert_eq!(fs::read(&target).unwrap(), image());
    assert_eq!(
        fs::read(root.0.join(".xilink-update/previous.exe")).unwrap(),
        b"original"
    );
    let applied = Release {
        tag: format!("v{VERSION}"),
        ..r
    };
    cache.remember(&applied).unwrap();
    assert!(cache.load().is_none());
    assert!(!root.0.join(".xilink-update/previous.exe").exists());
    assert!(!root.0.join(".xilink-update/package.zip").exists());
}

#[cfg(windows)]
#[test]
fn probes_exclude_other_instances_and_never_drop_their_own_claim() {
    let root = TestDir::new();
    let path = root.0.join("app.exe");
    fs::write(&path, b"original").unwrap();
    let a = Instance::claim(&path, 37).unwrap();
    let b = Instance::claim(&path, 505).unwrap();
    assert_eq!(a.exclusive().unwrap_err(), tr!(update.multiple));
    assert!(b.exclusive().is_err());
    drop(b);
    let guard = a.exclusive().unwrap();
    assert!(Instance::claim(&path, 505).is_err());
    drop(guard);
    let _b = Instance::claim(&path, 505).unwrap();
    assert!(a.exclusive().is_err());
    assert_eq!(fs::read(&path).unwrap(), b"original");
}

struct Fake {
    checks: AtomicUsize,
    downloads: AtomicUsize,
    offline: bool,
    bytes: Vec<u8>,
}
impl Source for Fake {
    fn latest(&self) -> Result<Option<Release>> {
        self.checks.fetch_add(1, Ordering::SeqCst);
        if self.offline {
            Err("offline".into())
        } else {
            Ok(Some(release_for(&self.bytes)))
        }
    }
    fn open(&self, _: &Release) -> Result<Box<dyn Read>> {
        self.downloads.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(Cursor::new(self.bytes.clone())))
    }
}

fn fixture(dir: &TestDir, offline: bool) -> (Updates, Arc<Fake>) {
    let source = Arc::new(Fake {
        checks: AtomicUsize::new(0),
        downloads: AtomicUsize::new(0),
        offline,
        bytes: archive("XiLink.exe", &image()),
    });
    let updates = Updates {
        source: Some(source.clone()),
        cache: Some(Cache::new(&dir.0)),
        startup: true,
        ..Updates::default()
    };
    (updates, source)
}

fn drain(u: &mut Updates) {
    let timeout = Instant::now() + Duration::from_secs(5);
    loop {
        assert!(!u.poll(&Wake::default(), RestartGuard::default()));
        if u.job.is_none() {
            break;
        }
        assert!(Instant::now() < timeout);
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn startup_retries_exactly_three_times_and_manual_check_is_single_shot() {
    let root = TestDir::new();
    let (mut u, source) = fixture(&root, true);
    for attempt in 1..=3 {
        let start = Instant::now();
        drain(&mut u);
        assert_eq!(u.phase(), Phase::Retry(attempt));
        assert!(u.retry.unwrap().0 >= start + Duration::from_secs(3));
        drain(&mut u);
        assert_eq!(source.checks.load(Ordering::SeqCst), attempt as usize);
        u.retry.as_mut().unwrap().0 = Instant::now();
    }
    drain(&mut u);
    assert_eq!(source.checks.load(Ordering::SeqCst), 4);
    assert_eq!(u.phase(), Phase::Idle);
    assert!(u.problem().is_some());
    u.request(Action::Check, &Wake::default());
    drain(&mut u);
    assert_eq!(source.checks.load(Ordering::SeqCst), 5);
    assert!(u.retry.is_none());
    assert!(root.snapshot().is_empty());
}

#[test]
fn successful_no_update_replaces_a_downloaded_offer_even_after_restart() {
    struct Current;
    impl Source for Current {
        fn latest(&self) -> Result<Option<Release>> {
            github::parse(
                &serde_json::to_vec(&metadata(&format!("v{VERSION}"), b"")).unwrap(),
                VERSION,
            )
        }
        fn open(&self, _: &Release) -> Result<Box<dyn Read>> {
            panic!("no update to download")
        }
    }
    let root = TestDir::new();
    let wake = Wake::default();
    let (mut u, _) = fixture(&root, false);
    drain(&mut u);
    u.request(Action::Download, &wake);
    drain(&mut u);
    assert!(u.downloaded());
    let old = u.release().unwrap().clone();
    drop(u);

    let (mut u, _) = fixture(&root, true);
    drain(&mut u);
    assert!(u.downloaded(), "offline checks preserve a verified package");
    u.source = Some(Arc::new(Current));
    u.request(Action::Check, &wake);
    drain(&mut u);
    assert!(u.release().is_none());
    assert!(!u.downloaded());
    assert!(u.problem().is_none() && u.blocker().is_none());
    u.request(Action::Restart, &wake);
    assert_eq!(u.phase(), Phase::Idle);
    drop(u);

    let (mut offline, _) = fixture(&root, true);
    drain(&mut offline);
    assert!(offline.release().is_none() && !offline.downloaded());
    let cache = Cache::new(&root.0);
    assert!(matches!(
        cache.prepare(&old).unwrap(),
        Output::InvalidPackage
    ));
    let bytes = archive("XiLink.exe", &image());
    assert!(cache.download(&old, &bytes[..], |_| true).is_err());
    assert!(cache.load().is_none());
    // Re-offering the same version is allowed after a fresh positive check.
    let (mut again, _) = fixture(&root, false);
    drain(&mut again);
    assert_eq!(again.release(), Some(&old));
    assert!(again.downloaded());
    let mut different = old.clone();
    different.tag = "V999.11.0".into();
    cache.remember(&different).unwrap();
    cache.withdraw(&old).unwrap();
    assert_eq!(cache.load().unwrap().0, different);
}

#[test]
fn automatic_check_never_downloads_and_concurrent_clicks_are_coalesced() {
    let root = TestDir::new();
    let (mut u, source) = fixture(&root, false);
    drain(&mut u);
    assert!(u.release().is_some());
    assert_eq!(source.downloads.load(Ordering::SeqCst), 0);
    let wake = Wake::default();
    u.request(Action::Restart, &wake);
    assert!(u.job.is_none());
    for _ in 0..8 {
        u.request(Action::Download, &wake);
        u.request(Action::Check, &wake);
    }
    drain(&mut u);
    assert!(u.downloaded());
    assert!(u.release().is_some());
    assert_eq!(source.checks.load(Ordering::SeqCst), 1);
    assert_eq!(source.downloads.load(Ordering::SeqCst), 1);
    drop(u);
    let (mut offline, _) = fixture(&root, true);
    drain(&mut offline);
    assert!(offline.release().is_some() && offline.downloaded());
    for (serial_busy, unsaved, reason) in [
        (true, false, tr!(update.serial)),
        (false, true, tr!(update.saving)),
    ] {
        offline.poll(
            &wake,
            RestartGuard {
                serial_busy,
                unsaved,
            },
        );
        assert_eq!(offline.blocker(), Some(reason));
        offline.request(Action::Restart, &wake);
        assert!(offline.job.is_none());
    }
}

#[test]
fn shutdown_drops_late_results_and_never_installs_a_prepared_file() {
    let root = TestDir::new();
    let (mut u, source) = fixture(&root, false);
    drain(&mut u);
    u.request(Action::Download, &Wake::default());
    drain(&mut u);
    let before = root.snapshot();
    u.blocked = None;
    u.request(Action::Restart, &Wake::default());
    let deadline = Instant::now() + Duration::from_secs(5);
    while u.job.as_ref().unwrap().result.is_empty() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(1));
    }
    u.shutdown();
    assert!(!u.poll(&Wake::default(), RestartGuard::default()));
    assert_eq!(before, root.snapshot());
    assert!(u.ready);
    assert_eq!(source.downloads.load(Ordering::SeqCst), 1);
}

#[cfg(windows)]
#[test]
fn rechecks_connection_and_instance_after_preparation() {
    let root = TestDir::new();
    let path = root.0.join("XiLink.exe");
    fs::write(&path, b"original").unwrap();
    let (mut u, _) = fixture(&root, false);
    u.instance = Some(Instance::claim(&path, 35).unwrap());
    let wake = Wake::default();
    drain(&mut u);
    u.request(Action::Download, &wake);
    drain(&mut u);
    let before = root.snapshot();
    for serial_busy in [true, false] {
        u.request(Action::Restart, &wake);
        assert_eq!(u.phase(), Phase::Preparing);
        let _second = (!serial_busy).then(|| Instance::claim(&path, 64).unwrap());
        let deadline = Instant::now() + Duration::from_secs(5);
        while u.job.is_some() {
            assert!(!u.poll(
                &wake,
                RestartGuard {
                    serial_busy,
                    unsaved: false
                }
            ));
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(1));
        }
        let reason = if serial_busy {
            tr!(update.serial)
        } else {
            tr!(update.multiple)
        };
        assert_eq!(u.problem(), Some(reason));
        assert_eq!(root.snapshot(), before);
        assert!(u.ready);
        drop(_second);
        u.next_probe = None;
        u.poll(&wake, RestartGuard::default());
    }
}
