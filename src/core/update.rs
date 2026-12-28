//! One owner per window, with at most one worker. A worker returns facts
//! over its own bounded channel. Only the UI thread can authorize replacement.
mod github;
mod package;
#[cfg(test)]
mod tests;
#[cfg(windows)]
mod windows;

use super::events::Wake;
use package::Cache;
use serde::{Deserialize, Serialize};
use std::{
    io::Read,
    sync::{
        atomic::{AtomicU8, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use tempfile::NamedTempFile;
use xilink_i18n::tr;

#[cfg(windows)]
pub(crate) use windows::Instance;
#[cfg(not(windows))]
pub(crate) struct Instance;
#[cfg(not(windows))]
impl Instance {
    pub(crate) fn enter() -> std::io::Result<Self> {
        Err(std::io::ErrorKind::Unsupported.into())
    }
}

const VERSION: &str = env!("CARGO_PKG_VERSION");
const MAX_PACKAGE: u64 = 64 * 1024 * 1024;
const RETRY: Duration = Duration::from_secs(setting!(update.retry_seconds));
const RETRIES: u8 = setting!(update.retries);
type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Release {
    tag: String,
    sha: String,
    notes: Vec<String>,
    size: u64,
}
impl Release {
    pub(crate) fn version(&self) -> &str {
        &self.tag[1..]
    }
    pub(crate) fn notes(&self) -> &[String] {
        &self.notes
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Action {
    Check,
    Download,
    Restart,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    Checking,
    Retry(u8),
    Idle,
    Downloading(u8),
    Preparing,
    Restarting,
}

enum Output {
    Restored(Option<(Release, bool)>),
    Checked(Option<(Release, bool)>, bool),
    Downloaded,
    InvalidPackage,
    Prepared(NamedTempFile),
}
struct Job {
    action: Action,
    attempts_left: u8,
    result: flume::Receiver<Result<Output>>,
    progress: Arc<AtomicU8>,
    cancel: flume::Sender<()>,
}

trait Source: Send + Sync {
    fn latest(&self) -> Result<Option<Release>>;
    fn open(&self, release: &Release) -> Result<Box<dyn Read>>;
}
struct GitHub;
impl Source for GitHub {
    fn latest(&self) -> Result<Option<Release>> {
        github::latest()
    }
    fn open(&self, release: &Release) -> Result<Box<dyn Read>> {
        Ok(Box::new(github::package(release)?))
    }
}

#[derive(Default)]
pub(crate) struct Updates {
    source: Option<Arc<dyn Source>>,
    cache: Option<Cache>,
    instance: Option<Instance>,
    startup: bool,
    job: Option<Job>,
    retry: Option<(Instant, u8)>,
    release: Option<Release>,
    ready: bool,
    problem: Option<String>,
    blocked: Option<String>,
    next_probe: Option<Instant>,
    restarting: bool,
}

#[derive(Default)]
pub(crate) struct RestartGuard {
    pub serial_busy: bool,
    pub unsaved: bool,
}

impl Updates {
    pub(crate) fn new(instance: Option<Instance>) -> Self {
        Self {
            startup: cfg!(windows),
            cache: super::program_directory()
                .ok()
                .map(|path| Cache::new(&path)),
            instance,
            source: Some(Arc::new(GitHub)),
            ..Self::default()
        }
    }

    pub(crate) fn phase(&self) -> Phase {
        if self.restarting {
            return Phase::Restarting;
        }
        if let Some(job) = &self.job {
            return match job.action {
                Action::Check => Phase::Checking,
                Action::Restart => Phase::Preparing,
                Action::Download => Phase::Downloading(job.progress.load(Ordering::Relaxed)),
            };
        }
        if let Some((_, left)) = self.retry {
            return Phase::Retry(RETRIES - left + 1);
        }
        Phase::Idle
    }
    pub(crate) fn release(&self) -> Option<&Release> {
        self.release.as_ref()
    }
    pub(crate) fn downloaded(&self) -> bool {
        self.ready
    }
    pub(crate) fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }
    pub(crate) fn blocker(&self) -> Option<&str> {
        self.blocked.as_deref()
    }

    pub(crate) fn request(&mut self, action: Action, wake: &Wake) {
        if self.job.is_some() || self.restarting {
            return;
        }
        match action {
            Action::Check => {}
            Action::Download if self.release.is_some() && !self.ready => {}
            Action::Restart if self.ready && self.blocked.is_none() => {}
            _ => return,
        }
        self.retry = None;
        self.problem = None;
        self.start(action, false, 0, wake);
    }

    pub(crate) fn shutdown(&mut self) {
        self.retry = None;
        self.startup = false;
        if let Some(job) = self.job.take() {
            // Cancel without processing any late install request. A socket
            // read may still be in progress; never wait for its HTTP timeout.
            drop(job.cancel);
            let _ = job
                .result
                .recv_timeout(Duration::from_millis(setting!(update.shutdown_ms)));
        }
    }

    fn start(&mut self, action: Action, restore: bool, attempts_left: u8, wake: &Wake) {
        let (Some(source), Some(cache)) = (self.source.clone(), self.cache.clone()) else {
            self.problem = Some(tr!(update.instance_error).into());
            return;
        };
        let release = self.release.clone();
        let (tx, result) = flume::bounded(2);
        let (cancel, stop) = flume::bounded(0);
        let progress = Arc::new(AtomicU8::new(0));
        let reported = progress.clone();
        let notify = wake.clone();
        let worker = std::thread::Builder::new()
            .name("xilink-update".into())
            .spawn(move || {
                let run = || -> Result<Output> {
                    let mut release = release;
                    if restore {
                        let cached = cache.load();
                        release = cached.as_ref().map(|(release, _)| release.clone());
                        tx.send(Ok(Output::Restored(cached)))
                            .map_err(|_| tr!(update.interrupted))?;
                        notify.now();
                    }
                    if action == Action::Check {
                        let latest = source.latest()?;
                        if stop.is_disconnected() {
                            return Err(tr!(update.interrupted).into());
                        }
                        let Some(latest) = latest else {
                            let saved = release
                                .as_ref()
                                .is_none_or(|old| cache.withdraw(old).is_ok());
                            return Ok(Output::Checked(None, saved));
                        };
                        let saved = cache.remember(&latest).is_ok();
                        let ready = cache.valid(&latest);
                        return Ok(Output::Checked(Some((latest, ready)), saved));
                    }
                    let release = release.ok_or(tr!(update.interrupted))?;
                    if action == Action::Download {
                        let body = source.open(&release)?;
                        if stop.is_disconnected() {
                            return Err(tr!(update.interrupted).into());
                        }
                        cache.download(&release, body, |percent| {
                            reported.store(percent, Ordering::Relaxed);
                            notify.now();
                            !stop.is_disconnected()
                        })?;
                        Ok(Output::Downloaded)
                    } else {
                        cache.prepare(&release)
                    }
                };
                let _ = tx.send(run());
                notify.now();
            });
        if worker.is_ok() {
            self.job = Some(Job {
                action,
                attempts_left,
                result,
                progress,
                cancel,
            });
        } else {
            self.problem = Some(tr!(update.interrupted).into());
        }
        wake.now();
    }

    pub(crate) fn poll(&mut self, wake: &Wake, guard: RestartGuard) -> bool {
        let now = Instant::now();
        if std::mem::take(&mut self.startup) {
            self.start(Action::Check, true, RETRIES, wake)
        } else if let Some((when, left)) = self.retry {
            if now >= when {
                self.retry = None;
                self.start(Action::Check, false, left - 1, wake)
            } else {
                wake.after(when - now)
            }
        }
        while let Some(job) = &self.job {
            let event = match job.result.try_recv() {
                Ok(event) => event,
                Err(flume::TryRecvError::Empty) => break,
                Err(flume::TryRecvError::Disconnected) => Err(tr!(update.interrupted).into()),
            };
            if let Ok(Output::Restored(cached)) = event {
                self.accept(cached);
                continue;
            }
            let job = self.job.take().unwrap();
            self.problem = None;
            match event {
                Ok(Output::Checked(latest, saved)) => {
                    self.accept(latest);
                    if !saved {
                        self.problem = Some(tr!(update.cache_error).into());
                    }
                }
                Ok(Output::Downloaded) => self.ready = true,
                Ok(Output::InvalidPackage) => {
                    self.ready = false;
                    self.problem = Some(tr!(update.corrupt).into());
                }
                Ok(Output::Prepared(file)) => match self.restart(file, &guard) {
                    Ok(()) => self.restarting = true,
                    Err(err) => self.problem = Some(err),
                },
                Ok(Output::Restored(_)) => unreachable!(),
                Err(_) if job.attempts_left > 0 => {
                    self.retry = Some((now + RETRY, job.attempts_left));
                    wake.after(RETRY);
                }
                Err(err) => {
                    self.problem = Some(err);
                }
            }
        }
        if self.ready && !self.restarting {
            if let Some(reason) = guard.reason() {
                self.blocked = Some(reason.into());
                self.next_probe = None;
            } else if self.next_probe.is_none_or(|time| time <= now) {
                self.blocked = self.probe().err();
                self.next_probe = Some(now + Duration::from_millis(setting!(update.probe_ms)));
            }
        }
        self.restarting
    }

    fn accept(&mut self, offer: Option<(Release, bool)>) {
        self.ready = offer.as_ref().is_some_and(|(_, ready)| *ready);
        self.release = offer.map(|(release, _)| release);
        self.next_probe = None;
        self.blocked = None;
    }

    #[cfg(windows)]
    fn probe(&self) -> Result<std::fs::File> {
        self.instance
            .as_ref()
            .ok_or(tr!(update.instance_error))?
            .exclusive()
    }

    #[cfg(windows)]
    fn restart(&self, file: NamedTempFile, guard: &RestartGuard) -> Result<()> {
        if let Some(reason) = guard.reason() {
            return Err(reason.into());
        }
        let _exclusive = self.probe()?;
        let path = self.instance.as_ref().unwrap().path();
        self.cache.as_ref().unwrap().install(path, file, |exe| {
            std::process::Command::new(exe).spawn().map(|_| ())
        })
    }

    #[cfg(not(windows))]
    fn probe(&self) -> Result<()> {
        Err(tr!(update.unsupported).into())
    }
    #[cfg(not(windows))]
    fn restart(&self, _: NamedTempFile, _: &RestartGuard) -> Result<()> {
        self.probe()
    }
}

impl RestartGuard {
    fn reason(&self) -> Option<&'static str> {
        if self.serial_busy {
            Some(tr!(update.serial))
        } else if self.unsaved {
            Some(tr!(update.saving))
        } else {
            None
        }
    }
}
