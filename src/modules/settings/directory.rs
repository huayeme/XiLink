use crate::core::config::{CapturePreferences, Change, CheckedDirectory, ConfigStore};
use crate::core::events::Wake;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use xilink_i18n::tr;

const CHECK_DELAY: Duration = Duration::from_millis(250);
const CHECK_TIMEOUT: Duration = Duration::from_secs(2);
#[cfg(windows)]
mod watch;
const TIMED_OUT: &str = tr!(directory.timeout);
type Check = Result<CheckedDirectory, &'static str>;
type Status = Result<(), &'static str>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Purpose {
    Preview,
    Commit,
    Finish,
}

struct Pending {
    rx: flume::Receiver<Check>,
    deadline: Instant,
}

struct Validation {
    input: String,
    default: PathBuf,
    purpose: Purpose,
    due: Instant,
    pending: Option<Pending>,
    status: Option<Status>,
    #[cfg(windows)]
    watch: Option<watch::Subscription>,
}

#[derive(Default)]
pub(super) struct DirectoryEdit {
    draft: Option<String>,
    validation: Option<Validation>,
}

impl DirectoryEdit {
    pub(super) fn text<'a>(&'a self, saved: &'a str) -> &'a str {
        self.draft.as_deref().unwrap_or(saved)
    }

    pub(super) fn replace(&mut self, input: String) {
        self.draft = Some(input);
        // Selecting the same folder is a new request, even if the string is identical.
        self.validation = None;
    }

    pub(super) fn is_editing(&self) -> bool {
        self.draft.is_some()
    }

    pub(super) fn update(
        &mut self,
        ctx: Option<&egui::Context>,
        config: &mut ConfigStore,
        default: &Path,
        purpose: Purpose,
    ) -> Option<Status> {
        let commit = purpose != Purpose::Preview && self.draft.is_some();
        if let Some(draft) = &mut self.draft {
            if commit && CapturePreferences::is_default_path(draft) {
                draft.clear();
            }
        }
        let input = self.text(&config.get().capture_preferences.directory);
        let now = Instant::now();
        if !self
            .validation
            .as_ref()
            .is_some_and(|v| v.input == input && v.default == default && v.purpose == purpose)
        {
            self.validation = Some(Validation {
                input: input.to_owned(),
                default: default.to_owned(),
                purpose,
                due: if commit { now } else { now + CHECK_DELAY },
                pending: None,
                status: None,
                #[cfg(windows)]
                watch: None,
            });
        }
        let validation = self.validation.as_mut()?;
        let Some(result) = validation.poll(ctx) else {
            return validation.status;
        };
        let status = result.map(|directory| {
            if commit {
                config.apply(Change::Directory(directory));
                self.draft = None;
            }
        });
        validation.status = Some(status);
        Some(status)
    }
}

impl Validation {
    fn poll(&mut self, ctx: Option<&egui::Context>) -> Option<Check> {
        #[cfg(windows)]
        if self
            .watch
            .as_ref()
            .is_some_and(watch::Subscription::changed)
        {
            self.pending = None;
            self.watch = None;
            self.due = Instant::now();
            if let Err(reason) = self.start(ctx) {
                return Some(Err(reason));
            }
        }
        if self.pending.is_none() {
            if self.status.is_some() {
                return None;
            }
            if let (Some(ctx), Some(delay)) = (ctx, self.due.checked_duration_since(Instant::now()))
            {
                ctx.request_repaint_after(delay);
                return None;
            }
            if let Err(reason) = self.start(ctx) {
                return Some(Err(reason));
            }
        }
        let Pending { rx, deadline } = self.pending.as_ref()?;
        let result = if let Some(ctx) = ctx {
            match rx.try_recv() {
                Ok(result) => result,
                Err(flume::TryRecvError::Disconnected) => Err(tr!(directory.check_failed)),
                Err(flume::TryRecvError::Empty) => {
                    if let Some(delay) = deadline.checked_duration_since(Instant::now()) {
                        ctx.request_repaint_after(delay);
                        return None;
                    }
                    self.status = Some(Err(TIMED_OUT));
                    return None;
                }
            }
        } else {
            rx.recv_deadline(*deadline)
                .unwrap_or(Err(tr!(directory.check_interrupted)))
        };
        // A reply already queued when the UI resumes can also be stale.
        let expired = Instant::now() >= *deadline;
        self.pending = None;
        Some(if expired { Err(TIMED_OUT) } else { result })
    }
    fn start(&mut self, ctx: Option<&egui::Context>) -> Result<(), &'static str> {
        let input = self.input.clone();
        let default = self.default.clone();
        let (tx, rx) = flume::bounded(1);
        let wake = ctx.cloned().map(Wake::from);
        let deadline = Instant::now() + CHECK_TIMEOUT;
        #[cfg(windows)]
        let listener = if self.purpose != Purpose::Finish && wake.is_some() {
            watch::subscribe(&mut self.watch)
        } else {
            None
        };
        std::thread::Builder::new()
            .name("capture-directory-check".into())
            .spawn(move || {
                #[cfg(windows)]
                let watch = listener.and_then(|listener| listener.arm(&input, &default));
                let _ = tx.send(CheckedDirectory::validate(input, &default));
                if let Some(wake) = wake {
                    wake.now();
                    #[cfg(windows)]
                    if let Some(watch) = watch {
                        watch.wait(&wake);
                    }
                }
            })
            .map_err(|_| tr!(directory.check_failed))?;
        self.pending = Some(Pending { rx, deadline });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::TestDir;

    #[test]
    fn committing_rechecks_both_successful_and_failed_previews() {
        let root = TestDir::new();
        let file = root.0.join("candidate");
        let input = file.to_str().unwrap().to_owned();
        let mut config = ConfigStore::default();
        let mut edit = DirectoryEdit::default();
        edit.replace(input.clone());
        assert_eq!(
            edit.update(None, &mut config, &root.0, Purpose::Preview),
            Some(Ok(()))
        );
        std::fs::write(&file, b"keep").unwrap();
        assert!(matches!(
            edit.update(None, &mut config, &root.0, Purpose::Commit),
            Some(Err(_))
        ));
        assert!(config.get().capture_preferences.directory.is_empty());
        assert!(matches!(
            edit.update(None, &mut config, &root.0, Purpose::Preview),
            Some(Err(_))
        ));
        std::fs::rename(&file, root.0.join("original")).unwrap();
        std::fs::create_dir(&file).unwrap();
        assert_eq!(
            edit.update(None, &mut config, &root.0, Purpose::Commit),
            Some(Ok(()))
        );
        assert_eq!(config.get().capture_preferences.directory, input);
    }

    #[test]
    fn a_changed_default_target_invalidates_the_empty_input_check() {
        let root = TestDir::new();
        let file = root.0.join("file");
        std::fs::write(&file, b"keep").unwrap();
        let mut config = ConfigStore::default();
        let mut edit = DirectoryEdit::default();
        assert!(matches!(
            edit.update(None, &mut config, &file, Purpose::Preview),
            Some(Err(_))
        ));
        assert_eq!(
            edit.update(None, &mut config, &root.0, Purpose::Preview),
            Some(Ok(()))
        );
    }

    #[test]
    fn a_missing_subdirectory_can_only_be_accepted_after_its_parent_recovers() {
        let root = TestDir::new();
        let parent = root.0.join("parent");
        let path = parent.join("capture");
        let mut edit = DirectoryEdit::default();
        let mut config = ConfigStore::default();
        std::fs::write(&parent, b"keep").unwrap();
        edit.replace(path.to_str().unwrap().to_owned());
        assert!(matches!(
            edit.update(None, &mut config, &root.0, Purpose::Commit),
            Some(Err(_))
        ));
        assert!(config.get().capture_preferences.directory.is_empty());
        std::fs::rename(&parent, root.0.join("original")).unwrap();
        std::fs::create_dir(&parent).unwrap();
        edit.replace(path.to_str().unwrap().to_owned());
        assert_eq!(
            edit.update(None, &mut config, &root.0, Purpose::Commit),
            Some(Ok(()))
        );
        assert_eq!(
            config.get().capture_preferences.directory,
            path.to_str().unwrap()
        );
        assert!(!path.exists());
    }

    #[test]
    fn an_old_pending_result_cannot_reject_the_next_directory() {
        let root = TestDir::new();
        let previous = root.0.join("previous").to_str().unwrap().to_owned();
        let (late, rx) = flume::bounded(1);
        let mut edit = DirectoryEdit {
            draft: Some(previous.clone()),
            validation: Some(Validation {
                input: previous,
                default: root.0.clone(),
                purpose: Purpose::Commit,
                due: Instant::now(),
                pending: Some(Pending {
                    rx,
                    deadline: Instant::now() + CHECK_TIMEOUT,
                }),
                status: None,
                #[cfg(windows)]
                watch: None,
            }),
        };
        let mut saved = ConfigStore::default();
        let next = root.0.join("next").to_str().unwrap().to_owned();
        edit.replace(next.clone());
        assert_eq!(
            edit.update(None, &mut saved, &root.0, Purpose::Commit),
            Some(Ok(()))
        );
        assert!(late.try_send(Err("expired")).is_err());
        assert_eq!(saved.get().capture_preferences.directory, next);
        assert!(!root.0.join("next").exists());
    }

    #[test]
    fn pending_validation_never_overwrites_the_previous_value_on_timeout() {
        let root = TestDir::new();
        let path = root.0.join("slow").to_str().unwrap().to_owned();
        let (late, rx) = flume::bounded(1);
        let mut edit = DirectoryEdit {
            draft: Some(path.clone()),
            validation: Some(Validation {
                input: path,
                default: root.0.clone(),
                purpose: Purpose::Commit,
                due: Instant::now(),
                pending: Some(Pending {
                    rx,
                    deadline: Instant::now(),
                }),
                status: None,
                #[cfg(windows)]
                watch: None,
            }),
        };
        let mut saved = ConfigStore::default();
        assert!(matches!(
            edit.update(
                Some(&egui::Context::default()),
                &mut saved,
                &root.0,
                Purpose::Commit
            ),
            Some(Err(_))
        ));
        assert!(saved.get().capture_preferences.directory.is_empty());
        let same = edit.text("").to_owned();
        let old = CheckedDirectory::validate(same.clone(), &root.0).unwrap();
        late.send(Ok(old)).unwrap();
        assert!(matches!(
            edit.update(
                Some(&egui::Context::default()),
                &mut saved,
                &root.0,
                Purpose::Commit
            ),
            Some(Err(_))
        ));
        assert!(saved.get().capture_preferences.directory.is_empty());
        edit.replace(same.clone());
        assert_eq!(
            edit.update(None, &mut saved, &root.0, Purpose::Commit),
            Some(Ok(()))
        );
        assert_eq!(saved.get().capture_preferences.directory, same);
    }

    #[test]
    fn event_only_unchanged_input_does_not_repeat_a_check() {
        let root = TestDir::new();
        let target = root.0.join("data");
        let mut edit = DirectoryEdit::default();
        let mut config = ConfigStore::default();
        assert_eq!(
            edit.update(None, &mut config, &target, Purpose::Commit),
            Some(Ok(()))
        );
        edit.validation.as_mut().unwrap().due = Instant::now() - Duration::from_secs(3);
        std::fs::write(&target, b"keep").unwrap();
        assert_eq!(
            edit.update(None, &mut config, &target, Purpose::Commit),
            Some(Ok(()))
        );
        edit.replace(String::new());
        assert!(matches!(
            edit.update(None, &mut config, &target, Purpose::Commit),
            Some(Err(_))
        ));
    }
}
