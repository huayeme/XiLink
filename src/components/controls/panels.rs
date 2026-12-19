use super::{paint_centered_text, secondary};
use crate::theme::{line, muted, INLINE_GAP, PANEL_GAP, PANEL_PADDING, ROW_GAP};
use crate::{Icon, ThemeConfig};
use egui::{pos2, Align, Color32, Rect, Sense, StrokeKind, Ui};

pub fn card(ui: &Ui, t: &ThemeConfig, rect: Rect) {
    ui.painter().rect(
        rect,
        t.panel_radius(),
        t.surface_color,
        line(t),
        StrokeKind::Inside,
    );
}

pub fn modal(id: egui::Id, t: &ThemeConfig) -> egui::Modal {
    let [r, g, b, _] = t.surface_color.to_srgba_unmultiplied();
    egui::Modal::new(id)
        .area(egui::Modal::default_area(id).fade_in(false))
        .backdrop_color(Color32::TRANSPARENT)
        .frame(
            egui::Frame::NONE
                .fill(Color32::from_rgb(r, g, b))
                .stroke(line(t))
                .inner_margin(PANEL_PADDING)
                .corner_radius(t.panel_radius())
                .shadow(egui::Shadow {
                    offset: [0, 6],
                    blur: 22,
                    spread: 0,
                    color: t.shadow_color,
                }),
        )
}

#[derive(Clone, Copy)]
pub enum Status {
    Idle,
    Pending,
    Active,
    Error,
}

pub fn status(ui: &Ui, t: &ThemeConfig, r: Rect, hint: &str, state: Status, tooltip: Option<&str>) {
    let cy = r.center().y;
    let painter = ui.painter();
    card(ui, t, r);
    let color = match state {
        Status::Error => t.danger_color,
        Status::Active => t.success_color,
        Status::Pending => t.warning_color,
        Status::Idle => t.scrollbar_color,
    };
    let dot = r.left() + PANEL_GAP + 4.;
    painter.circle_filled(pos2(dot, cy), 3.7, color);

    let color = muted(t);
    let status_x = dot + 4. + INLINE_GAP;
    let status = egui::WidgetText::from(secondary(t, hint)).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        (r.right() - PANEL_GAP - status_x).max(0.),
        egui::TextStyle::Body,
    );
    let response = ui.interact(r, ui.scope_id().with("status"), Sense::hover());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), hint));
    if let Some(error) = tooltip {
        response.on_hover_text(error);
    }
    paint_centered_text(painter, pos2(status_x, cy), Align::Min, status, color);
}

pub fn split_status_bar(rect: Rect, t: &ThemeConfig) -> (Rect, Rect) {
    let mut body = rect.shrink(t.spacing());
    let mut status = body;
    status.min.y = status.max.y - 42.;
    body.max.y = status.min.y - t.spacing();
    (body, status)
}

pub fn empty_state(ui: &Ui, t: &ThemeConfig, area: Rect, icon: Icon, title: &str, sub: &str) {
    let w = area.width();
    let p = ui.painter();
    let c = area.center();
    let large = area.height() > 145. && w > 260.;
    let response = ui.interact(area, ui.scope_id().with("empty"), Sense::hover());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), title));
    if large {
        ui.ctx()
            .accesskit_node_builder(response.id, |node| node.set_description(sub));
    }
    let title = egui::WidgetText::from(super::title(t, title)).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        w,
        egui::TextStyle::Heading,
    );
    let title_center = c + egui::vec2(0., if large { 24. } else { 0. });
    if large {
        let radius = 32.;
        let center = title_center - egui::vec2(0., title.size().y * 0.5 + ROW_GAP + radius);
        p.circle_filled(center, radius, t.accent_color.gamma_multiply(0.08));
        icon.paint(p, center, 32., t.accent_color);
    }
    super::paint_centered_text(p, title_center, egui::Align::Center, title, t.text_color);
    if large {
        let subtitle = egui::WidgetText::from(super::secondary(t, sub)).into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            w,
            egui::TextStyle::Small,
        );
        super::paint_centered_text(
            p,
            c + egui::vec2(0., 51.),
            egui::Align::Center,
            subtitle,
            super::muted(t),
        );
    }
}

pub fn panel(
    ui: &mut egui::Ui,
    t: &ThemeConfig,
    rect: egui::Rect,
    id: &str,
    body: impl FnOnce(&mut egui::Ui),
) {
    if !rect.is_positive() {
        return;
    }
    card(ui, t, rect);
    let inset = PANEL_PADDING.left_top() + egui::Vec2::splat(line(t).width);
    let inner = rect.shrink2(inset.min(rect.size() / 4.));
    ui.scope_builder(egui::UiBuilder::new().id_salt(id).max_rect(inner), |ui| {
        ui.shrink_clip_rect(inner.expand(2.));
        body(ui);
    });
}
