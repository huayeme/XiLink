use egui::{
    accesskit::Action, text_edit::TextEditState, Context, Event, Id, ImeEvent, Key, RawInput, Ui,
};
use std::collections::VecDeque;

// TextEdit resolves focus for a whole pass. Give each pass one edit target:
// confirmed text, the IME candidate, or the controls changing focus. A submit
// ends the current edit, so it observes the same state as a separate frame.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    Confirmed,
    Candidate,
    Control,
}

fn target(event: &Event) -> Option<Target> {
    match event {
        Event::PointerButton { .. }
        | Event::Key {
            key: Key::Tab | Key::Escape,
            pressed: true,
            ..
        }
        | Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
            action: Action::Click | Action::Focus,
            ..
        }) => Some(Target::Control),
        Event::Ime(ImeEvent::Preedit { text, .. })
            if !text.is_empty() && text != "\n" && text != "\r" =>
        {
            Some(Target::Candidate)
        }
        Event::Text(_)
        | Event::Paste(_)
        | Event::Cut
        | Event::Ime(ImeEvent::Preedit { .. } | ImeEvent::Commit(_))
        | Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
            action: Action::SetValue | Action::ReplaceSelectedText,
            ..
        }) => Some(Target::Confirmed),
        _ => None,
    }
}

fn submit(event: &Event) -> bool {
    matches!(event, Event::Key { key: Key::Enter, pressed: true, modifiers, .. }
        if modifiers.matches_exact(egui::Modifiers::CTRL))
}

fn batch_end(events: &[Event], composing: bool) -> usize {
    let mut current = None;
    for (index, event) in events.iter().enumerate() {
        let next = match target(event) {
            Some(next) => next,
            None if matches!(event, Event::Key { pressed: true, .. } | Event::Copy) => {
                match current {
                    Some(Target::Candidate) => Target::Candidate,
                    None if composing => Target::Candidate,
                    _ => Target::Confirmed,
                }
            }
            None => continue,
        };
        if current.is_some_and(|old| old != next) {
            return index;
        }
        current = Some(next);
        // A press and its release form one gesture. A later click must not
        // take effect first simply because its control is drawn earlier.
        if next == Target::Control && !matches!(event, Event::PointerButton { pressed: true, .. }) {
            return index + 1;
        }
        if submit(event) && matches!(event, Event::Key { repeat: false, .. }) {
            return index + 1;
        }
    }
    events.len()
}

#[derive(Default)]
struct OrderedInput {
    remaining: VecDeque<Event>,
    composing: Option<Id>,
}

/// Called before egui reads the pass limit. Each extra pass consumes at
/// least one input event. Only mixed input actually requests extra passes.
pub fn prepare_input(ctx: &Context, events: &[Event]) {
    ctx.plugin_or_default::<OrderedInput>();
    let limit = events.len().max(2);
    ctx.options_mut(|o| o.max_passes = limit.try_into().expect("at least two passes"));
}

impl egui::Plugin for OrderedInput {
    fn debug_name(&self) -> &'static str {
        "xilink text input"
    }

    fn input_hook(&mut self, ctx: &Context, input: &mut RawInput) {
        if input.viewport_id != egui::ViewportId::ROOT {
            return;
        }
        let composing = self
            .composing
            .is_some_and(|id| ctx.memory(|m| m.has_focus(id)));
        if self.remaining.is_empty() {
            let end = batch_end(&input.events, composing);
            if end < input.events.len() {
                self.remaining = input.events.split_off(end).into();
            }
        } else {
            let end = batch_end(self.remaining.make_contiguous(), composing);
            input.events.extend(self.remaining.drain(..end));
        }
    }

    fn on_begin_pass(&mut self, ui: &mut Ui) {
        if ui.ctx().viewport_id() == egui::ViewportId::ROOT {
            self.composing = None;
            if !self.remaining.is_empty() {
                ui.ctx().request_discard("continue ordered text input");
            }
        }
    }
}

/// The IME edits a preview with its own cursor and undo history. Only a commit
/// or a direct replacement edits the original text and its original selection.
#[derive(Clone, Default)]
pub struct Composition {
    preview: Option<(String, TextEditState)>,
}

impl Composition {
    pub fn preview(&self) -> Option<&str> {
        self.preview.as_ref().map(|(text, _)| text.as_str())
    }

    fn restore(&mut self, ctx: &Context, id: Id) {
        if let Some((_, state)) = self.preview.take() {
            state.store(ctx, id);
        }
    }

    pub(super) fn edit<R>(
        &mut self,
        ui: &mut Ui,
        id: Id,
        text: &mut String,
        draw: impl FnOnce(&mut Ui, &mut String) -> R,
    ) -> R {
        let plugin = ui.ctx().plugin_or_default::<OrderedInput>();
        if !ui.is_enabled() || !ui.memory(|m| m.owns_ime_events(id)) {
            self.restore(ui.ctx(), id);
            return draw(ui, text);
        }
        match ui.input(|i| i.events.iter().find_map(target)) {
            Some(Target::Candidate) if self.preview.is_none() => {
                let state = TextEditState::load(ui.ctx(), id).unwrap_or_default();
                let mut preview = TextEditState::default();
                preview.cursor = state.cursor;
                preview.store(ui.ctx(), id);
                self.preview = Some((text.clone(), state));
            }
            Some(Target::Confirmed) => self.restore(ui.ctx(), id),
            _ => {}
        }
        let Some((preview, _)) = &mut self.preview else {
            return draw(ui, text);
        };
        let response = draw(ui, preview);
        if ui.memory(|m| m.has_focus(id)) {
            plugin.lock().composing = Some(id);
        } else {
            self.restore(ui.ctx(), id);
            ui.ctx().request_repaint();
        }
        response
    }

    pub(super) fn take_submit(ui: &Ui, id: Id) -> bool {
        if !ui.is_enabled() || !ui.memory(|m| m.has_focus(id)) {
            return false;
        }
        let mut pressed = false;
        ui.input_mut(|i| {
            i.events.retain(|event| {
                if submit(event) {
                    pressed |= matches!(event, Event::Key { repeat: false, .. });
                    false
                } else {
                    true
                }
            })
        });
        pressed
    }
}

pub(super) fn with_composition<R>(
    ui: &mut Ui,
    id: Id,
    draw: impl FnOnce(&mut Ui, &mut Composition) -> R,
) -> R {
    let mut composition = ui
        .data_mut(|d| d.remove_temp::<Composition>(id))
        .unwrap_or_default();
    let result = draw(ui, &mut composition);
    if composition.preview.is_some() {
        ui.data_mut(|d| d.insert_temp(id, composition));
    }
    result
}

#[test]
fn a_click_after_an_edit_runs_once_and_only_mixed_frames_need_a_second_pass() {
    let ctx = Context::default();
    let render = |events: Vec<Event>| {
        prepare_input(&ctx, &events);
        let mut passes = Vec::new();
        ctx.run_ui(
            RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                passes.push(ui.input(|i| i.events.clone()));
            },
        )
        .textures_delta
        .clear();
        passes
    };
    let text = Event::Text("A".into());
    let click = |pressed| Event::PointerButton {
        pos: egui::pos2(50., 50.),
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    assert_eq!(render(vec![text.clone()]), [vec![text.clone()]]);
    assert_eq!(
        render(vec![text.clone(), click(true), click(false)]),
        [vec![text], vec![click(true), click(false)]]
    );
    assert_eq!(render(vec![]), [Vec::<Event>::new()]);
    let typing = vec![Event::Text("1".into()); 128];
    assert_eq!(render(typing.clone()), [typing]);
    let alternating: Vec<_> = (0..8)
        .flat_map(|_| [Event::Text("2".into()), click(true), click(false)])
        .collect();
    let passes = render(alternating.clone());
    assert_eq!(passes.len(), 16);
    assert_eq!(
        passes.into_iter().flatten().collect::<Vec<_>>(),
        alternating
    );
    assert_eq!(render(vec![]), [Vec::<Event>::new()]);
}
