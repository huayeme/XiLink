use super::*;
use xilink_i18n::tr;

#[test]
fn resizing_reuses_native_crlf_layout_only_while_the_width_is_frozen() {
    let ctx = egui::Context::default();
    let theme = ThemeConfig::default();
    ctx.run_ui(Default::default(), |ui| {
        theme.apply(ui);
        let id = ui.make_persistent_id("crlf-resize");
        let height = super::super::data_row_height(ui);
        let render = |text: &str, width| {
            let viewport = Rect::from_min_size(pos2(0., 0.), vec2(width, 150.));
            layout(ui, id, text, &theme, width, height, viewport)
        };
        let cached = || ctx.data(|d| d.get_temp::<Option<CachedDraft>>(id).flatten());
        let mut text = "AA 01 23 FF\r\n".repeat(800);
        render(&text, 620.);
        assert!(cached().is_none());
        ctx.set_dragged_id(Id::unique("splitter"));
        let first = render(&text, 580.);
        assert!(Arc::ptr_eq(&first, &cached().unwrap().galley));
        assert!(Arc::ptr_eq(&first, &render(&text, 400.)));
        text.replace_range(..2, "AB");
        let edited = render(&text, 360.);
        assert_eq!(edited.text(), text);
        assert_eq!(edited.job.wrap.max_width, 620.);
        ctx.stop_dragging();
        let released = render(&text, 360.);
        assert_eq!(released.job.wrap.max_width, 360.);
        assert_eq!(released.text(), text);
        assert!(cached().is_none());
    })
    .textures_delta
    .clear();
}

#[test]
fn dragging_reuses_long_draft_layout_until_release() {
    let ctx = egui::Context::default();
    let theme = ThemeConfig::default();
    ctx.run_ui(Default::default(), |ui| {
        theme.apply(ui);
        let height = super::super::data_row_height(ui);
        for text in [
            "AA 01 23 FF ".repeat(4096),
            concat!(tr!(sample.pair), tr!(sample.test)).repeat(1024),
        ] {
            let id = ui.make_persistent_id(text.len());
            let render = |width| {
                let viewport = Rect::from_min_size(pos2(0., 0.), vec2(width, 150.));
                layout(ui, id, &text, &theme, width, height, viewport)
            };
            let before = render(620.);
            ctx.set_dragged_id(Id::unique("splitter"));
            for width in [570., 450., 640., 330.] {
                assert!(Arc::ptr_eq(&before, &render(width)));
            }
            ctx.stop_dragging();
            let after = render(330.);
            assert_eq!(after.text(), text);
            assert_eq!(after.job.wrap.max_width, 330.);
            assert!(after.rows.len() > before.rows.len());
            assert!(Arc::ptr_eq(&after, &render(330.)));
        }
    })
    .textures_delta
    .clear();
}

fn compare(ui: &Ui, text: &str, width: f32, top: f32) {
    let theme = ThemeConfig::default();
    let font = data_font(&theme);
    let height = ui.fonts_mut(|f| f.row_height(&font)) + crate::theme::DATA_ROW_GAP;
    let viewport = Rect::from_min_size(pos2(0., top), vec2(width, 185.));
    let id = Id::unique("draft");
    let result = layout(ui, id, text, &theme, width, height, viewport);
    let mut job = LayoutJob::simple(text.to_owned(), font, theme.text_color, width);
    job.keep_trailing_whitespace = true;
    job.sections[0].format.line_height = Some(height);
    let reference = ui.fonts_mut(|f| f.layout_job(job));
    assert_eq!(
        reference.rows.len(),
        result.rows.len(),
        "scale {} width {width}",
        ui.pixels_per_point()
    );
    assert_eq!(reference.rect, result.rect);
    for (i, (a, b)) in reference.rows.iter().zip(&result.rows).enumerate() {
        assert_eq!(
            (a.pos.y, a.size.x, a.size.y),
            (b.pos.y, b.size.x, b.size.y),
            "row {i} scale {}",
            ui.pixels_per_point()
        );
        assert_eq!(a.ends_with_newline, b.ends_with_newline);
        assert_eq!(a.glyphs.len(), b.glyphs.len());
        for (j, (g, h)) in a.glyphs.iter().zip(&b.glyphs).enumerate() {
            assert_eq!(
                (g.chr, g.pos),
                (h.chr, h.pos),
                "row {i}, char {j}, scale {}",
                ui.pixels_per_point()
            );
        }
        if a.rect().intersects(viewport) {
            assert_eq!(a.visuals.mesh.indices.len(), b.visuals.mesh.indices.len());
            for (g, h) in a.visuals.mesh.vertices.iter().zip(&b.visuals.mesh.vertices) {
                assert_eq!(g, h, "mesh row {i}, scale {}", ui.pixels_per_point());
            }
        }
    }
    if text.is_ascii() && text.len() >= LARGE_DRAFT {
        assert!(result.num_vertices < reference.num_vertices / 2);
    }
}

#[test]
fn long_drafts_match_native_wrapping_cursor_and_visible_mesh() {
    for scale in [1., 1.25, 1.5, 2.] {
        let context = egui::Context::default();
        context.set_pixels_per_point(scale);
        context
            .run_ui(Default::default(), |ui| {
                let text = "AB12 CD34 ".repeat(1378);
                compare(ui, &text, 465.4, 0.);
                compare(ui, &text, 605., 3000.);
                compare(ui, &text, 605., 22.);
                compare(ui, &text, 606., 1200.);
                compare(ui, &format!("{text}AB\n"), 606., 1200.);
                let alphabet: String = (' '..='~').collect();
                compare(ui, &alphabet.repeat(120), 313., 384.);
                let mixed = "a-bC0123?xYz. ,!    abcde\n\nAB-01/02=03".repeat(300);
                compare(ui, &mixed, 151., 2210.);
                compare(ui, &tr!(sample.combining).repeat(750), 332., 0.);
            })
            .textures_delta
            .clear();
    }
}

#[test]
fn mixed_preview_keeps_wrapped_selection_aligned_after_scrolling() {
    let ctx = egui::Context::default();
    let theme = ThemeConfig::default();
    let text = tr!(sample.mixed).repeat(400);
    ctx.run_ui(Default::default(), |ui| {
        theme.apply(ui);
        let height = super::super::data_row_height(ui);
        let top = height * 351.;
        let clip = Rect::from_min_size(pos2(0., top), vec2(130., 160.));
        let mut full = layout(ui, Id::unique("preview"), &text, &theme, 130., height, clip);
        let range = egui::text::CCursorRange::two(
            full.cursor_from_pos(vec2(30., top + 20.)),
            full.cursor_from_pos(vec2(44., top + 220.)),
        );
        let page = preview(&full, clip, Some(range), ui.visuals());
        assert!(page.rows.len() < 16);
        assert_eq!(page.text(), text);
        assert_eq!(page.rect, full.rect);
        egui::text_selection::visuals::paint_text_selection(&mut full, ui.visuals(), &range, None);
        let mut checked = 0;
        for row in full.rows.iter().filter(|r| r.rect().intersects(clip)) {
            let actual = page.rows.iter().find(|r| r.pos == row.pos).unwrap();
            assert_eq!(actual.visuals.mesh, row.visuals.mesh);
            checked += 1;
        }
        assert!(checked >= 5);
    })
    .textures_delta
    .clear();
}

#[test]
fn selection_across_unpainted_rows_copies_and_replaces_exact_text() {
    let ctx = egui::Context::default();
    let id = Id::unique("long-input");
    let theme = ThemeConfig::default();
    let mut text = "01 23 45 67 89 AB CD EF ".repeat(1024);
    let original = text.clone();
    let mut frame = |events: Vec<egui::Event>, width| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                let rect = Rect::from_min_size(pos2(10., 10.), vec2(width, 160.));
                super::super::data_editor(ui, &theme, rect, id, &mut text, "hint");
            },
        );
        output.textures_delta.clear();
        output.platform_output.commands
    };
    frame(vec![], 450.);
    ctx.memory_mut(|m| m.request_focus(id));
    let mut state = egui::TextEdit::load_state(&ctx, id).unwrap();
    state
        .cursor
        .set_char_range(Some(egui::text::CCursorRange::select_all_str(&original)));
    state.store(&ctx, id);
    let commands = frame(vec![egui::Event::Copy], 611.);
    assert!(commands
        .iter()
        .any(|cmd| matches!(cmd, egui::OutputCommand::CopyText(s) if s == &original)));
    frame(vec![egui::Event::Paste(tr!(sample.emoji).into())], 330.);
    assert_eq!(text, tr!(sample.emoji));
}
