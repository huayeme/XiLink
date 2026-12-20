use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::net::UnixStream;
use std::time::Instant;

pub(in crate::modules::terminal) struct Signal {
    input: UnixStream,
    output: UnixStream,
}

impl Signal {
    pub(super) fn new(_: bool) -> io::Result<Self> {
        let (input, output) = UnixStream::pair()?;
        output.set_nonblocking(true)?;
        Ok(Self { input, output })
    }

    pub(super) fn notify(&self) {
        let _ = (&self.output).write(&[1]);
    }

    #[cfg(test)]
    pub(super) fn wait_command(&self, deadline: Option<Instant>) -> io::Result<()> {
        self.wait(-1, deadline)
    }

    fn wait(&self, port: RawFd, deadline: Option<Instant>) -> io::Result<()> {
        let mut fds = [self.input.as_raw_fd(), port].map(|fd| libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        });
        loop {
            let timeout = deadline.map_or(-1, |end| {
                end.saturating_duration_since(Instant::now())
                    .as_nanos()
                    .div_ceil(1_000_000)
                    .min(i32::MAX as u128) as i32
            });
            if unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, timeout) } >= 0 {
                if fds[0].revents != 0 {
                    (&self.input).read(&mut [0; 64])?;
                }
                if fds[1].revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
                    return Err(io::ErrorKind::BrokenPipe.into());
                }
                return Ok(());
            }
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        }
    }
}

#[cfg(not(test))]
pub(in crate::modules::terminal) fn open_device(
    settings: &super::PortSettings,
) -> serialport::Result<impl super::SerialIo> {
    use serialport::SerialPort;
    let mut port = settings.builder().open_native()?;
    // The builder ignores DTR errors. Report a failed line change before Opened.
    port.write_data_terminal_ready(settings.dtr)?;
    if settings.flow_control != serialport::FlowControl::Hardware {
        port.write_request_to_send(settings.manual_rts)?;
    }
    Ok(port)
}

#[cfg(not(test))]
impl super::SerialIo for serialport::TTYPort {
    fn input_ready(&self) -> io::Result<usize> {
        Ok(serialport::SerialPort::bytes_to_read(self)? as usize)
    }

    fn output_queued(&self) -> io::Result<u32> {
        Ok(serialport::SerialPort::bytes_to_write(self)?)
    }

    fn wait(&self, signal: &Signal, deadline: Option<Instant>) -> io::Result<()> {
        if deadline.is_some() && self.output_queued()? != 0 {
            if unsafe { libc::tcdrain(self.as_raw_fd()) } != 0 {
                return Err(io::Error::last_os_error());
            }
            return Ok(());
        }
        signal.wait(self.as_raw_fd(), deadline)
    }
}
