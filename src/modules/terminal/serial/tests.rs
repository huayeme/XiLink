use super::*;
use crate::core::config::{DisplayMode, SerialPreferences};
use crate::core::events::Notices;
use crate::core::TestDir;
use crate::modules::terminal::{Draft, Terminal};
use eframe::egui;
use std::cell::Cell;
use std::fs;
use std::io::{Cursor, ErrorKind};
use xilink_i18n::tr;

#[derive(Default)]
struct Port {
    rx: Cursor<Vec<u8>>,
    tx: Vec<u8>,
    reads: VecDeque<ErrorKind>,
    writes: VecDeque<io::Result<usize>>,
    queued: Cell<VecDeque<u32>>,
    stop: Arc<AtomicBool>,
    stop_after: Option<usize>,
    polls: Cell<usize>,
}

// Button-driven tests must never open an OS device, even if validation regresses.
pub(crate) fn open_device(
    builder: serialport::SerialPortBuilder,
) -> serialport::Result<impl SerialIo> {
    if builder != serialport::new("mock", 115200).timeout(Duration::from_millis(50)) {
        return Err(serialport::Error::new(
            serialport::ErrorKind::NoDevice,
            "unknown mock port",
        ));
    }
    Ok(Port {
        rx: Cursor::new(b"ready\n".to_vec()),
        ..Default::default()
    })
}

impl Read for Port {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self.reads.pop_front() {
            Some(error) => Err(error.into()),
            None => self.rx.read(buf),
        }
    }
}

impl Write for Port {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let count = self.writes.pop_front().unwrap_or(Ok(bytes.len()))?;
        assert!(count <= bytes.len());
        self.tx.extend_from_slice(&bytes[..count]);
        if self.stop_after == Some(self.tx.len()) {
            self.stop.store(true, Ordering::Relaxed);
        }
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl SerialIo for Port {
    fn input_ready(&self) -> io::Result<usize> {
        self.polls.set(self.polls.get() + 1);
        assert!(self.polls.get() < 4096, "worker stopped making progress");
        Ok(self.rx.get_ref().len() - self.rx.position() as usize)
    }

    fn output_queued(&self) -> io::Result<u32> {
        let mut queue = self.queued.take();
        let size = queue.pop_front().unwrap_or(0);
        self.queued.set(queue);
        Ok(size)
    }
}

impl Terminal {
    pub(crate) fn run_mock_session(
        &mut self,
        app: &Notices,
        capture: &CapturePreferences,
        input: &[u8],
    ) -> serialport::SerialPortBuilder {
        if self.selected_port.is_empty() {
            self.selected_port = "mock".into();
        }
        let before = self.records.totals().0;
        let (tx, rx) = flume::bounded(1);
        let bytes = input.to_vec();
        self.open_port(app, egui::Context::default(), capture, move |builder| {
            tx.send(builder).unwrap();
            Ok(Port {
                rx: Cursor::new(bytes),
                ..Default::default()
            })
        });
        assert!(self.is_connecting());
        self.connection.shutdown();
        self.handle_background_events(app, Default::default());
        assert_eq!(self.connection.state(), ConnectionState::Closed);
        assert_eq!(self.records.totals().0 - before, input.len() as u64);
        assert!(self.capture_error().is_none());
        rx.try_recv().unwrap()
    }
}

fn capture_to(root: &TestDir) -> CapturePreferences {
    CapturePreferences {
        raw: true,
        directory: root.0.to_str().unwrap().to_owned(),
        ..Default::default()
    }
}

#[test]
fn duplex_partial_writes_and_transient_reads_drain_in_order() {
    let (app, notices) = crate::core::events::record_notices();
    let (events, bg_rx) = event_channel(Wake::default());
    let (bg_tx, requests) = flume::bounded(1);
    let mut terminal = Terminal {
        connection: Connection::mock(ConnectionState::Open, bg_rx, Some(bg_tx)),
        draft: Draft::with_text(tr!(sample.test).into()),
        ..Default::default()
    };
    let prefs = SerialPreferences {
        append_crlf: true,
        ..Default::default()
    };
    terminal.draft.send_data(&terminal.connection, &app, prefs);
    terminal.draft.send_data(&terminal.connection, &app, prefs);
    assert_eq!(requests.len(), 1);
    let progress = terminal.draft.progress();
    let expected = concat!(tr!(sample.test), "\r\n").as_bytes();
    let mut port = Port {
        rx: Cursor::new(b"reply".to_vec()),
        reads: [ErrorKind::TimedOut, ErrorKind::Interrupted].into(),
        writes: [Err(ErrorKind::Interrupted.into()), Ok(1), Ok(2)].into(),
        stop_after: Some(expected.len()),
        ..Default::default()
    };
    let root = TestDir::new();
    let capture = capture_to(&root);
    let mut session = CapturePlan::new(&capture, Wake::default())
        .unwrap()
        .start("COM1");
    let stop = port.stop.clone();
    assert_eq!(
        communicate(
            &mut port,
            &requests,
            &events,
            &mut session,
            &stop,
            3,
            OUTPUT_STALL_TIMEOUT
        ),
        None
    );
    session.unwrap().finish();
    terminal.handle_background_events(&app, prefs);
    assert!(notices.is_empty());
    assert_eq!(port.tx, expected);
    assert_eq!(progress.accepted(), expected.len());
    assert!(!terminal.draft.send_pending());
    assert_eq!(terminal.records.totals(), (5, 8));
    let session = root.only_child();
    assert_eq!(fs::read(session.join("000001-rx.bin")).unwrap(), b"reply");
    assert_eq!(fs::read(session.join("000001-tx.bin")).unwrap(), expected);
}

#[test]
fn interrupted_send_reports_exact_progress_and_preserves_the_new_draft() {
    let (app, notices) = crate::core::events::record_notices();
    let (events, bg_rx) = event_channel(Wake::default());
    let (bg_tx, requests) = flume::bounded(1);
    let mut terminal = Terminal {
        connection: Connection::mock(ConnectionState::Open, bg_rx, Some(bg_tx)),
        draft: Draft::with_text("01 02 FF".into()),
        ..Default::default()
    };
    let mut prefs = SerialPreferences {
        send_format: DisplayMode::Hex,
        append_crlf: true,
        ..Default::default()
    };
    terminal.draft.send_data(&terminal.connection, &app, prefs);
    terminal.draft.replace_draft("next".into());
    prefs.send_format = DisplayMode::Ascii;
    prefs.append_crlf = false;
    let port = Port {
        writes: [Ok(2), Err(ErrorKind::BrokenPipe.into())].into(),
        ..Default::default()
    };
    serve_port(
        Ok(port),
        "COM8".into(),
        requests,
        events,
        None,
        &AtomicBool::new(false),
        3,
    );
    terminal.handle_background_events(&app, prefs);
    assert_eq!(terminal.connection.state(), ConnectionState::Closed);
    assert_eq!(terminal.records.totals().1, 2);
    assert!(notices.try_iter().any(|event| matches!(event, crate::core::events::Notice {text, is_error: true} if text.contains("2/5") && text.contains(&tr!(serial.write_failed, error = io::Error::from(ErrorKind::BrokenPipe))))));
    terminal.draft.restore_draft(&mut prefs);
    assert_eq!(terminal.draft.text(), "next");
    terminal.draft.replace_draft(String::new());
    terminal.draft.restore_draft(&mut prefs);
    assert_eq!(terminal.draft.text(), "01 02 FF");
    assert_eq!(prefs.send_format, DisplayMode::Hex);
    assert!(prefs.append_crlf);
    assert!(!terminal.draft.has_recoverable_draft());
}

#[test]
fn blocked_zero_and_undrained_writes_never_confirm_success() {
    for (queued, zero, accepted, error) in [
        (vec![8], false, 0, tr!(serial.stalled).to_owned()),
        (vec![0, 1], false, 3, tr!(serial.drain_timeout, queued = 1)),
        (
            vec![0],
            true,
            0,
            tr!(
                serial.write_failed,
                error = io::Error::from(ErrorKind::WriteZero)
            ),
        ),
    ] {
        let (tx, requests) = flume::bounded(1);
        let (events, receiver) = event_channel(Wake::default());
        let progress = Arc::new(AtomicUsize::new(0));
        tx.send(SendRequest {
            bytes: vec![1, 2, 3],
            accepted: progress.clone(),
        })
        .unwrap();
        let mut port = Port {
            queued: Cell::new(queued.into()),
            ..Default::default()
        };
        if zero {
            port.writes.push_back(Ok(0));
        }
        let result = communicate(
            &mut port,
            &requests,
            &events,
            &mut None,
            &AtomicBool::new(false),
            4,
            Duration::ZERO,
        );
        assert_eq!(result.unwrap(), error);
        assert_eq!(progress.load(Ordering::Relaxed), accepted);
        assert!(!receiver
            .take()
            .0
            .iter()
            .any(|e| matches!(e, BackgroundEvent::SendDrained)));
    }
}

#[test]
fn open_and_read_failures_end_the_session_with_an_error() {
    let failed = serialport::Error::new(serialport::ErrorKind::NoDevice, "offline");
    let broken = Port {
        rx: Cursor::new(vec![1]),
        reads: [ErrorKind::BrokenPipe].into(),
        ..Default::default()
    };
    for (port, expected) in [
        (
            Err(failed),
            tr!(serial.open_failed, port = "COM9", error = "offline"),
        ),
        (
            Ok(broken),
            tr!(
                serial.read_failed,
                error = io::Error::from(ErrorKind::BrokenPipe)
            ),
        ),
    ] {
        let (_tx, requests) = flume::bounded(1);
        let (events, receiver) = event_channel(Wake::default());
        serve_port(
            port,
            "COM9".into(),
            requests,
            events,
            None,
            &AtomicBool::new(false),
            4,
        );
        let (events, connected) = receiver.take();
        assert!(!connected);
        assert!(matches!(events.back(), Some(BackgroundEvent::Closed(Some(e))) if e == &expected));
    }
}

#[test]
fn close_drains_pending_input_even_if_the_display_is_overloaded() {
    let root = TestDir::new();
    let capture = capture_to(&root);
    let (tx, requests) = flume::bounded(1);
    tx.send(SendRequest {
        bytes: vec![1],
        accepted: Arc::default(),
    })
    .unwrap();
    let (events, receiver) = event_channel(Wake::default());
    let input: Vec<u8> = (0..=255).cycle().take(1024 * 1024 + 23).collect();
    let port = Port {
        rx: Cursor::new(input.clone()),
        ..Default::default()
    };
    let plan = CapturePlan::new(&capture, Wake::default()).unwrap();
    let report = plan.report();
    serve_port(
        Ok(port),
        "COM3".into(),
        requests,
        events,
        Some(plan),
        &AtomicBool::new(true),
        64,
    );
    assert_eq!(report.result(), Some(&Ok(())));
    let (events, connected) = receiver.take();
    assert!(!connected);
    assert!(matches!(events.front(), Some(BackgroundEvent::Opened(_))));
    assert!(matches!(events.back(), Some(BackgroundEvent::Closed(None))));
    assert_eq!(events.len(), DISPLAY_QUEUE_BYTES / 1024 + 3);
    assert!(
        matches!(&events[events.len()-2], BackgroundEvent::DisplayGap {rx_bytes,tx_bytes:0}
        if *rx_bytes as usize == input.len() - DISPLAY_QUEUE_BYTES)
    );
    let directory = root.only_child();
    assert!(fs::read(directory.join("000001-rx.bin")).unwrap() == input);
    assert!(!directory.join("000001-tx.bin").exists());
}

#[test]
fn capture_failure_is_reported_once_and_does_not_stop_serial_input() {
    let root = TestDir::new();
    let mut capture = capture_to(&root);
    let blocked = root.0.join("file");
    fs::write(&blocked, b"existing").unwrap();
    capture.directory = blocked.to_str().unwrap().to_owned();
    let (events, receiver) = event_channel(Wake::default());
    let (_tx, requests) = flume::bounded(1);
    let port = Port {
        rx: Cursor::new(b"hello".to_vec()),
        ..Default::default()
    };
    let plan = CapturePlan::new(&capture, Wake::default()).unwrap();
    let report = plan.report();
    serve_port(
        Ok(port),
        "COM2".into(),
        requests,
        events,
        Some(plan),
        &AtomicBool::new(true),
        64,
    );
    let message = report.result().unwrap().as_ref().unwrap_err();
    assert!(message.contains(tr!(directory.is_file)) && message.contains("file"));
    let (events, _) = receiver.take();
    assert!(matches!(&events[1], BackgroundEvent::Data{bytes,..} if bytes == b"hello"));
    assert!(matches!(events.back(), Some(BackgroundEvent::Closed(None))));
    assert_eq!(fs::read(blocked).unwrap(), b"existing");
}

#[test]
fn separate_sends_are_confirmed_in_order_only_after_output_drains() {
    let (tx, requests) = flume::bounded(2);
    for bytes in [b"ab", b"cd"] {
        tx.send(SendRequest {
            bytes: bytes.to_vec(),
            accepted: Arc::default(),
        })
        .unwrap();
    }
    let (events, receiver) = event_channel(Wake::default());
    let mut port = Port {
        queued: Cell::new([0, 2, 1, 0, 0, 1, 0].into()),
        stop_after: Some(4),
        ..Default::default()
    };
    let stop = port.stop.clone();
    assert_eq!(
        communicate(
            &mut port,
            &requests,
            &events,
            &mut None,
            &stop,
            4,
            OUTPUT_STALL_TIMEOUT
        ),
        None
    );
    assert_eq!(port.tx, b"abcd");
    assert!(port.queued.take().is_empty());
    let (mut events, _) = receiver.take();
    let mut ids = Vec::new();
    for sent in [b"ab", b"cd"] {
        let Some(BackgroundEvent::Data {
            direction: CaptureDirection::Tx,
            bytes,
            transfer: Some((id, true)),
            ..
        }) = events.pop_front()
        else {
            panic!("expected a complete send")
        };
        assert_eq!(bytes, sent);
        ids.push(id);
        assert!(matches!(
            events.pop_front(),
            Some(BackgroundEvent::SendDrained)
        ));
    }
    assert_ne!(ids[0], ids[1]);
    assert!(events.is_empty());
}

#[test]
fn readable_capture_joins_partial_writes_only_within_one_send() {
    let root = TestDir::new();
    let mut capture = capture_to(&root);
    capture.readable = true;
    let (events, _receiver) = event_channel(Wake::default());
    let (tx, requests) = flume::bounded(3);
    // The same two bytes form a cent sign in one send, then arrive as two independent sends.
    for bytes in [vec![0xC2, 0xA2], vec![0xC2], vec![0xA2]] {
        tx.send(SendRequest {
            bytes,
            accepted: Arc::default(),
        })
        .unwrap();
    }
    let port = Port {
        stop_after: Some(4),
        ..Default::default()
    };
    let stop = port.stop.clone();
    let plan = CapturePlan::new(&capture, Wake::default()).unwrap();
    let report = plan.report();
    serve_port(
        Ok(port),
        "mock".into(),
        requests,
        events,
        Some(plan),
        &stop,
        1,
    );
    assert_eq!(report.result(), Some(&Ok(())));
    let dir = root.only_child();
    assert_eq!(
        fs::read(dir.join("000001-tx.bin")).unwrap(),
        [0xC2, 0xA2, 0xC2, 0xA2]
    );
    let log = fs::read_to_string(dir.join("000001.log")).unwrap();
    let lines: Vec<_> = log
        .lines()
        .map(|line| line.split_once("] ").unwrap().1)
        .collect();
    assert_eq!(
        lines,
        [concat!("TX ", tr!(sample.cent)), r"TX \xC2", r"TX \xA2"]
    );
}

#[test]
fn pausing_and_clearing_the_display_never_truncates_capture() {
    let root = TestDir::new();
    let (app, notices) = crate::core::events::record_notices();
    let capture = capture_to(&root);
    let (events, bg_rx) = event_channel(Wake::default());
    let mut session = CapturePlan::new(&capture, Wake::default())
        .unwrap()
        .start("COM1");
    let mut t = Terminal {
        connection: Connection::mock(ConnectionState::Closed, bg_rx, None),
        ..Default::default()
    };
    t.records.set_paused(true, Default::default());
    assert!(record_transfer(
        &events,
        &mut session,
        CaptureDirection::Rx,
        b"before",
        None
    ));
    t.handle_background_events(&app, Default::default());
    t.records.refresh_rx_display(Default::default());
    assert!(t.records.lines().is_empty());
    assert_eq!(t.records.totals().0, 6);
    t.records.clear_records();
    t.records.set_paused(false, Default::default());
    assert!(record_transfer(
        &events,
        &mut session,
        CaptureDirection::Rx,
        b"after",
        None
    ));
    t.handle_background_events(&app, Default::default());
    t.records.refresh_rx_display(Default::default());
    assert_eq!(t.records.lines()[0].text(), "after");
    assert_eq!(t.records.totals().0, 5);
    session.unwrap().finish();
    assert!(notices.is_empty());
    assert_eq!(
        fs::read(root.only_child().join("000001-rx.bin")).unwrap(),
        b"beforeafter"
    );
}

impl Terminal {
    pub(crate) fn open_live_mock(
        &mut self,
        app: &Notices,
        capture: &CapturePreferences,
        input: &[u8],
    ) {
        self.selected_port = "mock".into();
        let expected = self.records.totals().0 + input.len() as u64;
        let bytes = input.to_vec();
        self.open_port(app, egui::Context::default(), capture, move |_| {
            Ok(Port {
                rx: Cursor::new(bytes),
                ..Default::default()
            })
        });
        let deadline = Instant::now() + Duration::from_secs(3);
        while self.records.totals().0 < expected {
            assert!(Instant::now() < deadline, "mock input was not received");
            self.handle_background_events(app, Default::default());
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(self.is_open());
    }

    pub(crate) fn mock_capture_failure(&mut self, message: &str) {
        self.connection = Connection::mock(ConnectionState::Closed, EventReceiver::default(), None);
        self.connection.mock_recording()(message);
    }
}

#[test]
fn previous_capture_failure_after_reconnect_is_announced_once() {
    let (app, notices) = crate::core::events::record_notices();
    let mut terminal = Terminal {
        connection: Connection::mock(ConnectionState::Closed, EventReceiver::default(), None),
        ..Default::default()
    };
    let previous = terminal.connection.mock_recording();
    let (release, finish) = flume::bounded(1);
    let worker = terminal.connection.current.as_mut().unwrap();
    worker.thread = Some(std::thread::spawn(move || {
        finish.recv().unwrap();
        previous("final write failed");
    }));
    let root = TestDir::new();
    terminal.open_live_mock(&app, &capture_to(&root), b"new");
    release.send(()).unwrap();
    terminal.connection.finishing[0]
        .thread
        .take()
        .unwrap()
        .join()
        .unwrap();
    for _ in 0..2 {
        terminal.handle_background_events(&app, Default::default());
    }
    assert!(terminal.is_open());
    assert!(terminal.capture_error().is_none());
    assert!(terminal.connection.finishing.is_empty());
    assert_eq!(terminal.status_bar_hint().1, tr!(status.recording));
    terminal.on_exit(&app, Default::default());
    assert_eq!(
        fs::read(root.only_child().join("000001-rx.bin")).unwrap(),
        b"new"
    );
    let failures: Vec<_> = notices.try_iter().filter(|n| n.is_error).collect();
    assert_eq!(failures.len(), 1);
    assert_eq!(
        failures[0].text,
        tr!(
            capture.previous_failed,
            port = "mock",
            reason = "final write failed"
        )
    );
}

impl Connection {
    pub(in crate::modules::terminal) fn mock(
        state: ConnectionState,
        events: EventReceiver,
        requests: Option<Sender<SendRequest>>,
    ) -> Self {
        Self {
            state,
            current: Some(SerialWorker {
                port: "mock".into(),
                capture: Recording::Disabled,
                close_requested: Arc::default(),
                requests: requests.unwrap_or_else(|| flume::bounded(1).0),
                events,
                thread: None,
            }),
            finishing: Vec::new(),
        }
    }

    pub(in crate::modules::terminal) fn mock_state(&mut self, state: ConnectionState) {
        self.state = state;
    }

    pub(in crate::modules::terminal) fn mock_recording(&mut self) -> impl FnOnce(&str) + 'static {
        let (report, fail) = CaptureReport::mock();
        self.current.as_mut().unwrap().capture = Recording::Pending(report);
        fail
    }

    pub(in crate::modules::terminal) fn close_requested(&self) -> bool {
        self.current
            .as_ref()
            .unwrap()
            .close_requested
            .load(Ordering::Relaxed)
    }

    pub(in crate::modules::terminal) fn has_worker(&self) -> bool {
        self.current.is_some()
    }
}

#[test]
fn a_failure_seen_between_poll_and_reconnect_is_not_reported_twice() {
    let (app, notices) = crate::core::events::record_notices();
    let mut terminal = Terminal {
        connection: Connection::mock(ConnectionState::Closed, EventReceiver::default(), None),
        ..Default::default()
    };
    let failure = terminal.connection.mock_recording();
    terminal.handle_background_events(&app, Default::default());
    failure("finalization failed");
    let visible = terminal.capture_error().is_some();
    terminal.open_live_mock(&app, &CapturePreferences::default(), b"next");
    terminal.on_exit(&app, Default::default());
    let notifications = notices
        .try_iter()
        .filter(|n| n.is_error && n.text.contains("finalization failed"))
        .count();
    assert_eq!(usize::from(visible) + notifications, 1);
}

#[test]
fn a_delivered_failure_is_not_replayed_when_the_worker_retires() {
    let (app, notices) = crate::core::events::record_notices();
    let mut terminal = Terminal::default();
    terminal.mock_capture_failure("write failed");
    terminal.handle_background_events(&app, Default::default());
    assert!(terminal.capture_error().is_some());
    terminal.open_live_mock(&app, &CapturePreferences::default(), b"next");
    terminal.on_exit(&app, Default::default());
    assert!(terminal.capture_error().is_none());
    assert!(!notices.try_iter().any(|notice| notice.is_error));
}

#[test]
fn display_batches_share_one_wake_but_control_events_wake_immediately() {
    let (tx, rx) = flume::unbounded();
    let (events, receiver) = event_channel(Wake::new(move |delay| tx.send(delay).unwrap()));
    for _ in 0..100 {
        events.data(CaptureDirection::Rx, Local::now(), b"byte", None);
    }
    events.control(BackgroundEvent::SendDrained);
    assert_eq!(
        rx.try_iter().collect::<Vec<_>>(),
        [DISPLAY_BATCH_DELAY, Duration::ZERO]
    );
    assert_eq!(receiver.take().0.len(), 101);
    events.data(CaptureDirection::Rx, Local::now(), b"next", None);
    assert_eq!(rx.try_recv().unwrap(), DISPLAY_BATCH_DELAY);
    drop(events);
    assert_eq!(rx.try_recv().unwrap(), Duration::ZERO);
    assert!(!receiver.take().1);
}
