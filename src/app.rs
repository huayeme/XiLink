use crate::core::config::{self, ConfigStore, ExitSaveError, Persistence, Subscription};
use crate::core::events::{NoticeInbox, Notices, Wake};
use crate::core::logger::RuntimeLog;
use crate::core::update::{Instance, RestartGuard, Updates};
use crate::modules::{settings::SettingsModule, terminal::Terminal};
use eframe::egui;
use std::sync::Arc;
use xilink_i18n::tr;
use xilink_ui::{controls, Icon, ThemeConfig, ThreePanelLayout, TitleBar, Window};

#[cfg(windows)]
mod clipboard;
#[cfg(test)]
mod tests;

impl From<egui::Context> for Wake {
    fn from(ctx: egui::Context) -> Self {
        Self::new(move |delay| ctx.request_repaint_after(delay))
    }
}

pub struct MyApp {
    terminal: Terminal,
    terminal_layout: ThreePanelLayout,
    settings: SettingsModule,

    notices: Notices,
    inbox: Arc<NoticeInbox>,
    config: ConfigStore,
    repaint: Subscription,
    persistence: Persistence,
    runtime_log: Option<RuntimeLog>,
    window: Window,
}

impl MyApp {
    pub fn new(
        notices: Notices,
        inbox: Arc<NoticeInbox>,
        runtime_log: RuntimeLog,
        instance: Option<Instance>,
    ) -> Self {
        let mut app = Self::from_config(notices, inbox, config::open());
        app.settings = SettingsModule::with_updates(Updates::new(instance));
        app.attach_runtime_log(runtime_log);
        app
    }

    fn attach_runtime_log(&mut self, log: RuntimeLog) {
        self.runtime_log = Some(log);
        self.sync_runtime_log(None);
    }

    fn sync_runtime_log(&mut self, previous: Option<bool>) {
        let Some(log) = &mut self.runtime_log else {
            return;
        };
        let enabled = self.config.get().runtime_log_enabled;
        if previous == Some(enabled) {
            return;
        }
        if let Err(error) = log.set_enabled(enabled) {
            if let Some(before) = previous {
                self.config.apply(config::Change::RuntimeLog(before));
            }
            self.notices.error(tr!(log.write_failed, error = error));
        }
    }

    fn from_config(
        notices: Notices,
        inbox: Arc<NoticeInbox>,
        (mut config, persistence): (ConfigStore, Persistence),
    ) -> Self {
        Self {
            terminal: Terminal::new(),
            terminal_layout: Terminal::layout(),
            settings: SettingsModule::default(),

            notices,
            inbox,

            window: Window::default(),
            runtime_log: None,
            repaint: config.subscribe(),
            config,
            persistence,
        }
    }
}

impl eframe::App for MyApp {
    fn raw_input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        #[cfg(windows)]
        clipboard::translate(&mut input.events, || {
            clipboard_win::get_clipboard_string().ok()
        });
        controls::prepare_input(ctx, &input.events);
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        egui::Rgba::TRANSPARENT.to_array()
    }

    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        let current_time = ctx.input(|i| i.time);
        let wake = self.inbox.attach(|| ctx.clone().into());
        self.terminal.poll_ports(ctx, &self.notices);
        self.terminal.handle_background_events(&self.notices);

        self.persistence.update(wake, &self.config);
        if self.settings.poll_updates(
            wake,
            RestartGuard {
                serial_busy: !self.terminal.ready_for_restart(),
                unsaved: !self.persistence.ready_for_restart(),
            },
        ) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if let Some(notice) = self.inbox.take() {
            self.window
                .notify(notice.text, notice.is_error, current_time);
        }

        self.window.update(ctx, frame);
    }

    fn ui(&mut self, root: &mut egui::Ui, frame: &mut eframe::Frame) {
        if self.settings.restarting() {
            return;
        }
        let logging = self.config.get().runtime_log_enabled;
        let theme = &ThemeConfig::for_appearance(self.config.get().appearance);
        let title = TitleBar {
            name: env!("CARGO_BIN_NAME"),
            icon: Icon::Original(include_str!("static/icons/XiLink.svg")),
            action: Icon::Settings,
            action_label: tr!(settings.title),
            badge: self.settings.update_available(),
            active: self.settings.is_open(),
        };
        self.window.show(
            root,
            theme,
            self.config.get().drag_transparent_enabled,
            title,
            |ui, content| {
                self.settings.set_open(content.action_active);
                let (main, status) = controls::split_status_bar(content.rect, theme);
                content.region(ui, main, !self.settings.is_open(), |ui| {
                    crate::modules::serial_controls(&mut self.config, |prefs, capture| {
                        self.terminal.show_content(
                            ui,
                            theme,
                            &self.notices,
                            &mut self.terminal_layout,
                            prefs,
                            capture,
                        );
                    });
                });
                content.region(ui, status, true, |ui| {
                    let (level, hint, capture_error) = self.terminal.present_status();
                    let config_error = self.persistence.failure();
                    let response = if config_error.is_some() {
                        let text = tr!(config.unsaved, hint = hint);
                        controls::status(ui, theme, status, &text, controls::Status::Error)
                    } else {
                        controls::status(ui, theme, status, hint, level)
                    };
                    if capture_error.is_some() || config_error.is_some() {
                        response.on_hover_ui(|ui| {
                            if let Some(reason) = capture_error {
                                controls::label(ui, tr!(capture.stopped, reason = reason));
                            }
                            if let Some(error) = config_error {
                                controls::label(ui, error);
                            }
                        });
                    }
                });
                if self.settings.is_open() {
                    content.dim(ui);
                    self.settings.set_window(frame);
                    self.settings
                        .show(ui.ctx(), theme, &mut self.config, &self.notices);
                }
            },
        );
        if self.repaint.take_changed() {
            self.sync_runtime_log(Some(logging));
            root.ctx().request_repaint();
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.terminal.on_exit(&self.notices);
        self.settings.shutdown();
        self.settings
            .finish_edits(None, &mut self.config, &self.notices);
        match self.persistence.finish(&self.config) {
            Ok(()) => {}
            Err(ExitSaveError::TimedOut) => tracing::warn!(
                action = "config_save_on_exit_timed_out",
                "{}",
                tr!(config.exit_timeout)
            ),
            Err(ExitSaveError::WriteFailed(message)) => {
                tracing::error!(action = "config_save_on_exit_failed", message = %message);
            }
        }
    }
}
