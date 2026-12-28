use super::{
    draft::{Draft, PayloadError},
    serial::{Connection, SendError, SendOrigin, SendProgress},
};
use crate::core::config::DisplayMode;
use crate::core::events::Notices;
use eframe::egui;
use std::cell::OnceCell;
use std::collections::VecDeque;
use std::num::NonZeroU64;
use std::time::{Duration, Instant};
use xilink_i18n::tr;
use xilink_ui::{controls, Icon, ThemeConfig};

const MAX_ITEMS: usize = setting!(schedule.max_items);
pub(super) const MIN_INTERVAL_MS: u64 = 10;
pub(super) const MAX_INTERVAL_MS: u64 = 86_400_000;
const DEFAULT_INTERVAL_MS: u64 = setting!(schedule.default_interval_ms);
const _: () =
    assert!(MIN_INTERVAL_MS <= DEFAULT_INTERVAL_MS && DEFAULT_INTERVAL_MS <= MAX_INTERVAL_MS);

#[derive(Clone, Debug)]
pub(super) struct ScheduleItem {
    id: u64,
    enabled: bool,
    pub(super) format: DisplayMode,
    payload: String,
    interval_text: String,
    repeat_text: String,
    validation: OnceCell<Result<(), PayloadError>>,
}

impl ScheduleItem {
    fn new(id: u64) -> Self {
        Self {
            id,
            enabled: true,
            format: DisplayMode::Ascii,
            payload: String::new(),
            interval_text: DEFAULT_INTERVAL_MS.to_string(),
            repeat_text: String::new(),
            validation: OnceCell::new(),
        }
    }

    fn payload_error(&self) -> Option<&'static str> {
        self.validation
            .get_or_init(|| Draft::validate_payload(&self.payload, self.format))
            .err()
            .map(PayloadError::message)
    }

    #[cfg(test)]
    pub(super) fn command(payload: &str, interval: &str, repeat: &str) -> Self {
        Self {
            payload: payload.into(),
            interval_text: interval.into(),
            repeat_text: repeat.into(),
            ..Self::new(1)
        }
    }
}

struct ActiveTask {
    item_index: usize,
    bytes: Vec<u8>,
    interval: Duration,
    limit: Option<u64>,
    next_due: Instant,
    sent_count: u64,
    queued_or_inflight: bool,
}

impl ActiveTask {
    fn finished(&self) -> bool {
        self.limit.is_some_and(|limit| self.sent_count >= limit)
    }

    fn ready_at(&self) -> Option<Instant> {
        (!self.queued_or_inflight && !self.finished()).then_some(self.next_due)
    }

    fn progress(&self) -> String {
        match self.limit {
            Some(limit) => tr!(
                schedule.progress_total,
                sent = self.sent_count,
                total = limit
            ),
            None => tr!(schedule.progress_count, sent = self.sent_count),
        }
    }
}

struct InFlight {
    run_id: u64,
    task_index: usize,
    progress: SendProgress,
    total: usize,
}

impl InFlight {
    fn interrupted(&self) -> String {
        tr!(
            schedule.interrupted,
            accepted = self.progress.accepted(),
            total = self.total
        )
    }
}

struct ActiveRun {
    run_id: u64,
    tasks: Vec<ActiveTask>,
    queued: VecDeque<usize>,
}

impl ActiveRun {
    fn total_sent(&self) -> u128 {
        self.tasks
            .iter()
            .map(|task| u128::from(task.sent_count))
            .sum()
    }

    fn next_due(&self) -> Option<Instant> {
        self.tasks.iter().filter_map(ActiveTask::ready_at).min()
    }
}

pub(super) struct SchedulePanelOutcome {
    pub(super) close: bool,
    pub(super) send_once: Option<Vec<u8>>,
}

pub(super) struct Schedule {
    items: Vec<ScheduleItem>,
    next_id: u64,
    append_crlf: bool,
    next_run_id: u64,
    focus_item: Option<u64>,
    active: Option<ActiveRun>,
    // A stopped run may still own the single write until the worker confirms its result.
    in_flight: Option<InFlight>,
}

impl Default for Schedule {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            next_id: 1,
            append_crlf: false,
            next_run_id: 1,
            focus_item: None,
            active: None,
            in_flight: None,
        }
    }
}

impl Schedule {
    pub(super) fn is_running(&self) -> bool {
        self.active.is_some()
    }

    pub(super) fn awaiting_result(&self) -> bool {
        self.in_flight.is_some()
    }

    pub(super) fn request_focus_first(&mut self) {
        if self.active.is_none() {
            if let Some(first) = self.items.first() {
                self.focus_item = Some(first.id);
            }
        }
    }

    fn add_item(&mut self) {
        if self.items.len() >= MAX_ITEMS || self.active.is_some() {
            return;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.items.push(ScheduleItem::new(id));
        self.focus_item = Some(id);
    }

    pub(super) fn start_disabled_reason(&self, connection: &Connection) -> Option<&'static str> {
        if let Some(reason) = connection.send_unavailable() {
            return Some(reason);
        }
        let mut enabled_any = false;
        for item in &self.items {
            if !item.enabled {
                continue;
            }
            enabled_any = true;
            if let Err(err) = parse_repeat(&item.repeat_text) {
                return Some(err);
            }
            if let Err(err) = parse_interval(&item.interval_text) {
                return Some(err);
            }
            if let Some(err) = item.payload_error() {
                return Some(err);
            }
        }
        if !enabled_any {
            return Some(tr!(schedule.no_enabled));
        }
        None
    }

    pub(super) fn start(
        &mut self,
        now: Instant,
        connection: &Connection,
        notices: &Notices,
    ) -> Option<Duration> {
        if self.active.is_some() {
            return self.tick(now, connection, notices);
        }
        if let Some(reason) = self.start_disabled_reason(connection) {
            notices.error(reason);
            return None;
        }
        let mut tasks = Vec::new();
        for (item_index, item) in self.items.iter().enumerate() {
            if !item.enabled {
                continue;
            }
            let limit = match parse_repeat(&item.repeat_text) {
                Ok(limit) => limit,
                Err(err) => {
                    notices.error(err);
                    return None;
                }
            };
            let interval = match parse_interval(&item.interval_text) {
                Ok(interval) => interval,
                Err(err) => {
                    notices.error(err);
                    return None;
                }
            };
            let bytes = match Draft::decode_payload(&item.payload, item.format, self.append_crlf) {
                Ok(bytes) => bytes,
                Err(err) => {
                    notices.error(err.message());
                    return None;
                }
            };
            tasks.push(ActiveTask {
                item_index,
                bytes,
                interval,
                limit,
                next_due: now,
                sent_count: 0,
                queued_or_inflight: false,
            });
        }
        if tasks.is_empty() {
            notices.error(tr!(schedule.no_enabled));
            return None;
        }
        let run_id = self.next_run_id;
        self.next_run_id = self.next_run_id.wrapping_add(1);
        self.active = Some(ActiveRun {
            run_id,
            tasks,
            queued: VecDeque::new(),
        });
        self.tick(now, connection, notices)
    }

    pub(super) fn stop(&mut self) {
        self.active = None;
        if self
            .in_flight
            .as_ref()
            .is_some_and(|write| write.progress.cancel_if_unstarted())
        {
            self.in_flight = None;
        }
    }

    fn take_write(&mut self, run_id: u64) -> Option<InFlight> {
        self.in_flight.take_if(|write| write.run_id == run_id)
    }

    pub(super) fn tick(
        &mut self,
        now: Instant,
        connection: &Connection,
        notices: &Notices,
    ) -> Option<Duration> {
        let run = self.active.as_mut()?;
        if connection.send_unavailable().is_some() {
            return None;
        }
        let mut due = Vec::new();
        for (index, task) in run.tasks.iter().enumerate() {
            if let Some(when) = task.ready_at().filter(|&when| when <= now) {
                due.push((when, index));
            }
        }
        due.sort_by_key(|&(when, index)| (when, index));
        for (_, index) in due {
            run.tasks[index].queued_or_inflight = true;
            run.queued.push_back(index);
        }

        if self.in_flight.is_none() {
            if let Some(&task_index) = run.queued.front() {
                let bytes = &run.tasks[task_index].bytes;
                match connection.try_send(bytes.clone(), SendOrigin::Scheduled(run.run_id)) {
                    Ok(progress) => {
                        run.queued.pop_front();
                        self.in_flight = Some(InFlight {
                            run_id: run.run_id,
                            task_index,
                            progress,
                            total: bytes.len(),
                        });
                    }
                    Err(SendError::QueueFull) => {}
                    Err(SendError::Unavailable(reason)) => {
                        self.active = None;
                        notices.error(tr!(schedule.stopped, reason = reason));
                        return None;
                    }
                }
            }
        }
        run.next_due().map(|due| due.saturating_duration_since(now))
    }

    pub(super) fn record_drained(&mut self, run_id: u64, now: Instant, notices: &Notices) {
        let Some(write) = self.take_write(run_id) else {
            return;
        };
        let Some(run) = self.active.as_mut().filter(|run| run.run_id == run_id) else {
            return;
        };
        let task = &mut run.tasks[write.task_index];
        task.sent_count += 1;
        task.queued_or_inflight = false;
        if !task.finished() {
            // Queue time does not count toward the interval. Never catch up missed periods.
            task.next_due = write.progress.started_at().unwrap_or(now) + task.interval;
        }
        if run.tasks.iter().all(ActiveTask::finished) {
            let total = run.total_sent();
            self.active = None;
            notices.info(tr!(schedule.completed, count = total));
        }
    }

    pub(super) fn on_send_failed(&mut self, run_id: u64, error: String, notices: &Notices) {
        let Some(write) = self.take_write(run_id) else {
            return;
        };
        let reason = if self.active.take_if(|run| run.run_id == run_id).is_some() {
            tr!(schedule.stopped, reason = error)
        } else {
            tr!(schedule.previous_failed, reason = error)
        };
        notices.error(format!("{reason}\n{}", write.interrupted()));
    }

    pub(super) fn on_connection_closed(&mut self, unexpected: bool, notices: &Notices) {
        let was_running = self.active.take().is_some();
        if let Some(write) = self.in_flight.take() {
            notices.error(format!(
                "{}\n{}",
                tr!(schedule.disconnected),
                write.interrupted()
            ));
        } else if was_running && unexpected {
            notices.error(tr!(schedule.disconnected));
        }
    }

    fn header_progress(&self) -> Option<String> {
        let run = self.active.as_ref()?;
        let sent = run.total_sent();
        let target: Option<u128> = run
            .tasks
            .iter()
            .map(|task| task.limit.map(u128::from))
            .sum();
        Some(match target {
            Some(total) => tr!(schedule.progress_total, sent = sent, total = total),
            None => tr!(schedule.progress_count, sent = sent),
        })
    }

    pub(super) fn show_panel(
        &mut self,
        ui: &mut egui::Ui,
        t: &ThemeConfig,
        connection: &Connection,
        draft_pending: bool,
        notices: &Notices,
    ) -> SchedulePanelOutcome {
        let mut close_requested = false;
        let mut send_once = None;
        let running = self.active.is_some();

        // Header row: icon + title on left, optional progress + collapse button on right
        ui.horizontal(|ui| {
            controls::heading(ui, t, Icon::Clock, tr!(schedule.title));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let collapse =
                    controls::IconButton::new(t, Icon::ChevronRight, tr!(filter.collapse))
                        .id("collapse-schedule")
                        .show(ui);
                if collapse.clicked() {
                    close_requested = true;
                }
                if let Some(progress) = self.header_progress() {
                    controls::label(ui, controls::secondary(t, progress));
                }
            });
        });
        controls::divider(ui, t);

        // Anchor the action to the panel, independent of scroll margins and item spacing.
        let mut footer = ui.available_rect_before_wrap();
        footer.min.y = (footer.bottom() - controls::field_height(ui, t)).max(footer.top());
        ui.add_space(-f32::from(ui.spacing().scroll.content_margin.top));
        let mut options = footer.translate(egui::vec2(0., -footer.height() - controls::INLINE_GAP));
        options.min.y = options.bottom() - controls::COMPACT_ROW_HEIGHT;
        let scroll_h = (options.top() - controls::ROW_GAP - ui.cursor().top()).max(0.);

        let mut remove_index = None;
        let mut add_requested = false;
        let mut changed = false;
        let focus_target = self.focus_item.take();
        let conn_unavailable = connection.send_unavailable();

        controls::vertical_scroll_area()
            .id_salt("schedule-items")
            .max_height(scroll_h)
            .min_scrolled_height(0.)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let inner_w = ui.available_width();
                let mut tasks = self.active.iter().flat_map(|run| &run.tasks).peekable();
                for (index, item) in self.items.iter_mut().enumerate() {
                    if index > 0 {
                        // The divider already has an inline gap. Top up to the group spacing.
                        ui.add_space(controls::ROW_GAP - controls::INLINE_GAP);
                        controls::divider(ui, t);
                        ui.add_space(controls::ROW_GAP - controls::INLINE_GAP);
                    }
                    let (interval_error, repeat_error, payload_error) = if running {
                        (None, None, None)
                    } else {
                        (
                            parse_interval(&item.interval_text).err(),
                            parse_repeat(&item.repeat_text).err(),
                            item.payload_error(),
                        )
                    };
                    let send_once_disabled_hint = if running {
                        Some(tr!(schedule.running_locked))
                    } else if draft_pending {
                        Some(tr!(draft.draining))
                    } else if let Some(reason) = conn_unavailable {
                        Some(reason)
                    } else {
                        payload_error
                    };
                    let task = tasks.next_if(|task| task.item_index == index);
                    let progress_text = task.map(ActiveTask::progress);
                    let progress_counts =
                        task.and_then(|task| Some((task.sent_count, task.limit?)));
                    let payload_error = payload_error.filter(|_| !item.payload.is_empty());
                    let mut is_hex = item.format == DisplayMode::Hex;
                    let placeholder = if is_hex {
                        tr!(schedule.placeholder_hex)
                    } else {
                        tr!(schedule.placeholder_utf8)
                    };
                    let outcome = controls::schedule_item_card(
                        ui,
                        controls::ScheduleItemProps {
                            theme: t,
                            id: egui::IdSalt::new(("schedule-item", item.id)),
                            width: inner_w,
                            locked: running,
                            enabled: &mut item.enabled,
                            is_hex: &mut is_hex,
                            interval: &mut item.interval_text,
                            repeat: &mut item.repeat_text,
                            repeat_label: tr!(schedule.repeat),
                            repeat_placeholder: tr!(schedule.infinite),
                            repeat_unit: tr!(schedule.cycles),
                            repeat_error,
                            payload: &mut item.payload,
                            utf8_label: tr!(settings.utf8),
                            hex_label: tr!(settings.hex),
                            switch_to_hex: tr!(schedule.switch_to_hex),
                            switch_to_utf8: tr!(schedule.switch_to_utf8),
                            toggle_label: tr!(schedule.toggle_item),
                            interval_unit: tr!(schedule.ms),
                            interval_hint: tr!(schedule.interval_hint),
                            payload_placeholder: placeholder,
                            remove_label: tr!(schedule.remove_item),
                            send_once_label: tr!(schedule.send_once),
                            send_once_disabled_hint,
                            progress_text: progress_text.as_deref(),
                            progress_counts,
                            interval_error,
                            payload_error,
                            request_focus: focus_target == Some(item.id),
                        },
                    );
                    item.format = if is_hex {
                        DisplayMode::Hex
                    } else {
                        DisplayMode::Ascii
                    };
                    if outcome.changed {
                        // Revalidate before the footer reads this edit in the same frame.
                        item.validation.take();
                        changed = true;
                    }
                    if outcome.submitted {
                        add_requested = true;
                    }
                    if outcome.remove {
                        remove_index = Some(index);
                    }
                    if outcome.send_once {
                        match Draft::decode_payload(&item.payload, item.format, self.append_crlf) {
                            Ok(bytes) => send_once = Some(bytes),
                            Err(err) => notices.error(err.message()),
                        }
                    }
                }

                if !self.items.is_empty() {
                    ui.add_space(controls::ROW_GAP - controls::INLINE_GAP);
                }
                if !running
                    && self.items.len() < MAX_ITEMS
                    && controls::Button::new(t, tr!(schedule.add_item))
                        .id("add-schedule-item")
                        .icon(Icon::Plus)
                        .show_width(ui, inner_w)
                        .clicked()
                {
                    add_requested = true;
                }
            });

        let mut options_ui = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("schedule-options")
                .max_rect(options),
        );
        options_ui.add_enabled_ui(!running, |ui| {
            changed |= controls::switch(
                ui,
                t,
                options.width(),
                tr!(settings.append_crlf),
                &mut self.append_crlf,
            )
            .changed();
        });

        if let Some(index) = remove_index {
            self.items.remove(index);
            changed = true;
        }
        if add_requested {
            self.add_item();
            changed = true;
        }

        let toggled = if self.active.is_some() {
            let clicked = controls::Button::new(t, tr!(schedule.stop))
                .id("toggle-schedule")
                .variant(controls::ButtonVariant::Danger)
                .at(ui, footer)
                .clicked();
            if clicked {
                self.stop();
            }
            clicked
        } else {
            let disabled_reason = self.start_disabled_reason(connection);
            let mut button = controls::Button::new(t, tr!(schedule.start))
                .id("toggle-schedule")
                .variant(controls::ButtonVariant::Primary)
                .enabled(disabled_reason.is_none());
            if let Some(reason) = disabled_reason {
                button = button.tooltip(reason);
            }
            let clicked = button.at(ui, footer).clicked();
            if clicked {
                if let Some(delay) = self.start(Instant::now(), connection, notices) {
                    ui.ctx().request_repaint_after(delay);
                }
            }
            clicked
        };

        if changed || toggled || close_requested || send_once.is_some() {
            ui.ctx().request_repaint();
        }

        SchedulePanelOutcome {
            close: close_requested,
            send_once,
        }
    }
}

fn parse_interval(text: &str) -> Result<Duration, &'static str> {
    let trimmed = text.trim();
    let ms = trimmed
        .parse::<u64>()
        .map_err(|_| tr!(schedule.invalid_interval))?;
    if !(MIN_INTERVAL_MS..=MAX_INTERVAL_MS).contains(&ms) {
        return Err(tr!(schedule.invalid_interval));
    }
    Ok(Duration::from_millis(ms))
}

fn parse_repeat(text: &str) -> Result<Option<u64>, &'static str> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let count = trimmed
        .parse::<NonZeroU64>()
        .map_err(|_| tr!(schedule.invalid_repeat))?;
    Ok(Some(count.get()))
}

#[cfg(test)]
impl Schedule {
    pub(super) fn set_items(&mut self, items: Vec<ScheduleItem>) {
        self.next_id = items.iter().map(|i| i.id).max().unwrap_or(0) + 1;
        self.items = items;
    }

    pub(super) fn set_append_crlf(&mut self, append_crlf: bool) {
        self.append_crlf = append_crlf;
    }

    pub(super) fn items(&self) -> &[ScheduleItem] {
        &self.items
    }

    pub(super) fn active_run_id(&self) -> Option<u64> {
        self.active.as_ref().map(|run| run.run_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::terminal::serial::ConnectionState;

    fn item(id: u64, format: DisplayMode, payload: &str, interval: &str) -> ScheduleItem {
        ScheduleItem {
            id,
            format,
            ..ScheduleItem::command(payload, interval, "")
        }
    }

    #[test]
    fn schedule_footer_fits_the_panel_with_or_without_scroll() {
        let (app, _notices) = crate::core::events::record_notices();
        let (tx, _requests) = flume::bounded(2);
        let conn = Connection::mock(ConnectionState::Open, Default::default(), Some(tx));
        let theme = ThemeConfig::default();
        let ctx = egui::Context::default();
        let mut sched = Schedule::default();
        for count in [0, 1, MAX_ITEMS] {
            sched.set_items(
                (1..=count)
                    .map(|i| item(i as u64, DisplayMode::Ascii, "AT", "100"))
                    .collect(),
            );
            if count == MAX_ITEMS {
                sched.start(Instant::now(), &conn, &app);
            }
            for scale in [1., 1.25, 1.5, 2.] {
                let mut raw = egui::RawInput::default();
                raw.viewports
                    .get_mut(&egui::ViewportId::ROOT)
                    .unwrap()
                    .native_pixels_per_point = Some(scale);
                ctx.run_ui(raw, |ui| {
                    theme.apply(ui);
                    let area = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(248., 440.));
                    controls::panel(ui, &theme, area, "schedule-test", |ui| {
                        let bottom = ui.max_rect().bottom();
                        let id = ui.make_persistent_id(egui::IdSalt::new("toggle-schedule"));
                        sched.show_panel(ui, &theme, &conn, false, &app);
                        let rect = ui.ctx().read_response(id).unwrap().rect;
                        assert!(
                            ui.clip_rect().contains_rect(rect),
                            "{rect:?} clipped at {:?}",
                            ui.clip_rect()
                        );
                        assert!(
                            (rect.bottom() - bottom).abs() <= 0.5,
                            "{rect:?}, bottom {bottom}"
                        );
                    });
                })
                .textures_delta
                .clear();
            }
        }
    }

    #[test]
    fn unchanged_commands_are_not_revalidated_on_repaint() {
        use super::super::draft::VALIDATIONS;
        let (app, _notices) = crate::core::events::record_notices();
        let (tx, _requests) = flume::bounded(2);
        let conn = Connection::mock(ConnectionState::Open, Default::default(), Some(tx));
        let theme = ThemeConfig::default();
        let ctx = egui::Context::default();
        let mut sched = Schedule::default();
        let command = "AB ".repeat(4096);
        sched.set_items(
            (1..=64)
                .map(|i| item(i, DisplayMode::Hex, &command, "100"))
                .collect(),
        );
        let draw = |sched: &mut Schedule| {
            ctx.run_ui(Default::default(), |ui| {
                theme.apply(ui);
                sched.show_panel(ui, &theme, &conn, false, &app);
            })
            .textures_delta
            .clear();
        };
        VALIDATIONS.set(0);
        draw(&mut sched);
        assert_eq!(VALIDATIONS.get(), 64);
        VALIDATIONS.set(0);
        draw(&mut sched);
        assert_eq!(VALIDATIONS.get(), 0);
        sched.start(Instant::now(), &conn, &app);
        assert!(sched.is_running());
        VALIDATIONS.set(0);
        draw(&mut sched);
        assert_eq!(VALIDATIONS.get(), 0);
    }

    #[test]
    fn schedule_long_command_preview_preserves_the_whole_command() {
        let (app, _notices) = crate::core::events::record_notices();
        let (tx, _requests) = flume::bounded(2);
        let conn = Connection::mock(ConnectionState::Open, Default::default(), Some(tx));
        let theme = ThemeConfig::default();
        let ctx = egui::Context::default();
        let mut sched = Schedule::default();
        let command = "01 03 00 00 00 02 C4 0B ".repeat(4);
        sched.set_items(vec![item(1, DisplayMode::Hex, &command, "500")]);
        for editing in [false, true] {
            if editing {
                sched.focus_item = Some(1);
            }
            let mut draw = || {
                ctx.run_ui(egui::RawInput::default(), |ui| {
                    theme.apply(ui);
                    ui.set_width(210.);
                    sched.show_panel(ui, &theme, &conn, false, &app);
                })
            };
            draw().textures_delta.clear();
            let output = draw();
            let preview = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == command => Some(&text.galley),
                    _ => None,
                })
                .expect("visible command");
            assert_eq!(preview.elided, !editing);
            assert_eq!(sched.items[0].payload, command);
        }
    }

    #[test]
    fn schedule_options_share_a_row_and_footer_stays_fixed() {
        let (app, _notices) = crate::core::events::record_notices();
        let (tx, _requests) = flume::bounded(2);
        let conn = Connection::mock(ConnectionState::Open, Default::default(), Some(tx));
        let mut screen = crate::modules::test_ui::TestUi::new();
        screen.use_app_font();
        for width in [248., 296., 400.] {
            screen.resize(egui::vec2(width, 440.));
            let mut anchor = None;
            for count in [1, MAX_ITEMS] {
                let mut sched = Schedule::default();
                sched.set_items(
                    (1..=count)
                        .map(|id| item(id as u64, DisplayMode::Ascii, "AT", "100"))
                        .collect(),
                );
                sched.items[0].payload = "AT+PING".into();
                sched.items[0].interval_text = "1000".into();
                sched.items[0].repeat_text = "5".into();
                let theme = ThemeConfig::default();
                screen.frame(vec![], |ui| {
                    theme.apply(ui);
                    controls::panel(
                        ui,
                        &theme,
                        ui.available_rect_before_wrap(),
                        "schedule-test",
                        |ui| {
                            sched.show_panel(ui, &theme, &conn, false, &app);
                        },
                    );
                });
                let field = |name| {
                    screen
                        .nodes()
                        .find(|node| {
                            node.role() == egui::accesskit::Role::TextInput
                                && node.value() == Some(name)
                        })
                        .unwrap()
                        .bounds()
                        .unwrap()
                };
                let command = field("AT+PING");
                let interval = field("1000");
                let repeat = field("5");
                assert!(command.y1 < interval.y0 && interval.x1 < repeat.x0);
                assert_eq!(interval.y0, repeat.y0);
                assert!(interval.width() >= 32. && repeat.width() >= 26.);
                let switch = screen.bounds(tr!(settings.append_crlf));
                let start = screen.bounds(tr!(schedule.start));
                assert!(repeat.y1 < switch.y0 && switch.y1 < start.y0);
                let footer = (switch.y0, start.y0);
                assert_eq!(*anchor.get_or_insert(footer), footer);
            }
        }
    }

    #[test]
    fn repeat_fields_edit_independently_and_completed_items_leave_the_queue() {
        use crate::modules::test_ui::TestUi;
        let mut screen = TestUi::new();
        let (app, notices) = crate::core::events::record_notices();
        let (tx, requests) = flume::bounded(2);
        let conn = Connection::mock(ConnectionState::Open, Default::default(), Some(tx));
        let mut sched = Schedule::default();
        sched.set_items(vec![
            item(1, DisplayMode::Ascii, "A", "100"),
            item(2, DisplayMode::Ascii, "B", "100"),
            item(3, DisplayMode::Ascii, "C", "100"),
        ]);
        sched.items[0].repeat_text = "1".into();
        sched.items[1].enabled = false;
        sched.items[1].repeat_text = "0".into();
        sched.items[2].repeat_text = "7".into();
        let theme = ThemeConfig::default();
        let draw = |sched: &mut Schedule, screen: &mut TestUi, events| {
            screen.frame(events, |ui| {
                theme.apply(ui);
                ui.set_width(280.);
                sched.show_panel(ui, &theme, &conn, false, &app);
            });
        };
        draw(&mut sched, &mut screen, vec![]);
        let edit = screen.replace("7", "3");
        draw(&mut sched, &mut screen, vec![edit]);
        assert_eq!(sched.items[0].repeat_text, "1");
        assert_eq!(sched.items[2].repeat_text, "3");
        let t0 = Instant::now();
        sched.start(t0, &conn, &app);
        let id = sched.active_run_id().unwrap();
        for (ms, expected) in [(0, b"A"), (0, b"C"), (100, b"C"), (200, b"C")] {
            let now = t0 + Duration::from_millis(ms);
            sched.tick(now, &conn, &app);
            assert_eq!(requests.try_recv().unwrap().bytes, expected);
            sched.record_drained(id, now, &app);
            if ms == 100 {
                draw(&mut sched, &mut screen, vec![]);
                for progress in ["1 / 1", "2 / 3", "3 / 4"] {
                    assert!(screen.node(progress).is_some(), "{progress}");
                }
            }
        }
        assert!(!sched.is_running());
        assert!(requests.is_empty());
        assert_eq!(
            notices.try_recv().unwrap().text,
            tr!(schedule.completed, count = 4)
        );
    }

    #[test]
    fn unlimited_item_continues_after_finite_item_finishes() {
        let (app, notices) = crate::core::events::record_notices();
        let (tx, requests) = flume::bounded(2);
        let conn = Connection::mock(ConnectionState::Open, Default::default(), Some(tx));
        let mut sched = Schedule::default();
        sched.set_items(vec![
            item(1, DisplayMode::Ascii, "A", "100"),
            item(2, DisplayMode::Ascii, "B", "100"),
        ]);
        sched.items[0].repeat_text = "1".into();
        let t0 = Instant::now();
        sched.start(t0, &conn, &app);
        let id = sched.active_run_id().unwrap();
        for (ms, expected) in [(0, b"A"), (0, b"B"), (100, b"B"), (200, b"B")] {
            let now = t0 + Duration::from_millis(ms);
            sched.tick(now, &conn, &app);
            assert_eq!(requests.try_recv().unwrap().bytes, expected);
            sched.record_drained(id, now, &app);
        }
        assert_eq!(
            sched.header_progress(),
            Some(tr!(schedule.progress_count, sent = 4))
        );
        assert!(notices.is_empty());
        sched.stop();
        sched.start(t0 + Duration::from_secs(1), &conn, &app);
        assert_eq!(requests.try_recv().unwrap().bytes, b"A");
        assert_eq!(
            sched.header_progress(),
            Some(tr!(schedule.progress_count, sent = 0))
        );
    }

    #[test]
    fn simulated_schedule_respects_each_interval_and_queue_bound() {
        for count in [1, 2, 64] {
            let (app, notices) = crate::core::events::record_notices();
            let (tx, requests) = flume::bounded(2);
            let conn = Connection::mock(ConnectionState::Open, Default::default(), Some(tx));
            let mut sched = Schedule::default();
            let interval = |i: usize| [10, 97, 250][i % 3];
            sched.set_items(
                (0..count)
                    .map(|i| ScheduleItem {
                        id: i as u64 + 1,
                        ..ScheduleItem::command(&i.to_string(), &interval(i).to_string(), "4")
                    })
                    .collect(),
            );
            let mut now = Instant::now();
            sched.start(now, &conn, &app);
            let id = sched.active_run_id().unwrap();
            let mut earliest = vec![now; count];
            let mut sent = vec![0; count];
            for step in 0..4 * count {
                let delay = sched.tick(now, &conn, &app);
                if requests.is_empty() {
                    now += delay.expect("outstanding commands require a wakeup");
                    sched.tick(now, &conn, &app);
                }
                let req = requests.try_recv().unwrap();
                let i: usize = std::str::from_utf8(&req.bytes).unwrap().parse().unwrap();
                assert!(now >= earliest[i], "early dispatch of {i} at step {step}");
                now += Duration::from_millis([0, 9, 90, 300][step % 4]);
                req.start_write(now);
                earliest[i] = now + Duration::from_millis(interval(i));
                sent[i] += 1;
                // Repeated polls before drain must not accumulate duplicate work.
                for _ in 0..3 {
                    now += Duration::from_millis([1, 4, 83][step % 3]);
                    sched.tick(now, &conn, &app);
                    let run = sched.active.as_ref().unwrap();
                    assert!(run.queued.len() < count);
                    let mut seen = vec![false; count];
                    seen[i] = true;
                    for &index in &run.queued {
                        assert!(!std::mem::replace(&mut seen[index], true));
                    }
                    assert!(requests.is_empty());
                }
                sched.record_drained(id, now, &app);
            }
            assert_eq!(sent, vec![4; count]);
            assert!(!sched.is_running() && !sched.awaiting_result());
            assert!(!notices.try_recv().unwrap().is_error);
            assert!(notices.is_empty());
        }
    }

    #[test]
    fn queued_command_keeps_minimum_interval() {
        let (app, _notices) = crate::core::events::record_notices();
        let (tx, requests) = flume::bounded(2);
        let conn = Connection::mock(ConnectionState::Open, Default::default(), Some(tx));
        let mut sched = Schedule::default();
        sched.set_items(vec![
            item(1, DisplayMode::Ascii, "A", "1000"),
            item(2, DisplayMode::Ascii, "B", "100"),
        ]);
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        sched.start(t0, &conn, &app);
        let id = sched.active_run_id().unwrap();
        assert_eq!(requests.try_recv().unwrap().bytes, b"A");
        sched.record_drained(id, at(90), &app);
        sched.tick(at(90), &conn, &app);
        let b = requests.try_recv().unwrap();
        assert_eq!(b.bytes, b"B");
        b.start_write(at(90));
        sched.record_drained(id, at(92), &app);
        sched.tick(at(100), &conn, &app);
        assert!(requests.is_empty());
        sched.tick(at(189), &conn, &app);
        assert!(requests.is_empty());
        sched.tick(at(190), &conn, &app);
        assert_eq!(requests.try_recv().unwrap().bytes, b"B");
    }

    #[test]
    fn driver_delay_does_not_count_toward_next_period() {
        let (app, _notices) = crate::core::events::record_notices();
        let (tx, requests) = flume::bounded(2);
        let conn = Connection::mock(ConnectionState::Open, Default::default(), Some(tx));
        let mut sched = Schedule::default();
        sched.set_items(vec![item(1, DisplayMode::Ascii, "X", "100")]);
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        sched.start(t0, &conn, &app);
        let id = sched.active_run_id().unwrap();
        requests.try_recv().unwrap().start_write(at(85));
        sched.record_drained(id, at(92), &app);
        assert_eq!(
            sched.tick(at(100), &conn, &app),
            Some(Duration::from_millis(85))
        );
        assert!(requests.is_empty());
        sched.tick(at(185), &conn, &app);
        requests.try_recv().unwrap().start_write(at(185));
        sched.record_drained(id, at(450), &app);
        sched.tick(at(450), &conn, &app);
        assert_eq!(requests.len(), 1);
    }

    #[test]
    fn stopped_write_finishes_once_and_cannot_update_the_next_run() {
        for disconnect in [false, true] {
            let (app, notices) = crate::core::events::record_notices();
            let (tx, requests) = flume::bounded(2);
            let conn = Connection::mock(ConnectionState::Open, Default::default(), Some(tx));
            let mut sched = Schedule::default();
            sched.set_items(vec![item(1, DisplayMode::Ascii, "old", "100")]);
            let now = Instant::now();
            sched.start(now, &conn, &app);
            let old = sched.active_run_id().unwrap();
            requests.try_recv().unwrap().start_write(now);
            sched.stop();
            sched.stop();
            assert!(sched.awaiting_result());
            if disconnect {
                sched.on_connection_closed(true, &app);
                assert!(notices
                    .try_recv()
                    .unwrap()
                    .text
                    .contains(tr!(schedule.disconnected)));
            }
            sched.set_items(vec![item(2, DisplayMode::Ascii, "new", "100")]);
            sched.start(now, &conn, &app);
            let new = sched.active_run_id().unwrap();
            if !disconnect {
                assert!(requests.is_empty());
                sched.record_drained(old, now, &app);
                sched.tick(now, &conn, &app);
            }
            assert_eq!(requests.try_recv().unwrap().bytes, b"new");
            sched.on_send_failed(old, "late".into(), &app);
            sched.record_drained(old, now, &app);
            assert_eq!(sched.active_run_id(), Some(new));
            assert!(sched.awaiting_result());
            assert_eq!(sched.active.as_ref().unwrap().total_sent(), 0);
            assert!(notices.is_empty());
        }
    }

    #[test]
    fn independent_intervals_wait_for_drain_and_stop_after_cycle_limit() {
        let (app, notices) = crate::core::events::record_notices();
        let (bg_tx, requests) = flume::bounded(2);
        let conn = Connection::mock(ConnectionState::Open, Default::default(), Some(bg_tx));
        let mut sched = Schedule::default();
        sched.set_items(vec![
            item(1, DisplayMode::Ascii, "PING", "100"),
            item(2, DisplayMode::Hex, "01 03", "250"),
        ]);
        sched.items[0].repeat_text = "2".into();
        sched.items[1].repeat_text = "2".into();
        sched.set_append_crlf(true);

        let t0 = Instant::now();
        sched.start(t0, &conn, &app);
        assert!(sched.is_running());
        let run_id = sched.active_run_id().unwrap();

        // First due item is dispatched immediately; second stays queued until drain.
        let req1 = requests.try_recv().unwrap();
        req1.start_write(t0);
        assert_eq!(req1.bytes, b"PING\r\n");
        assert!(requests.try_recv().is_err());

        // Even past A's next interval, nothing is pushed while in_flight is undrained.
        sched.tick(t0 + Duration::from_millis(120), &conn, &app);
        assert!(requests.try_recv().is_err());

        // Stale run_id events are ignored.
        sched.record_drained(run_id + 99, t0 + Duration::from_millis(120), &app);
        assert!(sched.is_running());
        assert_eq!(sched.active.as_ref().unwrap().tasks[0].sent_count, 0);

        // Drain A -> queued B is dispatched on next tick.
        let t1 = t0 + Duration::from_millis(30);
        sched.record_drained(run_id, t1, &app);
        assert_eq!(sched.active.as_ref().unwrap().tasks[0].sent_count, 1);
        sched.tick(t1, &conn, &app);
        let req2 = requests.try_recv().unwrap();
        req2.start_write(t1);
        assert_eq!(req2.bytes, [0x01, 0x03, 0x0D, 0x0A]);

        // Drain B -> neither task due yet until t0 + 100ms.
        let t2 = t0 + Duration::from_millis(50);
        sched.record_drained(run_id, t2, &app);
        assert_eq!(sched.active.as_ref().unwrap().tasks[1].sent_count, 1);
        let delay = sched.tick(t2, &conn, &app).unwrap();
        assert_eq!(delay, Duration::from_millis(50));
        assert!(requests.try_recv().is_err());

        // At t0 + 100ms, A sends its 2nd cycle.
        let t3 = t0 + Duration::from_millis(100);
        sched.tick(t3, &conn, &app);
        assert_eq!(requests.try_recv().unwrap().bytes, b"PING\r\n");
        sched.record_drained(run_id, t3 + Duration::from_millis(5), &app);
        assert_eq!(sched.active.as_ref().unwrap().tasks[0].sent_count, 2);
        assert!(sched.is_running());

        // B's interval starts at its actual first write, 30ms after A.
        sched.tick(t0 + Duration::from_millis(250), &conn, &app);
        assert!(requests.is_empty());
        let t4 = t1 + Duration::from_millis(250);
        sched.tick(t4, &conn, &app);
        assert_eq!(requests.try_recv().unwrap().bytes, [0x01, 0x03, 0x0D, 0x0A]);
        sched.record_drained(run_id, t4 + Duration::from_millis(5), &app);
        assert!(!sched.is_running());
        assert!(notices
            .try_iter()
            .any(|n| !n.is_error && n.text == tr!(schedule.completed, count = 4)));
    }

    #[test]
    fn full_queue_waits_without_stopping_and_failures_or_disconnect_stop_the_run() {
        let (app, notices) = crate::core::events::record_notices();
        let (bg_tx, requests) = flume::bounded(1);
        let conn = Connection::mock(ConnectionState::Open, Default::default(), Some(bg_tx));
        // Occupy the bounded(1) channel with a manual send first.
        let _manual = conn.send(b"MANUAL".to_vec()).unwrap();

        let mut sched = Schedule::default();
        sched.set_items(vec![item(1, DisplayMode::Ascii, "AUTO", "100")]);
        let t0 = Instant::now();
        sched.start(t0, &conn, &app);
        assert!(sched.is_running());
        assert!(notices.is_empty());

        // Pop manual send -> next tick immediately dispatches the waiting scheduled packet.
        assert_eq!(requests.try_recv().unwrap().bytes, b"MANUAL");
        sched.tick(t0 + Duration::from_millis(10), &conn, &app);
        assert_eq!(requests.try_recv().unwrap().bytes, b"AUTO");

        // Failure on the active run stops scheduling and reports error.
        let run_id = sched.active_run_id().unwrap();
        sched.on_send_failed(run_id, tr!(serial.stalled).into(), &app);
        assert!(!sched.is_running());
        assert!(notices
            .try_iter()
            .any(|n| n.is_error && n.text.contains(tr!(serial.stalled))));

        // Restart and simulate unexpected disconnect -> stops and notifies.
        sched.start(t0 + Duration::from_millis(20), &conn, &app);
        assert!(sched.is_running());
        sched.on_connection_closed(true, &app);
        assert!(!sched.is_running());
        assert!(notices
            .try_iter()
            .any(|n| n.is_error && n.text.contains(tr!(schedule.disconnected))));
    }

    #[test]
    fn validation_rejects_invalid_intervals_repeats_and_payloads() {
        let conn = Connection::mock(ConnectionState::Open, Default::default(), None);
        let mut sched = Schedule::default();
        assert_eq!(
            sched.start_disabled_reason(&conn),
            Some(tr!(schedule.no_enabled))
        );

        sched.set_items(vec![item(1, DisplayMode::Ascii, "AT", "9")]);
        assert_eq!(
            sched.start_disabled_reason(&conn),
            Some(tr!(schedule.invalid_interval))
        );

        sched.set_items(vec![item(1, DisplayMode::Hex, "0G", "100")]);
        assert_eq!(
            sched.start_disabled_reason(&conn),
            Some(tr!(draft.invalid_hex))
        );

        sched.set_items(vec![item(1, DisplayMode::Ascii, "AT", "100")]);
        sched.items[0].repeat_text = "0".into();
        assert_eq!(
            sched.start_disabled_reason(&conn),
            Some(tr!(schedule.invalid_repeat))
        );

        sched.items[0].repeat_text.clear();
        assert_eq!(sched.start_disabled_reason(&conn), None);

        let closed = Connection::default();
        assert_eq!(
            sched.start_disabled_reason(&closed),
            Some(tr!(serial.open_first))
        );
    }
}
