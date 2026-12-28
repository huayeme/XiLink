use super::{format_bytes, format_choice, BYTES_PER_KB, HEADER_TOOLS};
use crate::core::capture::CaptureDirection;
use crate::core::config::{DisplayMode, HistoryPreferences, SerialPreferences};
use crate::core::data_pipeline::RingBuffer;
use crate::core::events::Notices;
use crate::modules::terminal_log::{LogCache, LogLine, LogPosition, Packet, RecordBreak};
use chrono::{DateTime, Local};
use eframe::egui;
use std::time::{Duration, Instant};
use xilink_i18n::tr;
use xilink_ui::{controls, Icon, ThemeConfig};

pub(super) mod filter;
pub(super) mod traffic;

use filter::FilterState;

#[derive(Default)]
struct FilteredView {
    indices: Vec<usize>,
    revision: u64,
    mode: Option<DisplayMode>,
    scanned_len: usize,
    first_pos: Option<LogPosition>,
    tails: [Option<Tail>; 2],
}

struct Tail {
    index: usize,
    position: LogPosition,
    bytes: usize,
}

impl FilteredView {
    fn reusable_prefix(&self, lines: &[LogLine]) -> usize {
        // With append-only packets, only the last fragment in each direction
        // can grow or lose an incomplete UTF-8 suffix to a later fragment.
        let mut start = self.scanned_len.min(lines.len());
        for tail in self.tails.iter().flatten() {
            if !lines.get(tail.index).is_some_and(|line| {
                line.position == tail.position && line.raw_bytes().len() == tail.bytes
            }) {
                start = start.min(tail.index);
            }
        }
        start
    }
}

pub(super) struct Records {
    rx_bytes: u64,
    tx_bytes: u64,
    omitted_rx_bytes: u64,
    omitted_tx_bytes: u64,
    rx_buffer: RingBuffer<Packet>,
    pending_break: RecordBreak,
    packets_evicted: bool,
    display_limited: bool,
    rx_dirty: bool,
    cached_rx_lines: Vec<LogLine>,
    log_cache: LogCache,
    last_rx_refresh: Option<Instant>,
    data_view: controls::DataView<LogPosition>,
    paused_format: Option<(DisplayMode, bool)>,
    filter: FilterState,
    filtered: FilteredView,
}

impl Default for Records {
    fn default() -> Self {
        Self::new(HistoryPreferences::default())
    }
}

impl Records {
    pub(super) fn new(history: HistoryPreferences) -> Self {
        Self {
            rx_bytes: 0,
            tx_bytes: 0,
            omitted_rx_bytes: 0,
            omitted_tx_bytes: 0,
            rx_buffer: RingBuffer::new(history.max_packets as usize),
            pending_break: RecordBreak::default(),
            packets_evicted: false,
            display_limited: false,
            rx_dirty: false,
            cached_rx_lines: Vec::new(),
            log_cache: LogCache::new(history.max_rows as usize),
            last_rx_refresh: None,
            data_view: controls::DataView::new("rx"),
            paused_format: None,
            filter: FilterState::default(),
            filtered: FilteredView::default(),
        }
    }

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
        if bytes.is_empty() {
            return;
        }
        let sent = matches!(direction, CaptureDirection::Tx);
        if sent {
            self.tx_bytes += bytes.len() as u64;
        } else {
            self.rx_bytes += bytes.len() as u64;
        }
        // Only actual data occupies history. A boundary matters when the next
        // packet arrives, and repeated boundaries need only two direction flags.
        let packet = Packet::fragment(time, bytes, sent, transfer)
            .after(std::mem::take(&mut self.pending_break));
        if self.rx_buffer.push(packet).is_some() {
            self.packets_evicted = true;
        }
        self.rx_dirty = true;
    }

    pub(super) fn gap(&mut self, rx_bytes: u64, tx_bytes: u64) {
        self.rx_bytes += rx_bytes;
        self.tx_bytes += tx_bytes;
        self.omitted_rx_bytes += rx_bytes;
        self.omitted_tx_bytes += tx_bytes;
        self.pending_break.rx |= rx_bytes != 0;
        self.pending_break.tx |= tx_bytes != 0;
    }

    pub(super) fn end_session(&mut self) {
        self.pending_break = RecordBreak { rx: true, tx: true };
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
        // The notice belongs to the snapshot available to copy, even while paused.
        self.display_limited = self.packets_evicted || self.log_cache.rows_clipped();
        // A resume can replace the rows between the toolbar and the data view.
        // Publish the new rows and their matching indices together.
        self.refresh_filtered(prefs.receive_format);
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
            && self.cached_rx_lines.len() > setting!(history.throttle_above_rows)
            && !self
                .log_cache
                .format_changed(prefs.receive_format, prefs.show_timestamp)
        {
            if let Some(last) = self.last_rx_refresh {
                if let Some(remaining) = Duration::from_millis(setting!(history.refresh_ms))
                    .checked_sub(now.duration_since(last))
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
        self.pending_break = RecordBreak::default();
        self.packets_evicted = false;
        self.display_limited = false;
        self.cached_rx_lines.clear();
        self.log_cache.clear();
        self.last_rx_refresh = None;
        self.rx_bytes = 0;
        self.tx_bytes = 0;
        self.omitted_rx_bytes = 0;
        self.omitted_tx_bytes = 0;
        self.rx_dirty = false;
        self.filtered = FilteredView::default();
        self.data_view.clear();
    }

    pub(super) fn has_active_filter(&mut self, prefs: SerialPreferences) -> bool {
        let (mode, _) = self.display_format(prefs);
        self.filter.is_filtering(mode)
    }

    pub(super) fn focus_filter(&mut self) {
        self.filter.request_focus_first();
    }

    fn sync_filtered(&mut self, mode: DisplayMode) -> bool {
        if self.filtered.mode != Some(mode) || self.filtered.revision != self.filter.revision() {
            self.refresh_filtered(mode);
        }
        self.filtered.mode.is_some()
    }

    fn refresh_filtered(&mut self, mode: DisplayMode) {
        if !self.filter.is_filtering(mode) {
            if !self.filtered.indices.is_empty() || self.filtered.mode.is_some() {
                self.filtered = FilteredView::default();
            }
            return;
        }
        let rev = self.filter.revision();
        let len = self.cached_rx_lines.len();
        let first_pos = self.cached_rx_lines.first().map(|l| l.position);
        let start = if self.filtered.mode == Some(mode)
            && self.filtered.revision == rev
            && self.filtered.first_pos == first_pos
        {
            self.filtered.reusable_prefix(&self.cached_rx_lines)
        } else {
            0
        };
        for tail in &mut self.filtered.tails {
            tail.take_if(|row| row.index >= start);
        }
        let indices = &mut self.filtered.indices;
        indices.truncate(indices.partition_point(|&i| i < start));
        for index in start..len {
            let line = &self.cached_rx_lines[index];
            self.filtered.tails[usize::from(line.sent)] = Some(Tail {
                index,
                position: line.position,
                bytes: line.raw_bytes().len(),
            });
            if self.filter.matches(line, mode) {
                indices.push(index);
            }
        }
        self.filtered.revision = rev;
        self.filtered.mode = Some(mode);
        self.filtered.scanned_len = len;
        self.filtered.first_pos = first_pos;
    }

    pub(super) fn show_filter_panel(
        &mut self,
        ui: &mut egui::Ui,
        t: &ThemeConfig,
        prefs: SerialPreferences,
    ) -> bool {
        let (mode, _) = self.display_format(prefs);
        let filtering = self.sync_filtered(mode);
        let total = self.cached_rx_lines.len();
        let matched = if filtering {
            self.filtered.indices.len()
        } else {
            total
        };
        let close = self.filter.show_panel(ui, t, mode, matched, total);
        self.sync_filtered(mode);
        close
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
            let filtering = self.sync_filtered(self.display_format(*prefs).0);
            let visible_count = if filtering {
                self.filtered.indices.len()
            } else {
                self.cached_rx_lines.len()
            };
            let copy_hint = if visible_count == 0 {
                tr!(records.nothing_to_copy)
            } else {
                tr!(records.copy)
            };
            let copy = controls::IconButton::new(t, Icon::Copy, copy_hint)
                .enabled(visible_count > 0)
                .show(ui);
            if copy.clicked() {
                let text = if filtering {
                    self.filtered
                        .indices
                        .iter()
                        .map(|&index| self.cached_rx_lines[index].text())
                        .collect::<Vec<_>>()
                        .join("\n")
                } else {
                    self.cached_rx_lines
                        .iter()
                        .map(LogLine::text)
                        .collect::<Vec<_>>()
                        .join("\n")
                };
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
        if self.display_limited {
            controls::label(ui, controls::notice(t, tr!(records.history_limit)));
        }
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
        } else if self.filtered.mode.is_some() && self.filtered.indices.is_empty() {
            controls::empty_state(
                ui,
                t,
                area,
                Icon::Filter,
                tr!(filter.no_match),
                tr!(filter.no_match_hint),
            );
        } else if let Some(active_mode) = self.filtered.mode {
            let lines = &self.cached_rx_lines;
            let mut highlights = self.filter.highlighter(active_mode);
            self.data_view.show_keyed_highlighted(
                ui,
                t,
                &self.filtered.indices,
                prefs.auto_scroll,
                |&index| lines[index].position,
                (
                    |&index| (lines[index].text(), lines[index].sent),
                    |&index, visible, out| highlights.collect(&lines[index], visible, out),
                ),
            );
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
    pub(super) fn filter_mut(&mut self) -> &mut FilterState {
        &mut self.filter
    }
    pub(super) fn visible_texts(&mut self, prefs: SerialPreferences) -> Vec<String> {
        let (mode, _) = self.display_format(prefs);
        if self.sync_filtered(mode) {
            self.filtered
                .indices
                .iter()
                .map(|&index| self.cached_rx_lines[index].text().to_owned())
                .collect()
        } else {
            self.cached_rx_lines
                .iter()
                .map(|line| line.text().to_owned())
                .collect()
        }
    }
}
