use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use xilink_i18n::tr;

#[derive(Clone)]
pub(crate) struct Wake(Arc<dyn Fn(Duration) + Send + Sync>);

impl Wake {
    pub(crate) fn new(schedule: impl Fn(Duration) + Send + Sync + 'static) -> Self {
        Self(Arc::new(schedule))
    }

    pub(crate) fn now(&self) {
        self.after(Duration::ZERO);
    }

    pub(crate) fn after(&self, delay: Duration) {
        (self.0)(delay);
    }
}

#[cfg(test)]
impl Default for Wake {
    fn default() -> Self {
        Self::new(|_| {})
    }
}

#[derive(Debug)]
pub(crate) struct Notice {
    pub text: String,
    pub is_error: bool,
}

#[derive(Clone)]
pub(crate) struct Notices(Arc<dyn Fn(Notice) + Send + Sync>);

impl Notices {
    fn publish(&self, notice: Notice) {
        (self.0)(notice);
    }

    pub(crate) fn error(&self, text: impl Into<String>) {
        self.publish(Notice {
            text: text.into(),
            is_error: true,
        });
    }

    pub(crate) fn info(&self, text: impl Into<String>) {
        self.publish(Notice {
            text: text.into(),
            is_error: false,
        });
    }
}

#[derive(Default)]
struct Pending {
    visible: Option<Notice>,
    first_error: Option<String>,
    errors: usize,
}

/// The window has one toast. Coalesce routine messages between frames.
/// A burst of routine messages can neither evict an error nor grow a queue.
#[derive(Default)]
pub(crate) struct NoticeInbox {
    pending: Mutex<Pending>,
    repaint: OnceLock<Wake>,
}

impl NoticeInbox {
    pub(crate) fn new() -> (Notices, Arc<Self>) {
        let inbox = Arc::new(Self::default());
        let target = Arc::downgrade(&inbox);
        let publisher = Notices(Arc::new(move |notice| {
            if notice.is_error {
                tracing::warn!(target: "notification", "{}", notice.text);
            } else {
                tracing::debug!(target: "notification", "{}", notice.text);
            }
            if let Some(inbox) = target.upgrade() {
                inbox.present(notice);
            }
        }));
        (publisher, inbox)
    }

    pub(crate) fn attach(&self, build: impl FnOnce() -> Wake) -> &Wake {
        self.repaint.get_or_init(build)
    }

    fn present(&self, notice: Notice) {
        let mut pending = self.pending.lock().unwrap_or_else(|p| p.into_inner());
        let wake = pending.visible.is_none();
        if notice.is_error {
            if pending.errors == 1 {
                pending.first_error = pending.visible.take().map(|notice| notice.text);
            }
            pending.errors += 1;
        }
        if notice.is_error || pending.errors == 0 {
            pending.visible = Some(notice);
        }
        drop(pending);
        if wake {
            if let Some(wake) = self.repaint.get() {
                wake.now();
            }
        }
    }

    pub(crate) fn take(&self) -> Option<Notice> {
        let pending = std::mem::take(&mut *self.pending.lock().unwrap_or_else(|p| p.into_inner()));
        let mut notice = pending.visible?;
        if let Some(first) = pending.first_error {
            let repeated = first == notice.text;
            if !repeated {
                let separator = if pending.errors == 2 {
                    "\n"
                } else {
                    concat!("\n", tr!(common.ellipsis), "\n")
                };
                notice.text = format!("{first}{separator}{}", notice.text);
            }
            if repeated || pending.errors > 2 {
                notice
                    .text
                    .push_str(&tr!(notice.error_count, count = pending.errors));
            }
        }
        Some(notice)
    }
}

#[cfg(test)]
pub(crate) fn record_notices() -> (Notices, flume::Receiver<Notice>) {
    let (tx, rx) = flume::unbounded();
    (Notices(Arc::new(move |event| tx.send(event).unwrap())), rx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_burst_of_routine_notices_cannot_drop_the_following_error() {
        let (app, inbox) = NoticeInbox::new();
        for _ in 0..50_000 {
            app.info("routine");
        }
        app.error("write failed");
        for _ in 0..50_000 {
            app.info("routine");
        }
        let event = inbox.take().unwrap();
        assert!(event.is_error);
        assert_eq!(event.text, "write failed");
        assert!(inbox.take().is_none());
    }

    #[test]
    fn a_worker_wakes_the_window_and_errors_take_priority_until_consumed() {
        let (tx, wakes) = flume::unbounded();
        let (notices, inbox) = NoticeInbox::new();
        inbox.attach(|| Wake::new(move |delay| tx.send(delay).unwrap()));
        let worker = notices.clone();
        std::thread::spawn(move || {
            worker.error("disk");
            worker.error("connection");
            worker.info("ready");
        })
        .join()
        .unwrap();
        assert!(wakes.try_recv().unwrap().is_zero());
        let notice = inbox.take().unwrap();
        assert!(notice.is_error);
        assert_eq!(notice.text, "disk\nconnection");
        assert!(inbox.take().is_none());
        notices.info("old");
        notices.info("new");
        let notice = inbox.take().unwrap();
        assert!(!notice.is_error);
        assert_eq!(notice.text, "new");
    }

    #[test]
    fn an_error_burst_has_a_bounded_summary() {
        let (notices, inbox) = NoticeInbox::new();
        notices.error("first");
        for _ in 0..100 {
            notices.error("middle");
        }
        notices.error("last");
        assert_eq!(
            inbox.take().unwrap().text,
            format!(
                "first\n{}\nlast{}",
                tr!(common.ellipsis),
                tr!(notice.error_count, count = 102)
            )
        );
        notices.error("same");
        notices.error("same");
        assert_eq!(
            inbox.take().unwrap().text,
            format!("same{}", tr!(notice.error_count, count = 2))
        );
    }
}
