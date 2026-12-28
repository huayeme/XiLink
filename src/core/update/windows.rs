use super::Result;
use std::{
    fs::File,
    io,
    os::windows::io::AsRawHandle,
    path::{Path, PathBuf},
    ptr,
};
use windows_sys::Win32::{
    Foundation::{LocalFree, ERROR_LOCK_VIOLATION},
    Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    },
    Storage::FileSystem::{
        GetFileInformationByHandle, LockFileEx, BY_HANDLE_FILE_INFORMATION,
        LOCKFILE_EXCLUSIVE_LOCK, LOCKFILE_FAIL_IMMEDIATELY,
    },
    System::IO::{OVERLAPPED, OVERLAPPED_0, OVERLAPPED_0_0},
};
use xilink_i18n::tr;

// Each instance owns one byte beyond EOF. A probe locks the two ranges
// around its byte, so simultaneous probes never release their own claims.
pub(crate) struct Instance {
    file: File,
    path: PathBuf,
    slot: u32,
}

fn lock(file: &File, start: u32, len: u32) -> io::Result<()> {
    if len == 0 {
        return Ok(());
    }
    let mut request = OVERLAPPED {
        Anonymous: OVERLAPPED_0 {
            Anonymous: OVERLAPPED_0_0 {
                Offset: start,
                OffsetHigh: 1,
            },
        },
        ..Default::default()
    };
    // SAFETY: synchronous file handle, valid output storage, nonblocking call.
    if unsafe {
        LockFileEx(
            file.as_raw_handle(),
            LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY,
            0,
            len,
            0,
            &mut request,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn identity(file: &File) -> io::Result<(u32, u32, u32)> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the file remains open and the output is a single initialized struct.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((
        info.dwVolumeSerialNumber,
        info.nFileIndexHigh,
        info.nFileIndexLow,
    ))
}

impl Instance {
    pub(crate) fn enter() -> io::Result<Self> {
        Self::claim(&std::env::current_exe()?, std::process::id())
    }

    pub(super) fn claim(path: &Path, slot: u32) -> io::Result<Self> {
        let file = File::open(path)?;
        for _ in 0..setting!(update.lock_attempts) {
            match lock(&file, slot, 1) {
                Err(e) if e.raw_os_error() == Some(ERROR_LOCK_VIOLATION as i32) => {
                    std::thread::sleep(std::time::Duration::from_millis(setting!(
                        update.lock_delay_ms
                    )))
                }
                other => {
                    other?;
                    return Ok(Self {
                        file,
                        path: path.to_owned(),
                        slot,
                    });
                }
            }
        }
        Err(io::ErrorKind::WouldBlock.into())
    }

    pub(super) fn exclusive(&self) -> Result<File> {
        let probe = || -> io::Result<File> {
            let other = File::open(&self.path)?;
            if identity(&other)? != identity(&self.file)? {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            lock(&other, 0, self.slot)?;
            if self.slot < u32::MAX {
                lock(&other, self.slot + 1, u32::MAX - self.slot)?;
            }
            Ok(other)
        };
        probe().map_err(|e| {
            if e.raw_os_error() == Some(ERROR_LOCK_VIOLATION as i32) {
                tr!(update.multiple).into()
            } else {
                tr!(update.instance_error).into()
            }
        })
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }
}

// Bind offline release metadata (including the trusted SHA-256) to this
// Windows account. Never accept an unprotected sidecar as an update source.
pub(super) fn receipt(input: &[u8], protect: bool) -> io::Result<Vec<u8>> {
    let blob = |s: &[u8]| CRYPT_INTEGER_BLOB {
        cbData: s.len() as u32,
        pbData: s.as_ptr().cast_mut(),
    };
    let data = blob(input);
    let entropy = blob(b"huayeme/XiLink - release metadata v1");
    let mut output = CRYPT_INTEGER_BLOB::default();
    // SAFETY: input and entropy live through these synchronous calls, optional
    // pointers are null. The Windows-allocated result is copied then freed once.
    unsafe {
        let ok = if protect {
            CryptProtectData(
                &data,
                ptr::null(),
                &entropy,
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &data,
                ptr::null_mut(),
                &entropy,
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        let bytes = if output.cbData == 0 {
            Vec::new()
        } else {
            std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec()
        };
        LocalFree(output.pbData.cast());
        Ok(bytes)
    }
}
