use super::*;
use crate::core::config::{DisplayMode, SerialPreferences};
use crate::core::events::Notices;
use crate::core::TestDir;
use crate::modules::terminal::schedule::{Schedule, ScheduleItem};
use crate::modules::terminal::{Draft, Terminal};
use eframe::egui;
use std::cell::Cell;
use std::fs;
use std::io::{Cursor, ErrorKind};
use xilink_i18n::tr;

impl Default for Control {
    fn default() -> Self {
        Self::new().unwrap()
    }
}

impl Control {
    fn closed() -> Self {
        let control = Self::default();
        control.close();
        control
    }
}

#[derive(Default)]
struct Port {
    rx: Cursor<Vec<u8>>,
    tx: Vec<u8>,
    reads: VecDeque<ErrorKind>,
    writes: VecDeque<io::Result<usize>>,
    queued: std::cell::RefCell<VecDeque<u32>>,
    stop: Arc<Control>,
    stop_after: Option<usize>,
    close_on_idle: bool,
    polls: Cell<usize>,
    probes: Option<Sender<()>>,
    on_output_check: Option<Box<dyn Fn(usize) + Send>>,
}

// Button-driven tests must never open an OS device, even if validation regresses.
pub(crate) fn open_device(settings: &PortSettings) -> serialport::Result<impl SerialIo> {
    if settings.builder()
        != serialport::new("mock", 115200)
            .flow_control(settings.flow_control)
            .timeout(Duration::from_millis(50))
    {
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
            self.stop.close();
        }
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl SerialIo for Port {
    fn wait(&self, signal: &Signal, deadline: Option<Instant>) -> io::Result<()> {
        if self.rx.position() < self.rx.get_ref().len() as u64 || !self.queued.borrow().is_empty() {
            return Ok(());
        }
        if self.close_on_idle && deadline.is_none() {
            self.stop.close();
            return Ok(());
        }
        signal.wait_command(deadline)
    }

    fn input_ready(&self) -> io::Result<usize> {
        if let Some(tx) = &self.probes {
            let _ = tx.send(());
        }
        self.polls.set(self.polls.get() + 1);
        assert!(self.polls.get() < 4096, "worker stopped making progress");
        Ok(self.rx.get_ref().len() - self.rx.position() as usize)
    }

    fn output_queued(&self) -> io::Result<u32> {
        if let Some(check) = &self.on_output_check {
            check(self.tx.len());
        }
        Ok(self.queued.borrow_mut().pop_front().unwrap_or(0))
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
        self.open_port(app, egui::Context::default(), capture, move |settings| {
            tx.send((settings.builder(), settings.dtr, settings.manual_rts))
                .unwrap();
            Ok(Port {
                rx: Cursor::new(bytes),
                ..Default::default()
            })
        });
        assert!(self.is_connecting());
        self.connection.shutdown();
        self.handle_background_events(app);
        assert_eq!(self.connection.state(), ConnectionState::Closed);
        assert_eq!(self.records.totals().0 - before, input.len() as u64);
        assert!(self.connection.capture_error().is_none());
        let (builder, dtr, manual_rts) = rx.try_recv().unwrap();
        assert_eq!((dtr, manual_rts), (self.dtr, self.manual_rts));
        builder
    }
}

fn capture_to(root: &TestDir) -> CapturePreferences {
    CapturePreferences {
        readable: true,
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
    terminal.handle_background_events(&app);
    assert!(notices.is_empty());
    assert_eq!(port.tx, expected);
    assert_eq!(progress.accepted(), expected.len());
    assert!(!terminal.draft.send_pending());
    assert_eq!(terminal.records.totals(), (5, 8));
    let saved = root.recorded_bytes();
    assert_eq!(saved.rx, b"reply");
    assert_eq!(saved.tx, expected);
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
    let prefs = SerialPreferences {
        send_format: DisplayMode::Hex,
        append_crlf: true,
        ..Default::default()
    };
    terminal.draft.send_data(&terminal.connection, &app, prefs);
    terminal.draft.replace_draft("next".into());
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
        &Control::default(),
        3,
    );
    terminal.handle_background_events(&app);
    assert_eq!(terminal.connection.state(), ConnectionState::Closed);
    assert_eq!(terminal.records.totals().1, 2);
    assert!(notices.try_iter().any(|event| matches!(event, crate::core::events::Notice {text, is_error: true} if text.contains("2/5") && text.contains(&tr!(serial.write_failed, error = io::Error::from(ErrorKind::BrokenPipe))))));
    assert_eq!(terminal.draft.text(), "next");
    assert!(!terminal.draft.send_pending());
}

#[test]
fn a_send_timeout_leaves_the_draft_and_reception_active() {
    let (app, notices) = crate::core::events::record_notices();
    let (events, bg_rx) = event_channel(Wake::default());
    let (bg_tx, requests) = flume::bounded(1);
    let mut terminal = Terminal {
        connection: Connection::mock(ConnectionState::Open, bg_rx, Some(bg_tx)),
        draft: Draft::with_text("abc".into()),
        ..Default::default()
    };
    let prefs = SerialPreferences::default();
    terminal.draft.send_data(&terminal.connection, &app, prefs);
    let request = requests.try_recv().unwrap();
    request.state.accepted.store(1, Ordering::Relaxed);
    terminal.draft.replace_draft("next".into());
    events.control(BackgroundEvent::SendFailed(
        SendOrigin::Manual,
        tr!(serial.stalled).into(),
    ));
    events.data(CaptureDirection::Rx, Local::now(), b"OK", None);
    terminal.handle_background_events(&app);
    assert!(terminal.is_open());
    assert!(!terminal.draft.send_pending());
    assert_eq!(terminal.records.totals().0, 2);
    assert!(notices
        .try_iter()
        .any(|n| n.is_error && n.text.contains("1/3")));
    assert!(requests.is_empty());
    terminal.draft.send_data(&terminal.connection, &app, prefs);
    assert_eq!(requests.try_recv().unwrap().bytes, b"next");
}

#[test]
fn blocked_zero_and_undrained_writes_never_confirm_success() {
    for (queued, writes, accepted, error) in [
        (vec![8], vec![], 0, tr!(serial.stalled).to_owned()),
        (vec![0, 1], vec![], 3, tr!(serial.drain_timeout, queued = 1)),
        (vec![], vec![Ok(0)], 0, tr!(serial.stalled).to_owned()),
        #[cfg(windows)]
        (
            vec![],
            vec![Err(io::Error::from_raw_os_error(
                windows_sys::Win32::Foundation::ERROR_SEM_TIMEOUT as i32,
            ))],
            0,
            tr!(serial.stalled).to_owned(),
        ),
        #[cfg(windows)]
        (
            vec![],
            vec![Err(io::Error::from_raw_os_error(
                windows_sys::Win32::Foundation::ERROR_TIMEOUT as i32,
            ))],
            0,
            tr!(serial.stalled).to_owned(),
        ),
        (
            vec![],
            vec![Ok(1), Err(ErrorKind::TimedOut.into())],
            1,
            tr!(serial.stalled).to_owned(),
        ),
    ] {
        let (tx, requests) = flume::bounded(1);
        let (events, receiver) = event_channel(Wake::default());
        let progress = SendProgress::default();
        tx.send(SendRequest {
            bytes: vec![1, 2, 3],
            state: progress.0.clone(),
            origin: SendOrigin::Manual,
        })
        .unwrap();
        let mut port = Port {
            queued: std::cell::RefCell::new(queued.into()),
            writes: writes.into(),
            close_on_idle: true,
            ..Default::default()
        };
        let control = port.stop.clone();
        assert_eq!(
            communicate(
                &mut port,
                &requests,
                &events,
                &mut None,
                &control,
                4,
                Duration::ZERO
            ),
            None
        );
        assert_eq!(progress.accepted(), accepted);
        let (queue, ..) = receiver.take();
        assert_eq!(
            queue
                .iter()
                .filter(|e| matches!(e, BackgroundEvent::SendFailed(_, reason) if *reason == error))
                .count(),
            1
        );
        assert!(!queue
            .iter()
            .any(|e| matches!(e, BackgroundEvent::SendDrained(_))));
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
            &Control::default(),
            4,
        );
        let (events, connected, _) = receiver.take();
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
        state: Arc::default(),
        origin: SendOrigin::Manual,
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
        &Control::closed(),
        64,
    );
    assert_eq!(report.result(), Some(&Ok(())));
    let (events, connected, _) = receiver.take();
    assert!(!connected);
    assert!(matches!(events.front(), Some(BackgroundEvent::Opened(_))));
    assert!(matches!(events.back(), Some(BackgroundEvent::Closed(None))));
    assert_eq!(events.len(), DISPLAY_QUEUE_BYTES / 1024 + 3);
    assert!(
        matches!(&events[events.len()-2], BackgroundEvent::DisplayGap {rx_bytes,tx_bytes:0}
        if *rx_bytes as usize == input.len() - DISPLAY_QUEUE_BYTES)
    );
    let saved = root.recorded_bytes();
    assert!(saved.rx == input);
    assert!(saved.tx.is_empty());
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
        &Control::closed(),
        64,
    );
    let message = report.result().unwrap().as_ref().unwrap_err();
    assert!(message.contains(tr!(directory.is_file)) && message.contains("file"));
    let (events, ..) = receiver.take();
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
            state: Arc::default(),
            origin: SendOrigin::Manual,
        })
        .unwrap();
    }
    let (events, receiver) = event_channel(Wake::default());
    let mut port = Port {
        queued: std::cell::RefCell::new([0, 2, 1, 0, 0, 1, 0].into()),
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
    let (mut events, ..) = receiver.take();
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
            Some(BackgroundEvent::SendDrained(SendOrigin::Manual))
        ));
    }
    assert_ne!(ids[0], ids[1]);
    assert!(events.is_empty());
}

#[test]
fn readable_capture_joins_partial_writes_only_within_one_send() {
    let root = TestDir::new();
    let capture = capture_to(&root);
    let (events, _receiver) = event_channel(Wake::default());
    let (tx, requests) = flume::bounded(3);
    // The same two bytes form a cent sign in one send, then arrive as two independent sends.
    for bytes in [vec![0xC2, 0xA2], vec![0xC2], vec![0xA2]] {
        tx.send(SendRequest {
            bytes,
            state: Arc::default(),
            origin: SendOrigin::Manual,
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
    let log = root.capture_log();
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
    t.handle_background_events(&app);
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
    t.handle_background_events(&app);
    t.records.refresh_rx_display(Default::default());
    assert_eq!(t.records.lines()[0].text(), "after");
    assert_eq!(t.records.totals().0, 5);
    session.unwrap().finish();
    assert!(notices.is_empty());
    assert_eq!(root.recorded_bytes().rx, b"beforeafter");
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
            self.handle_background_events(app);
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
    let (done, completion) = flume::bounded(0);
    worker.completion = completion;
    let worker_thread = std::thread::spawn(move || {
        finish.recv().unwrap();
        previous("final write failed");
        drop(done);
    });
    let root = TestDir::new();
    terminal.open_live_mock(&app, &capture_to(&root), b"new");
    release.send(()).unwrap();
    worker_thread.join().unwrap();
    for _ in 0..2 {
        terminal.handle_background_events(&app);
    }
    assert!(terminal.is_open());
    assert!(terminal.connection.capture_error().is_none());
    assert!(terminal.connection.finishing.is_empty());
    assert!(terminal.connection.capturing());
    terminal.on_exit(&app);
    assert_eq!(root.recorded_bytes().rx, b"new");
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
            sample: None,
            current: Some(SerialWorker {
                port: "mock".into(),
                capture: Recording::Disabled,
                control: Arc::default(),
                requests: requests.unwrap_or_else(|| flume::bounded(1).0),
                events,
                completion: flume::bounded(0).1,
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
            .control
            .closing
            .load(Ordering::Acquire)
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
    terminal.handle_background_events(&app);
    failure("finalization failed");
    let visible = terminal
        .present_capture_error()
        .map(|(_, reason)| reason)
        .is_some();
    terminal.open_live_mock(&app, &CapturePreferences::default(), b"next");
    terminal.on_exit(&app);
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
    terminal.handle_background_events(&app);
    assert_eq!(
        terminal.present_capture_error().map(|(_, reason)| reason),
        Some("write failed")
    );
    terminal.open_live_mock(&app, &CapturePreferences::default(), b"next");
    terminal.on_exit(&app);
    assert!(terminal.connection.capture_error().is_none());
    assert!(!notices.try_iter().any(|notice| notice.is_error));
}

#[test]
fn rate_includes_overflow_and_excludes_queued_writes_and_retired_sessions() {
    let (app, notices) = crate::core::events::record_notices();
    let (events, receiver) = event_channel(Wake::default());
    let (requests, _pending) = flume::bounded(1);
    let mut terminal = Terminal {
        connection: Connection::mock(ConnectionState::Opening, receiver, Some(requests)),
        ..Default::default()
    };
    terminal.records.set_paused(true, Default::default());
    events.control(BackgroundEvent::Opened("mock".into()));
    terminal.handle_background_events(&app);
    terminal.connection.send(vec![0; 100]).unwrap();
    events.data(
        CaptureDirection::Rx,
        Local::now(),
        &vec![0; DISPLAY_QUEUE_BYTES + 1],
        None,
    );
    events.data(CaptureDirection::Tx, Local::now(), b"OK", None);
    let snapshot = || {
        let queue = events.queue.upgrade().unwrap();
        let locked = queue.lock().unwrap();
        locked
            .traffic
            .as_ref()
            .unwrap()
            .sample(Instant::now() + Duration::from_millis(500))
    };
    let rates = [DISPLAY_QUEUE_BYTES as u64 + 1, 2];
    assert_eq!(snapshot().rates, rates);
    terminal.handle_background_events(&app);
    assert!(terminal.records.paused());
    assert_eq!(terminal.records.totals(), (rates[0], rates[1]));
    let [rx, tx] = terminal.records.transfer_rows(Some(snapshot()));
    assert_eq!(rx.rate, "262.15 KB/s");
    assert_eq!(rx.exact_rate, "262145 B/s");
    assert_eq!(tx.rate, "2 B/s");
    terminal.records.clear_records();
    assert_eq!(snapshot().rates, rates);
    events.control(BackgroundEvent::Closed(None));
    terminal.handle_background_events(&app);
    assert!(terminal.connection.sample().is_none());
    for row in terminal.records.transfer_rows(terminal.connection.sample()) {
        assert_eq!(row.rate, "0 B/s");
    }
    events.control(BackgroundEvent::Opened("mock".into()));
    terminal.handle_background_events(&app);
    assert_eq!(snapshot().rates, [0, 0]);
    drop(events);
    terminal.handle_background_events(&app);
    assert!(notices.try_recv().unwrap().is_error);
    assert!(terminal.connection.sample().is_none());
}

#[test]
fn display_batches_share_one_wake_but_control_events_wake_immediately() {
    let (tx, rx) = flume::unbounded();
    let (events, receiver) = event_channel(Wake::new(move |delay| tx.send(delay).unwrap()));
    for _ in 0..100 {
        events.data(CaptureDirection::Rx, Local::now(), b"byte", None);
    }
    events.control(BackgroundEvent::SendDrained(SendOrigin::Manual));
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

#[test]
fn event_only_idle_port_sleeps_until_send_and_close() {
    let (probes, observed) = flume::unbounded();
    let (wake, notified) = flume::unbounded();
    let mut connection = Connection::default();
    let settings = PortSettings {
        name: "mock".into(),
        baud_rate: 115200,
        data_bits: serialport::DataBits::Eight,
        parity: serialport::Parity::None,
        stop_bits: serialport::StopBits::One,
        flow_control: serialport::FlowControl::None,
        dtr: false,
        manual_rts: false,
    };
    connection
        .open(
            settings,
            &Default::default(),
            Wake::new(move |_| {
                let _ = wake.send(());
            }),
            move |_| {
                Ok(Port {
                    probes: Some(probes),
                    ..Default::default()
                })
            },
        )
        .unwrap();
    let (app, _notices) = crate::core::events::record_notices();
    let timeout = Duration::from_secs(2);
    notified.recv_timeout(timeout).unwrap();
    connection.poll(&app, |_, _| {});
    observed.recv_timeout(timeout).unwrap();
    let idle = observed.recv_timeout(Duration::from_millis(60));
    let progress = connection.send(b"event".to_vec()).unwrap();
    notified.recv_timeout(timeout).unwrap();
    connection.shutdown();
    connection.poll(&app, |_, _| {});
    assert_eq!(connection.state(), ConnectionState::Closed);
    assert_eq!(progress.accepted(), 5);
    assert_eq!(idle, Err(flume::RecvTimeoutError::Timeout));
}

#[test]
fn send_timeout_keeps_the_session_open_for_the_next_request() {
    for (queued, accepted) in [(vec![8], 0), (vec![0, 1], 3)] {
        let (tx, requests) = flume::bounded(2);
        for bytes in [b"abc".as_slice(), b"d"] {
            tx.send(SendRequest {
                bytes: bytes.to_vec(),
                state: Arc::default(),
                origin: SendOrigin::Manual,
            })
            .unwrap();
        }
        let (events, receiver) = event_channel(Wake::default());
        let mut port = Port {
            queued: std::cell::RefCell::new(queued.into()),
            stop_after: Some(accepted + 1),
            ..Default::default()
        };
        let control = port.stop.clone();
        let result = communicate(
            &mut port,
            &requests,
            &events,
            &mut None,
            &control,
            4,
            Duration::ZERO,
        );
        assert_eq!(result, None);
        assert_eq!(port.tx.len(), accepted + 1);
        assert_eq!(port.tx.last(), Some(&b'd'));
        assert_eq!(
            receiver
                .take()
                .0
                .iter()
                .filter(|e| matches!(e, BackgroundEvent::SendDrained(_)))
                .count(),
            1
        );
    }
}

fn scheduled_command(payload: &str) -> Schedule {
    let mut schedule = Schedule::default();
    schedule.set_items(vec![ScheduleItem::command(payload, "100", "1")]);
    schedule
}

fn drain_requests(port: &mut Port, requests: &Receiver<SendRequest>, events: &EventSender) {
    port.close_on_idle = true;
    let control = port.stop.clone();
    assert_eq!(
        communicate(
            port,
            requests,
            events,
            &mut None,
            &control,
            2,
            OUTPUT_STALL_TIMEOUT
        ),
        None
    );
}

#[test]
fn stop_scheduled_send_behind_manual_only_sends_manual() {
    let (app, notices) = crate::core::events::record_notices();
    let (tx, requests) = flume::bounded(2);
    let (events, receiver) = event_channel(Wake::default());
    let mut terminal = Terminal {
        connection: Connection::mock(ConnectionState::Open, receiver, Some(tx)),
        schedule: scheduled_command("AUTO"),
        ..Default::default()
    };
    terminal
        .draft
        .send_bytes(&terminal.connection, &app, b"M".to_vec());
    terminal
        .schedule
        .start(Instant::now(), &terminal.connection, &app);
    assert_eq!(requests.len(), 2);
    terminal.schedule.stop();
    terminal.schedule.stop();
    let mut port = Port::default();
    drain_requests(&mut port, &requests, &events);
    assert_eq!(port.tx, b"M");
    terminal.handle_background_events(&app);
    assert!(!terminal.draft.send_pending());
    assert_eq!(terminal.records.totals().1, 1);
    assert!(notices.is_empty());
}

#[test]
fn stop_scheduled_send_after_dequeue_never_splits_a_frame() {
    for (stop_at, expected) in [(0, &b""[..]), (2, &b"AUTO"[..])] {
        let (app, _notices) = crate::core::events::record_notices();
        let (tx, requests) = flume::bounded(2);
        let (events, receiver) = event_channel(Wake::default());
        let conn = Connection::mock(ConnectionState::Open, Default::default(), Some(tx));
        let mut schedule = scheduled_command("AUTO");
        schedule.start(Instant::now(), &conn, &app);
        let id = schedule.active_run_id().unwrap();
        let schedule = std::cell::RefCell::new(schedule);
        let mut port = Port {
            on_output_check: Some(Box::new(move |sent| {
                if sent == stop_at {
                    schedule.borrow_mut().stop();
                }
            })),
            ..Default::default()
        };
        drain_requests(&mut port, &requests, &events);
        assert_eq!(port.tx, expected);
        let (queue, ..) = receiver.take();
        if stop_at == 0 {
            assert!(queue.is_empty());
        } else {
            assert!(
                matches!(queue.back(), Some(BackgroundEvent::SendDrained(SendOrigin::Scheduled(run))) if *run == id)
            );
        }
    }
}

#[test]
fn stop_scheduled_send_releases_queue_and_wakes_restarted_run() {
    let (app, _notices) = crate::core::events::record_notices();
    let (tx, requests) = flume::bounded(2);
    let (wake, wakes) = flume::unbounded();
    let (events, receiver) = event_channel(Wake::new(move |delay| {
        let _ = wake.send(delay);
    }));
    let conn = Connection::mock(ConnectionState::Open, Default::default(), Some(tx));
    let mut schedule = scheduled_command("AUTO");
    for _ in 0..2 {
        schedule.start(Instant::now(), &conn, &app);
        schedule.stop();
    }
    schedule.start(Instant::now(), &conn, &app);
    let current = schedule.active_run_id().unwrap();
    let mut port = Port::default();
    drain_requests(&mut port, &requests, &events);
    assert!(port.tx.is_empty());
    assert!(receiver.take().0.is_empty());
    assert_eq!(wakes.try_recv().unwrap(), Duration::ZERO);
    schedule.tick(Instant::now(), &conn, &app);
    let mut port = Port::default();
    drain_requests(&mut port, &requests, &events);
    assert_eq!(port.tx, b"AUTO");
    assert!(
        matches!(receiver.take().0.back(), Some(BackgroundEvent::SendDrained(SendOrigin::Scheduled(run))) if *run == current)
    );
}

#[test]
fn stopped_run_reports_partial_timeout_even_after_restart() {
    for restart in [false, true] {
        let (app, notices) = crate::core::events::record_notices();
        let (tx, requests) = flume::bounded(2);
        let (events, receiver) = event_channel(Wake::default());
        let connection = Connection::mock(ConnectionState::Open, receiver, Some(tx));
        let mut schedule = scheduled_command(&"X".repeat(1000));
        schedule.start(Instant::now(), &connection, &app);
        let schedule = Arc::new(Mutex::new(schedule));
        let running = schedule.clone();
        let mut port = Port {
            close_on_idle: true,
            writes: [Ok(300), Err(ErrorKind::TimedOut.into())].into(),
            on_output_check: Some(Box::new(move |sent| {
                if sent == 300 {
                    running.lock().unwrap().stop();
                }
            })),
            ..Default::default()
        };
        let control = port.stop.clone();
        assert_eq!(
            communicate(
                &mut port,
                &requests,
                &events,
                &mut None,
                &control,
                512,
                OUTPUT_STALL_TIMEOUT
            ),
            None
        );
        assert_eq!(port.tx.len(), 300);
        let mut terminal = Terminal {
            connection,
            schedule: std::mem::take(&mut *schedule.lock().unwrap()),
            ..Default::default()
        };
        if restart {
            terminal
                .schedule
                .start(Instant::now(), &terminal.connection, &app);
        }
        terminal.handle_background_events(&app);
        assert_eq!(terminal.schedule.is_running(), restart);
        let errors: Vec<_> = notices.try_iter().filter(|n| n.is_error).collect();
        assert_eq!(errors.len(), 1);
        assert!(errors[0].text.contains("300/1000"));
        assert!(errors[0]
            .text
            .contains(&tr!(schedule.previous_failed, reason = tr!(serial.stalled))));
        if restart {
            terminal
                .schedule
                .tick(Instant::now(), &terminal.connection, &app);
            assert_eq!(requests.try_recv().unwrap().bytes.len(), 1000);
        }
    }
}

#[test]
fn stop_cannot_cancel_a_published_timeout_before_the_first_byte() {
    for restart in [false, true] {
        let (app, notices) = crate::core::events::record_notices();
        let (tx, requests) = flume::bounded(2);
        let (events, receiver) = event_channel(Wake::default());
        let mut terminal = Terminal {
            connection: Connection::mock(ConnectionState::Open, receiver, Some(tx)),
            schedule: scheduled_command("AUTO"),
            ..Default::default()
        };
        terminal
            .schedule
            .start(Instant::now(), &terminal.connection, &app);
        let mut port = Port {
            queued: std::cell::RefCell::new([8].into()),
            close_on_idle: true,
            ..Default::default()
        };
        let control = port.stop.clone();
        assert_eq!(
            communicate(
                &mut port,
                &requests,
                &events,
                &mut None,
                &control,
                4,
                Duration::ZERO
            ),
            None
        );
        assert!(port.tx.is_empty());
        // The worker has finished, but the UI has not consumed SendFailed yet.
        terminal.schedule.stop();
        terminal.schedule.stop();
        if restart {
            terminal
                .schedule
                .start(Instant::now(), &terminal.connection, &app);
        }
        terminal.handle_background_events(&app);
        terminal.handle_background_events(&app);
        let errors: Vec<_> = notices.try_iter().filter(|n| n.is_error).collect();
        assert_eq!(errors.len(), 1);
        assert!(errors[0].text.contains("0/4"));
        assert!(errors[0].text.contains(tr!(serial.stalled)));
        assert_eq!(terminal.schedule.is_running(), restart);
        assert!(!terminal.schedule.awaiting_result());
    }
}

#[test]
fn stopped_run_reports_drain_timeout_once() {
    let (app, notices) = crate::core::events::record_notices();
    let (tx, requests) = flume::bounded(2);
    let (events, receiver) = event_channel(Wake::default());
    let mut terminal = Terminal {
        connection: Connection::mock(ConnectionState::Open, receiver, Some(tx)),
        schedule: scheduled_command("AUTO"),
        ..Default::default()
    };
    terminal
        .schedule
        .start(Instant::now(), &terminal.connection, &app);
    let mut port = Port {
        queued: std::cell::RefCell::new([0, 2].into()),
        close_on_idle: true,
        ..Default::default()
    };
    let control = port.stop.clone();
    assert_eq!(
        communicate(
            &mut port,
            &requests,
            &events,
            &mut None,
            &control,
            4,
            Duration::ZERO
        ),
        None
    );
    terminal.schedule.stop();
    for _ in 0..2 {
        terminal.handle_background_events(&app);
    }
    let error = notices.try_recv().unwrap();
    assert!(error.is_error);
    assert!(error.text.contains("4/4"));
    assert!(error.text.contains(&tr!(serial.drain_timeout, queued = 2)));
    assert!(notices.is_empty());
    assert!(!terminal.schedule.awaiting_result());
}

impl SendRequest {
    pub(in crate::modules::terminal) fn start_write(&self, at: Instant) {
        assert!(self.state.prepare_write(true, at, false));
    }
}
