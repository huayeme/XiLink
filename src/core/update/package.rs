use super::{github, Release, Result, MAX_PACKAGE, VERSION};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read, Seek, Write},
    path::{Path, PathBuf},
    time::Duration,
};
use tempfile::NamedTempFile;
use xilink_i18n::tr;

const INVALID: &str = tr!(update.corrupt);
const WRITE: &str = tr!(update.cache_error);
const MAX_EXE: u64 = 128 * 1024 * 1024;
const ARCHIVE: &str = "package.zip";
const RECEIPT: &str = "release.dat";
const PREVIOUS: &str = "previous.exe";

#[cfg(windows)]
use super::windows::receipt;

#[cfg(not(windows))]
fn receipt(bytes: &[u8], _: bool) -> io::Result<Vec<u8>> {
    Ok(bytes.to_owned())
}

#[derive(Clone)]
pub(super) struct Cache(PathBuf);

// Keep the original receipt format for live offers. A withdrawn receipt
// still identifies our files, but cannot authorize an offline install.
#[derive(serde::Serialize, serde::Deserialize, PartialEq)]
#[serde(untagged)]
enum Receipt {
    Active(Release),
    Withdrawn { withdrawn: Release },
}

impl Cache {
    pub(super) fn new(dir: &Path) -> Self {
        Self(dir.join(".xilink-update"))
    }

    // Never follow a link or directory junction, even for cleanup.
    fn path(&self, name: &str) -> io::Result<PathBuf> {
        let meta = fs::symlink_metadata(&self.0)?;
        if !meta.is_dir() || redirected(&meta) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let path = self.0.join(name);
        match fs::symlink_metadata(&path) {
            Ok(meta) if !meta.is_file() || redirected(&meta) => {
                Err(io::ErrorKind::PermissionDenied.into())
            }
            Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err),
            _ => Ok(path),
        }
    }

    pub(super) fn remember(&self, release: &Release) -> io::Result<()> {
        self.store(Receipt::Active(release.clone()))
    }

    pub(super) fn withdraw(&self, release: &Release) -> io::Result<()> {
        self.store(Receipt::Withdrawn {
            withdrawn: release.clone(),
        })
    }

    fn store(&self, next: Receipt) -> io::Result<()> {
        if let Err(e) = fs::create_dir(&self.0) {
            if e.kind() != io::ErrorKind::AlreadyExists {
                return Err(e);
            }
        }
        let path = self.path(RECEIPT)?;
        // A familiar filename alone is not proof that we created it.
        // Establish ownership before writing into an existing portable folder.
        let previous = self.read_receipt();
        if previous.is_none()
            && (path.try_exists()?
                || self.path(ARCHIVE)?.try_exists()?
                || self.path(PREVIOUS)?.try_exists()?)
        {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        if let Receipt::Withdrawn { withdrawn } = &next {
            if !matches!(&previous, Some(Receipt::Active(old)) if old == withdrawn) {
                return Ok(());
            }
        }
        if previous.as_ref() == Some(&next) {
            return Ok(());
        }
        let bytes = receipt(&serde_json::to_vec(&next)?, true)?;
        let mut file = NamedTempFile::new_in(&self.0)?;
        file.write_all(&bytes)?;
        file.as_file().sync_all()?;
        if previous.is_some() {
            file.persist(path)?;
        } else if let Err(e) = file.persist_noclobber(&path) {
            if self.read_receipt().as_ref() != Some(&next) {
                return Err(e.error);
            }
        }
        Ok(())
    }

    fn read(&self) -> Option<Release> {
        match self.read_receipt()? {
            Receipt::Active(release) => Some(release),
            Receipt::Withdrawn { .. } => None,
        }
    }

    fn read_receipt(&self) -> Option<Receipt> {
        const MAX: u64 = 512 * 1024;
        let mut bytes = Vec::new();
        File::open(self.path(RECEIPT).ok()?)
            .ok()?
            .take(MAX + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        if bytes.len() as u64 > MAX {
            return None;
        }
        let record: Receipt = serde_json::from_slice(&receipt(&bytes, false).ok()?).ok()?;
        let release = match &record {
            Receipt::Active(r) | Receipt::Withdrawn { withdrawn: r } => r,
        };
        if !(1..=MAX_PACKAGE).contains(&release.size)
            || release.sha.len() != 64
            || github::newer(&release.tag, VERSION).is_err()
        {
            return None;
        }
        Some(record)
    }

    pub(super) fn load(&self) -> Option<(Release, bool)> {
        let release = self.read()?;
        if !github::newer(&release.tag, VERSION).ok()? {
            // The new executable has actually started. Wait briefly for the
            // previous image to be released, outside the UI thread.
            if let Ok(old) = self.path(PREVIOUS) {
                for _ in 0..setting!(update.cleanup_attempts) {
                    if !old.exists() || fs::remove_file(&old).is_ok() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(setting!(update.cleanup_delay_ms)));
                }
                if old.exists() {
                    return None;
                }
            }
            if self.read().as_ref() != Some(&release) {
                return None;
            }
            for name in [ARCHIVE, RECEIPT] {
                if let Ok(path) = self.path(name) {
                    let _ = fs::remove_file(path);
                }
            }
            return None;
        }
        let ready = self.valid(&release);
        Some((release, ready))
    }

    pub(super) fn valid(&self, release: &Release) -> bool {
        self.verified(release).is_ok()
    }

    fn verified(&self, release: &Release) -> Result<File> {
        if self.read().as_ref() != Some(release) {
            return Err(INVALID.into());
        }
        let path = self.path(ARCHIVE).map_err(|_| INVALID)?;
        let mut options = File::options();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ);
        }
        let mut file = options.open(path).map_err(|_| INVALID)?;
        verify(&mut file, release)?;
        Ok(file)
    }

    pub(super) fn download(
        &self,
        release: &Release,
        mut input: impl Read,
        mut report: impl FnMut(u8) -> bool,
    ) -> Result<()> {
        match self.read_receipt() {
            None => self.remember(release).map_err(|_| WRITE)?,
            Some(Receipt::Active(current)) if current == *release => {}
            _ => return Err(INVALID.into()),
        }
        let target = self.path(ARCHIVE).map_err(|_| WRITE)?;
        let mut file = NamedTempFile::new_in(&self.0).map_err(|_| WRITE)?;
        let mut buf = [0; setting!(update.download_buffer_kib) * 1024];
        let mut total = 0;
        let mut last = 0;
        loop {
            let n = input
                .read(&mut buf)
                .map_err(|_| tr!(update.download_error))?;
            if n == 0 {
                break;
            }
            total += n as u64;
            if total > release.size {
                return Err(INVALID.into());
            }
            file.write_all(&buf[..n]).map_err(|_| WRITE)?;
            let progress = (total * 100 / release.size).min(99) as u8;
            if progress != last {
                if !report(progress) {
                    return Err(tr!(update.interrupted).into());
                }
                last = progress;
            }
        }
        verify(file.as_file_mut(), release)?;
        extract(file.as_file_mut(), &mut io::sink())?;
        file.as_file().sync_all().map_err(|_| WRITE)?;
        if self.read().as_ref() != Some(release) {
            return Err(INVALID.into());
        }
        file.persist(target).map_err(|_| WRITE)?;
        Ok(())
    }

    pub(super) fn prepare(&self, release: &Release) -> Result<super::Output> {
        let Ok(archive) = self.verified(release) else {
            return Ok(super::Output::InvalidPackage);
        };
        let mut file = NamedTempFile::new_in(&self.0).map_err(|_| WRITE)?;
        extract(archive, &mut file)?;
        file.as_file().sync_all().map_err(|_| WRITE)?;
        Ok(super::Output::Prepared(file))
    }

    pub(super) fn install(
        &self,
        target: &Path,
        staged: NamedTempFile,
        launch: impl FnOnce(&Path) -> io::Result<()>,
    ) -> Result<()> {
        let failed = tr!(update.install_error);
        let backup = self.path(PREVIOUS).map_err(|_| failed)?;
        if backup.try_exists().map_err(|_| failed)? {
            return Err(failed.into());
        }
        // All files are on the same volume. Windows permits renaming the
        // running image. Keep it until the successor has started successfully.
        fs::rename(target, &backup).map_err(|_| failed)?;
        let placed = staged.persist_noclobber(target);
        let started = match placed {
            Ok(file) => {
                drop(file);
                launch(target)
            }
            Err(e) => Err(e.error),
        };
        if started.is_ok() {
            return Ok(());
        }
        fs::rename(&backup, target)
            .map_err(|_| tr!(update.restore_error, path = backup.display()))?;
        Err(failed.into())
    }
}

#[cfg(windows)]
fn redirected(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.file_attributes() & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
        != 0
}
#[cfg(not(windows))]
fn redirected(meta: &fs::Metadata) -> bool {
    meta.is_symlink()
}

fn verify(file: &mut File, release: &Release) -> Result<()> {
    if file.metadata().map_err(|_| INVALID)?.len() != release.size {
        return Err(INVALID.into());
    }
    file.rewind().map_err(|_| INVALID)?;
    let mut hash = Sha256::new();
    let n = io::copy(&mut file.take(release.size + 1), &mut hash).map_err(|_| INVALID)?;
    if n != release.size || format!("{:x}", hash.finalize()) != release.sha {
        return Err(INVALID.into());
    }
    file.rewind().map_err(|_| INVALID)?;
    Ok(())
}

// Read one exact member. No archive path is ever used as a filesystem path.
fn extract(reader: impl Read + Seek, out: &mut impl Write) -> Result<()> {
    let mut archive = zip::ZipArchive::new(reader).map_err(|_| INVALID)?;
    if archive.len() > 32
        || archive
            .file_names_raw()
            .filter(|&s| s == b"XiLink.exe")
            .count()
            != 1
    {
        return Err(INVALID.into());
    }
    let member = archive.by_name("XiLink.exe").map_err(|_| INVALID)?;
    let size = member.size();
    if !member.is_file() || member.encrypted() || !(64..=MAX_EXE).contains(&size) {
        return Err(INVALID.into());
    }
    let mut stream = member.take(size + 1);
    let mut header = vec![0; size.min(4096) as usize];
    stream.read_exact(&mut header).map_err(|_| INVALID)?;
    let pe = u32::from_le_bytes(header[60..64].try_into().unwrap()) as usize;
    if &header[..2] != b"MZ"
        || pe < 64
        || pe > header.len() - 6
        || &header[pe..pe + 6] != b"PE\0\0\x64\x86"
    {
        return Err(INVALID.into());
    }
    out.write_all(&header).map_err(|_| WRITE)?;
    let written = io::copy(&mut stream, out).map_err(|_| INVALID)?;
    if written + header.len() as u64 != size {
        return Err(INVALID.into());
    }
    Ok(())
}
