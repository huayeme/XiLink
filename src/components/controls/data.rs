use super::{
    compact_heading, divider, field_height, field_label, scroll_area, validation_hint,
    vertical_scroll_area, TOOL_SIZE,
};
use crate::theme::{data_font, line, muted, COMPACT_GAP, DATA_ROW_GAP, SCROLL_INSET};
use crate::{Icon, ThemeConfig};
use egui::{vec2, Align, Layout, Rect, Response, Sense, TextStyle, Ui, UiBuilder};
use std::collections::BTreeMap;
use std::ops::Range;

mod draft;
#[cfg(test)]
mod tests;

pub struct DataHeader {
    pub actions: Rect,
    hint: Rect,
}

impl DataHeader {
    pub fn tools(&self, ui: &mut Ui, show: impl FnOnce(&mut Ui)) {
        let mut tools = ui.new_child(
            UiBuilder::new()
                .id_salt("header-actions")
                .max_rect(self.actions)
                .layout(Layout::right_to_left(Align::Center)),
        );
        show(&mut tools);
    }

    pub fn show_error(&self, ui: &mut Ui, t: &ThemeConfig, error: &str) {
        validation_hint(ui, t, self.hint, error);
    }
}

pub fn data_header(
    ui: &mut Ui,
    t: &ThemeConfig,
    icon: Icon,
    (title, short): (&str, &str),
    tool_count: usize,
    selector: impl FnOnce(&mut Ui),
) -> DataHeader {
    let height = field_height(ui, t);
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let mut right = ui.new_child(
        UiBuilder::new()
            .id_salt("header-controls")
            .max_rect(row)
            .layout(Layout::right_to_left(Align::Center)),
    );
    let count = tool_count.max(1) as f32;
    let width = count * TOOL_SIZE + (count - 1.) * ui.spacing().item_spacing.x;
    let (actions, _) =
        right.allocate_exact_size(vec2(width.min(row.width()), height), Sense::hover());
    let (rule, _) = right.allocate_exact_size(vec2(1., height), Sense::hover());
    right
        .painter()
        .vline(rule.center().x, rule.y_range(), line(t));
    selector(&mut right);
    let left = right.available_rect_before_wrap();
    let mut label = ui.new_child(
        UiBuilder::new()
            .id_salt("header-title")
            .max_rect(left)
            .layout(Layout::left_to_right(Align::Center)),
    );
    compact_heading(&mut label, t, left.width(), icon, title, short);
    divider(ui, t);
    DataHeader {
        actions,
        hint: label.available_rect_before_wrap(),
    }
}

fn data_row_height(ui: &Ui) -> f32 {
    ui.text_style_height(&TextStyle::Monospace) + DATA_ROW_GAP
}

fn data_scrollbars(ui: &mut Ui) {
    let scroll = &mut ui.spacing_mut().scroll;
    scroll.floating_width = 6.;
    // The whole reserved gutter accepts drags, even before the handle expands.
    scroll.bar_width = f32::from(SCROLL_INSET);
}

fn data_text_bounds(frame: egui::Rect, line_height: f32) -> egui::Rect {
    let line_height = line_height.max(1.);
    let inset = f32::from(SCROLL_INSET);
    let vertical = (COMPACT_GAP - DATA_ROW_GAP * 0.5)
        .max(0.)
        .min((frame.height() - line_height).max(0.));
    let horizontal = inset.min(frame.width() / 3.);
    let mut text = frame.shrink2(egui::vec2(horizontal, vertical));
    let rows = ((text.height() + vertical.min(3.0)) / line_height).floor();
    text.max.y = (text.top() + rows.max(1.) * line_height).min(frame.bottom());
    text
}

pub fn data_editor(
    ui: &mut Ui,
    t: &ThemeConfig,
    rect: Rect,
    id: egui::Id,
    text: &mut String,
    hint: &str,
) -> Response {
    super::input::with_composition(ui, id, |ui, composition| {
        DataEditor {
            id,
            hint,
            submit_on_ctrl_enter: false,
        }
        .show(ui, t, rect, text, composition)
        .0
    })
}

pub struct DataEditor<'a> {
    pub id: egui::Id,
    pub hint: &'a str,
    pub submit_on_ctrl_enter: bool,
}

// Input events are shared by the whole window. Only an edit addressed to
// this field needs TextEdit's full cursor map and per-row accessibility tree.
fn preview_draft(ui: &Ui, id: egui::Id, rect: Rect) -> bool {
    use egui::Event;
    if !ui.is_enabled() {
        return true;
    }
    let focused = ui.memory(|m| m.has_focus(id));
    if egui::TextEdit::load_state(ui.ctx(), id).is_none_or(|s| focused && s.cursor.is_empty()) {
        return false;
    }
    let dragged = ui.ctx().dragged_id();
    ui.input(|i| {
        if i.events.iter().any(|e| match e {
            Event::AccessKitActionRequest(request) => request.target_node == id.accesskit_id(),
            Event::Key { pressed: true, .. }
            | Event::Text(_)
            | Event::Ime(_)
            | Event::Copy
            | Event::Cut
            | Event::Paste(_) => focused,
            _ => false,
        }) {
            return false;
        }
        if let Some(dragged) = dragged {
            return dragged != id;
        }
        if let Some(origin) = i.pointer.press_origin() {
            return !rect.contains(origin);
        }
        !i.pointer.any_released() || !i.pointer.interact_pos().is_some_and(|p| rect.contains(p))
    })
}

fn paint_preview(
    ui: &mut Ui,
    id: egui::Id,
    galley: std::sync::Arc<egui::Galley>,
    height: f32,
    hint: &str,
) -> Response {
    use egui::emath::GuiRounding;
    use egui::text_selection::{text_cursor_state::cursor_rect, visuals};

    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), galley.size().y.max(height)));
    let response = ui
        .interact(rect, id, Sense::click_and_drag())
        .on_hover_cursor(egui::CursorIcon::Text);
    ui.ctx().accesskit_node_builder(id, |node| {
        node.set_role(egui::accesskit::Role::MultilineTextInput);
        node.set_placeholder(hint);
        node.set_value(galley.text());
        if ui.is_enabled() {
            node.add_action(egui::accesskit::Action::SetValue);
            node.add_action(egui::accesskit::Action::ReplaceSelectedText);
        } else {
            node.set_read_only();
        }
    });
    let pos = rect.min.round_to_pixels(ui.pixels_per_point());
    let cursor = if response.has_focus() && ui.is_enabled() {
        egui::TextEdit::load_state(ui.ctx(), id).and_then(|s| s.cursor.range(&galley))
    } else {
        None
    };
    let caret = cursor.map(|range| {
        let row_height = ui.text_style_height(&TextStyle::Monospace);
        cursor_rect(&galley, &range.primary, row_height).translate(pos.to_vec2())
    });
    if ui.is_rect_visible(rect) {
        let clip = ui.clip_rect().translate(-pos.to_vec2());
        let visible = draft::preview(&galley, clip, cursor, ui.visuals());
        ui.painter().galley(pos, visible, ui.visuals().text_color());
    }
    if let Some(caret) = caret {
        visuals::paint_text_cursor(ui, ui.painter(), caret, ui.input(|i| i.time));
        if ui.memory(|m| m.owns_ime_events(id)) {
            let global = ui
                .ctx()
                .layer_transform_to_global(ui.layer_id())
                .unwrap_or_default();
            ui.output_mut(|o| {
                o.ime = Some(egui::output::IMEOutput {
                    purpose: egui::IMEPurpose::Normal,
                    rect: global * rect,
                    cursor_rect: global * caret,
                    should_interrupt_composition: false,
                })
            });
        }
    }
    response
}

impl DataEditor<'_> {
    pub fn show(
        self,
        ui: &mut Ui,
        t: &ThemeConfig,
        rect: Rect,
        text: &mut String,
        composition: &mut super::Composition,
    ) -> (Response, bool) {
        let Self {
            id,
            hint,
            submit_on_ctrl_enter,
        } = self;
        let submitted = submit_on_ctrl_enter && super::Composition::take_submit(ui, id);
        let line_height = data_row_height(ui);
        let inner = data_text_bounds(rect, line_height);
        // Give the padding a text cursor behind the editor and its floating scrollbar.
        ui.interact(rect, id.with("padding"), Sense::hover())
            .on_hover_cursor(egui::CursorIcon::Text);
        if ui.is_enabled()
            && ui.rect_contains_pointer(rect)
            && ui.input(|input| {
                input.pointer.primary_clicked()
                    && input
                        .pointer
                        .interact_pos()
                        .is_some_and(|p| !inner.contains(p))
            })
        {
            ui.memory_mut(|memory| memory.request_focus(id));
        }
        let preview = text.len() >= draft::LARGE_DRAFT
            && composition.preview().is_none()
            && preview_draft(ui, id, rect);
        let mut viewport = ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(inner));
        viewport.shrink_clip_rect(inner);
        data_scrollbars(&mut viewport);
        viewport.spacing_mut().extra_text_line_spacing = DATA_ROW_GAP;
        viewport.spacing_mut().interact_size.y = line_height;
        let response = vertical_scroll_area()
            .id_salt("data-scroll")
            .content_margin(egui::Margin {
                right: SCROLL_INSET,
                ..egui::Margin::ZERO
            })
            .max_height(inner.height())
            .min_scrolled_height(0.)
            .auto_shrink([false, false])
            .show_viewport(&mut viewport, |ui, visible| {
                composition.edit(ui, id, text, |ui, text| {
                    let mut layout = |ui: &Ui, buffer: &dyn egui::TextBuffer, width: f32| {
                        draft::layout(ui, id, buffer.as_str(), t, width, line_height, visible)
                    };
                    if preview {
                        let galley = layout(ui, text, ui.available_width());
                        return paint_preview(ui, id, galley, inner.height(), hint);
                    }
                    ui.add(
                        egui::TextEdit::multiline(text)
                            .interactive(ui.is_enabled())
                            .id(id)
                            .layouter(&mut layout)
                            .font(data_font(t))
                            .text_color(t.text_color)
                            .hint_text(field_label(t, hint).font(data_font(t)))
                            .min_size(vec2(ui.available_width(), inner.height()))
                            .desired_width(f32::INFINITY)
                            .desired_rows(1)
                            .frame(egui::Frame::NONE),
                    )
                })
            })
            .inner;
        (response, submitted)
    }
}

#[cfg(test)]
thread_local! {
    static MEASURED_CHARS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

// Keep sparse byte/advance pairs only for visible, variable-width rows. A row
// key identifies its starting position, not its contents (a stream can grow).
const COLUMN_CACHE_BYTES: usize = setting!(ui.column_cache_mib) * 1024 * 1024;
const COLUMN_STRIDE: usize = setting!(ui.column_stride);

#[derive(Default)]
struct Columns {
    text: String,
    stops: Vec<(usize, f64)>,
    width: f64,
}

impl Columns {
    fn cost(&self) -> usize {
        self.text.capacity() + self.stops.capacity() * size_of::<(usize, f64)>()
    }

    fn visible(
        &mut self,
        text: &str,
        left: f64,
        right: f64,
        mut advance: impl FnMut(char) -> f64,
    ) -> (f32, Range<usize>, f32) {
        if !text.starts_with(&self.text) {
            *self = Self::default();
        }
        let prefix = self.text.len();
        for (i, ch) in text[prefix..].char_indices() {
            let at = prefix + i;
            if self
                .stops
                .last()
                .is_none_or(|&(prev, _)| at - prev >= COLUMN_STRIDE)
            {
                self.stops.push((at, self.width));
            }
            self.width += advance(ch);
        }
        if text.len() <= COLUMN_CACHE_BYTES {
            self.text.push_str(&text[prefix..]);
        }

        let before = self.stops.partition_point(|&(_, x)| x < left);
        let (block, mut offset) = self.stops[before.saturating_sub(1)];
        let (mut start, mut end) = (block, block);
        let mut x = offset;
        for (i, ch) in text[block..].char_indices() {
            if x >= right {
                break;
            }
            end = block + i + ch.len_utf8();
            x += advance(ch);
            if x < left {
                start = end;
                offset = x;
            }
        }
        (offset as f32, start..end, self.width as f32)
    }
}

// Preserve one logical row and its scroll extent without shaping megabytes of offscreen text.
fn visible_columns(
    ui: &Ui,
    font: &egui::FontId,
    text: &str,
    columns: &mut Columns,
) -> (f32, Range<usize>, f32) {
    let clip = ui.clip_rect();
    let origin = ui.cursor().left();
    let left = f64::from((clip.left() - origin - 32.).max(0.));
    let right = f64::from((clip.right() - origin + 32.).max(0.));
    ui.fonts_mut(|fonts| {
        let cell = f64::from(fonts.glyph_width(font, '0').max(1.));
        if text.is_ascii() && !text.as_bytes().contains(&b'\t') {
            let start = ((left / cell).floor() as usize).min(text.len());
            let end = ((right / cell).ceil() as usize).min(text.len());
            return (
                (cell * start as f64) as f32,
                start..end,
                (cell * text.len() as f64) as f32,
            );
        }

        columns.visible(text, left, right, |ch| {
            #[cfg(test)]
            MEASURED_CHARS.set(MEASURED_CHARS.get() + 1);
            match ch {
                '\t' => 4. * cell,
                ' '..='~' => cell,
                _ => f64::from(fonts.glyph_width(font, ch)),
            }
        })
    })
}

fn highlighted_job(
    text: &str,
    visible: std::ops::Range<usize>,
    highlights: &[std::ops::Range<usize>],
    font: egui::FontId,
    color: egui::Color32,
    t: &ThemeConfig,
    row_h: f32,
) -> egui::text::LayoutJob {
    let shown = &text[visible.clone()];
    if highlights.is_empty() {
        let mut job = egui::text::LayoutJob::simple_singleline(shown.to_owned(), font, color);
        job.first_row_min_height = row_h;
        return job;
    }
    let is_dark = t.appearance == crate::Appearance::Dark;
    let hl_bg = t
        .icon_color
        .gamma_multiply(if is_dark { 0.26 } else { 0.16 });
    let hl_fg = if is_dark {
        t.icon_color.lerp_to_gamma(egui::Color32::WHITE, 0.45)
    } else {
        t.icon_color.lerp_to_gamma(t.text_color, 0.25)
    };
    let normal = egui::text::TextFormat::simple(font.clone(), color);
    let mark = egui::text::TextFormat {
        font_id: font,
        color: hl_fg,
        background: hl_bg,
        ..Default::default()
    };
    let mut job = egui::text::LayoutJob {
        wrap: egui::text::TextWrapping::no_max_width(),
        first_row_min_height: row_h,
        ..Default::default()
    };
    let mut cursor = visible.start;
    for range in highlights {
        let start = range.start.max(cursor).min(visible.end);
        let end = range.end.max(start).min(visible.end);
        if start == end || !text.is_char_boundary(start) || !text.is_char_boundary(end) {
            continue;
        }
        if start > cursor {
            job.append(&text[cursor..start], 0., normal.clone());
        }
        job.append(&text[start..end], 0., mark.clone());
        cursor = end;
    }
    if cursor < visible.end {
        job.append(&text[cursor..visible.end], 0., normal);
    }
    job
}

pub struct DataView<K = ()> {
    id: &'static str,
    at_bottom: bool,
    was_following: bool,
    anchor: Option<(usize, K)>,
    reset_horizontal: bool,
    reset_scroll: bool,
    columns: BTreeMap<K, Columns>,
    metrics: Option<std::sync::Arc<egui::Galley>>,
}

impl DataView {
    pub fn show<T>(
        &mut self,
        ui: &mut Ui,
        t: &ThemeConfig,
        rows: &[T],
        auto_scroll: bool,
        line: impl Fn(&T) -> (&str, bool),
    ) {
        self.show_keyed(ui, t, rows, auto_scroll, |_| (), line);
    }
}

impl<K: Ord> DataView<K> {
    pub fn new(id: &'static str) -> Self {
        Self {
            id,
            at_bottom: true,
            was_following: false,
            anchor: None,
            reset_horizontal: false,
            reset_scroll: false,
            columns: BTreeMap::new(),
            metrics: None,
        }
    }

    pub fn clear(&mut self) {
        *self = Self::new(self.id);
        self.reset_scroll = true;
    }

    pub fn reset_horizontal(&mut self) {
        self.reset_horizontal = true;
    }

    fn anchored_offset<T>(
        &mut self,
        rows: &[T],
        key: &impl Fn(&T) -> K,
        offset: f32,
        row_step: f32,
    ) -> f32 {
        let Some((index, start)) = &mut self.anchor else {
            return offset;
        };
        if rows.get(*index).is_some_and(|row| key(row) == *start) {
            return offset;
        }
        let after = rows.partition_point(|row| key(row) <= *start);
        let Some(next) = after.checked_sub(1) else {
            self.anchor = None;
            return 0.;
        };
        let delta = next as f32 - *index as f32;
        *index = next;
        offset + delta * row_step
    }

    pub fn show_keyed<'a, T>(
        &mut self,
        ui: &mut Ui,
        t: &ThemeConfig,
        rows: &'a [T],
        auto_scroll: bool,
        key: impl Fn(&T) -> K,
        line: impl Fn(&'a T) -> (&'a str, bool),
    ) {
        self.show_keyed_highlighted(ui, t, rows, auto_scroll, key, (line, |_, _, _| {}));
    }

    pub fn show_keyed_highlighted<'a, T, L, H>(
        &mut self,
        ui: &mut Ui,
        t: &ThemeConfig,
        rows: &'a [T],
        auto_scroll: bool,
        key: impl Fn(&T) -> K,
        render: (L, H),
    ) where
        L: Fn(&'a T) -> (&'a str, bool),
        H: FnMut(&'a T, Range<usize>, &mut Vec<Range<usize>>),
    {
        let (line, mut highlight) = render;
        let area = ui.available_rect_before_wrap();
        let scroll_id = ui.make_persistent_id(egui::IdSalt::new(self.id));
        if std::mem::take(&mut self.reset_scroll) {
            egui::scroll_area::State::default().store(ui.ctx(), scroll_id);
        }
        data_scrollbars(ui);
        ui.spacing_mut().item_spacing.y = DATA_ROW_GAP;
        let row_h = ui.text_style_height(&egui::TextStyle::Monospace);
        let row_step = data_row_height(ui);
        let row_count = rows.len();
        let height = row_count as f32 * row_step - ui.spacing().item_spacing.y
            + 2. * f32::from(SCROLL_INSET);
        let max_y = (height - area.height()).max(0.);
        let reset_horizontal = std::mem::take(&mut self.reset_horizontal);
        let follow = auto_scroll && (!self.was_following || self.at_bottom);
        self.was_following = auto_scroll;
        let mut scroll = scroll_area(egui::ScrollArea::both())
            .id_salt(self.id)
            .content_margin(egui::Margin::same(SCROLL_INSET))
            .auto_shrink([false, false])
            .min_scrolled_height(0.)
            .stick_to_bottom(follow);
        if reset_horizontal {
            scroll = scroll.horizontal_scroll_offset(0.);
        }
        if follow {
            scroll = scroll.vertical_scroll_offset(max_y);
        } else if let Some(state) = egui::scroll_area::State::load(ui.ctx(), scroll_id) {
            let old_y = state.clamped_offset().y;
            let y = self
                .anchored_offset(rows, &key, old_y, row_step)
                .clamp(0., max_y);
            if y != old_y {
                scroll = scroll.vertical_scroll_offset(y);
            }
        }
        let output = scroll.show_rows(ui, row_h, row_count, |ui, visible| {
            let mut clip = ui.clip_rect();
            clip.max -= egui::Vec2::splat(f32::from(SCROLL_INSET));
            ui.shrink_clip_rect(clip);
            let mut ranges = Vec::new();
            let mut next = BTreeMap::new();
            let mut remaining = COLUMN_CACHE_BYTES;
            let mut measured = false;
            for row in &rows[visible] {
                ranges.clear();
                let (text, highlighted) = line(row);
                if text.is_empty() {
                    ui.allocate_exact_size(egui::vec2(2., row_h), egui::Sense::hover());
                } else {
                    let color = if highlighted { muted(t) } else { t.text_color };
                    let font = data_font(t);
                    let (offset, span, width) = if text.len() > 4096 {
                        if !measured {
                            // egui replaces the sample on font, atlas or scale changes.
                            let sample =
                                ui.painter()
                                    .layout_no_wrap("0".into(), font.clone(), t.text_color);
                            if self
                                .metrics
                                .as_ref()
                                .is_none_or(|old| !std::sync::Arc::ptr_eq(old, &sample))
                            {
                                self.columns.clear();
                            }
                            self.metrics = Some(sample);
                            measured = true;
                        }
                        let id = key(row);
                        let mut columns = self.columns.remove(&id).unwrap_or_default();
                        let result = visible_columns(ui, &font, text, &mut columns);
                        let cost = columns.cost();
                        if columns.text.len() == text.len() && cost <= remaining {
                            remaining -= cost;
                            next.insert(id, columns);
                        }
                        result
                    } else {
                        (0., 0..text.len(), 0.)
                    };
                    highlight(row, span.clone(), &mut ranges);
                    let job = highlighted_job(text, span, &ranges, font, color, t, row_h);
                    let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
                    if width > 0. {
                        let (rect, _) = ui.allocate_exact_size(vec2(width, row_h), Sense::hover());
                        let pos = rect.left_top() + vec2(offset, 0.);
                        ui.place(
                            Rect::from_min_size(pos, galley.size()),
                            egui::Label::new(galley).extend(),
                        );
                    } else {
                        ui.add(egui::Label::new(galley).extend());
                    }
                }
            }
            self.columns = next;
        });
        let offset = output.state.clamped_offset().y;
        let first = ((offset - f32::from(SCROLL_INSET)) / row_step).floor() as usize;
        // Keep the original byte position within a regrouped row. Adopting
        // the new row start on every refresh would drift on small evictions.
        if follow
            || self
                .anchor
                .as_ref()
                .is_none_or(|(index, _)| *index != first)
        {
            self.anchor = rows.get(first).map(|row| (first, key(row)));
        }
        self.at_bottom = offset >= output.content_size.y - output.inner_rect.height() - 0.5;
    }
}
