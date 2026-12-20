use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

pub(crate) struct TestDir(pub(crate) PathBuf);

#[derive(Default)]
pub(crate) struct RecordedBytes {
    pub(crate) rx: Vec<u8>,
    pub(crate) tx: Vec<u8>,
}

impl TestDir {
    pub(crate) fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("xilink-test-{}-{id}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("Could not create test directory {path:?}: {e}"),
            }
        }
    }

    pub(crate) fn only_child(&self) -> PathBuf {
        let mut entries = fs::read_dir(&self.0).unwrap();
        let path = entries.next().unwrap().unwrap().path();
        assert!(entries.next().is_none());
        path
    }

    pub(crate) fn capture_log(&self) -> String {
        let mut files = fs::read_dir(self.only_child()).unwrap();
        let log = files.next().unwrap().unwrap().path();
        assert!(files.next().is_none(), "expected one log per segment");
        assert_eq!(log.extension().unwrap(), "log");
        fs::read_to_string(log).unwrap()
    }

    pub(crate) fn recorded_bytes(&self) -> RecordedBytes {
        let mut recorded = RecordedBytes::default();
        for line in self.capture_log().lines() {
            let (tag, payload) = line.split_once("] ").unwrap().1.split_once(' ').unwrap();
            let output = match tag {
                "RX" => &mut recorded.rx,
                "TX" => &mut recorded.tx,
                _ => panic!("unexpected direction {tag}"),
            };
            let mut bytes = payload.bytes();
            while let Some(byte) = bytes.next() {
                output.push(if byte == b'\\' {
                    match bytes.next().unwrap() {
                        b'\\' => b'\\',
                        b'n' => b'\n',
                        b'r' => b'\r',
                        b't' => b'\t',
                        b'x' => {
                            let digits = [bytes.next().unwrap(), bytes.next().unwrap()];
                            u8::from_str_radix(std::str::from_utf8(&digits).unwrap(), 16).unwrap()
                        }
                        escape => panic!("invalid escape {escape}"),
                    }
                } else {
                    byte
                });
            }
        }
        recorded
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
