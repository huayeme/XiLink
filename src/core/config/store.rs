use super::{AppConfig, CapturePreferences, DisplayMode, HistoryPreferences};
use std::cell::Cell;
use std::num::NonZeroU32;
use std::path::Path;
use std::rc::{Rc, Weak};
use xilink_i18n::tr;
use xilink_ui::Appearance;

pub(crate) enum Change {
    Appearance(Appearance),
    TransparentDrag(bool),
    RuntimeLog(bool),
    ResetAppearance,
    ReceiveFormat(DisplayMode),
    SendFormat(DisplayMode),
    Timestamp(bool),
    AutoScroll(bool),
    AppendCrlf(bool),
    HistoryPackets(NonZeroU32),
    HistoryRows(NonZeroU32),
    RecordLog(bool),
    Directory(CheckedDirectory),
    SegmentSize(NonZeroU32),
    SegmentDuration(NonZeroU32),
}

/// The exact input checked on the directory worker. Never pair a result
/// with a different (possibly newer) text field value.
#[derive(Debug)]
pub(crate) struct CheckedDirectory(String);

impl CheckedDirectory {
    pub(crate) fn validate(input: String, default: &Path) -> Result<Self, &'static str> {
        const UNAVAILABLE: &str = tr!(directory.unavailable);
        let (value, path) = if CapturePreferences::is_default_path(&input) {
            if default.parent().is_none() {
                return Err(tr!(directory.invalid));
            }
            let target = crate::core::resolve_portable_path(default).map_err(|_| UNAVAILABLE)?;
            (
                String::new(),
                target.unwrap_or_else(|| default.to_path_buf()),
            )
        } else {
            let path = crate::core::explicit_path(&input).map_err(|_| tr!(directory.invalid))?;
            (input, path)
        };
        // Windows can report NotFound for a child of a regular file. Check the
        // nearest existing ancestor without creating directories before capture.
        for candidate in path.ancestors() {
            match std::fs::metadata(candidate) {
                Ok(meta) if meta.is_dir() => return Ok(Self(value)),
                Ok(_) if candidate == path => return Err(super::CAPTURE_PATH_IS_FILE),
                Ok(_) => return Err(tr!(directory.parent_is_file)),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
                Err(_) => return Err(UNAVAILABLE),
            }
        }
        Err(UNAVAILABLE)
    }
}

#[cfg_attr(test, derive(Default))]
pub(crate) struct ConfigStore {
    current: AppConfig,
    subscribers: Vec<Weak<Cell<bool>>>,
}

pub(crate) struct Subscription(Rc<Cell<bool>>);

impl Subscription {
    pub(crate) fn take_changed(&self) -> bool {
        self.0.replace(false)
    }
}

fn replace<T: PartialEq>(current: &mut T, value: T) -> bool {
    if *current == value {
        return false;
    }
    *current = value;
    true
}

impl ConfigStore {
    pub(super) fn new(current: AppConfig) -> Self {
        Self {
            current,
            subscribers: Vec::new(),
        }
    }

    pub(crate) fn get(&self) -> &AppConfig {
        &self.current
    }

    pub(crate) fn subscribe(&mut self) -> Subscription {
        let pending = Rc::new(Cell::new(false));
        self.subscribers.retain(|flag| flag.strong_count() != 0);
        self.subscribers.push(Rc::downgrade(&pending));
        Subscription(pending)
    }

    pub(crate) fn apply(&mut self, change: Change) {
        let config = &mut self.current;
        let serial = &mut config.serial_preferences;
        let capture = &mut config.capture_preferences;
        let changed = match change {
            Change::Appearance(mode) => replace(&mut config.appearance, mode),
            Change::TransparentDrag(on) => replace(&mut config.drag_transparent_enabled, on),
            Change::RuntimeLog(on) => replace(&mut config.runtime_log_enabled, on),
            Change::ResetAppearance => {
                let defaults = AppConfig::default();
                let mode = replace(&mut config.appearance, defaults.appearance);
                let drag = replace(
                    &mut config.drag_transparent_enabled,
                    defaults.drag_transparent_enabled,
                );
                mode || drag
            }
            Change::ReceiveFormat(format) => replace(&mut serial.receive_format, format),
            Change::SendFormat(format) => replace(&mut serial.send_format, format),
            Change::Timestamp(on) => replace(&mut serial.show_timestamp, on),
            Change::AutoScroll(on) => replace(&mut serial.auto_scroll, on),
            Change::AppendCrlf(on) => replace(&mut serial.append_crlf, on),
            Change::HistoryPackets(n) => {
                n.get() <= HistoryPreferences::PACKET_CEILING
                    && replace(&mut config.history.max_packets, n.get())
            }
            Change::HistoryRows(n) => {
                n.get() <= HistoryPreferences::ROW_CEILING
                    && replace(&mut config.history.max_rows, n.get())
            }
            Change::RecordLog(on) => replace(&mut capture.readable, on),
            Change::Directory(directory) => replace(&mut capture.directory, directory.0),
            Change::SegmentSize(size) => replace(&mut capture.segment_size_mib, size.get()),
            Change::SegmentDuration(minutes) => {
                replace(&mut capture.segment_duration_minutes, minutes.get())
            }
        };
        if changed {
            for pending in self.subscribers.iter().filter_map(Weak::upgrade) {
                pending.set(true);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slow_and_fast_subscribers_observe_the_same_latest_state_independently() {
        let mut store = ConfigStore::default();
        let fast = store.subscribe();
        let slow = store.subscribe();
        store.apply(Change::Timestamp(false));
        assert!(!fast.take_changed() && !slow.take_changed());
        for index in 0..50_001 {
            store.apply(Change::Timestamp(index % 2 == 0));
            assert!(fast.take_changed());
            assert!(!fast.take_changed());
        }
        let late = store.subscribe();
        assert!(store.get().serial_preferences.show_timestamp);
        assert!(!late.take_changed());
        assert!(slow.take_changed());
        assert!(!slow.take_changed());
        store.apply(Change::Timestamp(true));
        assert!(!fast.take_changed() && !slow.take_changed() && !late.take_changed());
        store.apply(Change::Timestamp(false));
        assert!(late.take_changed() && slow.take_changed() && fast.take_changed());
    }

    #[test]
    fn resetting_appearance_preserves_unrelated_preferences_and_is_idempotent() {
        let mut store = ConfigStore::default();
        store.apply(Change::RecordLog(true));
        store.apply(Change::RuntimeLog(true));
        store.apply(Change::SendFormat(DisplayMode::Hex));
        let expected = store.get().clone();
        store.apply(Change::Appearance(Appearance::Dark));
        store.apply(Change::TransparentDrag(false));
        let watcher = store.subscribe();
        store.apply(Change::ResetAppearance);
        assert!(watcher.take_changed());
        assert_eq!(store.get(), &expected);
        store.apply(Change::ResetAppearance);
        assert!(!watcher.take_changed());
    }
}
