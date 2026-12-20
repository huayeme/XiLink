use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::ptr::null;
use std::time::Instant;
use windows_sys::Win32::Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows_sys::Win32::System::Threading::{
    CreateEventW, SetEvent, WaitForMultipleObjects, INFINITE,
};

pub(crate) struct Signal(OwnedHandle);

impl Signal {
    pub(crate) fn new(manual_reset: bool) -> io::Result<Self> {
        let handle = unsafe { CreateEventW(null(), manual_reset.into(), 0, null()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(unsafe { OwnedHandle::from_raw_handle(handle) }))
    }

    #[cfg(test)]
    pub(crate) fn wait_command(&self, deadline: Option<Instant>) -> io::Result<()> {
        self.wait(None::<&Signal>, deadline).map(|_| ())
    }

    pub(crate) fn notify(&self) {
        // The handle is owned for the entire call and cannot be closed by another thread.
        unsafe {
            SetEvent(self.as_raw_handle());
        }
    }

    // True only if the device or directory fired before cancellation or the deadline.
    pub(crate) fn wait(
        &self,
        other: Option<&impl AsRawHandle>,
        deadline: Option<Instant>,
    ) -> io::Result<bool> {
        let timeout = deadline.map_or(INFINITE, |end| {
            let remaining = end.saturating_duration_since(Instant::now());
            remaining
                .as_nanos()
                .div_ceil(1_000_000)
                .min((INFINITE - 1) as u128) as u32
        });
        let handles = [
            self.as_raw_handle(),
            other.map_or(std::ptr::null_mut(), AsRawHandle::as_raw_handle),
        ];
        let count = if other.is_some() { 2 } else { 1 };
        match unsafe { WaitForMultipleObjects(count, handles.as_ptr(), 0, timeout) } {
            WAIT_OBJECT_0 | WAIT_TIMEOUT => Ok(false),
            n if n == WAIT_OBJECT_0 + 1 => Ok(true),
            _ => Err(io::Error::last_os_error()),
        }
    }
}

impl AsRawHandle for Signal {
    fn as_raw_handle(&self) -> RawHandle {
        self.0.as_raw_handle()
    }
}
