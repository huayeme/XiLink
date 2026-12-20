use crate::core::config::CapturePreferences;
use crate::core::data_pipeline::incomplete_utf8_suffix;
use crate::core::events::Wake;
use chrono::{DateTime, Local};
use flume::{Receiver, Sender, TrySendError};
use std::fs::{self, File};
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
        preferences.readable.then(|| Self {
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

    pub(crate) fn flush_batch(&mut self) {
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
    let result = run_capture(
        &directory,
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
    limits: CaptureLimits,
    records: &Receiver<Vec<CaptureRecord>>,
    outcome: &Completion,
    probe: &mut impl FnMut(&Path) -> io::Result<u64>,
) -> io::Result<()> {
    let mut writer = CaptureWriter::new(directory, limits, Instant::now());
    writer.check_space(0, Instant::now(), probe)?;
    let result = (|| {
        loop {
            let batch = if let Some(deadline) = writer.deadline() {
                let now = Instant::now();
                if now >= deadline {
                    writer.maintain(now)?;
                    continue;
                }
                match records.recv_deadline(deadline) {
                    Ok(batch) => batch,
                    Err(flume::RecvTimeoutError::Timeout) => continue,
                    Err(flume::RecvTimeoutError::Disconnected) => break,
                }
            } else {
                let Ok(batch) = records.recv() else { break };
                batch
            };
            for record in batch {
                writer.write(&record, Instant::now(), probe)?;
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
    limits: CaptureLimits,
    file: Option<CaptureFile>,
    started: Instant,
    checked: Instant,
    bytes_since_check: u64,
    text: Vec<u8>,
    pending_text: Option<CaptureRecord>,
    flush_at: Option<Instant>,
    last_partial: Instant,
}

impl<'a> CaptureWriter<'a> {
    fn new(directory: &'a Path, limits: CaptureLimits, now: Instant) -> Self {
        Self {
            directory,
            limits,
            file: None,
            started: now,
            checked: now,
            bytes_since_check: 0,
            text: Vec::new(),
            pending_text: None,
            flush_at: None,
            last_partial: now,
        }
    }

    fn write(
        &mut self,
        record: &CaptureRecord,
        now: Instant,
        probe: &mut impl FnMut(&Path) -> io::Result<u64>,
    ) -> io::Result<()> {
        // Include any held UTF-8 suffix in the size check before accepting a record.
        let mut pending = self.prepare_text(record)?;
        if self.file.as_ref().is_some_and(|file| {
            now.duration_since(self.started) >= self.limits.segment_age
                || file.length + self.text.len() as u64 > self.limits.segment_bytes
        }) {
            self.finish_segment(true)?;
            pending = self.prepare_text(record)?;
        }
        let text_length = self.text.len() as u64;
        if text_length > self.limits.segment_bytes {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                tr!(capture.record_too_large),
            ));
        }
        if self.file.is_none()
            || now.duration_since(self.checked) >= CHECK_INTERVAL
            || self.bytes_since_check + text_length >= CHECK_BYTES
        {
            self.check_space(text_length, now, probe)?;
        }
        if self.file.is_none() {
            self.file = Some(CaptureFile::create(self.directory, record.time)?);
            self.started = now;
        }
        let ready = pending
            .as_ref()
            .map_or(self.text.len(), |(offset, _)| *offset);
        if ready != 0 {
            self.write_bytes(ready)?;
        }
        self.pending_text = pending.map(|(_, line)| line);
        self.flush_at.get_or_insert(now + CHECK_INTERVAL);
        if self.pending_text.is_some() {
            self.last_partial = now;
        }
        Ok(())
    }

    fn prepare_text(
        &mut self,
        record: &CaptureRecord,
    ) -> io::Result<Option<(usize, CaptureRecord)>> {
        self.text.clear();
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

    fn write_bytes(&mut self, length: usize) -> io::Result<()> {
        let file = self.file.as_mut().expect("record has an active segment");
        file.output.write_all(&self.text[..length])?;
        file.length += length as u64;
        self.bytes_since_check += length as u64;
        Ok(())
    }

    fn flush_pending_text(&mut self) -> io::Result<()> {
        let Some(record) = self.pending_text.take() else {
            return Ok(());
        };
        self.text.clear();
        encode_line(&mut self.text, record.time, record.direction, &record.bytes)?;
        self.write_bytes(self.text.len())
    }

    fn deadline(&self) -> Option<Instant> {
        self.file.as_ref()?;
        let rotation = self.started + self.limits.segment_age;
        Some(self.flush_at.map_or(rotation, |flush| rotation.min(flush)))
    }

    fn maintain(&mut self, now: Instant) -> io::Result<()> {
        if now.duration_since(self.started) >= self.limits.segment_age {
            return self.finish_segment(true);
        }
        if now.duration_since(self.last_partial) >= CHECK_INTERVAL {
            self.flush_pending_text()?;
        }
        self.flush_at = self
            .pending_text
            .as_ref()
            .map(|_| self.last_partial + CHECK_INTERVAL);
        if let Some(file) = &mut self.file {
            file.output.flush()?;
        }
        Ok(())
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

    fn finish_segment(&mut self, complete: bool) -> io::Result<()> {
        self.flush_pending_text()?;
        self.flush_at = None;
        if let Some(file) = self.file.take() {
            file.finish(complete)?;
        }
        Ok(())
    }
}

struct CaptureFile {
    temporary: PathBuf,
    stamp: String,
    suffix: u64,
    output: BufWriter<File>,
    length: u64,
}

impl CaptureFile {
    fn filename(stamp: &str, suffix: u64) -> String {
        if suffix == 0 {
            format!("{stamp}.log")
        } else {
            format!("{stamp}_{suffix}.log")
        }
    }

    fn create(directory: &Path, time: DateTime<Local>) -> io::Result<Self> {
        let stamp = time.format("%Y%m%d_%H%M%S_%3f").to_string();
        let mut suffix = 0;
        loop {
            let destination = directory.join(Self::filename(&stamp, suffix));
            let temporary = destination.with_extension("log.partial");
            if !destination.try_exists()? {
                match File::options()
                    .write(true)
                    .create_new(true)
                    .open(&temporary)
                {
                    Ok(file) => {
                        return Ok(Self {
                            temporary,
                            stamp,
                            suffix,
                            output: BufWriter::with_capacity(FILE_BUFFER, file),
                            length: 0,
                        })
                    }
                    Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(err) => return Err(err),
                }
            }
            suffix += 1;
        }
    }

    fn finish(mut self, complete: bool) -> io::Result<()> {
        self.output.flush()?;
        self.output.get_ref().sync_all()?;
        drop(self.output);
        if !complete {
            return Ok(());
        }
        // A new file may have appeared while this segment was being written.
        loop {
            let destination = self
                .temporary
                .with_file_name(Self::filename(&self.stamp, self.suffix));
            match publish_log(&self.temporary, &destination) {
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => self.suffix += 1,
                result => return result,
            }
        }
    }
}

#[cfg(windows)]
fn publish_log(temporary: &Path, destination: &Path) -> io::Result<()> {
    use windows::core::HSTRING;
    use windows::Win32::Foundation::WIN32_ERROR;
    use windows::Win32::Storage::FileSystem::MoveFileW;

    let source = HSTRING::from(temporary.as_os_str());
    let target = HSTRING::from(destination.as_os_str());
    // MoveFileW never replaces an existing destination.
    unsafe { MoveFileW(&source, &target) }.map_err(|error| match WIN32_ERROR::from_error(&error) {
        Some(code) => io::Error::from_raw_os_error(code.0 as i32),
        None => io::Error::other(error),
    })
}

#[cfg(not(windows))]
fn publish_log(temporary: &Path, destination: &Path) -> io::Result<()> {
    fs::hard_link(temporary, destination)?;
    fs::remove_file(temporary)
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
