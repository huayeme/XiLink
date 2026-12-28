use super::records::traffic::{Sample, Traffic};
use crate::core::capture::{CaptureDirection, CapturePlan, CaptureReport, CaptureSession};
use crate::core::config::CapturePreferences;
use crate::core::events::{Notices, Wake};
use chrono::{DateTime, Local};
use flume::{Receiver, Sender};
use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};
use xilink_i18n::tr;

#[cfg(windows)]
use crate::core::signal::Signal;
#[cfg(windows)]
mod windows;
#[cfg(all(windows, not(test)))]
pub(super) use windows::open_device;
#[cfg(unix)]
mod unix;
#[cfg(all(unix, not(test)))]
pub(super) use unix::open_device;
#[cfg(unix)]
use unix::Signal;

pub(super) const DISPLAY_QUEUE_PACKETS: usize = setting!(serial.display_queue_packets);
const DISPLAY_QUEUE_BYTES: usize = setting!(serial.display_queue_kib) * 1024;
const DISPLAY_BATCH_DELAY: Duration = Duration::from_millis(setting!(serial.display_batch_ms));
const OUTPUT_STALL_TIMEOUT: Duration = Duration::from_millis(setting!(serial.stall_ms));

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(super) use tests::open_device;

#[derive(Default)]
enum WriteStart {
    #[default]
    Queued,
    Cancelled,
    TimedOut,
    Writing(Instant),
}

#[derive(Default)]
struct SendState {
    accepted: AtomicUsize,
    start: Mutex<WriteStart>,
    control: Weak<Control>,
}

impl SendState {
    // Stop, first write and timeout compete for the same queued request.
    // Commit the outcome before publishing the event, without locking across I/O.
    fn prepare_write(&self, writable: bool, now: Instant, stalled: bool) -> bool {
        let mut start = self.start.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(*start, WriteStart::Cancelled) {
            return false;
        }
        if writable {
            // An interrupted first write with no bytes accepted can be retried.
            *start = WriteStart::Writing(now);
        } else if stalled {
            *start = WriteStart::TimedOut;
        }
        true
    }
}

#[derive(Clone, Default)]
pub(super) struct SendProgress(Arc<SendState>);

impl SendProgress {
    pub(super) fn accepted(&self) -> usize {
        self.0.accepted.load(Ordering::Relaxed)
    }

    pub(super) fn started_at(&self) -> Option<Instant> {
        match *self.0.start.lock().unwrap_or_else(|e| e.into_inner()) {
            WriteStart::Writing(at) => Some(at),
            _ => None,
        }
    }

    pub(super) fn cancel_if_unstarted(&self) -> bool {
        {
            let mut start = self.0.start.lock().unwrap_or_else(|e| e.into_inner());
            if !matches!(*start, WriteStart::Queued) {
                return false;
            }
            *start = WriteStart::Cancelled;
        }
        if let Some(control) = self.0.control.upgrade() {
            control.signal.notify();
        }
        true
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum SendOrigin {
    #[default]
    Manual,
    Scheduled(u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SendError {
    QueueFull,
    Unavailable(&'static str),
}

impl SendError {
    pub(super) fn message(self) -> &'static str {
        match self {
            Self::QueueFull => tr!(serial.queue_full),
            Self::Unavailable(reason) => reason,
        }
    }
}

pub(super) struct SendRequest {
    pub(super) bytes: Vec<u8>,
    state: Arc<SendState>,
    origin: SendOrigin,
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
    SendDrained(SendOrigin),
    SendFailed(SendOrigin, String),
}

#[derive(Default)]
struct EventQueue {
    traffic: Option<Traffic>,
    events: VecDeque<BackgroundEvent>,
    data_bytes: usize,
    connected: bool,
}

#[derive(Default)]
pub(super) struct EventReceiver(Arc<Mutex<EventQueue>>);

impl EventReceiver {
    pub(super) fn take(&self) -> (VecDeque<BackgroundEvent>, bool, Option<Sample>) {
        let mut queue = self.0.lock().unwrap_or_else(|err| err.into_inner());
        queue.data_bytes = 0;
        let sample = queue
            .traffic
            .as_ref()
            .map(|traffic| traffic.sample(Instant::now()));
        (std::mem::take(&mut queue.events), queue.connected, sample)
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
            BackgroundEvent::Opened(_)
                | BackgroundEvent::Closed(_)
                | BackgroundEvent::SendDrained(_)
                | BackgroundEvent::SendFailed(_, _)
        ));
        self.update(Duration::ZERO, |queue| {
            if matches!(event, BackgroundEvent::Opened(_)) {
                queue.traffic = Some(Traffic::new(Instant::now()));
            }
            queue.events.push_back(event)
        })
    }

    pub(super) fn data(
        &self,
        direction: CaptureDirection,
        time: DateTime<Local>,
        bytes: &[u8],
        transfer: Option<(u64, bool)>,
    ) -> bool {
        self.update(DISPLAY_BATCH_DELAY, |queue| {
            if let Some(traffic) = &mut queue.traffic {
                traffic.record(Instant::now(), direction, bytes.len());
            }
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
    pub(super) flow_control: serialport::FlowControl,
    pub(super) dtr: bool,
    pub(super) manual_rts: bool,
}

impl PortSettings {
    fn timeout(&self) -> Duration {
        const _: () = assert!(setting!(serial.timeout_min_ms) <= setting!(serial.timeout_max_ms));
        Duration::from_millis(
            (12_000u64.div_ceil(u64::from(self.baud_rate)) + setting!(serial.timeout_margin_ms))
                .clamp(
                    setting!(serial.timeout_min_ms),
                    setting!(serial.timeout_max_ms),
                ),
        )
    }

    #[cfg(any(test, unix))]
    fn builder(&self) -> serialport::SerialPortBuilder {
        serialport::new(&self.name, self.baud_rate)
            .data_bits(self.data_bits)
            .parity(self.parity)
            .stop_bits(self.stop_bits)
            .flow_control(self.flow_control)
            .timeout(self.timeout())
    }
}

struct Control {
    closing: AtomicBool,
    signal: Signal,
}

impl Control {
    fn new() -> io::Result<Self> {
        Ok(Self {
            closing: AtomicBool::new(false),
            signal: Signal::new(false)?,
        })
    }

    fn close(&self) {
        self.closing.store(true, Ordering::Release);
        self.signal.notify();
    }
}

enum Recording {
    Disabled,
    Pending(CaptureReport),
    Failed { reason: String, reported: bool },
    Saved,
}

struct SerialWorker {
    port: String,
    capture: Recording,
    control: Arc<Control>,
    requests: Sender<SendRequest>,
    events: EventReceiver,
    completion: Receiver<()>,
}

impl SerialWorker {
    fn spawn<P: SerialIo>(
        settings: PortSettings,
        preferences: &CapturePreferences,
        wake: Wake,
        open: impl FnOnce(&PortSettings) -> serialport::Result<P> + Send + 'static,
    ) -> io::Result<Self> {
        let write_chunk = (settings.baud_rate / setting!(serial.write_baud_divisor))
            .clamp(1, setting!(serial.write_chunk_bytes)) as usize;
        let (requests, worker_requests) = flume::bounded(setting!(serial.send_queue));
        let (worker_events, events) = event_channel(wake.clone());
        let control = Arc::new(Control::new()?);
        let worker_control = Arc::clone(&control);
        let (done, completion) = flume::bounded::<()>(0);
        let finished = wake.clone();
        let capture = CapturePlan::new(preferences, wake);
        let status = capture.as_ref().map_or(Recording::Disabled, |plan| {
            Recording::Pending(plan.report())
        });
        let port = settings.name.clone();
        std::thread::Builder::new()
            .name(concat!(env!("CARGO_PKG_NAME"), "-serial").to_owned())
            .spawn(move || {
                serve_port(
                    open(&settings),
                    settings.name,
                    worker_requests,
                    worker_events,
                    capture,
                    &worker_control,
                    write_chunk,
                );
                drop(done);
                finished.now();
            })?;

        Ok(Self {
            port,
            capture: status,
            control,
            requests,
            events,
            completion,
        })
    }

    fn poll_capture(&mut self) {
        let Recording::Pending(report) = &self.capture else {
            return;
        };
        self.capture = match report.result() {
            None => return,
            Some(Ok(())) => Recording::Saved,
            Some(Err(reason)) => Recording::Failed {
                reason: reason.clone(),
                reported: false,
            },
        };
    }

    fn poll_retired_capture(&mut self, notices: &Notices) {
        self.poll_capture();
        // Reconnect can retire a worker between polling and drawing the bar.
        if let Recording::Failed { reason, reported } = &mut self.capture {
            if !*reported {
                notices.error(tr!(
                    capture.previous_failed,
                    port = self.port,
                    reason = reason
                ));
                *reported = true;
            }
        }
    }

    fn request_close(&self) {
        self.control.close();
    }

    fn finished(&self) -> bool {
        self.completion.is_disconnected()
    }
}

impl Drop for SerialWorker {
    fn drop(&mut self) {
        self.control.close();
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
    // Taken under the same lock as the batch, valid only until the next poll.
    sample: Option<Sample>,
    current: Option<SerialWorker>,
    finishing: Vec<SerialWorker>,
}

impl Connection {
    pub(super) fn idle(&self) -> bool {
        self.state == ConnectionState::Closed
            && self
                .current
                .iter()
                .chain(&self.finishing)
                .all(SerialWorker::finished)
    }

    pub(super) fn state(&self) -> ConnectionState {
        self.state
    }

    pub(super) fn connected(&self) -> bool {
        matches!(self.state, ConnectionState::Open | ConnectionState::Closing)
    }

    pub(super) fn sample(&self) -> Option<Sample> {
        self.sample
    }

    pub(super) fn open<P: SerialIo>(
        &mut self,
        settings: PortSettings,
        preferences: &CapturePreferences,
        wake: Wake,
        open: impl FnOnce(&PortSettings) -> serialport::Result<P> + Send + 'static,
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

    #[cfg(test)]
    pub(super) fn capture_error(&self) -> Option<&str> {
        match &self.current.as_ref()?.capture {
            Recording::Failed { reason, .. } => Some(reason),
            _ => None,
        }
    }

    pub(super) fn present_capture_error(&mut self) -> Option<&str> {
        let Recording::Failed { reason, reported } = &mut self.current.as_mut()?.capture else {
            return None;
        };
        *reported = true;
        Some(reason)
    }

    #[cfg(test)]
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
        self.try_send(bytes, SendOrigin::Manual)
            .map_err(SendError::message)
    }

    pub(super) fn try_send(
        &self,
        bytes: Vec<u8>,
        origin: SendOrigin,
    ) -> Result<SendProgress, SendError> {
        if let Some(reason) = self.send_unavailable() {
            return Err(SendError::Unavailable(reason));
        }
        let worker = self
            .current
            .as_ref()
            .ok_or(SendError::Unavailable(tr!(serial.disconnected)))?;
        let progress = SendProgress(Arc::new(SendState {
            control: Arc::downgrade(&worker.control),
            ..Default::default()
        }));
        let request = SendRequest {
            bytes,
            state: progress.0.clone(),
            origin,
        };
        match worker.requests.try_send(request) {
            Ok(()) => {
                worker.control.signal.notify();
                Ok(progress)
            }
            Err(flume::TrySendError::Full(_)) => Err(SendError::QueueFull),
            Err(flume::TrySendError::Disconnected(_)) => {
                Err(SendError::Unavailable(tr!(serial.disconnected)))
            }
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
            worker.poll_retired_capture(notices);
            !finished
        });
        let Some(worker) = &mut self.current else {
            return;
        };
        let (mut events, connected, sample) = worker.events.take();
        worker.poll_capture();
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
                    tracing::debug!(target: "serial", "{}", tr!(serial.opened, port = port));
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
        self.sample = if self.connected() { sample } else { None };
    }

    pub(super) fn shutdown(&mut self) {
        if let Some(worker) = &self.current {
            worker.request_close();
        }
        let deadline = Instant::now() + Duration::from_millis(setting!(serial.exit_ms));
        for worker in self.current.iter().chain(&self.finishing) {
            if matches!(
                worker.completion.recv_deadline(deadline),
                Err(flume::RecvTimeoutError::Timeout)
            ) {
                tracing::warn!("{}", tr!(serial.shutdown_timeout));
                break;
            }
        }
    }
}

pub(super) trait SerialIo: Read + Write {
    fn input_ready(&self) -> io::Result<usize>;
    fn output_queued(&self) -> io::Result<u32>;
    fn wait(&self, signal: &Signal, deadline: Option<Instant>) -> io::Result<()>;
}

struct PendingWrite {
    transfer: u64,
    bytes: Vec<u8>,
    offset: usize,
    state: Arc<SendState>,
    origin: SendOrigin,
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
        capture.record(direction, time, bytes, transfer);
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
    control: &Control,
    write_chunk: usize,
    output_stall_timeout: Duration,
) -> Option<String> {
    const CLOSE_DRAIN_TIMEOUT: Duration = Duration::from_millis(setting!(serial.close_drain_ms));

    let output_window = (write_chunk * setting!(serial.output_window_chunks)) as u32;
    let mut buffer = [0; setting!(serial.read_bytes)];
    let mut pending: Option<PendingWrite> = None;
    let mut awaiting_drain: Option<(Instant, SendOrigin)> = None;
    let mut closing = None;
    let mut closing_rx = 0;
    static NEXT_TRANSFER: AtomicU64 = AtomicU64::new(0);
    loop {
        if let Some(capture) = capture.as_mut() {
            capture.flush_due();
        }
        if closing.is_none()
            && (control.closing.load(Ordering::Acquire) || requests.is_disconnected())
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
        let mut wait = |port: &dyn SerialIo, deadline| {
            if read == 0 {
                if let Some(capture) = capture.as_mut() {
                    capture.flush_batch();
                }
                if let Err(error) = port.wait(&control.signal, deadline) {
                    return Some(tr!(serial.wait_failed, error = error));
                }
            }
            None
        };

        if let Some(closing) = closing {
            closing_rx = closing_rx.saturating_sub(read);
            match port.output_queued() {
                Ok(queued) => {
                    if queued == 0 {
                        if let Some((_, origin)) = awaiting_drain.take() {
                            events.control(BackgroundEvent::SendDrained(origin));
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
            if let Some(error) = wait(port, Some(closing + CLOSE_DRAIN_TIMEOUT)) {
                return Some(error);
            }
            continue;
        }

        if let Some((accepted_at, origin)) = awaiting_drain {
            match port.output_queued() {
                Ok(0) => {
                    if !events.control(BackgroundEvent::SendDrained(origin)) {
                        return None;
                    }
                    awaiting_drain = None;
                }
                Ok(queued) if accepted_at.elapsed() >= output_stall_timeout => {
                    awaiting_drain = None;
                    if !events.control(BackgroundEvent::SendFailed(
                        origin,
                        tr!(serial.drain_timeout, queued = queued),
                    )) {
                        return None;
                    }
                    continue;
                }
                Ok(_) => {
                    if let Some(error) = wait(port, Some(accepted_at + output_stall_timeout)) {
                        return Some(error);
                    }
                    continue;
                }
                Err(error) => return Some(tr!(serial.drain_failed, error = error)),
            }
        }

        if pending.is_none() {
            if let Ok(SendRequest {
                bytes,
                state,
                origin,
            }) = requests.try_recv()
            {
                pending = Some(PendingWrite {
                    transfer: NEXT_TRANSFER.fetch_add(1, Ordering::Relaxed),
                    bytes,
                    state,
                    origin,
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
            // Stop can arrive after dequeue or while waiting for driver capacity.
            // Once any byte is accepted, finish the frame to preserve its boundaries.
            let now = Instant::now();
            let stalled = now.duration_since(write.progress) >= output_stall_timeout;
            if write.offset == 0
                && matches!(write.origin, SendOrigin::Scheduled(_))
                && !write
                    .state
                    .prepare_write(queued < output_window, now, stalled)
            {
                pending = None;
                // A restarted run may be waiting for queue space with no timer due.
                events.wake.now();
                continue;
            }
            if queued < output_window {
                let size = write_chunk.min((output_window - queued) as usize);
                let end = (write.offset + size).min(write.bytes.len());
                let bytes = &write.bytes[write.offset..end];
                match port.write(bytes) {
                    Ok(0) => {}
                    Ok(count) => {
                        let bytes = &bytes[..count];
                        write.offset += count;
                        write.state.accepted.store(write.offset, Ordering::Relaxed);
                        write.progress = Instant::now();
                        let finished = write.offset == write.bytes.len();
                        if !record_transfer(
                            events,
                            capture,
                            CaptureDirection::Tx,
                            bytes,
                            Some((write.transfer, finished)),
                        ) {
                            return None;
                        }
                        if finished {
                            awaiting_drain = Some((write.progress, write.origin));
                            pending = None;
                        }
                        continue;
                    }
                    Err(error)
                        if error.kind() == io::ErrorKind::Interrupted
                            && write.progress.elapsed() < output_stall_timeout =>
                    {
                        continue
                    }
                    Err(error)
                        if matches!(
                            error.kind(),
                            io::ErrorKind::TimedOut
                                | io::ErrorKind::WriteZero
                                | io::ErrorKind::Interrupted
                        ) => {}
                    Err(error) => return Some(tr!(serial.write_failed, error = error)),
                }
            } else if !stalled {
                if let Some(error) = wait(port, Some(write.progress + output_stall_timeout)) {
                    return Some(error);
                }
                continue;
            }
            let origin = write.origin;
            pending = None;
            if !events.control(BackgroundEvent::SendFailed(
                origin,
                tr!(serial.stalled).to_owned(),
            )) {
                return None;
            }
            continue;
        }
        if let Some(error) = wait(port, None) {
            return Some(error);
        }
    }
}

fn serve_port(
    port: Result<impl SerialIo, serialport::Error>,
    port_name: String,
    requests: Receiver<SendRequest>,
    events: EventSender,
    capture_config: Option<CapturePlan>,
    control: &Control,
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
                    control,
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
