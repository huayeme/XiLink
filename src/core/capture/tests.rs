use super::CaptureDirection::{Rx, Tx};
use super::*;
use crate::core::TestDir;
use xilink_i18n::tr;

impl TestDir {
    fn writer(&self, start: Instant) -> CaptureWriter<'_> {
        CaptureWriter::new(
            &self.0,
            CaptureModes {
                raw: true,
                readable: true,
            },
            CaptureLimits {
                segment_bytes: 1024 * 1024,
                segment_age: Duration::from_secs(60),
                disk_reserve: 0,
            },
            start,
        )
    }

    fn log(&self, name: &str) -> String {
        fs::read_to_string(self.0.join(name)).unwrap()
    }
}

fn space(_: &Path) -> io::Result<u64> {
    Ok(u64::MAX)
}

fn record(direction: CaptureDirection, time: DateTime<Local>, bytes: &[u8]) -> CaptureRecord {
    CaptureRecord {
        direction,
        time,
        bytes: bytes.to_vec(),
        end_of_send: direction == Tx,
    }
}

fn timestamp(time: DateTime<Local>) -> String {
    time.format("[%Y-%m-%d %H:%M:%S%.3f]").to_string()
}

#[test]
fn modbus_request_is_complete_before_the_reply() {
    let dir = TestDir::new();
    let now = Instant::now();
    let time = Local::now();
    let mut writer = dir.writer(now);
    let request = [1, 3, 0, 0, 0, 10, 0xc5, 0xcd];
    writer
        .write(&record(Tx, time, &request), now, &mut space)
        .unwrap();
    writer
        .write(&record(Rx, time, b"OK"), now, &mut space)
        .unwrap();
    writer.maintain(now + CHECK_INTERVAL, &mut space).unwrap();
    let expected = format!(
        "{} TX \\x01\\x03\\x00\\x00\\x00\\n\\xC5\\xCD\n{} RX OK\n",
        timestamp(time),
        timestamp(time)
    );
    assert_eq!(dir.log("000001.log.partial"), expected);
    writer.finish_segment(true).unwrap();
    assert_eq!(dir.log("000001.log"), expected);
    assert_eq!(fs::read(dir.0.join("000001-tx.bin")).unwrap(), request);
}

#[test]
fn two_separate_sends_never_form_one_character() {
    let dir = TestDir::new();
    let now = Instant::now();
    let time = Local::now();
    let later = time + Duration::from_secs(2);
    let mut writer = dir.writer(now);
    writer
        .write(&record(Tx, time, &[0xc2]), now, &mut space)
        .unwrap();
    writer
        .write(&record(Tx, later, &[0xa2]), now, &mut space)
        .unwrap();
    writer.finish_segment(true).unwrap();
    assert_eq!(
        dir.log("000001.log"),
        format!(
            "{} TX \\xC2\n{} TX \\xA2\n",
            timestamp(time),
            timestamp(later)
        )
    );
}

#[test]
fn capture_thread_preserves_send_boundaries_through_chunking_and_close() {
    let root = TestDir::new();
    let preferences = CapturePreferences {
        raw: true,
        readable: true,
        directory: root.0.to_str().unwrap().to_owned(),
        ..Default::default()
    };
    let plan = CapturePlan::new(&preferences, Wake::default()).unwrap();
    let report = plan.report();
    let mut session = plan.start("COM3").unwrap();
    let time = Local::now();
    let mut first = vec![b'A'; CHUNK_BYTES - 1];
    first.extend_from_slice(tr!(sample.first).as_bytes());
    first.push(0xc2);
    session.record(Tx, time, &first, true);
    session.record(Tx, time, &[0xa2], true);
    session.record(Rx, time, b"OK\xcd", false);
    session.finish();
    assert_eq!(report.result(), Some(&Ok(())));

    let dir = fs::read_dir(&root.0)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let log = fs::read_to_string(dir.join("000001.log")).unwrap();
    let t = timestamp(time);
    assert_eq!(
        log,
        format!(
            "{t} TX {}{}\n{t} TX \\xC2\n{t} TX \\xA2\n{t} RX OK\\xCD\n",
            "A".repeat(CHUNK_BYTES - 1),
            tr!(sample.first)
        )
    );
    first.push(0xa2);
    assert_eq!(fs::read(dir.join("000001-tx.bin")).unwrap(), first);
    assert_eq!(fs::read(dir.join("000001-rx.bin")).unwrap(), b"OK\xcd");
}

#[test]
fn split_utf8_stays_readable_within_a_send_or_consecutive_reads() {
    for direction in [Tx, Rx] {
        let dir = TestDir::new();
        let now = Instant::now();
        let mut writer = dir.writer(now);
        let text = tr!(sample.multibyte);
        let time = Local::now();
        for (i, byte) in text.bytes().enumerate() {
            let mut part = record(direction, time, &[byte]);
            part.end_of_send = direction == Tx && i + 1 == text.len();
            writer.write(&part, now, &mut space).unwrap();
        }
        writer.finish_segment(true).unwrap();
        let log = dir.log("000001.log");
        let decoded: String = log
            .lines()
            .map(|line| line.split_once("] ").unwrap().1.split_once(' ').unwrap().1)
            .collect();
        assert_eq!(decoded, text);
    }
}

#[test]
fn an_incomplete_read_is_flushed_before_a_send_and_after_idle() {
    let dir = TestDir::new();
    let now = Instant::now();
    let mut writer = dir.writer(now);
    let time = Local::now();
    for rec in [
        record(Rx, time, b"A\xC2"),
        record(Tx, time, b"B"),
        record(Rx, time, b"\xA2\xCD"),
    ] {
        writer.write(&rec, now, &mut space).unwrap();
    }
    writer.maintain(now + CHECK_INTERVAL, &mut space).unwrap();
    let t = timestamp(time);
    let expected = format!("{t} RX A\\xC2\n{t} TX B\n{t} RX \\xA2\\xCD\n");
    assert_eq!(dir.log("000001.log.partial"), expected);
    writer.finish_segment(true).unwrap();
    assert_eq!(dir.log("000001.log"), expected);
}

#[test]
fn configured_minutes_rotate_files_from_the_first_record_at_the_exact_deadline() {
    let dir = TestDir::new();
    let start = Instant::now();
    let mut writer = dir.writer(start);
    writer.limits = CaptureLimits::from(&CapturePreferences {
        segment_size_mib: 3,
        segment_duration_minutes: 2,
        ..Default::default()
    });
    assert_eq!(writer.limits.segment_bytes, 3 * 1024 * 1024);
    let first = start + Duration::from_secs(30);
    for (seconds, bytes) in [(0, b"A"), (119, b"B"), (120, b"C")] {
        let now = first + Duration::from_secs(seconds);
        writer
            .write(&record(Rx, Local::now(), bytes), now, &mut space)
            .unwrap();
    }
    writer.finish_segment(true).unwrap();
    assert_eq!(fs::read(dir.0.join("000001-rx.bin")).unwrap(), b"AB");
    assert_eq!(fs::read(dir.0.join("000002-rx.bin")).unwrap(), b"C");
}

#[test]
fn time_rotation_does_not_create_a_new_log_for_an_old_byte() {
    for raw in [true, false] {
        let dir = TestDir::new();
        let now = Instant::now();
        let mut writer = dir.writer(now);
        writer.modes.raw = raw;
        let time = Local::now();
        writer
            .write(&record(Rx, time, b"A\xCD"), now, &mut space)
            .unwrap();
        writer
            .maintain(now + writer.limits.segment_age, &mut space)
            .unwrap();
        writer.finish_segment(true).unwrap();
        assert_eq!(
            dir.log("000001.log"),
            format!("{} RX A\\xCD\n", timestamp(time))
        );
        assert!(!dir.0.join("000002.log").exists());
        if raw {
            assert_eq!(fs::read(dir.0.join("000001-rx.bin")).unwrap(), b"A\xCD");
        }
    }
}

#[test]
fn size_rotation_does_not_join_bytes_across_files() {
    let dir = TestDir::new();
    let now = Instant::now();
    let mut writer = dir.writer(now);
    let time = Local::now();
    let first = format!("{} RX A\\xC2\n", timestamp(time));
    let second = format!("{} RX \\xA2B\n", timestamp(time));
    writer.limits.segment_bytes = first.len() as u64;
    writer
        .write(&record(Rx, time, b"A\xC2"), now, &mut space)
        .unwrap();
    writer
        .write(&record(Rx, time, b"\xA2B"), now, &mut space)
        .unwrap();
    writer.finish_segment(true).unwrap();
    assert_eq!(dir.log("000001.log"), first);
    assert_eq!(dir.log("000002.log"), second);
    assert_eq!(fs::read(dir.0.join("000001-rx.bin")).unwrap(), b"A\xC2");
    assert_eq!(fs::read(dir.0.join("000002-rx.bin")).unwrap(), b"\xA2B");
}

#[test]
fn raw_only_capture_rotates_both_files_on_the_first_byte_over_the_limit() {
    let root = TestDir::new();
    let preferences = CapturePreferences {
        raw: true,
        directory: root.0.to_str().unwrap().into(),
        segment_size_mib: 1,
        ..Default::default()
    };
    let plan = CapturePlan::new(&preferences, Wake::default()).unwrap();
    let report = plan.report();
    let mut session = plan.start("mock").unwrap();
    let time = Local::now();
    let mut first = vec![0x55; 1024 * 1024 - 1];
    session.record(Rx, time, &first, false);
    session.record(Tx, time, b"AB", true);
    session.record(Rx, time, b"C", false);
    session.record(Rx, time, b"D", false);
    session.record(Tx, time, b"E", true);
    session.finish();
    assert_eq!(report.result(), Some(&Ok(())));

    let dir = root.only_child();
    first.push(b'C');
    assert!(fs::read(dir.join("000001-rx.bin")).unwrap() == first);
    assert_eq!(fs::read(dir.join("000001-tx.bin")).unwrap(), b"AB");
    assert_eq!(fs::read(dir.join("000002-rx.bin")).unwrap(), b"D");
    assert_eq!(fs::read(dir.join("000002-tx.bin")).unwrap(), b"E");
    assert_eq!(fs::read_dir(dir).unwrap().count(), 4);
}

#[test]
fn disabled_capture_creates_nothing_and_single_modes_only_create_requested_files() {
    for (raw, readable) in [(false, false), (true, false), (false, true)] {
        let root = TestDir::new();
        let preferences = CapturePreferences {
            raw,
            readable,
            directory: root.0.to_str().unwrap().into(),
            ..Default::default()
        };
        let plan = CapturePlan::new(&preferences, Wake::default());
        if !raw && !readable {
            assert!(plan.is_none());
            assert_eq!(fs::read_dir(&root.0).unwrap().count(), 0);
            continue;
        }
        let plan = plan.unwrap();
        let report = plan.report();
        let mut session = plan.start("COM5").unwrap();
        let time = Local::now();
        session.record(Rx, time, b"hello", false);
        session.record(Tx, time, b"world", true);
        session.finish();
        assert_eq!(report.result(), Some(&Ok(())));
        let path = root.only_child();
        assert_eq!(path.join("000001-rx.bin").is_file(), raw);
        assert_eq!(path.join("000001-tx.bin").is_file(), raw);
        assert_eq!(path.join("000001.log").is_file(), readable);
        assert_eq!(fs::read_dir(path).unwrap().count(), if raw { 2 } else { 1 });
    }
}

#[test]
fn readable_records_escape_control_bytes_and_keep_one_line_per_record() {
    let time = Local::now();
    let mut encoded = Vec::new();
    let mut bytes = concat!(tr!(sample.greeting), "\\\r\n\t\0\u{202e}")
        .as_bytes()
        .to_vec();
    bytes.push(0xff);
    encode_line(&mut encoded, time, Rx, &bytes).unwrap();
    let line = String::from_utf8(encoded).unwrap();
    assert_eq!(line.lines().count(), 1);
    assert_eq!(
        line,
        format!(
            "{} RX {}\\\\\\r\\n\\t\\x00\\xE2\\x80\\xAE\\xFF\n",
            timestamp(time),
            tr!(sample.greeting)
        )
    );
}

#[test]
fn low_space_refuses_new_data_and_leaves_existing_segment_marked_partial() {
    let root = TestDir::new();
    let (tx, records) = flume::bounded(1);
    let time = Local::now();
    tx.send(vec![
        record(Rx, time, b"safe"),
        record(Tx, time, &vec![0; CHECK_BYTES as usize]),
    ])
    .unwrap();
    drop(tx);
    let outcome = CaptureReport::new(Wake::default()).0;
    let mut free = [u64::MAX, u64::MAX, FREE_RESERVE].into_iter();
    let error = run_capture(
        &root.0,
        CaptureModes {
            raw: true,
            readable: false,
        },
        (&CapturePreferences::default()).into(),
        &records,
        &outcome,
        &mut |_| Ok(free.next().unwrap_or(FREE_RESERVE)),
    )
    .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::StorageFull);
    assert_eq!(
        root.only_child().file_name().unwrap(),
        "000001-rx.bin.partial"
    );
    assert_eq!(fs::read(root.only_child()).unwrap(), b"safe");
}

#[test]
fn stalled_capture_queue_stops_once_without_blocking_or_publishing_a_complete_file() {
    let (tx, records) = flume::bounded(1);
    let (alerts, received) = flume::unbounded();
    let report = CaptureReport::new(Wake::new(move |delay| alerts.send(delay).unwrap()));
    let outcome = report.0.clone();
    // Hold the receiver until the producer has hit capacity, independent of disk speed.
    let mut session = CaptureSession {
        sender: Some(tx),
        batch: Vec::new(),
        batch_bytes: 0,
        batch_since: None,
        completion: flume::bounded(1).1,
        worker: None,
        outcome: outcome.clone(),
    };
    for _ in 0..3 {
        session.record(Rx, Local::now(), &[42; BATCH_BYTES], false);
    }
    assert!(session.sender.is_none());
    assert!(outcome.interrupted.load(Ordering::Acquire));
    assert_eq!(received.len(), 1);
    assert_eq!(received.try_recv().unwrap(), Duration::ZERO);
    assert!(report
        .result()
        .unwrap()
        .as_ref()
        .unwrap_err()
        .contains(tr!(capture.queue_full)));
    let root = TestDir::new();
    run_capture(
        &root.0,
        CaptureModes {
            raw: true,
            readable: false,
        },
        (&CapturePreferences::default()).into(),
        &records,
        &outcome,
        &mut space,
    )
    .unwrap();
    assert_eq!(
        root.only_child().file_name().unwrap(),
        "000001-rx.bin.partial"
    );
    assert_eq!(fs::read(root.only_child()).unwrap(), vec![42; BATCH_BYTES]);
}

#[test]
fn raw_tx_reaching_the_limit_first_rotates_both_directions() {
    let dir = TestDir::new();
    let now = Instant::now();
    let mut writer = dir.writer(now);
    writer.modes.readable = false;
    writer.limits.segment_bytes = 4;
    for (direction, bytes) in [
        (Rx, &b"a"[..]),
        (Tx, b"123"),
        (Tx, b"4"),
        (Tx, b"5"),
        (Rx, b"b"),
    ] {
        writer
            .write(&record(direction, Local::now(), bytes), now, &mut space)
            .unwrap();
    }
    writer.finish_segment(true).unwrap();
    assert_eq!(fs::read(dir.0.join("000001-tx.bin")).unwrap(), b"1234");
    assert_eq!(fs::read(dir.0.join("000001-rx.bin")).unwrap(), b"a");
    assert_eq!(fs::read(dir.0.join("000002-tx.bin")).unwrap(), b"5");
    assert_eq!(fs::read(dir.0.join("000002-rx.bin")).unwrap(), b"b");
}

#[test]
fn drain_timeout_releases_the_session_even_if_disk_io_is_still_blocked() {
    let (release, gate) = flume::bounded(1);
    let (done, completion) = flume::bounded(1);
    let (alert, error) = flume::bounded(1);
    let (returned, observed) = flume::bounded(1);
    let worker = std::thread::spawn(move || {
        gate.recv().unwrap();
        let _ = done.send(());
    });
    let report = CaptureReport::new(Wake::new(move |delay| alert.send(delay).unwrap()));
    let outcome = report.0.clone();
    let session = CaptureSession {
        sender: None,
        batch: Vec::new(),
        batch_bytes: 0,
        batch_since: None,
        completion,
        worker: Some(worker),
        outcome: outcome.clone(),
    };
    let closer = std::thread::spawn(move || {
        session.finish_with_timeout(Duration::ZERO);
        returned.send(()).unwrap();
    });
    error.recv_timeout(Duration::from_secs(2)).unwrap();
    let message = report.result().unwrap().as_ref().unwrap_err();
    let result = observed.recv_timeout(Duration::from_secs(1));
    release.send(()).unwrap();
    closer.join().unwrap();
    assert!(
        message.contains(tr!(capture.drain_timeout)) && outcome.interrupted.load(Ordering::Acquire)
    );
    assert!(
        result.is_ok(),
        "joining a blocked disk worker defeated the drain deadline"
    );
}

#[test]
fn the_first_final_result_is_immutable_and_only_wakes_once() {
    for success in [true, false] {
        let (tx, rx) = flume::unbounded();
        let report = CaptureReport::new(Wake::new(move |delay| tx.send(delay).unwrap()));
        let expected = if success {
            Ok(())
        } else {
            Err("disk".to_owned())
        };
        report.0.publish(expected.clone());
        report.0.error("late");
        report.0.publish(Ok(()));
        assert_eq!(report.result(), Some(&expected));
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), [Duration::ZERO]);
    }
}
