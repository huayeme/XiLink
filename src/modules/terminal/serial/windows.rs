use super::{PortSettings, SerialIo, Signal};
use serialport::{FlowControl, Parity, StopBits};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
#[cfg(not(test))]
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::ptr::null_mut;
use std::time::Instant;
use windows_sys::Win32::Devices::Communication::*;
use windows_sys::Win32::Foundation::{ERROR_IO_PENDING, ERROR_OPERATION_ABORTED};
use windows_sys::Win32::Storage::FileSystem::{ReadFile, WriteFile, FILE_FLAG_OVERLAPPED};
use windows_sys::Win32::System::Threading::ResetEvent;
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

struct Port {
    file: File,
    ready: Signal,
}

#[cfg(not(test))]
pub(in crate::modules::terminal) fn open_device(
    settings: &PortSettings,
) -> serialport::Result<impl SerialIo> {
    let name = if settings.name.starts_with('\\') {
        settings.name.clone()
    } else {
        format!(r"\\.\{}", settings.name)
    };
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OVERLAPPED)
        .open(name)?;
    let handle = file.as_raw_handle();
    let mut dcb = DCB {
        DCBlength: size_of::<DCB>() as u32,
        ..Default::default()
    };
    check(unsafe { GetCommState(handle, &mut dcb) })?;
    configure(&mut dcb, settings);
    check(unsafe { SetCommState(handle, &dcb) })?;
    let timeouts = COMMTIMEOUTS {
        ReadIntervalTimeout: u32::MAX,
        WriteTotalTimeoutConstant: settings.timeout().as_millis() as u32,
        ..Default::default()
    };
    check(unsafe { SetCommTimeouts(handle, &timeouts) })?;
    check(unsafe { SetCommMask(handle, EV_RXCHAR | EV_TXEMPTY | EV_ERR) })?;
    Ok(Port {
        file,
        ready: Signal::new(true)?,
    })
}

fn configure(dcb: &mut DCB, settings: &PortSettings) {
    dcb.BaudRate = settings.baud_rate;
    dcb.ByteSize = settings.data_bits.into();
    dcb.Parity = match settings.parity {
        Parity::None => NOPARITY,
        Parity::Odd => ODDPARITY,
        Parity::Even => EVENPARITY,
    };
    dcb.StopBits = match settings.stop_bits {
        StopBits::One => ONESTOPBIT,
        StopBits::Two => TWOSTOPBITS,
    };
    // Win32 DCB bitfields. Rebuild them on each open so the previous port
    // settings cannot leave a handshake enabled or override manual RTS.
    const CTS_FLOW: u32 = 1 << 2;
    const CONTINUE_ON_XOFF: u32 = 1 << 7;
    const OUT_X: u32 = 1 << 8;
    const IN_X: u32 = 1 << 9;
    const RTS_HANDSHAKE: u32 = 2 << 12;
    let manual_rts = u32::from(settings.manual_rts) << 12;
    let flow = match settings.flow_control {
        FlowControl::None => manual_rts,
        FlowControl::Hardware => CTS_FLOW | RTS_HANDSHAKE,
        FlowControl::Software => OUT_X | IN_X | manual_rts,
    };
    dcb._bitfield = (dcb._bitfield & CONTINUE_ON_XOFF)
        | 1 // fBinary
        | (u32::from(dcb.Parity != NOPARITY) << 1)
        | (u32::from(settings.dtr) << 4)
        | flow;
    dcb.XonChar = 17;
    dcb.XoffChar = 19;
    dcb.ErrorChar = 0;
    dcb.EofChar = 26;
}

fn check(ok: i32) -> io::Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

impl Port {
    fn status(&self) -> io::Result<COMSTAT> {
        let mut status = COMSTAT::default();
        check(unsafe { ClearCommError(self.file.as_raw_handle(), &mut 0, &mut status) })?;
        Ok(status)
    }

    // The worker issues only one operation at a time. Always reap a pending
    // operation, even after cancellation, before releasing its stack storage.
    fn run(
        &self,
        start: impl FnOnce(*mut OVERLAPPED) -> i32,
        interrupt: Option<(&Signal, Option<Instant>)>,
    ) -> io::Result<usize> {
        let handle = self.file.as_raw_handle();
        let mut op = OVERLAPPED {
            hEvent: self.ready.as_raw_handle(),
            ..Default::default()
        };
        check(unsafe { ResetEvent(op.hEvent) })?;
        let mut wake = Ok(true);
        let ptr = &raw mut op;
        if start(ptr) == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(ERROR_IO_PENDING as i32) {
                return Err(error);
            }
            if let Some((signal, deadline)) = interrupt {
                wake = signal.wait(Some(&self.ready), deadline);
                if !matches!(wake, Ok(true)) {
                    unsafe {
                        CancelIoEx(handle, ptr);
                    }
                }
            }
        }
        let mut bytes = 0;
        let result = check(unsafe { GetOverlappedResult(handle, ptr, &mut bytes, 1) });
        if !wake?
            && result
                .as_ref()
                .is_err_and(|err| err.raw_os_error() == Some(ERROR_OPERATION_ABORTED as i32))
        {
            return Ok(0);
        }
        result.map(|_| bytes as usize)
    }
}

impl Read for Port {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.run(
            |op| unsafe {
                ReadFile(
                    self.file.as_raw_handle(),
                    buf.as_mut_ptr(),
                    buf.len() as u32,
                    null_mut(),
                    op,
                )
            },
            None,
        )
    }
}

impl Write for Port {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.run(
            |op| unsafe {
                WriteFile(
                    self.file.as_raw_handle(),
                    buf.as_ptr(),
                    buf.len() as u32,
                    null_mut(),
                    op,
                )
            },
            None,
        )
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.sync_all()
    }
}

impl SerialIo for Port {
    fn input_ready(&self) -> io::Result<usize> {
        Ok(self.status()?.cbInQue as usize)
    }

    fn output_queued(&self) -> io::Result<u32> {
        Ok(self.status()?.cbOutQue)
    }

    fn wait(&self, signal: &Signal, deadline: Option<Instant>) -> io::Result<()> {
        let mut mask = 0;
        self.run(
            |op| unsafe { WaitCommEvent(self.file.as_raw_handle(), &mut mask, op) },
            Some((signal, deadline)),
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::io::FromRawHandle;
    use std::time::Duration;
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX,
    };
    use windows_sys::Win32::System::Pipes::{CreateNamedPipeW, PIPE_REJECT_REMOTE_CLIENTS};

    #[test]
    fn line_settings_are_applied_before_listening() {
        let mut dcb = DCB::default();
        let mut settings = PortSettings {
            name: "mock".into(),
            baud_rate: 9600,
            data_bits: serialport::DataBits::Seven,
            parity: Parity::Even,
            stop_bits: StopBits::Two,
            flow_control: FlowControl::None,
            dtr: false,
            manual_rts: false,
        };
        configure(&mut dcb, &settings);
        assert_eq!(
            (
                dcb.BaudRate,
                dcb.ByteSize,
                dcb.Parity,
                dcb.StopBits,
                dcb._bitfield
            ),
            (9600, 7, EVENPARITY, TWOSTOPBITS, 3)
        );
        settings.parity = Parity::None;
        settings.stop_bits = StopBits::One;
        configure(&mut dcb, &settings);
        assert_eq!(
            (dcb.Parity, dcb.StopBits, dcb._bitfield),
            (NOPARITY, ONESTOPBIT, 1)
        );
    }

    #[test]
    fn flow_and_line_flags_replace_previous_driver_settings_on_open() {
        let mut dcb = DCB {
            _bitfield: u32::MAX,
            ..Default::default()
        };
        for dtr in [true, false] {
            for manual_rts in [true, false] {
                for flow_control in [
                    FlowControl::Hardware,
                    FlowControl::Software,
                    FlowControl::None,
                ] {
                    let settings = PortSettings {
                        name: "mock".into(),
                        baud_rate: 115200,
                        data_bits: serialport::DataBits::Eight,
                        parity: Parity::None,
                        stop_bits: StopBits::One,
                        flow_control,
                        dtr,
                        manual_rts,
                    };
                    configure(&mut dcb, &settings);
                    let flags = dcb._bitfield;
                    let hardware = flow_control == FlowControl::Hardware;
                    let software = flow_control == FlowControl::Software;
                    assert_eq!((flags >> 4) & 3, u32::from(dtr));
                    assert_eq!(
                        (flags >> 12) & 3,
                        if hardware { 2 } else { u32::from(manual_rts) }
                    );
                    assert_eq!(flags & 4 != 0, hardware);
                    assert_eq!((flags >> 8) & 3, if software { 3 } else { 0 });
                    assert_eq!((dcb.XonChar, dcb.XoffChar), (0x11, 0x13));
                    assert_eq!(flags & 0x81, 0x81);
                }
            }
        }
    }

    #[test]
    fn overlapped_io_survives_command_and_deadline_cancellation() {
        let name = format!(r"\\.\pipe\xilink-io-test-{}", std::process::id());
        let wide: Vec<_> = name.encode_utf16().chain([0]).collect();
        let pipe = unsafe {
            CreateNamedPipeW(
                wide.as_ptr(),
                FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE | PIPE_ACCESS_DUPLEX,
                PIPE_REJECT_REMOTE_CLIENTS,
                1,
                4096,
                4096,
                0,
                std::ptr::null(),
            )
        };
        assert_ne!(pipe, INVALID_HANDLE_VALUE);
        let mut port = Port {
            file: unsafe { File::from_raw_handle(pipe) },
            ready: Signal::new(true).unwrap(),
        };
        let mut peer = OpenOptions::new()
            .read(true)
            .write(true)
            .open(name)
            .unwrap();
        let cmd = Signal::new(false).unwrap();
        let mut data = [0; 3];
        cmd.notify();
        for limit in [Duration::from_secs(2), Duration::ZERO] {
            let bytes = port
                .run(
                    |op| unsafe {
                        ReadFile(
                            port.file.as_raw_handle(),
                            data.as_mut_ptr(),
                            3,
                            null_mut(),
                            op,
                        )
                    },
                    Some((&cmd, Some(Instant::now() + limit))),
                )
                .unwrap();
            assert_eq!(bytes, 0);
        }
        peer.write_all(b"abc").unwrap();
        port.read_exact(&mut data).unwrap();
        assert_eq!(&data, b"abc");
        port.write_all(b"xyz").unwrap();
        peer.read_exact(&mut data).unwrap();
        assert_eq!(&data, b"xyz");
    }
}
