use super::{AppConfig, ConfigFile, ConfigStore, Subscription};
use crate::core::events::Wake;
use std::sync::Arc;
use std::time::{Duration, Instant};
use xilink_i18n::tr;

const SAVE_DEBOUNCE: Duration = Duration::from_millis(setting!(settings.save_delay_ms));
const EXIT_SAVE_TIMEOUT: Duration = Duration::from_millis(setting!(settings.exit_save_ms));
const INTERRUPTED: &str = tr!(config.worker_lost);

pub(crate) struct Persistence {
    changes: Subscription,
    file: Option<Arc<ConfigFile>>,
    load_error: Option<String>,
    saver: ConfigSaver,
}

impl Persistence {
    pub(crate) fn ready_for_restart(&self) -> bool {
        self.failure().is_none()
            && self.saver.changed_at.is_none()
            && self.saver.in_flight.is_none()
    }

    pub(super) fn new(changes: Subscription, file: Result<ConfigFile, String>) -> Self {
        let (file, load_error) = match file {
            Ok(file) => (Some(Arc::new(file)), None),
            Err(error) => {
                let warning = tr!(config.load_warning, error = error);
                tracing::warn!(target: "config", "{warning}");
                (None, Some(warning))
            }
        };
        Self {
            changes,
            file,
            load_error,
            saver: ConfigSaver::default(),
        }
    }

    pub(crate) fn failure(&self) -> Option<&str> {
        self.load_error.as_deref().or_else(|| self.saver.failure())
    }

    fn observe(&mut self) {
        if self.changes.take_changed() {
            self.saver.mark_dirty(Instant::now());
        }
    }

    pub(crate) fn update(&mut self, wake: &Wake, config: &ConfigStore) {
        self.observe();
        if let Some(file) = &self.file {
            self.saver.update(wake, file, config.get());
        }
    }

    pub(crate) fn finish(&mut self, config: &ConfigStore) -> Result<(), ExitSaveError> {
        // The last edit can be made during shutdown, after the last UI frame.
        self.observe();
        let Some(file) = self.file.take() else {
            return Ok(());
        };
        std::mem::take(&mut self.saver).finish(write_snapshot(&file, config.get()))
    }
}

type SaveResult = Result<(), String>;

fn write_snapshot(file: &Arc<ConfigFile>, current: &AppConfig) -> impl FnOnce() -> SaveResult {
    let file = Arc::clone(file);
    let snapshot = current.clone();
    move || file.save(&snapshot)
}

#[cfg(test)]
mod tests;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ExitSaveError {
    TimedOut,
    WriteFailed(String),
}

#[derive(Default)]
struct ConfigSaver {
    changed_at: Option<Instant>,
    in_flight: Option<flume::Receiver<SaveResult>>,
    failure: Option<String>,
}

impl ConfigSaver {
    fn failure(&self) -> Option<&str> {
        self.failure.as_deref()
    }

    fn mark_dirty(&mut self, now: Instant) {
        self.changed_at = Some(now);
    }

    fn update(&mut self, wake: &Wake, file: &Arc<ConfigFile>, current: &AppConfig) {
        let now = Instant::now();
        if let Some(result) = self.poll() {
            self.completed(result);
        }
        let Some(deadline) = self.next_attempt() else {
            return;
        };

        if now < deadline {
            wake.after(deadline.saturating_duration_since(now));
            return;
        }

        if let Err(message) = self.start(wake.clone(), write_snapshot(file, current)) {
            self.changed_at = None;
            self.completed(Err(message));
        }
    }

    fn next_attempt(&self) -> Option<Instant> {
        if self.in_flight.is_some() {
            return None;
        }
        Some(self.changed_at? + SAVE_DEBOUNCE)
    }

    fn start(
        &mut self,
        wake: Wake,
        save: impl FnOnce() -> SaveResult + Send + 'static,
    ) -> SaveResult {
        self.in_flight = Some(spawn_save(save, Some(wake))?);
        self.changed_at = None;
        Ok(())
    }

    fn poll(&mut self) -> Option<SaveResult> {
        let result = match self.in_flight.as_ref()?.try_recv() {
            Ok(result) => result,
            Err(flume::TryRecvError::Empty) => return None,
            Err(flume::TryRecvError::Disconnected) => Err(INTERRUPTED.to_owned()),
        };
        self.in_flight = None;
        Some(result)
    }

    fn completed(&mut self, result: SaveResult) {
        if let Err(message) = &result {
            tracing::warn!(target: "config", "{message}");
        }
        self.failure = result.err();
    }

    fn finish(
        self,
        save_latest: impl FnOnce() -> SaveResult + Send + 'static,
    ) -> Result<(), ExitSaveError> {
        self.finish_with_timeout(EXIT_SAVE_TIMEOUT, save_latest)
    }

    fn finish_with_timeout(
        self,
        timeout: Duration,
        save_latest: impl FnOnce() -> SaveResult + Send + 'static,
    ) -> Result<(), ExitSaveError> {
        let deadline = Instant::now() + timeout;
        let previous_result = self
            .in_flight
            .map(|rx| wait_for_save(rx, deadline))
            .transpose()?;
        if self.changed_at.is_none()
            && previous_result.map_or(self.failure.is_none(), |result| result.is_ok())
        {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(ExitSaveError::TimedOut);
        }

        let final_write = spawn_save(save_latest, None).map_err(ExitSaveError::WriteFailed)?;
        wait_for_save(final_write, deadline)?.map_err(ExitSaveError::WriteFailed)
    }
}

fn spawn_save(
    save: impl FnOnce() -> SaveResult + Send + 'static,
    wake: Option<Wake>,
) -> Result<flume::Receiver<SaveResult>, String> {
    let (tx, rx) = flume::bounded(1);
    std::thread::Builder::new()
        .name(concat!(env!("CARGO_PKG_NAME"), "-config-save").to_owned())
        .spawn(move || {
            let _ = tx.send(save());
            if let Some(wake) = wake {
                wake.now();
            }
        })
        .map_err(|err| tr!(config.start_failed, error = err))?;
    Ok(rx)
}

fn wait_for_save(
    rx: flume::Receiver<SaveResult>,
    deadline: Instant,
) -> Result<SaveResult, ExitSaveError> {
    match rx.recv_deadline(deadline) {
        Ok(result) => Ok(result),
        Err(flume::RecvTimeoutError::Timeout) => Err(ExitSaveError::TimedOut),
        Err(flume::RecvTimeoutError::Disconnected) => Ok(Err(INTERRUPTED.to_owned())),
    }
}
