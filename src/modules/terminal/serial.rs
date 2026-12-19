use crate::core::capture::{CaptureDirection, CapturePlan, CaptureReport, CaptureSession};
use crate::core::config::CapturePreferences;
use crate::core::events::{Notices, Wake};
use chrono::{DateTime, Local};
use flume::{Receiver, Sender};
use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use xilink_i18n::tr;

const SEND_QUEUE_CAPACITY: usize = 100;
pub(super) const DISPLAY_QUEUE_PACKETS: usize = 5000;
const DISPLAY_QUEUE_BYTES: usize = 256 * 1024;
const DISPLAY_BATCH_DELAY: Duration = Duration::from_millis(12);
const OUTPUT_STALL_TIMEOUT: Duration = Duration::from_secs(1);

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(super) use tests::open_device;

#[cfg(not(test))]
pub(super) fn open_device(
    builder: serialport::SerialPortBuilder,
) -> serialport::Result<impl SerialIo> {
    builder.open()
}

#[derive(Clone, Default)]
pub(super) struct SendProgress(Arc<AtomicUsize>);

impl SendProgress {
    pub(super) fn accepted(&self) -> usize {
        self.0.load(Ordering::Relaxed)
    }
}

pub(super) struct SendRequest {
    pub(super) bytes: Vec<u8>,
    accepted: Arc<AtomicUsize>,
}

pub(super) enum BackgroundEvent {
    Opened(String),
    Closed(Option<String>),
    Data {
        direction: CaptureDirection,
        time: DateTime<Local>,
        bytes: Vec<u8>,
        transfer: Option<(u64, bool)>,
    },
    DisplayGap {
        rx_bytes: u64,
        tx_bytes: u64,
    },
    SendDrained,
}

#[derive(Default)]
struct EventQueue {
    events: VecDeque<BackgroundEvent>,
    data_bytes: usize,
    connected: bool,
}

#[derive(Default)]
pub(super) struct EventReceiver(Arc<Mutex<EventQueue>>);

impl EventReceiver {
    pub(super) fn take(&self) -> (VecDeque<BackgroundEvent>, bool) {
        let mut queue = self.0.lock().unwrap_or_else(|err| err.into_inner());
        queue.data_bytes = 0;
        (std::mem::take(&mut queue.events), queue.connected)
    }
}

pub(super) struct EventSender {
    queue: Weak<Mutex<EventQueue>>,
    wake: Wake,
}

pub(super) fn event_channel(wake: Wake) -> (EventSender, EventReceiver) {
    let queue = Arc::new(Mutex::new(EventQueue {
        connected: true,
        ..EventQueue::default()
    }));
    let sender = EventSender {
        queue: Arc::downgrade(&queue),
        wake,
    };
    (sender, EventReceiver(queue))
}

impl EventSender {
    fn update(&self, delay: Duration, update: impl FnOnce(&mut EventQueue)) -> bool {
        let Some(queue) = self.queue.upgrade() else {
            return false;
        };
        let repaint = {
            let mut queue = queue.lock().unwrap_or_else(|err| err.into_inner());
            let was_empty = queue.events.is_empty();
            update(&mut queue);
            was_empty
        };
        // Control events must also wake up a frame already scheduled for data.
        if repaint || delay.is_zero() {
            self.wake.after(delay);
        }
        true
    }

    pub(super) fn control(&self, event: BackgroundEvent) -> bool {
        debug_assert!(matches!(
            event,
            BackgroundEvent::Opened(_) | BackgroundEvent::Closed(_) | BackgroundEvent::SendDrained
        ));
        self.update(Duration::ZERO, |queue| queue.events.push_back(event))
    }

    pub(super) fn data(
        &self,
        direction: CaptureDirection,
        time: DateTime<Local>,
        bytes: &[u8],
        transfer: Option<(u64, bool)>,
    ) -> bool {
        self.update(DISPLAY_BATCH_DELAY, |queue| {
            if queue.events.len() < DISPLAY_QUEUE_PACKETS
                && bytes.len() <= DISPLAY_QUEUE_BYTES - queue.data_bytes
            {
                queue.events.push_back(BackgroundEvent::Data {
                    direction,
                    time,
                    bytes: bytes.to_vec(),
                    transfer,
                });
                queue.data_bytes += bytes.len();
                return;
            }

            if !matches!(
                queue.events.back(),
                Some(BackgroundEvent::DisplayGap { .. })
            ) {
                queue.events.push_back(BackgroundEvent::DisplayGap {
                    rx_bytes: 0,
                    tx_bytes: 0,
                });
            }
            if let Some(BackgroundEvent::DisplayGap { rx_bytes, tx_bytes }) =
                queue.events.back_mut()
            {
                match direction {
                    CaptureDirection::Rx => *rx_bytes += bytes.len() as u64,
                    CaptureDirection::Tx => *tx_bytes += bytes.len() as u64,
                }
            }
        })
    }
}

impl Drop for EventSender {
    fn drop(&mut self) {
        if let Some(queue) = self.queue.upgrade() {
            queue
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .connected = false;
            self.wake.now();
        }
    }
}

pub(super) struct PortSettings {
    pub(super) name: String,
    pub(super) baud_rate: u32,
    pub(super) data_bits: serialport::DataBits,
    pub(super) parity: serialport::Parity,
    pub(super) stop_bits: serialport::StopBits,
}

enum Recording {
    Disabled,
    Pending(CaptureReport),
    Failed(Arc<str>),
    Saved,
}

struct SerialWorker {
    port: String,
    capture: Recording,
    close_requested: Arc<AtomicBool>,
    requests: Sender<SendRequest>,
    events: EventReceiver,
    thread: Option<JoinHandle<()>>,
}

impl SerialWorker {
    fn spawn<P: SerialIo>(
        settings: PortSettings,
        preferences: &CapturePreferences,
        wake: Wake,
        open: impl FnOnce(serialport::SerialPortBuilder) -> serialport::Result<P> + Send + 'static,
    ) -> io::Result<Self> {
        let timeout_ms = (12_000u64.div_ceil(u64::from(settings.baud_rate)) + 20).clamp(50, 250);
        let write_chunk = (settings.baud_rate / 500).clamp(1, 512) as usize;
        let builder = serialport::new(&settings.name, settings.baud_rate)
            .data_bits(settings.data_bits)
            .parity(settings.parity)
            .stop_bits(settings.stop_bits)
            .timeout(Duration::from_millis(timeout_ms));
        let (requests, worker_requests) = flume::bounded(SEND_QUEUE_CAPACITY);
        let (worker_events, events) = event_channel(wake.clone());
        let close_requested = Arc::new(AtomicBool::new(false));
        let worker_close = Arc::clone(&close_requested);
        let capture = CapturePlan::new(preferences, wake);
        let status = capture.as_ref().map_or(Recording::Disabled, |plan| {
            Recording::Pending(plan.report())
        });
        let port = settings.name.clone();
        let thread = std::thread::Builder::new()
            .name(concat!(env!("CARGO_PKG_NAME"), "-serial").to_owned())
            .spawn(move || {
                serve_port(
                    open(builder),
                    settings.name,
                    worker_requests,
                    worker_events,
                    capture,
                    &worker_close,
                    write_chunk,
                );
            })?;

        Ok(Self {
            port,
            capture: status,
            close_requested,
            requests,
            events,
            thread: Some(thread),
        })
    }

    // Latch the result once at the frame boundary. The status bar and toast
    // must see the same snapshot, even if another port opens in this frame.
    fn poll_capture(&mut self, previous: Option<&Notices>) {
        let Recording::Pending(report) = &self.capture else {
            return;
        };
        self.capture = match report.result() {
            None => return,
            Some(Ok(())) => Recording::Saved,
            Some(Err(reason)) => {
                if let Some(notices) = previous {
                    notices.error(tr!(
                        capture.previous_failed,
                        port = self.port,
                        reason = reason
                    ));
                }
                Recording::Failed(tr!(capture.stopped, reason = reason).into())
            }
        };
    }

    fn request_close(&self) {
        self.close_requested.store(true, Ordering::Relaxed);
    }

    fn finished(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) enum ConnectionState {
    #[default]
    Closed,
    Opening,
    Open,
    Closing,
}

#[derive(Default)]
pub(super) struct Connection {
    state: ConnectionState,
    current: Option<SerialWorker>,
    finishing: Vec<SerialWorker>,
}

impl Connection {
    pub(super) fn state(&self) -> ConnectionState {
        self.state
    }

    pub(super) fn open<P: SerialIo>(
        &mut self,
        settings: PortSettings,
        preferences: &CapturePreferences,
        wake: Wake,
        open: impl FnOnce(serialport::SerialPortBuilder) -> serialport::Result<P> + Send + 'static,
    ) -> io::Result<()> {
        if self.state != ConnectionState::Closed {
            return Err(io::Error::other(tr!(serial.in_use)));
        }
        let worker = SerialWorker::spawn(settings, preferences, wake, open)?;
        if let Some(previous) = self.current.replace(worker) {
            self.finishing.push(previous);
        }
        self.state = ConnectionState::Opening;
        Ok(())
    }

    pub(super) fn request_close(&mut self) {
        if self.state == ConnectionState::Open {
            if let Some(worker) = &self.current {
                worker.request_close();
            }
            self.state = ConnectionState::Closing;
        }
    }

    pub(super) fn capture_error(&self) -> Option<&Arc<str>> {
        match &self.current.as_ref()?.capture {
            Recording::Failed(message) => Some(message),
            _ => None,
        }
    }

    pub(super) fn capturing(&self) -> bool {
        self.current
            .as_ref()
            .is_some_and(|w| matches!(w.capture, Recording::Pending(_)))
    }

    pub(super) fn send_unavailable(&self) -> Option<&'static str> {
        match self.state {
            ConnectionState::Closed => Some(tr!(serial.open_first)),
            ConnectionState::Opening => Some(tr!(serial.opening)),
            ConnectionState::Open => None,
            ConnectionState::Closing => Some(tr!(serial.closing)),
        }
    }

    pub(super) fn send(&self, bytes: Vec<u8>) -> Result<SendProgress, &'static str> {
        if let Some(reason) = self.send_unavailable() {
            return Err(reason);
        }
        let worker = self.current.as_ref().ok_or(tr!(serial.disconnected))?;
        let progress = SendProgress::default();
        let request = SendRequest {
            bytes,
            accepted: progress.0.clone(),
        };
        match worker.requests.try_send(request) {
            Ok(()) => Ok(progress),
            Err(flume::TrySendError::Full(_)) => Err(tr!(serial.queue_full)),
            Err(flume::TrySendError::Disconnected(_)) => Err(tr!(serial.disconnected)),
        }
    }

    pub(super) fn poll(
        &mut self,
        notices: &Notices,
        mut handle: impl FnMut(BackgroundEvent, ConnectionState),
    ) {
        self.finishing.retain_mut(|worker| {
            // Observe completion before checking the result to avoid racing the final write.
            let finished = worker.finished();
            worker.poll_capture(Some(notices));
            !finished
        });
        let Some(worker) = &mut self.current else {
            return;
        };
        let (mut events, connected) = worker.events.take();
        worker.poll_capture(None);
        if !connected
            && self.state != ConnectionState::Closed
            && !events
                .iter()
                .any(|e| matches!(e, BackgroundEvent::Closed(_)))
        {
            events.push_back(BackgroundEvent::Closed(Some(
                tr!(serial.worker_lost).to_owned(),
            )));
        }
        for event in events {
            let previous = self.state;
            match event {
                BackgroundEvent::Opened(ref port) => {
                    self.state = ConnectionState::Open;
                    if !matches!(worker.capture, Recording::Failed(_)) {
                        notices.info(tr!(serial.opened, port = port));
                    }
                }
                BackgroundEvent::Closed(_) => {
                    if previous == ConnectionState::Opening {
                        worker.capture = Recording::Disabled;
                    }
                    self.state = ConnectionState::Closed;
                }
                _ => {}
            }
            handle(event, previous);
        }
    }

    pub(super) fn shutdown(&mut self) {
        if let Some(worker) = &self.current {
            worker.request_close();
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while self
            .current
            .iter()
            .chain(&self.finishing)
            .any(|w| !w.finished())
        {
            if Instant::now() >= deadline {
                tracing::warn!("{}", tr!(serial.shutdown_timeout));
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

pub(super) trait SerialIo: Read + Write {
    fn input_ready(&self) -> io::Result<usize>;
    fn output_queued(&self) -> io::Result<u32>;
}

impl SerialIo for Box<dyn serialport::SerialPort> {
    fn input_ready(&self) -> io::Result<usize> {
        self.bytes_to_read()
            .map(|bytes| bytes as usize)
            .map_err(Into::into)
    }

    fn output_queued(&self) -> io::Result<u32> {
        self.bytes_to_write().map_err(Into::into)
    }
}

struct PendingWrite {
    bytes: Vec<u8>,
    offset: usize,
    accepted: Arc<AtomicUsize>,
    progress: Instant,
}

fn record_transfer(
    events: &EventSender,
    capture: &mut Option<CaptureSession>,
    direction: CaptureDirection,
    bytes: &[u8],
    transfer: Option<(u64, bool)>,
) -> bool {
    let time = Local::now();
    if let Some(capture) = capture {
        capture.record(
            direction,
            time,
            bytes,
            transfer.is_some_and(|(_, finished)| finished),
        );
    }
    events.data(direction, time, bytes, transfer)
}

fn read_available(
    port: &mut impl SerialIo,
    buffer: &mut [u8],
    events: &EventSender,
    capture: &mut Option<CaptureSession>,
) -> io::Result<usize> {
    let available = port.input_ready()?.min(buffer.len());
    if available == 0 {
        return Ok(0);
    }
    match port.read(&mut buffer[..available]) {
        Ok(count) => {
            if count != 0
                && !record_transfer(
                    events,
                    capture,
                    CaptureDirection::Rx,
                    &buffer[..count],
                    None,
                )
            {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            Ok(count)
        }
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::TimedOut | io::ErrorKind::Interrupted
            ) =>
        {
            Ok(0)
        }
        Err(error) => Err(error),
    }
}

fn communicate(
    port: &mut impl SerialIo,
    requests: &Receiver<SendRequest>,
    events: &EventSender,
    capture: &mut Option<CaptureSession>,
    close_requested: &AtomicBool,
    write_chunk: usize,
    output_stall_timeout: Duration,
) -> Option<String> {
    const POLL_INTERVAL: Duration = Duration::from_millis(2);
    const IDLE_POLL_INTERVAL: Duration = Duration::from_millis(6);
    const IDLE_AFTER: Duration = Duration::from_millis(500);
    const CLOSE_DRAIN_TIMEOUT: Duration = Duration::from_secs(1);

    let output_window = (write_chunk * 2) as u32;
    let mut buffer = [0; 1024];
    let mut pending: Option<PendingWrite> = None;
    let mut awaiting_drain: Option<Instant> = None;
    let mut closing = None;
    let mut closing_rx = 0;
    let mut last_io = Instant::now();
    static NEXT_TRANSFER: AtomicU64 = AtomicU64::new(0);
    let mut transfer = NEXT_TRANSFER.fetch_add(1, Ordering::Relaxed);
    loop {
        if let Some(capture) = capture.as_mut() {
            capture.flush_due();
        }
        if closing.is_none()
            && (close_requested.load(Ordering::Relaxed) || requests.is_disconnected())
        {
            pending = None;
            closing = Some(Instant::now());
            closing_rx = match port.input_ready() {
                Ok(bytes) => bytes,
                Err(error) => {
                    return Some(tr!(serial.close_input_failed, error = error));
                }
            };
        }

        let read = match read_available(port, &mut buffer, events, capture) {
            Ok(read) => read,
            Err(error) => {
                return Some(tr!(serial.read_failed, error = error));
            }
        };
        if read != 0 {
            last_io = Instant::now();
        }

        if let Some(closing) = closing {
            closing_rx = closing_rx.saturating_sub(read);
            match port.output_queued() {
                Ok(queued) => {
                    if queued == 0 {
                        if awaiting_drain.take().is_some() {
                            events.control(BackgroundEvent::SendDrained);
                        }
                        if closing_rx == 0 {
                            return None;
                        }
                    }
                    if closing.elapsed() >= CLOSE_DRAIN_TIMEOUT {
                        let remaining = tr!(
                            serial.close_timeout,
                            closing_rx = closing_rx,
                            queued = queued
                        );
                        return Some(remaining);
                    }
                }
                Err(error) => {
                    return Some(tr!(serial.close_output_failed, error = error));
                }
            }
            if read == 0 {
                std::thread::sleep(POLL_INTERVAL);
            }
            continue;
        }

        if let Some(accepted_at) = awaiting_drain {
            match port.output_queued() {
                Ok(0) => {
                    if !events.control(BackgroundEvent::SendDrained) {
                        return None;
                    }
                    awaiting_drain = None;
                }
                Ok(queued) if accepted_at.elapsed() >= output_stall_timeout => {
                    return Some(tr!(serial.drain_timeout, queued = queued));
                }
                Ok(_) => {
                    if read == 0 {
                        std::thread::sleep(POLL_INTERVAL);
                    }
                    continue;
                }
                Err(error) => return Some(tr!(serial.drain_failed, error = error)),
            }
        }

        if pending.is_none() {
            if let Ok(SendRequest { bytes, accepted }) = requests.try_recv() {
                pending = Some(PendingWrite {
                    bytes,
                    accepted,
                    offset: 0,
                    progress: Instant::now(),
                });
            }
        }
        if let Some(write) = pending.as_mut() {
            let queued = match port.output_queued() {
                Ok(queued) => queued,
                Err(error) => {
                    return Some(tr!(serial.output_failed, error = error));
                }
            };
            if queued < output_window {
                let size = write_chunk.min((output_window - queued) as usize);
                let end = (write.offset + size).min(write.bytes.len());
                let bytes = &write.bytes[write.offset..end];
                match port.write(bytes) {
                    Ok(0) => {
                        let error = io::Error::from(io::ErrorKind::WriteZero);
                        return Some(tr!(serial.write_failed, error = error));
                    }
                    Ok(count) => {
                        let bytes = &bytes[..count];
                        write.offset += count;
                        write.accepted.store(write.offset, Ordering::Relaxed);
                        write.progress = Instant::now();
                        last_io = write.progress;
                        let finished = write.offset == write.bytes.len();
                        if !record_transfer(
                            events,
                            capture,
                            CaptureDirection::Tx,
                            bytes,
                            Some((transfer, finished)),
                        ) {
                            return None;
                        }
                        if finished {
                            awaiting_drain = Some(write.progress);
                            pending = None;
                            transfer = NEXT_TRANSFER.fetch_add(1, Ordering::Relaxed);
                        }
                        continue;
                    }
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                    Err(error) => return Some(tr!(serial.write_failed, error = error)),
                }
            }
            if write.progress.elapsed() >= output_stall_timeout {
                return Some(tr!(serial.stalled).to_owned());
            }
        }
        if read == 0 {
            let idle = pending.is_none()
                && awaiting_drain.is_none()
                && last_io.elapsed() >= IDLE_AFTER
                && capture.is_none();
            std::thread::sleep(if idle {
                IDLE_POLL_INTERVAL
            } else {
                POLL_INTERVAL
            });
        }
    }
}

fn serve_port(
    port: Result<impl SerialIo, serialport::Error>,
    port_name: String,
    requests: Receiver<SendRequest>,
    events: EventSender,
    capture_config: Option<CapturePlan>,
    close_requested: &AtomicBool,
    write_chunk: usize,
) {
    let mut capture = None;
    let error = match port {
        Ok(mut port) => {
            if let Some(config) = capture_config {
                capture = config.start(&port_name);
            }
            if events.control(BackgroundEvent::Opened(port_name)) {
                communicate(
                    &mut port,
                    &requests,
                    &events,
                    &mut capture,
                    close_requested,
                    write_chunk,
                    OUTPUT_STALL_TIMEOUT,
                )
            } else {
                None
            }
        }
        Err(err) => Some(tr!(serial.open_failed, port = port_name, error = err)),
    };
    drop(requests);
    events.control(BackgroundEvent::Closed(error));
    if let Some(capture) = capture {
        capture.finish();
    }
}
