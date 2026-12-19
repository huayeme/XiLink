use super::{explicit_path, portable_subdirectory, program_directory, read_portable_file};
use super::{resolve_portable_path, write_atomic};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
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
const LOCK_FILE: &str = concat!(env!("CARGO_PKG_NAME"), ".json.lock");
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
    pub raw: bool,
    pub readable: bool,
    pub directory: String,
    pub segment_size_mib: u32,
    pub segment_duration_minutes: u32,
}

impl Default for CapturePreferences {
    fn default() -> Self {
        Self {
            raw: false,
            readable: false,
            directory: String::new(),
            segment_size_mib: 64,
            segment_duration_minutes: 30,
        }
    }
}

impl CapturePreferences {
    pub fn enabled(&self) -> bool {
        self.raw || self.readable
    }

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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppConfig {
    pub appearance: Appearance,
    pub drag_transparent_enabled: bool,
    pub serial_preferences: SerialPreferences,
    pub capture_preferences: CapturePreferences,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            appearance: Appearance::default(),
            drag_transparent_enabled: true,
            serial_preferences: SerialPreferences::default(),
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
    snapshot: Mutex<Option<Vec<u8>>>,
}

// Windows usually resolves both spellings to the same entry but retains its original case.
fn stored_path(path: &Path) -> io::Result<PathBuf> {
    let legacy = match path.file_name().and_then(|s| s.to_str()) {
        Some(CONFIG_FILE) => path.with_file_name("XiLink.json"),
        Some(LOCK_FILE) => path.with_file_name("XiLink.json.lock"),
        _ => return Ok(path.to_owned()),
    };
    for &candidate in &[path, &legacy] {
        let entry = match fs::symlink_metadata(candidate) {
            Ok(entry) => entry,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        if entry.is_file() && fs::canonicalize(candidate)?.file_name() == legacy.file_name() {
            return Ok(legacy);
        }
        break;
    }
    Ok(path.to_owned())
}

fn read_config(path: &Path) -> Result<Option<Vec<u8>>, String> {
    let read_failed = |error| tr!(config.read_failed, path = path.display(), error = error);
    let stored = stored_path(path).map_err(read_failed)?;
    read_portable_file(&stored, |path| {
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
    .map_err(read_failed)
}

impl ConfigFile {
    fn open_at(path: PathBuf) -> Result<(AppConfig, Self), String> {
        let current = read_config(&path)?;
        let config = match current.as_deref() {
            Some(bytes) => AppConfig::from_saved_json(bytes)
                .map_err(|err| tr!(config.invalid, path = path.display(), error = err))?,
            None => AppConfig::default(),
        };
        Ok((
            config,
            Self {
                path,
                snapshot: Mutex::new(current),
            },
        ))
    }

    fn save(&self, config: &AppConfig) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(config)
            .map_err(|err| tr!(config.serialize_failed, error = err))?;
        if bytes.len() as u64 > MAX_CONFIG_BYTES {
            return Err(tr!(config.save_too_large).to_owned());
        }
        let mut snapshot = self.snapshot.lock().map_err(|err| err.to_string())?;
        let lock_path = self.path.with_extension("json.lock");
        let stored_lock =
            stored_path(&lock_path).map_err(|err| tr!(config.lock_failed, error = err))?;
        let lock_target = resolve_portable_path(&stored_lock).map_err(|err| err.to_string())?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(lock_target.as_deref().unwrap_or(&stored_lock))
            .map_err(|err| tr!(config.lock_failed, error = err))?;
        lock.try_lock()
            .map_err(|err| tr!(config.busy, error = err))?;
        if read_config(&self.path)? != *snapshot {
            return Err(tr!(config.conflict).to_owned());
        }
        if snapshot.as_deref() != Some(&bytes) {
            if stored_lock != lock_path {
                fs::rename(&stored_lock, &lock_path)
                    .map_err(|err| tr!(config.lock_failed, error = err))?;
            }
            replace_config(&self.path, &bytes)
                .map_err(|err| tr!(config.write_failed, error = err))?;
            *snapshot = Some(bytes);
        }
        Ok(())
    }
}

impl AppConfig {
    fn from_saved_json(content: &[u8]) -> serde_json::Result<Self> {
        let mut config: Self = serde_json::from_slice(content)?;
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

fn replace_config(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let stored = stored_path(path)?;
    let (target, permissions) = match resolve_portable_path(&stored)? {
        Some(target) => {
            let current = OpenOptions::new().write(true).open(&target)?;
            let permissions = current.metadata()?.permissions();
            if permissions.readonly() {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    tr!(config.read_only),
                ));
            }
            if stored != path {
                fs::rename(&stored, path)?;
                (path.to_owned(), Some(permissions))
            } else {
                (target, Some(permissions))
            }
        }
        None => (path.to_path_buf(), None),
    };
    write_atomic(&target, bytes, permissions)
}
