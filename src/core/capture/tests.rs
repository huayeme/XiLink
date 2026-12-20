use super::CaptureDirection::{Rx, Tx};
use super::*;
use crate::core::TestDir;
use xilink_i18n::tr;

impl TestDir {
    fn writer(&self, start: Instant) -> CaptureWriter<'_> {
        CaptureWriter::new(
            &self.0,
            CaptureLimits {
                segment_bytes: 1024 * 1024,
                segment_age: Duration::from_secs(60),
            },
            start,
        )
    }

    fn log(&self, name: &str) -> String {
        fs::read_to_string(self.0.join(name)).unwrap()
    }
}

fn record(direction: CaptureDirection, time: DateTime<Local>, bytes: &[u8]) -> CaptureRecord {
    CaptureRecord {
        direction,
        time,
        bytes: bytes.to_vec(),
        transfer: (direction == Tx).then_some((0, true)),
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
    writer.write(&record(Tx, time, &request), now).unwrap();
    writer.write(&record(Rx, time, b"OK"), now).unwrap();
    writer.maintain(now + FLUSH_DELAY).unwrap();
    let expected = format!(
        "{} TX \\x01\\x03\\x00\\x00\\x00\\n\\xC5\\xCD\n{} RX OK\n",
        timestamp(time),
        timestamp(time)
    );
    assert_eq!(dir.log(&format!("{}.partial", log_name(time))), expected);
    writer.finish_segment(true).unwrap();
    assert_eq!(dir.log(&log_name(time)), expected);
}

#[test]
fn partial_send_cannot_complete_a_character_with_the_next_send() {
    let dir = TestDir::new();
    let now = Instant::now();
    let time = Local::now();
    let mut writer = dir.writer(now);
    let mut first = record(Tx, time, &[0xc2]);
    first.transfer = Some((1, false));
    let mut next = record(Tx, time, &[0xa2]);
    next.transfer = Some((2, true));
    writer.write(&first, now).unwrap();
    writer.write(&next, now).unwrap();
    writer.finish_segment(true).unwrap();
    let stamp = timestamp(time);
    assert_eq!(
        dir.log(&log_name(time)),
        format!("{stamp} TX \\xC2\n{stamp} TX \\xA2\n")
    );
}

#[test]
fn two_separate_sends_never_form_one_character() {
    let dir = TestDir::new();
    let now = Instant::now();
    let time = Local::now();
    let later = time + Duration::from_secs(2);
    let mut writer = dir.writer(now);
    writer.write(&record(Tx, time, &[0xc2]), now).unwrap();
    writer.write(&record(Tx, later, &[0xa2]), now).unwrap();
    writer.finish_segment(true).unwrap();
    assert_eq!(
        dir.log(&log_name(time)),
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
    session.record(Tx, time, &first, Some((1, true)));
    session.record(Tx, time, &[0xa2], Some((2, true)));
    session.record(Rx, time, b"OK\xcd", None);
    session.finish();
    assert_eq!(report.result(), Some(&Ok(())));

    let log = root.capture_log();
    let t = timestamp(time);
    assert_eq!(
        log,
        format!(
            "{t} TX {}{}\n{t} TX \\xC2\n{t} TX \\xA2\n{t} RX OK\\xCD\n",
            "A".repeat(CHUNK_BYTES - 1),
            tr!(sample.first)
        )
    );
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
            part.transfer = (direction == Tx).then_some((1, i + 1 == text.len()));
            writer.write(&part, now).unwrap();
        }
        writer.finish_segment(true).unwrap();
        let log = dir.log(&log_name(time));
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
        writer.write(&rec, now).unwrap();
    }
    writer.maintain(now + FLUSH_DELAY).unwrap();
    let t = timestamp(time);
    let expected = format!("{t} RX A\\xC2\n{t} TX B\n{t} RX \\xA2\\xCD\n");
    assert_eq!(dir.log(&format!("{}.partial", log_name(time))), expected);
    writer.finish_segment(true).unwrap();
    assert_eq!(dir.log(&log_name(time)), expected);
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
    let start_time = Local::now();
    for (seconds, bytes) in [(0, b"A"), (119, b"B"), (120, b"C")] {
        let elapsed = Duration::from_secs(seconds);
        writer
            .write(&record(Rx, start_time + elapsed, bytes), first + elapsed)
            .unwrap();
    }
    writer.finish_segment(true).unwrap();
    let second_time = start_time + Duration::from_secs(120);
    assert_eq!(
        dir.log(&log_name(start_time)),
        format!(
            "{} RX A\n{} RX B\n",
            timestamp(start_time),
            timestamp(start_time + Duration::from_secs(119))
        )
    );
    assert_eq!(
        dir.log(&log_name(second_time)),
        format!("{} RX C\n", timestamp(second_time))
    );
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 2);
}

#[test]
fn time_rotation_does_not_create_a_new_log_for_an_old_byte() {
    let dir = TestDir::new();
    let now = Instant::now();
    let mut writer = dir.writer(now);
    let time = Local::now();
    writer.write(&record(Rx, time, b"A\xCD"), now).unwrap();
    writer.maintain(now + writer.limits.segment_age).unwrap();
    writer.finish_segment(true).unwrap();
    assert_eq!(dir.only_child(), dir.0.join(log_name(time)));
    assert_eq!(
        dir.log(&log_name(time)),
        format!("{} RX A\\xCD\n", timestamp(time))
    );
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
    writer.write(&record(Rx, time, b"A\xC2"), now).unwrap();
    writer.write(&record(Rx, time, b"\xA2B"), now).unwrap();
    writer.finish_segment(true).unwrap();
    assert_eq!(dir.log(&log_name(time)), first);
    assert_eq!(
        dir.log(&time.format("%Y%m%d_%H%M%S_%3f_1.log").to_string()),
        second
    );
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 2);
}

#[test]
fn disabled_capture_creates_nothing() {
    let root = TestDir::new();
    let preferences = CapturePreferences {
        directory: root.0.to_str().unwrap().into(),
        ..Default::default()
    };
    assert!(CapturePlan::new(&preferences, Wake::default()).is_none());
    assert_eq!(fs::read_dir(&root.0).unwrap().count(), 0);
}

#[test]
fn capture_rotates_at_the_encoded_byte_limit_including_both_directions() {
    let dir = TestDir::new();
    let now = Instant::now();
    let mut writer = dir.writer(now);
    let time = Local::now();
    let stamp = timestamp(time);
    let first = format!("{stamp} RX a\n{stamp} TX \\xFF\n");
    writer.limits.segment_bytes = first.len() as u64;
    writer.write(&record(Rx, time, b"a"), now).unwrap();
    writer.write(&record(Tx, time, &[0xff]), now).unwrap();
    let next = time + Duration::from_millis(1);
    writer.write(&record(Tx, next, b"b"), now).unwrap();
    writer.finish_segment(true).unwrap();
    assert_eq!(dir.log(&log_name(time)), first);
    assert_eq!(
        dir.log(&log_name(next)),
        format!("{} TX b\n", timestamp(next))
    );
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
fn file_safety_actual_write_failure_leaves_the_partial_log_intact() {
    let root = TestDir::new();
    let now = Instant::now();
    let time = Local::now();
    let mut writer = root.writer(now);
    writer.write(&record(Rx, time, b"safe"), now).unwrap();
    let file = writer.file.as_mut().unwrap();
    file.output.flush().unwrap();
    file.output = BufWriter::new(File::open(&file.temporary).unwrap());
    writer.write(&record(Tx, time, b"more"), now).unwrap();
    assert!(writer.finish_segment(true).is_err());
    drop(writer);
    assert_eq!(
        root.only_child(),
        root.0.join(format!("{}.partial", log_name(time)))
    );
    assert_eq!(
        fs::read_to_string(root.only_child()).unwrap(),
        format!("{} RX safe\n", timestamp(time))
    );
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
        session.record(Rx, Local::now(), &[42; BATCH_BYTES], None);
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
        (&CapturePreferences::default()).into(),
        &records,
        &outcome,
    )
    .unwrap();
    let partial = root.only_child();
    assert!(partial.to_string_lossy().ends_with(".log.partial"));
    let data = fs::read_to_string(partial).unwrap();
    assert!(data.ends_with(&format!(" RX {}\n", "*".repeat(BATCH_BYTES))));
    assert_eq!(data.lines().count(), 1);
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

fn log_name(time: DateTime<Local>) -> String {
    time.format("%Y%m%d_%H%M%S_%3f.log").to_string()
}

#[test]
fn log_only_records_both_directions_in_one_timestamped_file() {
    let dir = TestDir::new();
    let now = Instant::now();
    let time = Local::now();
    let mut writer = dir.writer(now);
    writer.write(&record(Tx, time, b"AT\r\n"), now).unwrap();
    let later = time + Duration::from_millis(42);
    writer.write(&record(Rx, later, b"OK"), now).unwrap();
    writer.finish_segment(true).unwrap();
    let name = log_name(time);
    assert_eq!(dir.only_child(), dir.0.join(&name));
    assert_eq!(
        dir.log(&name),
        format!(
            "{} TX AT\\r\\n\n{} RX OK\n",
            timestamp(time),
            timestamp(later)
        )
    );
}

#[test]
fn file_safety_log_only_finishing_never_overwrites_a_file_added_during_capture() {
    let dir = TestDir::new();
    let now = Instant::now();
    let time = Local::now();
    let mut writer = dir.writer(now);
    writer.write(&record(Rx, time, b"first"), now).unwrap();
    let partial = dir.only_child();
    assert_eq!(partial, dir.0.join(format!("{}.partial", log_name(time))));
    let occupied = partial.with_extension("");
    fs::write(&occupied, b"keep").unwrap();
    writer.finish_segment(true).unwrap();
    assert_eq!(fs::read(&occupied).unwrap(), b"keep");
    assert!(!partial.exists());
    let next = time.format("%Y%m%d_%H%M%S_%3f_1.log").to_string();
    assert_eq!(dir.log(&next), format!("{} RX first\n", timestamp(time)));
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 2);
}

#[test]
fn file_safety_existing_partial_is_never_reused_or_removed() {
    let dir = TestDir::new();
    let now = Instant::now();
    let time = Local::now();
    let existing = dir.0.join(format!("{}.partial", log_name(time)));
    fs::write(&existing, b"previous").unwrap();
    let mut writer = dir.writer(now);
    writer.write(&record(Rx, time, b"next"), now).unwrap();
    writer.finish_segment(true).unwrap();
    assert_eq!(fs::read(existing).unwrap(), b"previous");
    assert_eq!(
        dir.log(&time.format("%Y%m%d_%H%M%S_%3f_1.log").to_string()),
        format!("{} RX next\n", timestamp(time))
    );
}

#[test]
fn file_safety_segments_in_the_same_millisecond_preserve_every_existing_file() {
    let dir = TestDir::new();
    let now = Instant::now();
    let time = Local::now();
    let stem = time.format("%Y%m%d_%H%M%S_%3f").to_string();
    fs::write(dir.0.join(format!("{stem}.log")), b"finished").unwrap();
    fs::write(dir.0.join(format!("{stem}_1.log.partial")), b"incomplete").unwrap();
    fs::write(dir.0.join("notes.txt"), b"unrelated").unwrap();
    let before = dir.snapshot();
    let mut writer = dir.writer(now);
    writer.limits.segment_bytes = format!("{} RX A\n", timestamp(time)).len() as u64;
    for byte in b"ABC" {
        writer.write(&record(Rx, time, &[*byte]), now).unwrap();
    }
    writer.finish_segment(true).unwrap();
    let mut after = dir.snapshot();
    for (suffix, text) in [(2, "A"), (3, "B"), (4, "C")] {
        let name = format!("{stem}_{suffix}.log");
        assert_eq!(dir.log(&name), format!("{} RX {text}\n", timestamp(time)));
        after.remove(Path::new(&name));
    }
    assert_eq!(after, before);
}

#[test]
fn event_only_flushing_an_idle_log_waits_for_rotation() {
    let dir = TestDir::new();
    let now = Instant::now();
    let mut writer = dir.writer(now);
    writer.write(&record(Rx, Local::now(), b"X"), now).unwrap();
    assert_eq!(writer.deadline(), Some(now + FLUSH_DELAY));
    writer.maintain(now + FLUSH_DELAY).unwrap();
    assert_eq!(writer.deadline(), Some(now + writer.limits.segment_age));
    writer.finish_segment(true).unwrap();
}

#[test]
fn file_safety_small_capture_needs_no_fixed_free_space_reserve() {
    let root = TestDir::new();
    let (tx, records) = flume::bounded(1);
    tx.send(vec![record(Rx, Local::now(), b"test")]).unwrap();
    drop(tx);
    let outcome = CaptureReport::new(Wake::default()).0;
    run_capture(
        &root.0,
        (&CapturePreferences::default()).into(),
        &records,
        &outcome,
    )
    .unwrap();
    assert!(fs::read_to_string(root.only_child())
        .unwrap()
        .ends_with(" RX test\n"));
}
