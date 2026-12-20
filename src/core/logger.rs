use crate::core::events::Notices;
use std::fs::File;
use std::io;
use std::path::PathBuf;
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::{
    layer::SubscriberExt, reload, util::SubscriberInitExt, EnvFilter, Layer, Registry,
};
use xilink_i18n::tr;

const LOG_PREFIX: &str = concat!(env!("CARGO_PKG_NAME"), "_");
#[cfg(test)]
mod tests;

type FileLayer = Box<dyn Layer<Registry> + Send + Sync>;

pub(crate) struct RuntimeLog {
    directory: Box<dyn Fn() -> io::Result<PathBuf>>,
    layer: reload::Handle<Option<FileLayer>, Registry>,
    worker: Option<WorkerGuard>,
}

impl RuntimeLog {
    pub(crate) fn new(
        directory: impl Fn() -> io::Result<PathBuf> + 'static,
    ) -> (Self, impl tracing::Subscriber + Send + Sync) {
        let (layer, handle) = reload::Layer::new(None::<FileLayer>);
        let subscriber = tracing_subscriber::registry().with(layer);
        (
            Self {
                directory: Box::new(directory),
                layer: handle,
                worker: None,
            },
            subscriber,
        )
    }

    pub(crate) fn set_enabled(&mut self, enabled: bool) -> io::Result<()> {
        if self.worker.is_some() == enabled {
            return Ok(());
        }
        if !enabled {
            self.layer.reload(None).map_err(io::Error::other)?;
            self.worker = None;
            return Ok(());
        }

        let directory = (self.directory)()?;
        let now = chrono::Local::now().format("%Y%m%d_%H%M%S_%3f");
        let stem = format!("{LOG_PREFIX}{now}_{}", std::process::id());
        let mut suffix = 0;
        let file = loop {
            let name = if suffix == 0 {
                format!("{stem}.log")
            } else {
                format!("{stem}_{suffix}.log")
            };
            match File::options()
                .write(true)
                .create_new(true)
                .open(directory.join(name))
            {
                Ok(file) => break file,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => suffix += 1,
                Err(error) => return Err(error),
            }
        };
        let (writer, guard) = tracing_appender::non_blocking(file);
        let layer = tracing_subscriber::fmt::layer()
            .with_writer(writer)
            .with_ansi(false)
            .with_thread_ids(true)
            .with_target(true)
            .with_file(true)
            .with_line_number(true)
            .boxed();
        self.layer.reload(Some(layer)).map_err(io::Error::other)?;
        self.worker = Some(guard);
        tracing::info!("{}", tr!(log.started));
        Ok(())
    }
}

pub(crate) fn init(notices: Notices) -> RuntimeLog {
    let (log, subscriber) = RuntimeLog::new(|| super::portable_subdirectory("logs"));
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = subscriber.with(filter).try_init();

    std::panic::set_hook(Box::new(move |panic_info| {
        let backtrace = std::backtrace::Backtrace::force_capture();
        let msg = panic_info
            .payload_as_str()
            .unwrap_or(tr!(log.unknown_payload));
        let location_str = if let Some(loc) = panic_info.location() {
            format!("{}:{}:{}", loc.file(), loc.line(), loc.column())
        } else {
            tr!(log.unknown_location).to_string()
        };
        let error_msg = tr!(
            log.panic,
            location = location_str,
            reason = msg,
            trace = backtrace
        );

        tracing::error!("{}", error_msg);

        notices.error(tr!(log.fatal, message = error_msg));
    }));

    log
}
