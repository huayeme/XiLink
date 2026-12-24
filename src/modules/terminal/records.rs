use super::{format_bytes, format_choice, BYTES_PER_KB, HEADER_TOOLS};
use crate::core::capture::CaptureDirection;
use crate::core::config::{DisplayMode, SerialPreferences};
use crate::core::data_pipeline::RingBuffer;
use crate::core::events::Notices;
use crate::modules::terminal_log::{LogCache, LogLine, LogPosition, Packet};
use chrono::{DateTime, Local};
use eframe::egui;
use std::time::{Duration, Instant};
use xilink_i18n::tr;
use xilink_ui::{controls, Icon, ThemeConfig};

pub(super) mod traffic;

const HISTORY_PACKETS: usize = 5000;

pub(super) struct Records {
    rx_bytes: u64,
    tx_bytes: u64,
    omitted_rx_bytes: u64,
    omitted_tx_bytes: u64,
    rx_buffer: RingBuffer<Packet>,
    rx_dirty: bool,
    cached_rx_lines: Vec<LogLine>,
    log_cache: LogCache,
    last_rx_refresh: Option<Instant>,
    data_view: controls::DataView<LogPosition>,
    paused_format: Option<(DisplayMode, bool)>,
}

impl Default for Records {
    fn default() -> Self {
        Self {
            rx_bytes: 0,
            tx_bytes: 0,
            omitted_rx_bytes: 0,
            omitted_tx_bytes: 0,
            rx_buffer: RingBuffer::new(HISTORY_PACKETS),
            rx_dirty: false,
            cached_rx_lines: Vec::new(),
            log_cache: LogCache::default(),
            last_rx_refresh: None,
            data_view: controls::DataView::new("rx"),
            paused_format: None,
        }
    }
}

impl Records {
    pub(super) fn totals(&self) -> (u64, u64) {
        (self.rx_bytes, self.tx_bytes)
    }

    pub(super) fn transfer_rows(
        &self,
        sample: Option<traffic::Sample>,
    ) -> [controls::TransferRow; 2] {
        let (rx, tx) = self.totals();
        let [rx_rate, tx_rate] = sample.map_or([0; 2], |s| s.rates);
        let row = |bytes, rate| controls::TransferRow {
            total: format_bytes(bytes),
            exact_total: tr!(stats.byte_count, bytes = bytes),
            rate: tr!(stats.rate, amount = format_bytes(rate)),
            exact_rate: tr!(stats.rate, amount = tr!(stats.byte_count, bytes = rate)),
        };
        [row(rx, rx_rate), row(tx, tx_rate)]
    }

    pub(super) fn paused(&self) -> bool {
        self.paused_format.is_some()
    }

    pub(super) fn set_paused(&mut self, paused: bool, prefs: SerialPreferences) {
        if paused == self.paused() {
            return;
        }
        if paused {
            self.paused_format = Some(self.display_format(prefs));
        } else {
            self.paused_format = None;
            self.refresh_rx_display(prefs);
        }
    }

    pub(super) fn display_format(&self, prefs: SerialPreferences) -> (DisplayMode, bool) {
        self.paused_format
            .unwrap_or((prefs.receive_format, prefs.show_timestamp))
    }

    pub(super) fn record(
        &mut self,
        direction: CaptureDirection,
        time: DateTime<Local>,
        bytes: Vec<u8>,
        transfer: Option<(u64, bool)>,
    ) {
        let sent = matches!(direction, CaptureDirection::Tx);
        if sent {
            self.tx_bytes += bytes.len() as u64;
        } else {
            self.rx_bytes += bytes.len() as u64;
        }
        self.rx_buffer
            .push(Packet::fragment(time, bytes, sent, transfer));
        self.rx_dirty = true;
    }

    pub(super) fn gap(&mut self, rx_bytes: u64, tx_bytes: u64) {
        self.rx_bytes += rx_bytes;
        self.tx_bytes += tx_bytes;
        self.omitted_rx_bytes += rx_bytes;
        self.omitted_tx_bytes += tx_bytes;
        if rx_bytes != 0 {
            self.rx_buffer.push(Packet::RxGap);
            self.rx_dirty = true;
        }
        if tx_bytes != 0 {
            self.rx_buffer.push(Packet::TxGap);
            self.rx_dirty = true;
        }
    }

    pub(super) fn end_session(&mut self) {
        self.rx_buffer.push(Packet::SessionBoundary);
        self.rx_dirty = true;
    }

    fn rebuild_rx_cache(&mut self, prefs: SerialPreferences) {
        let (first, second) = self.rx_buffer.as_slices();
        // Release the previous snapshot so the stream can append in place.
        self.cached_rx_lines.clear();
        self.cached_rx_lines = self.log_cache.render(
            first.iter().chain(second),
            prefs.receive_format,
            prefs.show_timestamp,
        );
    }

    pub(super) fn refresh_rx_display(&mut self, prefs: SerialPreferences) {
        if self.paused() {
            return;
        }
        let reformat = self
            .log_cache
            .format_changed(prefs.receive_format, prefs.show_timestamp);
        if reformat {
            self.data_view.reset_horizontal();
        }
        if self.rx_dirty || reformat {
            self.rebuild_rx_cache(prefs);
            self.rx_dirty = false;
            self.last_rx_refresh = Some(Instant::now());
        }
    }

    pub(super) fn refresh_rx_frame(
        &mut self,
        ctx: &egui::Context,
        now: Instant,
        prefs: SerialPreferences,
    ) {
        if self.paused() {
            return;
        }
        if self.rx_dirty
            && self.cached_rx_lines.len() > 256
            && !self
                .log_cache
                .format_changed(prefs.receive_format, prefs.show_timestamp)
        {
            if let Some(last) = self.last_rx_refresh {
                if let Some(remaining) =
                    Duration::from_millis(40).checked_sub(now.duration_since(last))
                {
                    ctx.request_repaint_after(remaining);
                    return;
                }
            }
        }
        self.refresh_rx_display(prefs);
    }

    pub(super) fn clear_records(&mut self) {
        self.rx_buffer.clear();
        self.cached_rx_lines.clear();
        self.log_cache = LogCache::default();
        self.last_rx_refresh = None;
        self.rx_bytes = 0;
        self.tx_bytes = 0;
        self.omitted_rx_bytes = 0;
        self.omitted_tx_bytes = 0;
        self.rx_dirty = false;
        self.data_view.clear();
    }

    pub(super) fn show(
        &mut self,
        connected: bool,
        ui: &mut egui::Ui,
        t: &ThemeConfig,
        tx: &Notices,
        prefs: &mut SerialPreferences,
    ) {
        let header = controls::data_header(
            ui,
            t,
            Icon::Wave,
            (tr!(records.title), tr!(records.short_title)),
            HEADER_TOOLS,
            |ui| {
                let (mut mode, _) = self.display_format(*prefs);
                ui.add_enabled_ui(!self.paused(), |ui| {
                    if format_choice(ui, t, "rx", &mut mode) {
                        prefs.receive_format = mode;
                    }
                });
            },
        );
        self.refresh_rx_frame(ui.ctx(), Instant::now(), *prefs);
        header.tools(ui, |ui| {
            let can_clear = !self.rx_buffer.is_empty() || self.rx_bytes != 0 || self.tx_bytes != 0;
            let clear = controls::IconButton::new(t, Icon::Trash, tr!(records.clear))
                .enabled(can_clear)
                .show(ui);
            if clear.clicked() {
                self.clear_records();
                tx.info(tr!(records.cleared));
            }
            let copy_hint = if self.cached_rx_lines.is_empty() {
                tr!(records.nothing_to_copy)
            } else {
                tr!(records.copy)
            };
            let copy = controls::IconButton::new(t, Icon::Copy, copy_hint)
                .enabled(!self.cached_rx_lines.is_empty())
                .show(ui);
            if copy.clicked() {
                let text = self
                    .cached_rx_lines
                    .iter()
                    .map(LogLine::text)
                    .collect::<Vec<_>>()
                    .join("\n");
                ui.ctx().copy_text(text);
                tx.info(tr!(records.copied));
            }
            let (icon, hint) = if self.paused() {
                (Icon::Play, tr!(records.resume))
            } else {
                (Icon::Pause, tr!(records.pause))
            };
            let toggle = controls::IconButton::new(t, icon, hint)
                .id("pause-display")
                .selected(self.paused())
                .show(ui);
            if toggle.clicked() {
                self.set_paused(!self.paused(), *prefs);
                tx.info(if self.paused() {
                    tr!(records.paused_notice)
                } else {
                    tr!(records.resumed)
                });
            }
        });
        if self.omitted_rx_bytes != 0 || self.omitted_tx_bytes != 0 {
            let notice = controls::label(
                ui,
                controls::notice(
                    t,
                    tr!(
                        records.omitted,
                        rx = format_bytes(self.omitted_rx_bytes),
                        tx = format_bytes(self.omitted_tx_bytes)
                    ),
                ),
            );
            if self.omitted_rx_bytes.max(self.omitted_tx_bytes) >= BYTES_PER_KB {
                notice.on_hover_text(tr!(
                    records.omitted_bytes,
                    rx = self.omitted_rx_bytes,
                    tx = self.omitted_tx_bytes
                ));
            }
        }
        let area = ui.available_rect_before_wrap();
        if !area.is_positive() {
            return;
        }
        if self.cached_rx_lines.is_empty() {
            let (title, sub) = if self.paused() {
                (tr!(records.paused), tr!(records.paused_hint))
            } else if connected {
                (tr!(records.waiting_data), tr!(records.connected_hint))
            } else {
                (tr!(records.waiting_connection), tr!(records.connect_hint))
            };
            controls::empty_state(ui, t, area, Icon::Wave, title, sub);
        } else {
            self.data_view.show_keyed(
                ui,
                t,
                &self.cached_rx_lines,
                prefs.auto_scroll,
                |line| line.position,
                |line| (line.text(), line.sent),
            );
        }
    }
}

#[cfg(test)]
impl Records {
    pub(super) fn lines(&self) -> &[LogLine] {
        &self.cached_rx_lines
    }
    pub(super) fn omitted(&self) -> (u64, u64) {
        (self.omitted_rx_bytes, self.omitted_tx_bytes)
    }
    pub(super) fn packets(&self) -> (&[Packet], &[Packet]) {
        self.rx_buffer.as_slices()
    }
    pub(super) fn last_refresh(&self) -> Option<Instant> {
        self.last_rx_refresh
    }
    pub(super) fn dirty(&self) -> bool {
        self.rx_dirty
    }
}
