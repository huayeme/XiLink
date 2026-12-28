use super::format_choice;
use crate::core::config::{CapturePreferences, HistoryPreferences, SerialPreferences};
use crate::core::events::{Notices, Wake};
use eframe::egui;
use xilink_i18n::tr;
use xilink_ui::{
    controls, Icon, PanelLimit, RightPanelConfig, ThemeConfig, ThreePanelLayout, TitleTool,
};

mod draft;
mod records;
mod schedule;
mod serial;
#[cfg(test)]
mod tests;
use draft::Draft;
use records::Records;
use schedule::Schedule;
use serial::{BackgroundEvent, Connection, ConnectionState, PortSettings, SendOrigin};

const COMMON_BAUD_RATES: [&str; 13] = [
    "1200", "2400", "4800", "9600", "19200", "38400", "57600", "115200", "230400", "460800",
    "921600", "1000000", "2000000",
];

const HEADER_TOOLS: usize = 3;
const BYTES_PER_KB: u64 = 1_000;

fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 6] = [
        tr!(stats.kilobytes),
        tr!(stats.megabytes),
        tr!(stats.gigabytes),
        tr!(stats.terabytes),
        tr!(stats.petabytes),
        tr!(stats.exabytes),
    ];
    let mut unit = 0;
    let mut divisor = 1u64;
    while unit < UNITS.len() && bytes / divisor >= BYTES_PER_KB {
        divisor *= BYTES_PER_KB;
        unit += 1;
    }
    if unit == 0 {
        return tr!(stats.byte_count, bytes = bytes);
    }
    let mut hundredths = (u128::from(bytes) * 100 + u128::from(divisor / 2)) / u128::from(divisor);
    if hundredths >= 100_000 && unit < UNITS.len() {
        unit += 1;
        hundredths = 100;
    }
    tr!(
        stats.scaled_bytes,
        whole = hundredths / 100,
        fraction = hundredths % 100,
        unit = UNITS[unit - 1]
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RightTool {
    Filter,
    Schedule,
}

pub struct Terminal {
    connection: Connection,
    records: Records,
    draft: Draft,
    schedule: Schedule,
    active_tool: Option<RightTool>,
    available_ports: Vec<String>,
    port_scan: Option<flume::Receiver<Result<Vec<String>, String>>>,
    initial_port_scan: bool,
    notify_port_scan: bool,
    selected_port: String,
    baud_rate_str: String,
    data_bits: serialport::DataBits,
    parity: serialport::Parity,
    stop_bits: serialport::StopBits,
    flow_control: serialport::FlowControl,
    dtr: bool,
    manual_rts: bool,
}

impl Default for Terminal {
    fn default() -> Self {
        Self::with_history(HistoryPreferences::default())
    }
}

impl Terminal {
    fn with_history(history: HistoryPreferences) -> Self {
        Self {
            connection: Connection::default(),
            records: Records::new(history),
            draft: Draft::default(),
            schedule: Schedule::default(),
            active_tool: None,
            available_ports: Vec::new(),
            port_scan: None,
            initial_port_scan: false,
            notify_port_scan: false,
            selected_port: String::new(),
            baud_rate_str: setting!(serial.baud_rate).to_string(),
            data_bits: serialport::DataBits::Eight,
            parity: serialport::Parity::None,
            stop_bits: serialport::StopBits::One,
            flow_control: serialport::FlowControl::None,
            dtr: false,
            manual_rts: false,
        }
    }

    pub(crate) fn ready_for_restart(&self) -> bool {
        self.connection.idle()
    }

    pub fn title_tools(&mut self, prefs: SerialPreferences) -> [TitleTool<'static>; 2] {
        let filter_open = self.active_tool == Some(RightTool::Filter);
        let schedule_open = self.active_tool == Some(RightTool::Schedule);
        [
            TitleTool {
                icon: Icon::Filter,
                label: tr!(filter.title),
                badge: !filter_open && self.records.has_active_filter(prefs),
                active: filter_open,
            },
            TitleTool {
                icon: Icon::Clock,
                label: tr!(schedule.title),
                badge: !schedule_open && self.schedule.is_running(),
                active: schedule_open,
            },
        ]
    }

    pub fn toggle_title_tool(&mut self, index: usize) {
        let Some(tool) = [RightTool::Filter, RightTool::Schedule].get(index).copied() else {
            return;
        };
        if self.active_tool == Some(tool) {
            self.active_tool = None;
        } else {
            self.active_tool = Some(tool);
            match tool {
                RightTool::Filter => self.records.focus_filter(),
                RightTool::Schedule => self.schedule.request_focus_first(),
            }
        }
    }

    pub fn open_filter(&mut self) {
        self.active_tool = Some(RightTool::Filter);
        self.records.focus_filter();
    }

    pub fn layout() -> ThreePanelLayout {
        ThreePanelLayout::new(xilink_ui::PanelConfig {
            sidebar_ratio: 0.25,
            bottom_ratio: 0.20,
            min_sidebar: 228.,
            max_sidebar: 360.,
            min_content: 280.,
            min_bottom: 100.,
            max_sidebar_ratio: 0.35,
            max_bottom_ratio: 0.70,
            min_bottom_ratio_cap: 0.40,
        })
        .with_right(RightPanelConfig {
            ratio: 0.24,
            min: 248.,
            max: 400.,
            max_ratio: 0.36,
        })
    }

    pub fn new(history: HistoryPreferences) -> Self {
        Self {
            initial_port_scan: true,
            ..Self::with_history(history)
        }
    }

    fn is_open(&self) -> bool {
        self.connection.state() == ConnectionState::Open
    }

    fn is_connecting(&self) -> bool {
        self.connection.state() == ConnectionState::Opening
    }

    fn is_closing(&self) -> bool {
        self.connection.state() == ConnectionState::Closing
    }

    fn refresh_ports(&mut self, ctx: &egui::Context, notify: bool) -> std::io::Result<()> {
        if self.port_scan.is_some() {
            return Ok(());
        }
        let (tx, rx) = flume::bounded(1);
        let wake = Wake::from(ctx.clone());
        std::thread::Builder::new()
            .name(concat!(env!("CARGO_PKG_NAME"), "-port-list").to_owned())
            .spawn(move || {
                let result = serialport::available_ports()
                    .map(|ports| ports.into_iter().map(|port| port.port_name).collect())
                    .map_err(|error| error.to_string());
                let _ = tx.send(result);
                wake.now();
            })?;
        self.port_scan = Some(rx);
        self.notify_port_scan = notify;
        Ok(())
    }

    fn reconcile_selected_port(available_ports: &[String], selected_port: &mut String) {
        if !available_ports.contains(selected_port) {
            *selected_port = available_ports.first().cloned().unwrap_or_default();
        }
    }

    pub fn poll_ports(&mut self, ctx: &egui::Context, tx: &Notices) {
        if std::mem::take(&mut self.initial_port_scan) {
            if let Err(error) = self.refresh_ports(ctx, false) {
                tx.error(tr!(serial.scan_failed, error = error));
            }
        }
        let Some(scan) = &self.port_scan else { return };
        let result = match scan.try_recv() {
            Ok(result) => result,
            Err(flume::TryRecvError::Empty) => return,
            Err(flume::TryRecvError::Disconnected) => Err(tr!(serial.scan_stopped).to_owned()),
        };
        self.port_scan = None;
        match result {
            Ok(ports) => {
                self.available_ports = ports;
                if self.connection.state() == ConnectionState::Closed {
                    Self::reconcile_selected_port(&self.available_ports, &mut self.selected_port);
                }
                if self.notify_port_scan {
                    tx.info(tr!(serial.scan_result, count = self.available_ports.len()));
                }
            }
            Err(error) => tx.error(tr!(serial.scan_failed, error = error)),
        }
    }

    fn toggle_port(&mut self, app_tx: &Notices, ctx: egui::Context, capture: &CapturePreferences) {
        match self.connection.state() {
            ConnectionState::Open => {
                self.connection.request_close();
                ctx.request_repaint();
            }
            ConnectionState::Closed => self.open_port(app_tx, ctx, capture, serial::open_device),
            ConnectionState::Opening | ConnectionState::Closing => {}
        }
    }

    fn port_settings(&self) -> Result<PortSettings, &'static str> {
        if self.selected_port.is_empty() {
            return Err(tr!(serial.connect_device));
        }
        let baud_rate = self
            .baud_rate_str
            .trim()
            .parse::<std::num::NonZeroU32>()
            .map_err(|_| tr!(serial.invalid_baud))?;
        Ok(PortSettings {
            name: self.selected_port.clone(),
            baud_rate: baud_rate.get(),
            data_bits: self.data_bits,
            parity: self.parity,
            stop_bits: self.stop_bits,
            flow_control: self.flow_control,
            dtr: self.dtr,
            manual_rts: self.manual_rts,
        })
    }

    fn open_port<P: serial::SerialIo>(
        &mut self,
        app_tx: &Notices,
        ctx: egui::Context,
        capture: &CapturePreferences,
        open: impl FnOnce(&PortSettings) -> serialport::Result<P> + Send + 'static,
    ) {
        let settings = match self.port_settings() {
            Ok(settings) => settings,
            Err(message) => return app_tx.error(message),
        };
        if let Err(err) = self.connection.open(settings, capture, ctx.into(), open) {
            app_tx.error(tr!(serial.start_failed, error = err));
        }
    }

    pub fn poll_schedule(&mut self, ctx: &egui::Context, tx: &Notices) {
        if let Some(delay) = self
            .schedule
            .tick(std::time::Instant::now(), &self.connection, tx)
        {
            ctx.request_repaint_after(delay);
        }
    }

    pub fn handle_background_events(&mut self, app_tx: &Notices) {
        let now = std::time::Instant::now();
        self.connection.poll(app_tx, |event, previous| match event {
            BackgroundEvent::Opened(_) => {}
            BackgroundEvent::Data {
                direction,
                time,
                bytes,
                transfer,
            } => {
                self.records.record(direction, time, bytes, transfer);
            }
            BackgroundEvent::DisplayGap { rx_bytes, tx_bytes } => {
                self.records.gap(rx_bytes, tx_bytes)
            }
            BackgroundEvent::SendDrained(SendOrigin::Manual) => self.draft.drained(),
            BackgroundEvent::SendDrained(SendOrigin::Scheduled(run_id)) => {
                self.schedule.record_drained(run_id, now, app_tx);
            }
            BackgroundEvent::SendFailed(SendOrigin::Manual, error) => {
                let message = match self.draft.interrupted() {
                    Some(progress) => format!("{error}\n{progress}"),
                    None => error,
                };
                app_tx.error(message);
            }
            BackgroundEvent::SendFailed(SendOrigin::Scheduled(run_id), error) => {
                self.schedule.on_send_failed(run_id, error, app_tx);
            }
            BackgroundEvent::Closed(error) => {
                if matches!(previous, ConnectionState::Open | ConnectionState::Closing) {
                    self.records.end_session();
                }
                Self::reconcile_selected_port(&self.available_ports, &mut self.selected_port);
                let unexpected = error.is_some() || previous != ConnectionState::Closing;
                self.schedule.on_connection_closed(unexpected, app_tx);
                let interrupted = self.draft.interrupted();
                match (error, interrupted) {
                    (Some(error), Some(draft)) => app_tx.error(format!("{error}\n{draft}")),
                    (Some(error), None) | (None, Some(error)) => app_tx.error(error),
                    (None, None) if previous == ConnectionState::Closing => {
                        tracing::debug!(target: "serial", "{}", tr!(serial.closed))
                    }
                    _ => {}
                }
            }
        });
    }

    pub(crate) fn connected_for(&self) -> Option<std::time::Duration> {
        self.connection.sample().map(|sample| sample.elapsed)
    }

    pub(crate) fn present_capture_error(&mut self) -> Option<(&'static str, &str)> {
        let hint = if self.connection.state() == ConnectionState::Closed {
            tr!(status.previous_failed)
        } else {
            tr!(status.failed)
        };
        self.connection
            .present_capture_error()
            .map(|reason| (hint, reason))
    }

    pub fn on_exit(&mut self, app_tx: &Notices) {
        self.schedule.stop();
        self.connection.shutdown();
        self.handle_background_events(app_tx);
        if self.connection.state() != ConnectionState::Closed
            && (self.draft.send_pending() || self.schedule.awaiting_result())
        {
            tracing::warn!(target: "serial", "{}", tr!(serial.undrained_exit));
        }
    }

    fn config(
        &mut self,
        ui: &mut egui::Ui,
        t: &ThemeConfig,
        tx: &Notices,
        prefs: &mut SerialPreferences,
        capture: &CapturePreferences,
    ) {
        use serialport::{DataBits::*, FlowControl, Parity, StopBits};
        let width = ui.available_width();
        let form = controls::CompactForm::new(ui, t, tr!(port.baud));
        let edit_w = form.field_width;
        let can_configure = !self.is_open() && !self.is_connecting() && !self.is_closing();
        ui.add_enabled_ui(can_configure, |ui| {
            let port_menu = |ui: &mut egui::Ui, terminal: &mut Self, width: f32| {
                let port = if terminal.selected_port.is_empty() {
                    if terminal.port_scan.is_some() {
                        tr!(port.scanning)
                    } else {
                        tr!(port.empty)
                    }
                } else {
                    terminal.selected_port.as_str()
                };
                let port = port.to_owned();
                controls::combo_box(ui, t, "port", width, &port, |ui| {
                    if terminal.available_ports.is_empty() {
                        controls::label(ui, tr!(port.no_ports));
                    }
                    for port in &terminal.available_ports {
                        controls::dropdown_value(
                            ui,
                            &mut terminal.selected_port,
                            port.clone(),
                            port,
                        );
                    }
                });
            };
            let refresh = |ui: &mut egui::Ui, terminal: &mut Self| {
                let scanning = terminal.port_scan.is_some();
                let hint = if scanning {
                    tr!(port.refreshing)
                } else {
                    tr!(port.refresh)
                };
                let response = controls::IconButton::new(t, Icon::Refresh, hint)
                    .id("refresh-ports")
                    .enabled(!scanning)
                    .show(ui);
                if response.clicked() {
                    if let Err(error) = terminal.refresh_ports(ui.ctx(), true) {
                        tx.error(tr!(serial.scan_failed, error = error));
                    }
                }
            };
            let refresh_space = controls::TOOL_SIZE + ui.spacing().item_spacing.x;
            if form.stacked && edit_w < controls::COMPACT_SELECT_WIDTH + refresh_space {
                ui.horizontal(|ui| {
                    controls::label(ui, controls::field_label(t, tr!(port.name)));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        refresh(ui, self);
                    });
                });
                port_menu(ui, self, edit_w);
            } else {
                form.row(ui, tr!(port.name), |ui| {
                    ui.horizontal(|ui| {
                        port_menu(ui, self, edit_w - refresh_space);
                        refresh(ui, self);
                    });
                });
            }
            form.row(ui, tr!(port.baud), |ui| {
                controls::editable_combo(
                    ui,
                    t,
                    "baud-rate",
                    &mut self.baud_rate_str,
                    edit_w,
                    &COMMON_BAUD_RATES,
                    tr!(port.common_baud),
                );
            });
            form.select(
                ui,
                "data-bits",
                tr!(port.data_bits),
                &mut self.data_bits,
                &[(Eight, "8"), (Seven, "7"), (Six, "6"), (Five, "5")],
            );
            form.select(
                ui,
                "parity",
                tr!(port.parity),
                &mut self.parity,
                &[
                    (Parity::None, tr!(port.none)),
                    (Parity::Even, tr!(port.even)),
                    (Parity::Odd, tr!(port.odd)),
                ],
            );
            form.select(
                ui,
                "stop-bits",
                tr!(port.stop_bits),
                &mut self.stop_bits,
                &[(StopBits::One, "1"), (StopBits::Two, "2")],
            );
            form.select(
                ui,
                "flow-control",
                tr!(port.flow),
                &mut self.flow_control,
                &[
                    (FlowControl::None, tr!(port.flow_none)),
                    (FlowControl::Hardware, tr!(port.flow_hardware)),
                    (FlowControl::Software, tr!(port.flow_software)),
                ],
            );
            ui.allocate_ui_with_layout(
                egui::vec2(width, controls::COMPACT_ROW_HEIGHT),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    let half = (width - ui.spacing().item_spacing.x) * 0.5;
                    controls::switch(ui, t, half, tr!(port.dtr), &mut self.dtr);
                    if self.flow_control == FlowControl::Hardware {
                        controls::label(ui, controls::field_label(t, tr!(port.rts)));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            controls::label(ui, controls::field_label(t, tr!(port.automatic)))
                                .on_hover_text(tr!(port.rts_auto_hint));
                        });
                    } else {
                        controls::switch(ui, t, half, tr!(port.rts), &mut self.manual_rts);
                    }
                },
            );
        });
        let btn = if self.is_connecting() {
            tr!(port.opening)
        } else if self.is_closing() {
            tr!(port.closing)
        } else if self.is_open() {
            tr!(port.close)
        } else {
            tr!(port.open)
        };
        let variant = if self.is_open() || self.is_closing() {
            controls::ButtonVariant::Danger
        } else {
            controls::ButtonVariant::Primary
        };
        let response = controls::Button::new(t, btn)
            .id("connection")
            .variant(variant)
            .loading(self.is_connecting() || self.is_closing())
            .show_width(ui, width);
        if response.clicked() {
            self.toggle_port(tx, ui.ctx().clone(), capture);
        }
        form.section(ui, Icon::Down, tr!(settings.receive), |ui| {
            let (_, mut timestamp) = self.records.display_format(*prefs);
            ui.add_enabled_ui(!self.records.paused(), |ui| {
                if controls::switch(ui, t, width, tr!(settings.timestamp), &mut timestamp)
                    .on_disabled_hover_text(tr!(records.timestamp_locked))
                    .changed()
                {
                    prefs.show_timestamp = timestamp;
                }
            });
            controls::switch(
                ui,
                t,
                width,
                tr!(settings.auto_scroll),
                &mut prefs.auto_scroll,
            );
        });
        form.section(ui, Icon::Up, tr!(settings.send), |ui| {
            controls::switch(
                ui,
                t,
                width,
                tr!(settings.append_crlf),
                &mut prefs.append_crlf,
            );
        });
        form.section(ui, Icon::Chart, tr!(stats.title), |ui| {
            controls::transfer_stats(ui, t, self.records.transfer_rows(self.connection.sample()));
        });
    }

    pub fn show_content(
        &mut self,
        ui: &mut egui::Ui,
        t: &ThemeConfig,
        tx: &Notices,
        layout: &mut ThreePanelLayout,
        prefs: &mut SerialPreferences,
        capture: &CapturePreferences,
    ) {
        if let Some(sample) = self.connection.sample() {
            ui.ctx().request_repaint_after(
                sample
                    .next
                    .saturating_duration_since(std::time::Instant::now()),
            );
        }
        // Keep focused widgets alive for IME, shortcuts and popup interactions.
        // Background events are always drained separately by App::logic.
        if ui.opacity() == 0.0
            && !self.draft.composing()
            && !ui.ctx().egui_wants_keyboard_input()
            && !egui::Popup::is_any_open(ui.ctx())
            && !ui.input(|i| {
                i.pointer
                    .press_origin()
                    .is_some_and(|p| ui.max_rect().contains(p))
                    || i.pointer.any_released()
                    || i.events.iter().any(|e| {
                        matches!(
                            e,
                            egui::Event::Key { .. }
                                | egui::Event::Ime(_)
                                | egui::Event::MouseWheel { .. }
                        )
                    })
            })
        {
            return;
        }
        if ui.is_enabled()
            && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::F))
        {
            self.open_filter();
        }
        let rects = layout.compute_with_right(
            ui.available_rect_before_wrap(),
            t.spacing(),
            self.active_tool.is_some(),
        );
        controls::panel(ui, t, rects.sidebar, "connection", |ui| {
            ui.horizontal(|ui| controls::heading(ui, t, Icon::Sliders, tr!(port.title)));
            controls::divider(ui, t);
            // The scroll margin is part of the 8-point gap below this divider.
            // Counting it twice makes the sidebar scroll at the default window height.
            ui.add_space(-f32::from(ui.spacing().scroll.content_margin.top));
            controls::vertical_scroll_area()
                .id_salt("settings")
                .min_scrolled_height(0.)
                .auto_shrink([false, false])
                .show(ui, |ui| self.config(ui, t, tx, prefs, capture));
        });
        controls::panel(ui, t, rects.top, "receive", |ui| {
            self.records
                .show(self.connection.connected(), ui, t, tx, prefs)
        });
        controls::panel(ui, t, rects.bottom, "send", |ui| {
            self.draft.show(&self.connection, ui, t, tx, prefs)
        });
        if let (Some(tool), Some(right)) = (self.active_tool, rects.right) {
            let mut close = false;
            let mut send_once = None;
            controls::panel(ui, t, right, "right-tool", |ui| match tool {
                RightTool::Filter => {
                    close = self.records.show_filter_panel(ui, t, *prefs);
                }
                RightTool::Schedule => {
                    let outcome = self.schedule.show_panel(
                        ui,
                        t,
                        &self.connection,
                        self.draft.send_pending(),
                        tx,
                    );
                    close = outcome.close;
                    send_once = outcome.send_once;
                }
            });
            if let Some(bytes) = send_once {
                self.draft.send_bytes(&self.connection, tx, bytes);
            }
            if close {
                self.active_tool = None;
            }
        }
        if let Some(limit) = layout.handle_splitters_with_right(
            ui,
            &rects,
            tr!(layout.resize_sidebar),
            tr!(layout.resize_draft),
            self.active_tool.map(|_| tr!(layout.resize_right)),
        ) {
            let message = match limit {
                PanelLimit::SidebarMin => tr!(layout.sidebar_min),
                PanelLimit::SidebarMax => tr!(layout.sidebar_max),
                PanelLimit::RightMin => tr!(layout.right_min),
                PanelLimit::RightMax => tr!(layout.right_max),
                PanelLimit::BottomMin => tr!(layout.draft_min),
                PanelLimit::TopMin => tr!(layout.records_min),
            };
            tx.info(message);
        }
    }
}
