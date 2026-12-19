use egui::{Context, FullOutput, Id};
use std::time::Instant;

#[derive(Clone, Default)]
pub struct DragTrace {
    start: Option<Instant>,
    previous_cpu_us: u64,
    pub(super) history_us: u64,
    pub(super) editor_us: u64,
    pub(super) layout_us: u64,
    pub(super) calls: usize,
    pub(super) bytes: usize,
    pub(super) rows: usize,
    pub(super) width: f32,
    pub(super) wrap: f32,
}

impl DragTrace {
    pub fn begin(ctx: &Context) {
        let trace = Self {
            start: Some(Instant::now()),
            ..Default::default()
        };
        ctx.data_mut(|d| d.insert_temp(Id::NULL, Some(trace)));
    }

    pub(super) fn update(ctx: &Context, f: impl FnOnce(&mut Self)) {
        ctx.data_mut(|d| {
            if let Some(trace) = d.get_temp_mut_or::<Option<Self>>(Id::NULL, None) {
                f(trace);
            }
        });
    }

    pub fn previous_cpu(ctx: &Context, seconds: Option<f32>) {
        Self::update(ctx, |t| {
            t.previous_cpu_us = (seconds.unwrap_or_default() * 1_000_000.) as u64;
        });
    }

    pub fn take(ctx: &Context) -> Option<Self> {
        ctx.data_mut(|d| d.remove_temp::<Option<Self>>(Id::NULL))
            .flatten()
    }

    pub fn has_long_draft(&self) -> bool {
        self.bytes >= super::draft::LARGE_DRAFT
    }

    pub fn log(self, ctx: &Context, output: &FullOutput) {
        let ui_us = self.start.map_or(0, |s| s.elapsed().as_micros() as u64);
        let nodes = output
            .platform_output
            .accesskit_update
            .as_ref()
            .map_or(0, |t| t.nodes.len());
        let phase = ctx.input(|i| {
            if i.pointer.any_pressed() {
                "press"
            } else if i.pointer.any_released() {
                "release"
            } else if i.pointer.any_down() {
                "held"
            } else {
                "idle"
            }
        });
        tracing::info!(target: "drag_perf",
            frame = ctx.cumulative_frame_nr(), phase, dragging = ctx.dragged_id().is_some(),
            ui_us, previous_cpu_us = self.previous_cpu_us, history_us = self.history_us,
            editor_us = self.editor_us, layout_us = self.layout_us, calls = self.calls,
            bytes = self.bytes, rows = self.rows, width = self.width, wrap = self.wrap,
            nodes, "drag_trial");
    }
}
