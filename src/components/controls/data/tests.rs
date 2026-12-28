use super::*;
use std::cell::RefCell;
use xilink_i18n::tr;

#[test]
fn large_mixed_draft_preserves_text_and_accessibility_nodes() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let theme = ThemeConfig::default();
    let mut text = tr!(sample.line).repeat(9000);
    assert!(text.len() > 256 * 1024);
    let original = text.clone();
    let id = egui::Id::unique("mixed");
    ctx.memory_mut(|m| m.request_focus(id));
    let mut out = ctx.run_ui(Default::default(), |ui| {
        theme.apply(ui);
        let area = Rect::from_min_size(egui::Pos2::ZERO, vec2(620., 140.));
        data_editor(ui, &theme, area, id, &mut text, "");
    });
    out.textures_delta.clear();
    assert!(out.platform_output.accesskit_update.unwrap().nodes.len() >= 9000);
    assert_eq!(text, original);
}

#[test]
fn long_draft_drag_keeps_the_value_without_per_row_accessibility_work() {
    use egui::{accesskit::Role, pos2, Event, PointerButton};
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let id = egui::Id::unique("large-editor");
    let original = tr!(sample.status).repeat(15_840);
    let mut text = original.clone();
    let theme = ThemeConfig::default();
    let mut frame = |events, width, compact| {
        let mut out = ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                theme.apply(ui);
                let area = Rect::from_min_size(pos2(40., 80.), vec2(width, 150.));
                data_editor(ui, &theme, area, id, &mut text, "");
            },
        );
        out.textures_delta.clear();
        let tree = out.platform_output.accesskit_update.unwrap();
        let field = &tree
            .nodes
            .iter()
            .find(|(node, _)| *node == id.accesskit_id())
            .unwrap()
            .1;
        assert_eq!(field.role(), Role::MultilineTextInput);
        if compact {
            assert!(tree.nodes.len() < 32, "{} nodes", tree.nodes.len());
            assert_eq!(field.value(), Some(original.as_str()));
            assert!(field.supports_action(egui::accesskit::Action::SetValue));
        } else {
            assert!(tree.nodes.len() > 15_000);
        }
        out.platform_output.commands
    };
    let press = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(vec![], 640., false);
    frame(vec![], 640., true);
    let inside = pos2(95., 107.);
    frame(
        vec![
            Event::PointerMoved(inside),
            press(inside, true),
            press(inside, false),
        ],
        640.,
        false,
    );
    assert!(ctx.memory(|m| m.has_focus(id)));
    frame(vec![], 640., true);
    frame(vec![Event::PointerMoved(inside)], 640., true);
    frame(
        vec![egui::Event::Key {
            key: egui::Key::A,
            pressed: false,
            physical_key: None,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
        640.,
        true,
    );
    frame(
        vec![Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0., -600.),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: egui::Modifiers::NONE,
        }],
        640.,
        true,
    );
    frame(vec![], 640., true);
    let outside = pos2(15., 60.);
    frame(vec![Event::PointerMoved(outside)], 640., true);
    frame(vec![], 640., true);
    frame(
        vec![press(outside, true), press(outside, false)],
        640.,
        true,
    );
    frame(
        vec![
            Event::PointerMoved(inside),
            press(inside, true),
            press(inside, false),
        ],
        640.,
        false,
    );
    let mut state = egui::TextEdit::load_state(&ctx, id).unwrap();
    state
        .cursor
        .set_char_range(Some(egui::text::CCursorRange::select_all_str(&original)));
    state.store(&ctx, id);
    frame(
        vec![Event::PointerMoved(outside), press(outside, true)],
        640.,
        true,
    );
    frame(vec![Event::PointerMoved(pos2(190., 110.))], 490., true);
    frame(vec![press(pos2(190., 110.), false)], 490., false);
    let commands = frame(vec![Event::Copy], 490., false);
    assert!(commands
        .iter()
        .any(|c| matches!(c, egui::OutputCommand::CopyText(s) if s == &original)));
    assert_eq!(text, original);
}

#[test]
fn moving_outside_a_focused_draft_keeps_ime_and_visible_selection() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let id = egui::Id::unique("selected-draft");
    let mut text = "01 23 45 67 89 AB CD EF\n".repeat(1000);
    let theme = ThemeConfig::default();
    ctx.memory_mut(|m| m.request_focus(id));
    let mut frame = |events| {
        let mut out = ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                theme.apply(ui);
                let area = Rect::from_min_size(egui::pos2(40., 80.), vec2(640., 150.));
                data_editor(ui, &theme, area, id, &mut text, "");
            },
        );
        out.textures_delta.clear();
        let galley = out
            .shapes
            .into_iter()
            .find_map(|s| match s.shape {
                egui::Shape::Text(t) if t.galley.text().len() >= draft::LARGE_DRAFT => {
                    Some(t.galley)
                }
                _ => None,
            })
            .unwrap();
        (out.platform_output.ime.map(|ime| ime.cursor_rect), galley)
    };
    let (_, plain) = frame(vec![]);
    let mut state = egui::TextEdit::load_state(&ctx, id).unwrap();
    let mut selection = egui::text::CCursorRange::select_all(&plain);
    std::mem::swap(&mut selection.primary, &mut selection.secondary);
    state.cursor.set_char_range(Some(selection));
    state.store(&ctx, id);
    let (caret, native) = frame(vec![egui::Event::Copy]);
    let (outside, preview) = frame(vec![egui::Event::PointerMoved(egui::pos2(5., 5.))]);
    assert!(caret.is_some());
    assert_eq!(outside, caret);
    assert!(native.rows.len() > 1000);
    assert!(
        (4..20).contains(&preview.rows.len()),
        "{} rows sent to painter",
        preview.rows.len()
    );
    for (expected, actual) in native.rows.iter().zip(&preview.rows).take(4) {
        assert_eq!(actual.visuals.mesh, expected.visuals.mesh);
    }
    assert!(
        preview
            .rows
            .iter()
            .filter(|r| !r.visuals.mesh.is_empty())
            .count()
            < 20
    );
}

#[test]
fn editor_text_cursor_yields_to_the_scrollbar_only_while_visible() {
    use egui::{pos2, CursorIcon, Event};

    let ctx = egui::Context::default();
    let theme = ThemeConfig::default();
    let id = egui::Id::unique("editor-cursor");
    let rect = Rect::from_min_size(pos2(40., 80.), vec2(480., 180.));
    let gutter = rect.right_center() - vec2(f32::from(SCROLL_INSET) + 3., 0.);
    for lines in [1, 100, 2000, 1] {
        let mut text = "line\n".repeat(lines);
        let mut cursor_at = |pos| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    events: vec![Event::PointerMoved(pos)],
                    ..Default::default()
                },
                |ui| {
                    theme.apply(ui);
                    data_editor(ui, &theme, rect, id, &mut text, "");
                },
            );
            out.textures_delta.clear();
            out.platform_output.cursor_icon
        };
        for _ in 0..14 {
            cursor_at(rect.center());
        }
        assert_eq!(cursor_at(rect.center()), CursorIcon::Text);
        assert_eq!(
            cursor_at(rect.left_center() + vec2(2., 0.)),
            CursorIcon::Text
        );
        let expected = if lines == 1 {
            CursorIcon::Text
        } else {
            CursorIcon::Default
        };
        assert_eq!(cursor_at(gutter), expected, "lines={lines}");
    }
}

#[test]
fn data_scrollbars_can_be_dragged_from_the_inner_edge_of_the_gutter() {
    use egui::{Event, PointerButton, Shape};

    for (editor, axis) in [(false, 0), (false, 1), (true, 1)] {
        let ctx = egui::Context::default();
        let theme = ThemeConfig::default();
        let mut view = DataView::new("history");
        let line = "0123456789".repeat(64);
        let mut text = "line\n".repeat(500);
        let mut frame = |events| {
            let input = egui::RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(480., 180.))),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                theme.apply(ui);
                if editor {
                    let rect = ui.available_rect_before_wrap();
                    data_editor(ui, &theme, rect, egui::Id::unique("draft"), &mut text, "");
                } else {
                    view.show(ui, &theme, &[line.as_str(); 500], false, |row| {
                        (*row, false)
                    });
                }
            });
            out.textures_delta.clear();
            assert_eq!(
                out.platform_output.cursor_icon,
                egui::CursorIcon::Default,
                "editor={editor}, axis={axis}"
            );
            // The handle is the only filled rectangle along this axis.
            out.shapes.into_iter().find_map(|s| match s.shape {
                Shape::Rect(r)
                    if r.fill.a() > 0 && r.rect.size()[axis] > r.rect.size()[1 - axis] =>
                {
                    Some(r.rect)
                }
                _ => None,
            })
        };
        let mut settled = |events| {
            frame(events);
            for _ in 0..12 {
                frame(vec![]);
            }
            frame(vec![]).expect("missing scrollbar handle")
        };
        let handle = settled(vec![]);
        assert_eq!(handle.size()[1 - axis], 6.);
        settled(vec![Event::PointerMoved(handle.center())]);
        let mut pos = handle.center();
        pos[1 - axis] = handle.max[1 - axis] - 7.;
        settled(vec![
            Event::PointerMoved(pos),
            Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        pos[axis] += 50.;
        let dragged = settled(vec![Event::PointerMoved(pos)]);
        assert!(
            dragged.min[axis] > handle.min[axis] + 40.,
            "editor={editor}, axis={axis}"
        );
        assert_eq!(dragged.size()[1 - axis], 8.);
    }
}

#[test]
fn editor_preserves_the_first_complete_line_when_height_is_tight() {
    let line = 22.;
    let bounds = |height| {
        data_text_bounds(
            Rect::from_min_size(egui::Pos2::ZERO, vec2(480., height)),
            line,
        )
    };
    let top = bounds(200.).top();
    for height in [line, line + top, 28., 30., 34., 48., 60.] {
        let text = bounds(height);
        assert_eq!(text.top(), top.min(height - line));
        assert!(text.height() >= line && text.bottom() <= height);
    }
}

#[test]
fn large_history_only_formats_visible_rows_and_respects_follow_and_clear() {
    let ctx = egui::Context::default();
    let theme = ThemeConfig::default();
    let rows: Vec<_> = (0..20_000).map(|n| n.to_string()).collect();
    let frame = |view: &mut DataView, len, follow| {
        let visible = RefCell::new(Vec::new());
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(640., 220.))),
                ..Default::default()
            },
            |ui| {
                theme.apply(ui);
                visible.borrow_mut().clear();
                view.show(ui, &theme, &rows[..len], follow, |row: &String| {
                    visible.borrow_mut().push(row.parse::<usize>().unwrap());
                    (row.as_str(), false)
                });
            },
        )
        .textures_delta
        .clear();
        let indices = visible.into_inner();
        assert!(!indices.is_empty() && indices.len() < 32);
        indices
    };
    let mut view = DataView::new("rx");
    assert_eq!(frame(&mut view, rows.len(), false)[0], 0);
    view.reset_horizontal();
    assert_eq!(frame(&mut view, 10_000, true).last(), Some(&9999));
    assert_eq!(frame(&mut view, 20_000, true).last(), Some(&19999));
    view.clear();
    assert_eq!(frame(&mut view, 50, false)[0], 0);
}

#[test]
fn editor_snapshot_splits_selection_replacement_from_the_next_edit() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let theme = ThemeConfig::default();
    let id = egui::Id::unique("snapshot");
    let mut text = String::from("old");
    let mut composition = crate::controls::Composition::default();
    let mut frame = |events| {
        let mut result = None;
        let mut snapshot = None;
        let mut changed = false;
        let mut out = ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                let rect = Rect::from_min_size(egui::Pos2::ZERO, vec2(600., 180.));
                let (response, submit) = DataEditor {
                    id,
                    hint: "",
                    submit_on_ctrl_enter: true,
                }
                .show(ui, &theme, rect, &mut text, &mut composition);
                if submit {
                    assert!(snapshot.replace(text.clone()).is_none());
                }
                changed |= response.changed();
                result = Some(text.clone());
            },
        );
        out.textures_delta.clear();
        (changed, snapshot, result.unwrap())
    };
    frame(vec![]);
    ctx.memory_mut(|m| m.request_focus(id));
    let mut state = egui::TextEdit::load_state(&ctx, id).unwrap();
    state
        .cursor
        .set_char_range(Some(egui::text::CCursorRange::select_all_str("old")));
    state.store(&ctx, id);
    let (changed, snapshot, current) = frame(vec![
        egui::Event::Paste(tr!(sample.test).into()),
        egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::CTRL,
        },
        egui::Event::Text("!".into()),
    ]);
    assert!(changed);
    assert_eq!(snapshot.as_deref(), Some(tr!(sample.test)));
    assert_eq!(current, concat!(tr!(sample.test), "!"));
    assert_eq!(
        frame(vec![egui::Event::Text("1".into())]).2,
        concat!(tr!(sample.test), "!1")
    );
}

#[test]
fn keyed_rows_keep_the_reading_position_without_formatting_the_history() {
    let ctx = egui::Context::default();
    let theme = ThemeConfig::default();
    let mut view = DataView::new("keyed");
    let rows: Vec<_> = (0..40_000).collect();
    let mut frame = |start, shift, follow| {
        let visible = RefCell::new(Vec::new());
        let lookups = std::cell::Cell::new(0);
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(640., 220.))),
                ..Default::default()
            },
            |ui| {
                theme.apply(ui);
                visible.borrow_mut().clear();
                lookups.set(0);
                view.show_keyed(
                    ui,
                    &theme,
                    &rows[start..start + 20_000],
                    follow,
                    |n| {
                        lookups.set(lookups.get() + 1);
                        n * 1024 + shift
                    },
                    |n| {
                        visible.borrow_mut().push(*n);
                        ("same text", false)
                    },
                );
            },
        )
        .textures_delta
        .clear();
        assert!(lookups.get() <= 20 && visible.borrow().len() < 32);
        visible.into_inner()
    };
    let original = frame(0, 0, true);
    assert_eq!(frame(0, 0, false), original);
    assert!(frame(500, 0, false).contains(&19_999));
    // A stream without newlines is rewrapped when each small packet expires.
    // Evicting a few bytes must not move the view by a whole row every frame.
    for shift in 1..20 {
        assert!(frame(500, shift, false).contains(&19_998));
    }
    assert_eq!(frame(20_000, 0, false)[0], 20_000);
    assert_eq!(frame(20_000, 0, true).last(), Some(&39_999));
}

#[test]
fn full_size_hex_draft_reuses_layout_and_only_meshes_the_viewport() {
    let ctx = egui::Context::default();
    let text = "FF ".repeat(256 * 1024);
    let theme = ThemeConfig::default();
    ctx.run_ui(Default::default(), |ui| {
        theme.apply(ui);
        let id = egui::Id::unique("max-draft");
        let height = data_row_height(ui);
        let layout = |top| {
            draft::layout(
                ui,
                id,
                &text,
                &theme,
                600.,
                height,
                Rect::from_min_size(egui::pos2(0., top), vec2(600., 180.)),
            )
        };
        let first = layout(0.);
        assert!(first.rows.len() > 1000);
        assert!(std::sync::Arc::ptr_eq(&first, &layout(0.)));
        let bottom = first.rect.height() - 180.;
        drop(first);
        let scrolled = layout(bottom);
        assert_eq!(scrolled.text(), text);
        assert!(scrolled.rows[0].visuals.mesh.vertices.is_empty());
        assert!(!scrolled
            .rows
            .last()
            .unwrap()
            .visuals
            .mesh
            .vertices
            .is_empty());
        let painted = scrolled
            .rows
            .iter()
            .filter(|r| !r.visuals.mesh.vertices.is_empty())
            .count();
        assert!(painted <= (180. / height).ceil() as usize + 5);
    })
    .textures_delta
    .clear();
}

#[test]
fn mixed_columns_follow_appends_and_replacements_at_the_same_key() {
    let mut text = "a\t\u{4e2d}".repeat(4096);
    let mut columns = Columns::default();
    let advance = |ch| match ch {
        '\t' => 4.,
        'a' => 1.,
        _ => 2.,
    };
    let (_, _, width) = columns.visible(&text, 0., 50., advance);
    assert_eq!(width, 7. * 4096.);
    text.push_str("aa");
    let mut visits = 0;
    let (offset, span, width) = columns.visible(&text, 28000.5, 28007., |ch| {
        visits += 1;
        advance(ch)
    });
    assert_eq!(offset, 28000.);
    assert_eq!(&text[span], "a\t\u{4e2d}");
    assert_eq!(width, 7. * 4096. + 2.);
    assert!(visits < COLUMN_STRIDE + 8);
    text.replace_range(..1, "\t");
    let (_, _, replaced) = columns.visible(&text, 0., 50., advance);
    assert_eq!(replaced, width + 3.);
    assert!(columns.stops.len() <= text.len().div_ceil(COLUMN_STRIDE));
    assert!(columns.cost() <= COLUMN_CACHE_BYTES);
}

#[test]
fn a_single_long_record_only_lays_out_visible_columns() {
    let theme = ThemeConfig::default();
    for line in [
        "0123456789".repeat(3000),
        tr!(sample.line).trim().repeat(2000),
    ] {
        let ctx = egui::Context::default();
        let mut view = DataView::new("long");
        let text = format!("start{line}end");
        let mut frame = |events| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    events,
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(480., 180.))),
                    ..Default::default()
                },
                |ui| {
                    theme.apply(ui);
                    view.show_keyed_highlighted(
                        ui,
                        &theme,
                        &[&text],
                        false,
                        |_| (),
                        (
                            |row| (row.as_str(), false),
                            |row, span, out| {
                                assert!(span.len() < 2048);
                                assert!(row.get(span.clone()).is_some());
                                out.push(span);
                            },
                        ),
                    );
                },
            );
            out.textures_delta.clear();
            out.shapes
                .into_iter()
                .find_map(|s| match s.shape {
                    egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
                    _ => None,
                })
                .unwrap()
        };
        let first = frame(vec![]);
        assert!(first.starts_with("start"));
        assert!(first.len() < 2048, "laid out {} bytes", first.len());
        MEASURED_CHARS.set(0);
        assert_eq!(frame(vec![]), first);
        assert!(
            MEASURED_CHARS.get() < 1024,
            "measured {}",
            MEASURED_CHARS.get()
        );
        frame(vec![
            egui::Event::PointerMoved(egui::pos2(120., 40.)),
            egui::Event::MouseWheel {
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(-1_000_000., 0.),
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        for _ in 0..12 {
            frame(vec![]);
        }
        let last = frame(vec![]);
        assert!(last.ends_with("end"));
        assert!(last.len() < 2048);
        if !text.is_ascii() {
            ctx.set_pixels_per_point(1.5);
            MEASURED_CHARS.set(0);
            frame(vec![]);
            assert!(MEASURED_CHARS.get() >= text.chars().count());
        }
        view.clear();
        assert!(view.columns.is_empty());
    }
}
