use super::{CapturePreferences, Wake};
use crate::core::signal::Signal;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, RawHandle};
use std::path::Path;
use std::sync::Arc;
use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
use windows_sys::Win32::Storage::FileSystem::{
    FindCloseChangeNotification, FindFirstChangeNotificationW, FILE_NOTIFY_CHANGE_DIR_NAME,
    FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_SECURITY,
};

pub(super) struct Subscription {
    cancel: Arc<Signal>,
    changes: flume::Receiver<()>,
}

impl Subscription {
    pub(super) fn changed(&self) -> bool {
        self.changes.try_recv().is_ok()
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        self.cancel.notify();
    }
}

pub(super) struct Listener {
    cancel: Arc<Signal>,
    changes: flume::Sender<()>,
}

pub(super) fn subscribe(subscription: &mut Option<Subscription>) -> Option<Listener> {
    let cancel = Arc::new(Signal::new(false).ok()?);
    let (tx, rx) = flume::bounded(1);
    *subscription = Some(Subscription {
        cancel: cancel.clone(),
        changes: rx,
    });
    Some(Listener {
        cancel,
        changes: tx,
    })
}

impl Listener {
    pub(super) fn arm(self, input: &str, default: &Path) -> Option<Watch> {
        let target = if CapturePreferences::is_default_path(input) {
            default.to_owned()
        } else {
            crate::core::explicit_path(input).ok()?
        };
        // Arm before validation so a rename during the check is never missed.
        let parent = target.ancestors().skip(1).find(|path| path.is_dir())?;
        let path: Vec<_> = parent.as_os_str().encode_wide().chain([0]).collect();
        let filter = FILE_NOTIFY_CHANGE_FILE_NAME
            | FILE_NOTIFY_CHANGE_DIR_NAME
            | FILE_NOTIFY_CHANGE_SECURITY;
        let handle = unsafe { FindFirstChangeNotificationW(path.as_ptr(), 0, filter) };
        (handle != INVALID_HANDLE_VALUE).then(|| Watch {
            handle,
            listener: self,
        })
    }
}

pub(super) struct Watch {
    handle: RawHandle,
    listener: Listener,
}

impl Watch {
    pub(super) fn wait(self, wake: &Wake) {
        if matches!(self.listener.cancel.wait(Some(&self), None), Ok(true))
            && self.listener.changes.send(()).is_ok()
        {
            wake.now();
        }
    }
}

impl AsRawHandle for Watch {
    fn as_raw_handle(&self) -> RawHandle {
        self.handle
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        unsafe {
            FindCloseChangeNotification(self.handle);
        }
    }
}
