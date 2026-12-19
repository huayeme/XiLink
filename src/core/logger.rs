use crate::core::events::Notices;
use std::fs;
use std::io;
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt, EnvFilter};
use xilink_i18n::tr;

const LOG_PREFIX: &str = concat!(env!("CARGO_PKG_NAME"), "_");
#[cfg(test)]
mod tests;

pub fn init(notices: Notices) -> tracing_appender::non_blocking::WorkerGuard {
    let file = super::portable_subdirectory("logs").and_then(|directory| {
        let now = chrono::Local::now().format("%Y%m%d_%H%M%S_%3f");
        let filename = format!("{LOG_PREFIX}{now}_{}.log", std::process::id());
        let file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(directory.join(filename))?;
        cleanup_old_logs(&directory, 7);
        Ok(file)
    });
    let writer: Box<dyn io::Write + Send> = match file {
        Ok(file) => Box::new(file),
        Err(error) => {
            notices.error(tr!(log.write_failed, error = error));
            Box::new(io::sink())
        }
    };
    let (non_blocking, _guard) = tracing_appender::non_blocking(writer);

    let env_filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));

    let subscriber = tracing_subscriber::registry().with(env_filter).with(
        tracing_subscriber::fmt::layer()
            .with_writer(non_blocking)
            .with_ansi(false)
            .with_thread_ids(true)
            .with_target(true)
            .with_file(true)
            .with_line_number(true),
    );

    let _ = subscriber.try_init();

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

    tracing::info!("{}", tr!(log.started));

    _guard
}

fn cleanup_old_logs(log_dir: &std::path::Path, max_age_days: u64) {
    let cutoff = match std::time::SystemTime::now()
        .checked_sub(std::time::Duration::from_secs(max_age_days * 24 * 3600))
    {
        Some(t) => t,
        None => return,
    };

    let entries = match fs::read_dir(log_dir) {
        Ok(entries) => entries,
        Err(_) => return,
    };

    for entry in entries.flatten() {
        if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        let path = entry.path();
        let name = entry.file_name();
        if !name.to_str().is_some_and(is_application_log_name) {
            continue;
        }
        if entry
            .metadata()
            .and_then(|meta| meta.modified())
            .is_ok_and(|modified| modified < cutoff)
        {
            let _ = fs::remove_file(path);
        }
    }
}

fn is_application_log_name(name: &str) -> bool {
    let Some((timestamp, pid)) = name
        .strip_prefix(LOG_PREFIX)
        .or_else(|| name.strip_prefix("XiLink_"))
        .and_then(|s| s.strip_suffix(".log"))
        .and_then(|s| s.rsplit_once('_'))
    else {
        return false;
    };
    timestamp.len() == 19
        && !pid.is_empty()
        && pid.bytes().all(|b| b.is_ascii_digit())
        && pid.parse::<u32>().is_ok()
        && chrono::NaiveDateTime::parse_from_str(timestamp, "%Y%m%d_%H%M%S_%3f").is_ok()
}
