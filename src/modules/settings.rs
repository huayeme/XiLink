use super::format_choice;
use crate::core::config::{CapturePreferences, DEFAULT_CAPTURE_DIRECTORY};
use crate::core::config::{Change, ConfigStore, HistoryPreferences, SerialPreferences};
use crate::core::events::{Notices, Wake};
use crate::core::update::{Phase, RestartGuard, Updates};
use eframe::egui;
use std::path::{Path, PathBuf};
use xilink_i18n::tr;
use xilink_ui::controls::{
    form_divider, form_group, form_row, positive_number_row, switch_row, Button, CONTROL_WIDTH,
};
use xilink_ui::{controls, Icon, ThemeConfig};

mod about;
mod directory;
mod picker;
use directory::{DirectoryEdit, Purpose};
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
enum Category {
    #[default]
    General,
    Serial,
    Capture,
    About,
}

impl controls::NavigationPage for Category {
    const ALL: &'static [Self] = &[Self::General, Self::Serial, Self::Capture, Self::About];

    fn label(self) -> &'static str {
        match self {
            Self::General => tr!(settings.general),
            Self::Serial => tr!(settings.serial),
            Self::Capture => tr!(settings.capture),
            Self::About => tr!(settings.about),
        }
    }

    fn icon(self) -> Icon {
        match self {
            Self::General => Icon::Settings,
            Self::Serial => Icon::Sliders,
            Self::Capture => Icon::Copy,
            Self::About => Icon::Info,
        }
    }
}

#[derive(Default, PartialEq, Eq)]
enum Visibility {
    #[default]
    Closed,
    Open,
    Closing,
}

#[derive(Default)]
pub struct SettingsModule {
    updates: Updates,
    owner: Option<isize>,
    default_capture_path: Option<PathBuf>,
    edits: CaptureEdits,
    history: HistoryEdits,
    visibility: Visibility,
    category: Category,
}

#[derive(Default)]
struct CaptureEdits {
    pending_directory: Option<flume::Receiver<Result<Option<String>, String>>>,
    directory: DirectoryEdit,
    size: controls::NumberEdit,
    duration: controls::NumberEdit,
}

struct HistoryEdits {
    packets: controls::NumberEdit,
    rows: controls::NumberEdit,
}

impl Default for HistoryEdits {
    fn default() -> Self {
        Self {
            packets: controls::NumberEdit::with_maximum(HistoryPreferences::PACKET_CEILING),
            rows: controls::NumberEdit::with_maximum(HistoryPreferences::ROW_CEILING),
        }
    }
}

impl HistoryEdits {
    fn finish(&mut self, config: &mut ConfigStore) {
        if let Some(value) = self.packets.finish() {
            config.apply(Change::HistoryPackets(value));
        }
        if let Some(value) = self.rows.finish() {
            config.apply(Change::HistoryRows(value));
        }
    }

    fn show(&mut self, ui: &mut egui::Ui, theme: &ThemeConfig, config: &mut ConfigStore) {
        form_divider(ui, theme);
        form_group(
            ui,
            theme,
            Icon::Wave,
            tr!(settings.history),
            Some(tr!(settings.history_hint)),
            |ui, _| {
                let history = config.get().history;
                if let Some(n) = positive_number_row(
                    ui,
                    theme,
                    "history-packets",
                    tr!(settings.history_packets),
                    tr!(settings.packets),
                    history.max_packets,
                    &mut self.packets,
                ) {
                    config.apply(Change::HistoryPackets(n));
                }
                if let Some(n) = positive_number_row(
                    ui,
                    theme,
                    "history-rows",
                    tr!(settings.history_rows),
                    tr!(settings.rows),
                    history.max_rows,
                    &mut self.rows,
                ) {
                    config.apply(Change::HistoryRows(n));
                }
            },
        );
    }
}

impl CaptureEdits {
    fn finish_numbers(&mut self, config: &mut ConfigStore) {
        if let Some(size) = self.size.finish() {
            config.apply(Change::SegmentSize(size));
        }
        if let Some(duration) = self.duration.finish() {
            config.apply(Change::SegmentDuration(duration));
        }
    }
}

impl SettingsModule {
    pub(crate) fn with_updates(updates: Updates) -> Self {
        Self {
            updates,
            ..Self::default()
        }
    }

    pub(crate) fn poll_updates(&mut self, wake: &Wake, guard: RestartGuard) -> bool {
        self.updates.poll(wake, guard)
    }

    pub(crate) fn update_available(&self) -> bool {
        self.updates.release().is_some()
    }

    pub(crate) fn restarting(&self) -> bool {
        self.updates.phase() == Phase::Restarting
    }

    pub(crate) fn shutdown(&mut self) {
        self.updates.shutdown();
    }

    pub fn set_window(&mut self, frame: &eframe::Frame) {
        self.owner = picker::owner(frame);
    }

    pub fn is_open(&self) -> bool {
        self.visibility != Visibility::Closed
    }

    pub fn set_open(&mut self, active: bool) {
        if active != self.is_open() {
            self.visibility = if active {
                Visibility::Open
            } else {
                Visibility::Closing
            };
        }
    }

    fn close(&mut self) {
        self.edits = CaptureEdits::default();
        self.history = HistoryEdits::default();
        self.visibility = Visibility::Closed;
    }

    fn browse_directory(&mut self, ctx: &egui::Context, folder: Option<PathBuf>) {
        if self.edits.pending_directory.is_some() {
            return;
        }
        let (tx, rx) = flume::bounded(1);
        let wake = Wake::from(ctx.clone());
        let result_tx = tx.clone();
        let owner = self.owner;
        if let Err(error) = std::thread::Builder::new()
            .name(concat!(env!("CARGO_PKG_NAME"), "-picker").to_owned())
            .spawn(move || {
                let result = picker::choose_directory(owner, folder.as_deref()).and_then(|path| {
                    path.map(|path| {
                        path.into_os_string()
                            .into_string()
                            .map_err(|_| tr!(directory.invalid_name).to_owned())
                    })
                    .transpose()
                });
                let _ = result_tx.send(result);
                wake.now();
            })
        {
            let _ = tx.send(Err(tr!(directory.start_picker_failed, error = error)));
            ctx.request_repaint();
        }
        self.edits.pending_directory = Some(rx);
    }

    fn poll_selection(&mut self, tx: &Notices) {
        let Some(pending) = &self.edits.pending_directory else {
            return;
        };
        let result = match pending.try_recv() {
            Ok(result) => result,
            Err(flume::TryRecvError::Empty) => return,
            Err(flume::TryRecvError::Disconnected) => {
                Err(tr!(directory.picker_interrupted).to_owned())
            }
        };
        self.edits.pending_directory = None;
        match result {
            Ok(Some(directory)) => self.edits.directory.replace(directory),
            Ok(None) => {}
            Err(text) => {
                tx.error(text);
            }
        }
    }

    fn restore_defaults(config: &mut ConfigStore, tx: &Notices) {
        tracing::info!(target: "settings", action = "reset_to_defaults");
        config.apply(Change::ResetAppearance);
        tx.info(tr!(settings.reset_done));
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        theme: &ThemeConfig,
        config: &mut ConfigStore,
        tx: &Notices,
    ) -> bool {
        self.poll_selection(tx);
        let mut selected = self.category;
        let close = controls::navigation_dialog(
            ctx,
            theme,
            egui::Id::unique("settings-modal"),
            tr!(settings.title),
            &mut selected,
            |ui, category| match category {
                Category::General => Self::general_settings(ui, theme, config, tx),
                Category::About => about::show(ui, theme, &mut self.updates),
                Category::Serial => {
                    super::serial_controls(config, |prefs, _| serial_settings(ui, theme, prefs));
                    self.history.show(ui, theme, config);
                }
                Category::Capture => {
                    if self.default_capture_path.is_none() {
                        self.default_capture_path = CapturePreferences::default_directory().ok();
                    }
                    let default_path = self
                        .default_capture_path
                        .as_deref()
                        .unwrap_or(Path::new(""));
                    if capture_settings(
                        ui,
                        theme,
                        config,
                        default_path,
                        self.visibility == Visibility::Closing,
                        &mut self.edits,
                    ) {
                        let path = self
                            .edits
                            .directory
                            .text(&config.get().capture_preferences.directory);
                        let folder = if CapturePreferences::is_default_path(path) {
                            Some(default_path.to_owned())
                                .filter(|path| !path.as_os_str().is_empty())
                        } else {
                            crate::core::explicit_path(path).ok()
                        };
                        self.browse_directory(ui.ctx(), folder);
                    }
                }
            },
        );
        self.category = selected;
        if close {
            self.visibility = Visibility::Closing;
        }
        let closing = self.visibility == Visibility::Closing;
        if closing || selected != Category::Serial {
            self.history.finish(config);
        }
        if (closing || selected != Category::Capture) && !self.finish_capture(Some(ctx), config, tx)
        {
            return false;
        }
        if closing {
            self.close();
            ctx.request_repaint();
        }
        closing
    }

    pub(crate) fn finish_edits(
        &mut self,
        ctx: Option<&egui::Context>,
        config: &mut ConfigStore,
        tx: &Notices,
    ) -> bool {
        self.history.finish(config);
        self.finish_capture(ctx, config, tx)
    }

    fn finish_capture(
        &mut self,
        ctx: Option<&egui::Context>,
        config: &mut ConfigStore,
        tx: &Notices,
    ) -> bool {
        self.edits.pending_directory = None;
        self.edits.finish_numbers(config);
        let edit = &mut self.edits.directory;
        if edit.is_editing() {
            let default = self
                .default_capture_path
                .as_deref()
                .unwrap_or(Path::new(""));
            match edit.update(ctx, config, default, Purpose::Finish) {
                None => return false,
                Some(Err(reason)) => {
                    tx.error(tr!(directory.retained, reason = reason));
                }
                Some(Ok(())) => {}
            }
        }
        self.edits = CaptureEdits::default();
        true
    }

    fn general_settings(
        ui: &mut egui::Ui,
        theme: &ThemeConfig,
        config: &mut ConfigStore,
        tx: &Notices,
    ) {
        form_group(
            ui,
            theme,
            Icon::Edit,
            tr!(settings.appearance),
            None,
            |ui, _| {
                let mut appearance = config.get().appearance;
                if controls::appearance_picker(
                    ui,
                    theme,
                    [tr!(settings.light), tr!(settings.dark)],
                    &mut appearance,
                ) {
                    config.apply(Change::Appearance(appearance));
                }
            },
        );
        form_divider(ui, theme);
        let mut drag = config.get().drag_transparent_enabled;
        if switch_row(ui, theme, tr!(settings.transparent_drag), None, &mut drag) {
            config.apply(Change::TransparentDrag(drag));
        }
        form_divider(ui, theme);
        form_row(
            ui,
            theme,
            tr!(settings.reset),
            Some(tr!(settings.reset_hint)),
            CONTROL_WIDTH,
            |ui| {
                if Button::new(theme, tr!(settings.restore))
                    .show_width(ui, CONTROL_WIDTH)
                    .clicked()
                {
                    Self::restore_defaults(config, tx);
                }
            },
        );
        form_divider(ui, theme);
        let mut enabled = config.get().runtime_log_enabled;
        if switch_row(
            ui,
            theme,
            tr!(settings.runtime_log),
            Some(tr!(settings.runtime_log_hint)),
            &mut enabled,
        ) {
            config.apply(Change::RuntimeLog(enabled));
        }
    }
}

fn serial_settings(ui: &mut egui::Ui, theme: &ThemeConfig, preferences: &mut SerialPreferences) {
    form_group(
        ui,
        theme,
        Icon::Down,
        tr!(settings.receive),
        None,
        |ui, _| {
            form_row(
                ui,
                theme,
                tr!(settings.receive_format),
                None,
                CONTROL_WIDTH,
                |ui| {
                    format_choice(ui, theme, "default-rx", &mut preferences.receive_format);
                },
            );
            switch_row(
                ui,
                theme,
                tr!(settings.timestamp),
                None,
                &mut preferences.show_timestamp,
            );
            switch_row(
                ui,
                theme,
                tr!(settings.auto_scroll),
                None,
                &mut preferences.auto_scroll,
            );
        },
    );
    form_divider(ui, theme);
    form_group(ui, theme, Icon::Up, tr!(settings.send), None, |ui, _| {
        form_row(
            ui,
            theme,
            tr!(settings.send_format),
            None,
            CONTROL_WIDTH,
            |ui| {
                format_choice(ui, theme, "default-tx", &mut preferences.send_format);
            },
        );
        switch_row(
            ui,
            theme,
            tr!(settings.append_crlf),
            None,
            &mut preferences.append_crlf,
        );
    });
}

fn capture_settings(
    ui: &mut egui::Ui,
    theme: &ThemeConfig,
    config: &mut ConfigStore,
    default_path: &Path,
    closing: bool,
    edits: &mut CaptureEdits,
) -> bool {
    form_group(
        ui,
        theme,
        Icon::Copy,
        tr!(settings.save_options),
        None,
        |ui, _| {
            let mut readable = config.get().capture_preferences.readable;
            if switch_row(
                ui,
                theme,
                tr!(settings.save_log),
                Some(tr!(settings.save_log_hint)),
                &mut readable,
            ) {
                config.apply(Change::RecordLog(readable));
            }
        },
    );
    form_divider(ui, theme);
    let default_text = if default_path.as_os_str().is_empty() {
        tr!(
            settings.default_directory,
            directory = DEFAULT_CAPTURE_DIRECTORY
        )
    } else {
        display_path(default_path)
    };
    let mut browse = false;
    let waiting = edits.pending_directory.is_some();
    let edit = &mut edits.directory;
    let mut path = edit
        .text(&config.get().capture_preferences.directory)
        .to_owned();
    let mut focused = false;
    let mut changed = false;
    form_group(
        ui,
        theme,
        Icon::Edit,
        tr!(settings.directory),
        None,
        |ui, label_id| {
            ui.horizontal_wrapped(|ui| {
                let browse_width = 72.;
                let reset_width = 88.;
                let actions = browse_width + reset_width + 2. * ui.spacing().item_spacing.x;
                let width = ui.available_width();
                let field_width = if width >= actions + CONTROL_WIDTH {
                    width - actions
                } else {
                    width
                };
                ui.spacing_mut().item_spacing.y = controls::INLINE_GAP;
                ui.allocate_ui_with_layout(
                    egui::vec2(field_width, controls::field_height(ui, theme)),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        let field = controls::path_field(
                            ui,
                            theme,
                            "capture-directory",
                            &mut path,
                            &default_text,
                        )
                        .labelled_by(label_id);
                        focused = field.has_focus();
                        // A preedit repaints the widget without changing the confirmed path.
                        changed = field.changed()
                            && path != edit.text(&config.get().capture_preferences.directory);
                    },
                );
                browse = Button::new(theme, tr!(settings.browse))
                    .loading(waiting)
                    .show_width(ui, browse_width)
                    .clicked();
                if Button::new(theme, tr!(settings.restore))
                    .enabled(!waiting && !path.is_empty())
                    .show_width(ui, reset_width)
                    .clicked()
                {
                    path.clear();
                    changed = true;
                    focused = false;
                }
            });
            if changed {
                edits.pending_directory = None;
                edit.replace(path);
            }
            if !closing {
                let purpose = if focused {
                    Purpose::Preview
                } else {
                    Purpose::Commit
                };
                if let Some(Err(warning)) =
                    edit.update(Some(ui.ctx()), config, default_path, purpose)
                {
                    controls::validation_message(ui, theme, warning);
                }
            }
        },
    );
    form_divider(ui, theme);
    form_group(
        ui,
        theme,
        Icon::Clock,
        tr!(settings.segmentation),
        Some(tr!(settings.segment_hint)),
        |ui, _| {
            if let Some(value) = positive_number_row(
                ui,
                theme,
                "segment-size",
                tr!(settings.size_limit),
                tr!(settings.mib),
                config.get().capture_preferences.segment_size_mib,
                &mut edits.size,
            ) {
                config.apply(Change::SegmentSize(value));
            }
            if let Some(value) = positive_number_row(
                ui,
                theme,
                "segment-duration",
                tr!(settings.duration_limit),
                tr!(settings.minutes),
                config.get().capture_preferences.segment_duration_minutes,
                &mut edits.duration,
            ) {
                config.apply(Change::SegmentDuration(value));
            }
        },
    );
    browse
}

fn display_path(path: &Path) -> String {
    let text = path.to_string_lossy();
    if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else {
        text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned()
    }
}
