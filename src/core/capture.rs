use crate::core::config::CapturePreferences;
use crate::core::data_pipeline::incomplete_utf8_suffix;
use crate::core::events::Wake;
use chrono::{DateTime, Local};
use flume::{Receiver, Sender, TrySendError};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use xilink_i18n::tr;

#[cfg(test)]
mod tests;

const FREE_RESERVE: u64 = 256 * 1024 * 1024;
const CHECK_INTERVAL: Duration = Duration::from_secs(1);
const CHECK_BYTES: u64 = 1024 * 1024;
const DRAIN_TIMEOUT: Duration = Duration::from_secs(3);
const CHUNK_BYTES: usize = 16 * 1024;
const QUEUE_BATCHES: usize = 512;
const BATCH_BYTES: usize = 4 * 1024;
const BATCH_RECORDS: usize = 32;
const BATCH_DELAY: Duration = Duration::from_millis(5);
const FILE_BUFFER: usize = 128 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CaptureDirection {
    Rx,
    Tx,
}

impl CaptureDirection {
    fn text(self) -> &'static str {
        match self {
            Self::Rx => "RX",
            Self::Tx => "TX",
        }
    }

    fn file(self) -> usize {
        match self {
            Self::Rx => 0,
            Self::Tx => 1,
        }
    }
}

#[derive(Clone)]
struct CaptureRecord {
    direction: CaptureDirection,
    time: DateTime<Local>,
    bytes: Vec<u8>,
    end_of_send: bool,
}

impl CaptureRecord {
    fn continue_utf8(&mut self, bytes: &[u8]) -> usize {
        let start = self.bytes.len() - incomplete_utf8_suffix(&self.bytes);
        let original_len = self.bytes.len();
        for &byte in bytes {
            self.bytes.push(byte);
            match std::str::from_utf8(&self.bytes[start..]) {
                Ok(_) => break,
                Err(err) if err.error_len().is_none() => {}
                Err(_) => {
                    self.bytes.truncate(original_len);
                    break;
                }
            }
        }
        self.bytes.len() - original_len
    }
}

#[derive(Clone)]
pub(crate) struct CaptureReport(Arc<Completion>);

impl CaptureReport {
    fn new(wake: Wake) -> Self {
        Self(Arc::new(Completion {
            result: OnceLock::new(),
            interrupted: AtomicBool::new(false),
            wake,
        }))
    }

    pub(crate) fn result(&self) -> Option<&Result<(), String>> {
        self.0.result.get()
    }

    #[cfg(test)]
    pub(crate) fn mock() -> (Self, impl FnOnce(&str)) {
        let report = Self::new(Wake::default());
        let writer = report.0.clone();
        (report, move |reason| writer.error(reason))
    }
}

struct Completion {
    result: OnceLock<Result<(), String>>,
    interrupted: AtomicBool,
    wake: Wake,
}

impl Completion {
    fn publish(&self, result: Result<(), String>) {
        if self.result.set(result).is_ok() {
            if let Some(Err(reason)) = self.result.get() {
                tracing::warn!("{}", tr!(capture.failed, reason = reason));
            }
            self.wake.now();
        }
    }

    fn error(&self, reason: impl std::fmt::Display) {
        self.publish(Err(reason.to_string()));
    }
}

pub struct CaptureSession {
    sender: Option<Sender<Vec<CaptureRecord>>>,
    batch: Vec<CaptureRecord>,
    batch_bytes: usize,
    batch_since: Option<Instant>,
    completion: Receiver<()>,
    worker: Option<std::thread::JoinHandle<()>>,
    outcome: Arc<Completion>,
}

pub(crate) struct CapturePlan {
    preferences: CapturePreferences,
    report: CaptureReport,
}

impl CapturePlan {
    pub(crate) fn new(preferences: &CapturePreferences, wake: Wake) -> Option<Self> {
        preferences.enabled().then(|| Self {
            preferences: preferences.clone(),
            report: CaptureReport::new(wake),
        })
    }

    pub(crate) fn report(&self) -> CaptureReport {
        self.report.clone()
    }

    pub(crate) fn start(self, port: &str) -> Option<CaptureSession> {
        let Self {
            preferences,
            report,
        } = self;
        let port = port.to_owned();
        let (sender, records) = flume::bounded(QUEUE_BATCHES);
        let (complete, completion) = flume::bounded(1);
        let outcome = report.0;
        let worker_outcome = Arc::clone(&outcome);
        let worker = match std::thread::Builder::new()
            .name("serial-capture".to_owned())
            .spawn(move || {
                capture_worker(&preferences, &port, records, &worker_outcome);
                let _ = complete.send(());
            }) {
            Ok(worker) => worker,
            Err(err) => {
                outcome.error(tr!(capture.start_failed, error = err));
                return None;
            }
        };
        Some(CaptureSession {
            sender: Some(sender),
            batch: Vec::new(),
            batch_bytes: 0,
            batch_since: None,
            completion,
            worker: Some(worker),
            outcome,
        })
    }
}

impl CaptureSession {
    pub fn record(
        &mut self,
        direction: CaptureDirection,
        time: DateTime<Local>,
        bytes: &[u8],
        end_of_send: bool,
    ) {
        let mut chunks = bytes.chunks(CHUNK_BYTES);
        while let Some(chunk) = chunks.next() {
            if self.batch_bytes + chunk.len() > BATCH_BYTES {
                self.flush_batch();
            }
            if self.sender.is_none() {
                return;
            }
            self.batch_since.get_or_insert_with(Instant::now);
            self.batch_bytes += chunk.len();
            self.batch.push(CaptureRecord {
                direction,
                time,
                bytes: chunk.to_vec(),
                end_of_send: end_of_send && chunks.len() == 0,
            });
            if self.batch_bytes >= BATCH_BYTES || self.batch.len() == BATCH_RECORDS {
                self.flush_batch();
            }
        }
    }

    pub fn flush_due(&mut self) {
        if self
            .batch_since
            .is_some_and(|since| since.elapsed() >= BATCH_DELAY)
        {
            self.flush_batch();
        }
    }

    fn flush_batch(&mut self) {
        let Some(sender) = &self.sender else { return };
        if self.batch.is_empty() {
            return;
        }
        self.batch_since = None;
        self.batch_bytes = 0;
        match sender.try_send(std::mem::take(&mut self.batch)) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) => {
                self.outcome.interrupted.store(true, Ordering::Release);
                self.sender = None;
                self.outcome.error(tr!(capture.queue_full));
            }
            Err(TrySendError::Disconnected(_)) => {
                self.sender = None;
                self.outcome.error(tr!(capture.worker_stopped));
            }
        }
    }

    pub fn finish(self) {
        self.finish_with_timeout(DRAIN_TIMEOUT);
    }

    fn finish_with_timeout(mut self, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        if let Some(sender) = self.sender.take() {
            if !self.batch.is_empty()
                && sender
                    .send_deadline(std::mem::take(&mut self.batch), deadline)
                    .is_err()
            {
                self.outcome.interrupted.store(true, Ordering::Release);
                self.outcome.error(tr!(capture.submit_failed));
            }
        }
        match self.completion.recv_deadline(deadline) {
            Ok(()) => self.outcome.publish(Ok(())),
            Err(flume::RecvTimeoutError::Timeout) => {
                self.outcome.interrupted.store(true, Ordering::Release);
                self.outcome.error(tr!(capture.drain_timeout));
                // OS writes cannot be cancelled. The worker owns all remaining data
                // and the interrupted flag prevents publishing an incomplete segment.
                return;
            }
            Err(flume::RecvTimeoutError::Disconnected) => {
                self.outcome.error(tr!(capture.worker_lost))
            }
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[derive(Clone, Copy)]
struct CaptureModes {
    raw: bool,
    readable: bool,
}

struct CaptureLimits {
    segment_bytes: u64,
    segment_age: Duration,
    disk_reserve: u64,
}

impl From<&CapturePreferences> for CaptureLimits {
    fn from(preferences: &CapturePreferences) -> Self {
        Self {
            segment_bytes: u64::from(preferences.segment_size_mib.max(1)) * 1024 * 1024,
            segment_age: Duration::from_secs(
                u64::from(preferences.segment_duration_minutes.max(1)) * 60,
            ),
            disk_reserve: FREE_RESERVE,
        }
    }
}

fn capture_worker(
    preferences: &CapturePreferences,
    port: &str,
    records: Receiver<Vec<CaptureRecord>>,
    outcome: &Completion,
) {
    let directory = match preferences.prepare_directory().and_then(|base| {
        new_session_dir(&base, port).map_err(|error| {
            io::Error::new(
                error.kind(),
                tr!(capture.path_error, path = base.display(), error = error),
            )
        })
    }) {
        Ok(dir) => dir,
        Err(err) => {
            outcome.error(tr!(capture.prepare_failed, error = err));
            return;
        }
    };
    let modes = CaptureModes {
        raw: preferences.raw,
        readable: preferences.readable,
    };
    let result = run_capture(
        &directory,
        modes,
        preferences.into(),
        &records,
        outcome,
        &mut available_space,
    );
    if let Err(err) = result {
        outcome.error(tr!(
            capture.directory_error,
            error = err,
            path = directory.display()
        ));
    }
}

fn run_capture(
    directory: &Path,
    modes: CaptureModes,
    limits: CaptureLimits,
    records: &Receiver<Vec<CaptureRecord>>,
    outcome: &Completion,
    probe: &mut impl FnMut(&Path) -> io::Result<u64>,
) -> io::Result<()> {
    let mut writer = CaptureWriter::new(directory, modes, limits, Instant::now());
    writer.check_space(0, Instant::now(), probe)?;
    let mut maintenance = Instant::now() + CHECK_INTERVAL;
    let result = (|| {
        loop {
            let now = Instant::now();
            if now >= maintenance {
                writer.maintain(now, probe)?;
                maintenance = now + CHECK_INTERVAL;
            }
            match records.recv_deadline(maintenance) {
                Ok(batch) => {
                    for record in batch {
                        writer.write(&record, Instant::now(), probe)?;
                    }
                }
                Err(flume::RecvTimeoutError::Timeout) => {}
                Err(flume::RecvTimeoutError::Disconnected) => break,
            }
        }
        Ok(())
    })();
    if let Err(err) = result {
        let _ = writer.finish_segment(false);
        return Err(err);
    }
    writer.finish_segment(!outcome.interrupted.load(Ordering::Acquire))
}

fn new_session_dir(base: &Path, port: &str) -> io::Result<PathBuf> {
    static NEXT_SESSION: AtomicU64 = AtomicU64::new(0);
    let port: String = port
        .chars()
        .take(48)
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    fs::create_dir_all(base).map_err(|error| {
        if base.is_file() {
            io::Error::new(error.kind(), super::config::CAPTURE_PATH_IS_FILE)
        } else {
            error
        }
    })?;
    let time = Local::now().format("%Y%m%d_%H%M%S_%3f");
    loop {
        let sequence = NEXT_SESSION.fetch_add(1, Ordering::Relaxed);
        let path = base.join(format!("{time}_{port}_{}_{sequence}", std::process::id()));
        match fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(err),
        }
    }
}

struct CaptureWriter<'a> {
    directory: &'a Path,
    modes: CaptureModes,
    limits: CaptureLimits,
    files: [Option<CaptureFile>; 3],
    segment: u64,
    started: Instant,
    checked: Instant,
    bytes_since_check: u64,
    text: Vec<u8>,
    pending_text: Option<CaptureRecord>,
    last_write: Instant,
}

impl<'a> CaptureWriter<'a> {
    fn new(directory: &'a Path, modes: CaptureModes, limits: CaptureLimits, now: Instant) -> Self {
        Self {
            directory,
            modes,
            limits,
            files: [None, None, None],
            segment: 1,
            started: now,
            checked: now,
            bytes_since_check: 0,
            text: Vec::new(),
            pending_text: None,
            last_write: now,
        }
    }

    fn write(
        &mut self,
        record: &CaptureRecord,
        now: Instant,
        probe: &mut impl FnMut(&Path) -> io::Result<u64>,
    ) -> io::Result<()> {
        let raw_length = if self.modes.raw {
            record.bytes.len() as u64
        } else {
            0
        };
        let raw_file = record.direction.file();
        // Count the escaped form of any unfinished line now, so it always fits
        // in the same segment as its raw bytes, even if no more data arrives.
        let mut pending = self.prepare_text(record)?;
        if self.needs_rotation(now, raw_file, raw_length, self.text.len() as u64) {
            self.rotate(now)?;
            pending = self.prepare_text(record)?;
        }
        let text_length = self.text.len() as u64;
        if raw_length.max(text_length) > self.limits.segment_bytes {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                tr!(capture.record_too_large),
            ));
        }
        let has_records = self.has_records();
        if !has_records {
            self.started = now;
        }
        let incoming = raw_length + text_length;
        if !has_records
            || now.duration_since(self.checked) >= CHECK_INTERVAL
            || self.bytes_since_check + incoming >= CHECK_BYTES
        {
            self.check_space(incoming, now, probe)?;
        }
        if self.modes.raw {
            Self::write_file(
                &mut self.files[raw_file],
                self.directory,
                self.segment,
                raw_file,
                &record.bytes,
            )?;
        }
        let ready = pending
            .as_ref()
            .map_or(self.text.len(), |(offset, _)| *offset);
        if ready != 0 {
            Self::write_file(
                &mut self.files[2],
                self.directory,
                self.segment,
                2,
                &self.text[..ready],
            )?;
        }
        self.pending_text = pending.map(|(_, line)| line);
        self.last_write = now;
        self.bytes_since_check += raw_length + ready as u64;
        Ok(())
    }

    fn prepare_text(
        &mut self,
        record: &CaptureRecord,
    ) -> io::Result<Option<(usize, CaptureRecord)>> {
        self.text.clear();
        if !self.modes.readable {
            return Ok(None);
        }
        // Preview without consuming the previous line. Rotation can still put
        // this record in a different file and must then close that line first.
        let mut bytes = record.bytes.as_slice();
        if let Some(mut previous) = self.pending_text.clone() {
            if previous.direction == record.direction {
                let consumed = previous.continue_utf8(bytes);
                bytes = &bytes[consumed..];
            }
            encode_line(
                &mut self.text,
                previous.time,
                previous.direction,
                &previous.bytes,
            )?;
            if bytes.is_empty() {
                return Ok(
                    (!record.end_of_send && incomplete_utf8_suffix(&previous.bytes) != 0)
                        .then_some((0, previous)),
                );
            }
        }
        let offset = self.text.len();
        encode_line(&mut self.text, record.time, record.direction, bytes)?;
        if !record.end_of_send && incomplete_utf8_suffix(bytes) != 0 {
            return Ok(Some((
                offset,
                CaptureRecord {
                    bytes: bytes.to_vec(),
                    ..*record
                },
            )));
        }
        Ok(None)
    }

    fn has_records(&self) -> bool {
        self.pending_text.is_some() || self.files.iter().any(Option::is_some)
    }

    fn flush_pending_text(&mut self) -> io::Result<()> {
        let Some(record) = self.pending_text.take() else {
            return Ok(());
        };
        self.text.clear();
        encode_line(&mut self.text, record.time, record.direction, &record.bytes)?;
        self.bytes_since_check += self.text.len() as u64;
        Self::write_file(
            &mut self.files[2],
            self.directory,
            self.segment,
            2,
            &self.text,
        )
    }

    fn maintain(
        &mut self,
        now: Instant,
        probe: &mut impl FnMut(&Path) -> io::Result<u64>,
    ) -> io::Result<()> {
        if !self.has_records() {
            return Ok(());
        }
        self.check_space(0, now, probe)?;
        if now.duration_since(self.started) >= self.limits.segment_age {
            return self.rotate(now);
        }
        // A final binary RX byte can look like the start of a UTF-8 character.
        // Do not leave the last read unwritten while the device is idle.
        if now.duration_since(self.last_write) >= CHECK_INTERVAL {
            self.flush_pending_text()?;
        }
        for file in self.files.iter_mut().flatten() {
            file.output.flush()?;
        }
        Ok(())
    }

    fn needs_rotation(
        &self,
        now: Instant,
        raw_file: usize,
        raw_length: u64,
        text_length: u64,
    ) -> bool {
        self.has_records()
            && (now.duration_since(self.started) >= self.limits.segment_age
                || self.file_length(raw_file) + raw_length > self.limits.segment_bytes
                || self.file_length(2) + text_length > self.limits.segment_bytes)
    }

    fn rotate(&mut self, now: Instant) -> io::Result<()> {
        self.finish_segment(true)?;
        self.segment += 1;
        self.started = now;
        Ok(())
    }

    fn file_length(&self, index: usize) -> u64 {
        self.files[index].as_ref().map_or(0, |file| file.length)
    }

    fn check_space(
        &mut self,
        incoming: u64,
        now: Instant,
        probe: &mut impl FnMut(&Path) -> io::Result<u64>,
    ) -> io::Result<()> {
        let free = probe(self.directory).map_err(|err| {
            io::Error::new(err.kind(), tr!(capture.space_check_failed, error = err))
        })?;
        if free < self.limits.disk_reserve.saturating_add(incoming) {
            return Err(io::Error::new(
                io::ErrorKind::StorageFull,
                tr!(capture.disk_full),
            ));
        }
        self.checked = now;
        self.bytes_since_check = 0;
        Ok(())
    }

    fn write_file(
        file: &mut Option<CaptureFile>,
        directory: &Path,
        segment: u64,
        index: usize,
        bytes: &[u8],
    ) -> io::Result<()> {
        if file.is_none() {
            let suffix = ["-rx.bin", "-tx.bin", ".log"][index];
            let name = format!("{segment:06}{suffix}");
            let temporary = directory.join(format!("{name}.partial"));
            let output = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temporary)?;
            *file = Some(CaptureFile {
                destination: directory.join(name),
                temporary,
                output: BufWriter::with_capacity(FILE_BUFFER, output),
                length: 0,
            });
        }
        let file = file.as_mut().expect("capture file is open");
        file.output.write_all(bytes)?;
        file.length += bytes.len() as u64;
        Ok(())
    }

    fn finish_segment(&mut self, complete: bool) -> io::Result<()> {
        let mut result = self.flush_pending_text();
        let complete = complete && result.is_ok();
        for file in std::mem::take(&mut self.files).into_iter().flatten() {
            if let Err(err) = file.finish(complete) {
                if result.is_ok() {
                    result = Err(err);
                }
            }
        }
        result
    }
}

struct CaptureFile {
    destination: PathBuf,
    temporary: PathBuf,
    output: BufWriter<File>,
    length: u64,
}

impl CaptureFile {
    fn finish(mut self, complete: bool) -> io::Result<()> {
        self.output.flush()?;
        self.output.get_ref().sync_all()?;
        drop(self.output);
        if complete {
            fs::rename(self.temporary, self.destination)?;
        }
        Ok(())
    }
}

fn encode_line(
    output: &mut Vec<u8>,
    time: DateTime<Local>,
    direction: CaptureDirection,
    bytes: &[u8],
) -> io::Result<()> {
    write!(
        output,
        "[{}] {} ",
        time.format("%Y-%m-%d %H:%M:%S%.3f"),
        direction.text()
    )?;
    for chunk in bytes.utf8_chunks() {
        for ch in chunk.valid().chars() {
            match ch {
                '\\' => output.extend_from_slice(b"\\\\"),
                '\r' => output.extend_from_slice(b"\\r"),
                '\n' => output.extend_from_slice(b"\\n"),
                '\t' => output.extend_from_slice(b"\\t"),
                ch if ch.is_control()
                    || matches!(ch, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}') =>
                {
                    let mut bytes = [0; 4];
                    escape_hex(output, ch.encode_utf8(&mut bytes).as_bytes());
                }
                ch => {
                    let mut bytes = [0; 4];
                    output.extend_from_slice(ch.encode_utf8(&mut bytes).as_bytes());
                }
            }
        }
        escape_hex(output, chunk.invalid());
    }
    output.push(b'\n');
    Ok(())
}

fn escape_hex(output: &mut Vec<u8>, bytes: &[u8]) {
    const DIGITS: &[u8; 16] = b"0123456789ABCDEF";
    for &byte in bytes {
        output.extend_from_slice(&[
            b'\\',
            b'x',
            DIGITS[(byte >> 4) as usize],
            DIGITS[(byte & 15) as usize],
        ]);
    }
}

#[cfg(windows)]
fn available_space(path: &Path) -> io::Result<u64> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDiskFreeSpaceExW(
            path: *const u16,
            available: *mut u64,
            total: *mut u64,
            free: *mut u64,
        ) -> i32;
    }
    let name: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut available = 0;
    if unsafe {
        GetDiskFreeSpaceExW(
            name.as_ptr(),
            &mut available,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(available)
}

#[cfg(unix)]
fn available_space(path: &Path) -> io::Result<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes())?;
    let mut info = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    if unsafe { libc::statvfs(path.as_ptr(), info.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let info = unsafe { info.assume_init() };
    Ok((u128::from(info.f_bavail) * u128::from(info.f_frsize)).min(u128::from(u64::MAX)) as u64)
}

#[cfg(not(any(windows, unix)))]
fn available_space(_: &Path) -> io::Result<u64> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        tr!(capture.space_unsupported),
    ))
}
