//! Retain TextEdit's full character map for selection, IME, undo and accessibility.
//! Only visible rows of long, fixed-pitch serial data need textured triangles.
use crate::{theme::data_font, ThemeConfig};
use egui::epaint::text::{Galley, LayoutJob, PlacedRow, Row, TextFormat};
use egui::{emath::GuiRounding, pos2, vec2, Id, Rect, Ui};
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

pub(super) const LARGE_DRAFT: usize = setting!(ui.large_draft_bytes);

#[derive(Clone, Copy)]
struct WrapWidth(f32);

#[derive(Clone)]
struct CachedDraft {
    samples: Arc<Galley>,
    galley: Arc<Galley>,
    fixed: Option<FixedLayout>,
}

#[derive(Clone)]
struct FixedLayout {
    visible: Range<usize>,
    positions: Vec<Column>,
}

pub(super) fn layout(
    ui: &Ui,
    id: Id,
    text: &str,
    theme: &ThemeConfig,
    width: f32,
    height: f32,
    viewport: Rect,
) -> Arc<Galley> {
    let mut format = TextFormat::simple(data_font(theme), theme.text_color);
    format.line_height = Some(height);
    let requested_width = width.round();
    let mut width = requested_width;
    if text.len() >= LARGE_DRAFT {
        let dragging = ui.ctx().dragged_id().is_some();
        width = ui.data_mut(|data| {
            let previous = data.get_temp_mut_or(id, WrapWidth(width));
            if !dragging {
                previous.0 = width;
            }
            previous.0
        });
    }
    let cached = ui
        .data_mut(|d| d.remove_temp::<Option<CachedDraft>>(id))
        .flatten();
    let native = || {
        let mut job = LayoutJob::simple_format(text.to_owned(), format.clone());
        job.wrap.max_width = width;
        job.keep_trailing_whitespace = true;
        ui.fonts_mut(|f| f.layout_job(job))
    };
    if text.len() < LARGE_DRAFT {
        return native();
    }
    let ppp = ui.pixels_per_point();
    let samples = samples(ui, &format, ppp);
    let row_height = height.round_to_pixels(ppp);
    let first = (viewport.top() / row_height).floor() as usize;
    let last = (viewport.bottom() / row_height).ceil() as usize;
    let visible = first.saturating_sub(2)..last + 2;
    // Native jobs own a full copy of the text. Reuse their galley only while
    // width is frozen, leaving normal paragraph caching to egui during edits.
    let resizing = width != requested_width;
    let mut cached =
        cached.filter(|c| Arc::ptr_eq(&c.samples, &samples) && (resizing || c.fixed.is_some()));
    if let Some(old) = &mut cached {
        if old.galley.job.wrap.max_width == width && old.galley.text() == text {
            if let Some(fixed) = old.fixed.as_mut().filter(|f| f.visible != visible) {
                update_visible(
                    Arc::make_mut(&mut old.galley),
                    fixed.visible.clone(),
                    &visible,
                );
                fixed.visible = visible;
            }
            let galley = old.galley.clone();
            ui.data_mut(|d| d.insert_temp(id, cached));
            return galley;
        }
    }
    let (mut positions, previous) = cached
        .and_then(|c| {
            let fixed = c.fixed?;
            Some((fixed.positions, Arc::try_unwrap(c.galley).ok()))
        })
        .unwrap_or_default();
    let wrapped = if text.bytes().all(|b| matches!(b, b' '..=b'~' | b'\n')) {
        wrap(
            text,
            &samples,
            format.clone(),
            width,
            &mut positions,
            previous,
        )
    } else {
        None
    };
    let (galley, fixed) = match wrapped {
        Some(mut galley) => {
            update_visible(&mut galley, 0..0, &visible);
            (Arc::new(galley), Some(FixedLayout { visible, positions }))
        }
        None if resizing => (native(), None),
        None => return native(),
    };
    ui.data_mut(|d| {
        d.insert_temp(
            id,
            Some(CachedDraft {
                samples,
                fixed,
                galley: galley.clone(),
            }),
        )
    });
    galley
}

// Sample the font through egui's own cache, including the four subpixel
// positions used by epaint 0.38. A font atlas reset also invalidates our cache.
fn samples(ui: &Ui, format: &TextFormat, ppp: f32) -> Arc<Galley> {
    let mut job = LayoutJob::default();
    job.wrap.max_rows = 4 * 95 + 1;
    for byte in b' '..=b'~' {
        for phase in 0..4 {
            let s = [byte, b'\n'];
            job.append(
                std::str::from_utf8(&s).unwrap(),
                phase as f32 / (4. * ppp),
                format.clone(),
            );
        }
    }
    ui.fonts_mut(|f| f.layout_job(job))
}

#[derive(Clone, Copy)]
struct Column {
    cursor: f32,
    x: f32,
    phase: u8,
}

fn wrap(
    text: &str,
    samples: &Galley,
    format: TextFormat,
    width: f32,
    positions: &mut Vec<Column>,
    previous: Option<Galley>,
) -> Option<Galley> {
    let ppp = samples.pixels_per_point;
    let advance = samples.rows.first()?.glyphs.first()?.advance_width;
    let (blank, alphabet) = samples.rows.split_last()?;
    if alphabet.len() != 4 * 95
        || !blank.glyphs.is_empty()
        || alphabet
            .iter()
            .any(|row| row.glyphs.len() != 1 || row.glyphs[0].advance_width != advance)
    {
        return None;
    }
    let mut job = LayoutJob::simple_format(text.to_owned(), format);
    job.keep_trailing_whitespace = true;
    job.wrap.max_width = width;
    let limit = job.effective_wrap_width();
    let mut galley = Galley::concat(Arc::new(job), &[], ppp);
    let mut y = 0.;
    let mut same_prefix = previous
        .as_ref()
        .is_some_and(|old| text.starts_with(old.text()));
    let mut previous = previous.into_iter().flat_map(|old| old.rows);
    let mut repeated: HashMap<&[u8], (usize, Arc<Row>)> = HashMap::new();
    for line in text.split('\n') {
        // Advances accumulate across soft wraps. Matching the native pixel
        // phase also keeps the caret aligned near the end of a long line.
        while positions.len() <= line.len() {
            let x = positions
                .last()
                .map_or(0., |col| col.cursor + advance * ppp);
            let phase = ((x.fract() * 4. + 0.5) as u8) % 4;
            let snapped = x.trunc() + f32::from(x.fract() >= 0.875);
            positions.push(Column {
                cursor: x,
                x: snapped / ppp,
                phase,
            });
        }
        let line_width = positions[line.len()].cursor / ppp;
        let fits = line_width <= limit;
        let mut start = 0;
        loop {
            let left = positions[start].x;
            let end = if fits {
                line.len()
            } else {
                let n = positions[start..line.len()]
                    .partition_point(|c| c.x + advance - left <= limit)
                    .max(1);
                let stop = start + n;
                if stop == line.len() {
                    stop
                } else {
                    let chars = &line.as_bytes()[start..stop];
                    let cut = chars
                        .iter()
                        .rposition(|&b| b == b' ')
                        .or_else(|| chars.iter().rposition(|&b| b == b'-'))
                        .or_else(|| chars.iter().rposition(u8::is_ascii_punctuation));
                    cut.map_or(stop, |i| start + i + 1)
                }
            };
            let row_width = if fits {
                line_width
            } else if end == line.len() {
                positions[end - 1].x + advance - left
            } else {
                positions[end - 1].x - left + advance
            };
            let size = vec2(row_width, blank.size.y).round_ui();
            let chars = &line.as_bytes()[start..end];
            let columns = &positions[start..end];
            let old = previous.next();
            same_prefix &= old.as_ref().is_some_and(|r| r.glyphs.len() == chars.len());
            let unchanged = old
                .as_ref()
                .filter(|r| same_prefix && r.size == size && r.visuals.mesh.vertices.is_empty());
            // Repeated frames often have identical off-screen rows. Share them
            // only when every cursor stop is identical, even at fractional DPI.
            let shared = repeated.get(chars).filter(|(offset, row)| {
                size == row.size
                    && columns.iter().zip(&positions[*offset..]).all(|(a, b)| {
                        a.phase == b.phase && a.x - left == b.x - positions[*offset].x
                    })
            });
            let storage = if let Some(r) = unchanged {
                r.row.clone()
            } else if let Some((_, row)) = shared {
                row.clone()
            } else {
                let mut storage = old
                    .map(|r| r.row)
                    .filter(|r| Arc::strong_count(r) == 1)
                    .unwrap_or_else(|| blank.row.clone());
                let row = Arc::make_mut(&mut storage);
                row.size = size;
                row.visuals = Default::default();
                row.glyphs.clear();
                if row.glyphs.capacity() < chars.len() {
                    row.glyphs.reserve_exact(chars.len() + 8);
                }
                for (&byte, col) in chars.iter().zip(columns) {
                    let sample = &alphabet[usize::from(byte - b' ') * 4 + usize::from(col.phase)];
                    let mut glyph = sample.glyphs[0];
                    glyph.pos.x = col.x - left;
                    glyph.first_vertex = 0;
                    row.glyphs.push(glyph);
                }
                if repeated.len() < 256 {
                    repeated.insert(chars, (start, storage.clone()));
                }
                storage
            };
            let placed = PlacedRow {
                pos: pos2(0., y),
                row: storage,
                ends_with_newline: end == line.len(),
            };
            galley.rect |= placed.rect();
            y = (y + placed.size.y).round_to_pixels(ppp);
            galley.rows.push(placed);
            start = end;
            if start == line.len() {
                break;
            }
        }
    }
    galley.rows.last_mut()?.ends_with_newline = false;
    galley.rect = galley.rect.round_ui();
    if galley.rect.width() <= width + 1. {
        galley.rect.max.x = width.min(galley.rect.max.x).floor_ui();
    }
    Some(galley)
}

// Clipping happens after epaint reserves vertices and walks the submitted
// rows. Share only the visible rows and a guard row for glyph overhang.
pub(super) fn preview(
    full: &Galley,
    clip: Rect,
    selection: Option<egui::text::CCursorRange>,
    visuals: &egui::Visuals,
) -> Arc<Galley> {
    let first = full
        .rows
        .partition_point(|r| r.max_y() < clip.top())
        .saturating_sub(1);
    let end = (full.rows.partition_point(|r| r.min_y() <= clip.bottom()) + 1).min(full.rows.len());
    let mut page = Galley::concat(full.job.clone(), &[], full.pixels_per_point);
    page.rect = full.rect;
    page.elided = true;
    page.rows.extend_from_slice(&full.rows[first..end]);
    if let Some(last) = page.rows.last_mut() {
        last.ends_with_newline = false;
    }
    let mut page = Arc::new(page);
    if let Some(mut range) = selection.filter(|r| !r.is_empty()) {
        let skipped = full.rows[..first]
            .iter()
            .map(|r| r.char_count_including_newline().0)
            .sum();
        let last = page.end().index;
        for cursor in [&mut range.primary, &mut range.secondary] {
            cursor.index = cursor.index.saturating_sub(skipped).min(last);
        }
        egui::text_selection::visuals::paint_text_selection(&mut page, visuals, &range, None);
    }
    let visible = Arc::make_mut(&mut page);
    for row in &visible.rows {
        visible.mesh_bounds |= row.visuals.mesh_bounds.translate(row.pos.to_vec2());
        visible.num_indices += row.visuals.mesh.indices.len();
        visible.num_vertices += row.visuals.mesh.vertices.len();
    }
    page
}

fn update_visible(galley: &mut Galley, previous: Range<usize>, visible: &Range<usize>) {
    for (i, placed) in galley
        .rows
        .iter_mut()
        .enumerate()
        .take(previous.end)
        .skip(previous.start)
    {
        if !visible.contains(&i) {
            let row = Arc::make_mut(&mut placed.row);
            row.visuals = Default::default();
            for glyph in &mut row.glyphs {
                glyph.first_vertex = 0;
            }
        }
    }
    galley.mesh_bounds = Rect::NOTHING;
    galley.num_indices = 0;
    galley.num_vertices = 0;
    for (i, placed) in galley
        .rows
        .iter_mut()
        .enumerate()
        .take(visible.end)
        .skip(visible.start)
    {
        if !previous.contains(&i) {
            paint(
                Arc::make_mut(&mut placed.row),
                galley.pixels_per_point,
                galley.job.sections[0].format.color,
            );
        }
        galley.mesh_bounds |= placed.visuals.mesh_bounds.translate(placed.pos.to_vec2());
        galley.num_indices += placed.visuals.mesh.indices.len();
        galley.num_vertices += placed.visuals.mesh.vertices.len();
    }
}

fn paint(row: &mut Row, ppp: f32, color: egui::Color32) {
    let mesh = &mut row.visuals.mesh;
    for glyph in &mut row.glyphs {
        glyph.first_vertex = mesh.vertices.len() as u32;
        let uv = glyph.uv_rect;
        if !uv.is_nothing() {
            let min = (glyph.pos + uv.offset).round_to_pixels(ppp);
            let rect = Rect::from_min_size(min, uv.size);
            let uv_point = |[x, y]: [u16; 2]| pos2(f32::from(x), f32::from(y));
            let tex = Rect::from_min_max(uv_point(uv.min), uv_point(uv.max));
            mesh.add_rect_with_uv(rect, tex, color);
            row.visuals.mesh_bounds |= rect;
        }
    }
    row.visuals.glyph_vertex_range = 0..mesh.vertices.len();
}

#[cfg(test)]
mod tests;
