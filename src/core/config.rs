use super::{explicit_path, portable_subdirectory, program_directory, read_portable_file};
use super::{resolve_portable_path, write_atomic};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use xilink_i18n::tr;
use xilink_ui::Appearance;

mod save;
mod store;
pub(crate) use save::{ExitSaveError, Persistence};
pub(crate) use store::{Change, CheckedDirectory, ConfigStore, Subscription};

const CONFIG_FILE: &str = concat!(env!("CARGO_PKG_NAME"), ".json");
#[cfg(test)]
mod tests;
const MAX_CONFIG_BYTES: u64 = 2 * 1024 * 1024;
pub const DEFAULT_CAPTURE_DIRECTORY: &str = "data";
pub const CAPTURE_PATH_IS_FILE: &str = tr!(directory.is_file);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DisplayMode {
    #[default]
    Ascii,
    Hex,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SerialPreferences {
    pub receive_format: DisplayMode,
    pub send_format: DisplayMode,
    pub show_timestamp: bool,
    pub auto_scroll: bool,
    pub append_crlf: bool,
}

impl Default for SerialPreferences {
    fn default() -> Self {
        Self {
            receive_format: DisplayMode::Ascii,
            send_format: DisplayMode::Ascii,
            show_timestamp: false,
            auto_scroll: true,
            append_crlf: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapturePreferences {
    pub readable: bool,
    pub directory: String,
    pub segment_size_mib: u32,
    pub segment_duration_minutes: u32,
}

impl Default for CapturePreferences {
    fn default() -> Self {
        Self {
            readable: false,
            directory: String::new(),
            segment_size_mib: setting!(capture.segment_size_mib),
            segment_duration_minutes: setting!(capture.segment_duration_minutes),
        }
    }
}

impl CapturePreferences {
    pub fn prepare_directory(&self) -> io::Result<PathBuf> {
        if self.uses_default_directory() {
            portable_subdirectory(DEFAULT_CAPTURE_DIRECTORY)
        } else {
            explicit_path(&self.directory)
        }
    }

    pub fn uses_default_directory(&self) -> bool {
        Self::is_default_path(&self.directory)
    }

    pub fn is_default_path(input: &str) -> bool {
        input.trim().trim_matches('"').trim().is_empty()
    }

    pub fn default_directory() -> io::Result<PathBuf> {
        // Keep the logical location for display. A directory link may be retargeted
        // between checks, so resolve it only when validating or starting a recording.
        Ok(std::env::current_exe()?.with_file_name(DEFAULT_CAPTURE_DIRECTORY))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HistoryPreferences {
    pub max_packets: u32,
    pub max_rows: u32,
}

impl HistoryPreferences {
    pub const PACKET_CEILING: u32 = setting!(history.packet_ceiling);
    pub const ROW_CEILING: u32 = setting!(history.row_ceiling);
}

const _: () = {
    assert!(setting!(history.max_packets) <= HistoryPreferences::PACKET_CEILING);
    assert!(setting!(history.max_rows) <= HistoryPreferences::ROW_CEILING);
};

impl Default for HistoryPreferences {
    fn default() -> Self {
        Self {
            max_packets: setting!(history.max_packets),
            max_rows: setting!(history.max_rows),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppConfig {
    pub appearance: Appearance,
    pub drag_transparent_enabled: bool,
    #[serde(default)]
    pub runtime_log_enabled: bool,
    pub serial_preferences: SerialPreferences,
    #[serde(default)]
    pub history: HistoryPreferences,
    pub capture_preferences: CapturePreferences,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            appearance: Appearance::default(),
            drag_transparent_enabled: true,
            runtime_log_enabled: false,
            serial_preferences: SerialPreferences::default(),
            history: HistoryPreferences::default(),
            capture_preferences: CapturePreferences::default(),
        }
    }
}

pub(crate) fn open() -> (ConfigStore, Persistence) {
    let loaded = program_directory()
        .map_err(|error| error.to_string())
        .and_then(|dir| ConfigFile::open_at(dir.join(CONFIG_FILE)));
    from_file(loaded)
}

#[cfg(test)]
pub(crate) fn open_at(path: PathBuf) -> (ConfigStore, Persistence) {
    from_file(ConfigFile::open_at(path))
}

fn from_file(loaded: Result<(AppConfig, ConfigFile), String>) -> (ConfigStore, Persistence) {
    let (current, file) = match loaded {
        Ok((config, file)) => (config, Ok(file)),
        Err(error) => (AppConfig::default(), Err(error)),
    };
    let mut store = ConfigStore::new(current);
    let persistence = Persistence::new(store.subscribe(), file);
    (store, persistence)
}

struct ConfigFile {
    path: PathBuf,
    // This window's last successful save (initially its loaded settings).
    // None means it has never loaded or saved a file.
    saved_local: Mutex<Option<AppConfig>>,
}

fn read_config(path: &Path) -> Result<Option<Vec<u8>>, String> {
    read_portable_file(path, |path| {
        let mut bytes = Vec::new();
        File::open(path)?
            .take(MAX_CONFIG_BYTES + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_CONFIG_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                tr!(config.too_large),
            ));
        }
        Ok(bytes)
    })
    .map_err(|error| tr!(config.read_failed, path = path.display(), error = error))
}

impl ConfigFile {
    fn open_at(path: PathBuf) -> Result<(AppConfig, Self), String> {
        let current = read_config(&path)?;
        let config = match current.as_deref() {
            Some(bytes) => AppConfig::from_saved_json(bytes)
                .map_err(|err| tr!(config.invalid, path = path.display(), error = err))?,
            None => AppConfig::default(),
        };
        let saved_local = Mutex::new(current.map(|_| config.clone()));
        Ok((config, Self { path, saved_local }))
    }

    fn save(&self, config: &AppConfig) -> Result<(), String> {
        let mut saved_local = self.saved_local.lock().map_err(|err| err.to_string())?;
        let lock_path = self.path.with_extension("json.lock");
        let lock_path = resolve_portable_path(&lock_path)
            .map_err(|err| err.to_string())?
            .unwrap_or(lock_path);
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(lock_path)
            .map_err(|err| tr!(config.lock_failed, error = err))?;
        lock.lock()
            .map_err(|err| tr!(config.lock_failed, error = err))?;
        let current = read_config(&self.path)?;
        match current.as_deref() {
            Some(bytes) => {
                AppConfig::from_saved_json(bytes).map_err(|_| tr!(config.conflict).to_owned())?;
            }
            None if saved_local.is_some() => return Err(tr!(config.conflict).to_owned()),
            None => {}
        }
        if let Some(bytes) = config
            .to_saved_json(saved_local.as_ref(), current.as_deref())
            .map_err(|err| tr!(config.serialize_failed, error = err))?
        {
            if bytes.len() as u64 > MAX_CONFIG_BYTES {
                return Err(tr!(config.save_too_large).to_owned());
            }
            replace_config(&self.path, &bytes)
                .map_err(|err| tr!(config.write_failed, error = err))?;
        }
        // Never adopt other windows' settings as the baseline for local edits.
        *saved_local = Some(config.clone());
        Ok(())
    }
}

impl AppConfig {
    fn to_saved_json(
        &self,
        saved_local: Option<&Self>,
        current: Option<&[u8]>,
    ) -> serde_json::Result<Option<Vec<u8>>> {
        let local = serde_json::to_value(self)?;
        let Some(bytes) = current else {
            return serde_json::to_vec_pretty(&local).map(Some);
        };
        let before = serde_json::to_value(saved_local.unwrap_or(&Self::default()))?;
        let mut disk = serde_json::from_slice(bytes)?;
        if !merge_edits(&mut disk, &before, &local) {
            return Ok(None);
        }
        serde_json::to_vec_pretty(&disk).map(Some)
    }

    fn from_saved_json(content: &[u8]) -> serde_json::Result<Self> {
        let mut config: Self = serde_json::from_slice(content)?;
        let history = HistoryPreferences::default();
        if !(1..=HistoryPreferences::PACKET_CEILING).contains(&config.history.max_packets) {
            config.history.max_packets = history.max_packets;
        }
        if !(1..=HistoryPreferences::ROW_CEILING).contains(&config.history.max_rows) {
            config.history.max_rows = history.max_rows;
        }
        let defaults = CapturePreferences::default();
        if config.capture_preferences.segment_size_mib == 0 {
            config.capture_preferences.segment_size_mib = defaults.segment_size_mib;
        }
        if config.capture_preferences.segment_duration_minutes == 0 {
            config.capture_preferences.segment_duration_minutes = defaults.segment_duration_minutes;
        }
        Ok(config)
    }
}

// Walk local fields only. Unchanged siblings and unknown keys stay on disk.
fn merge_edits(disk: &mut Value, before: &Value, local: &Value) -> bool {
    if let (Value::Object(target), Value::Object(fields)) = (&mut *disk, local) {
        let mut changed = false;
        for (key, value) in fields {
            if &before[key] != value {
                let field = target.entry(key).or_insert(Value::Null);
                changed |= merge_edits(field, &before[key], value);
            }
        }
        changed
    } else if disk != local {
        disk.clone_from(local);
        true
    } else {
        false
    }
}

fn replace_config(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let (target, permissions) = match resolve_portable_path(path)? {
        Some(target) => {
            let current = OpenOptions::new().write(true).open(&target)?;
            let permissions = current.metadata()?.permissions();
            if permissions.readonly() {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    tr!(config.read_only),
                ));
            }
            (target, Some(permissions))
        }
        None => (path.to_path_buf(), None),
    };
    write_atomic(&target, bytes, permissions)
}
