use egui::{Event, Key};

// Translate in place before ordered input splits the frame. Each paste owns
// the original text, including CR, LF and CRLF, even across later UI passes.
pub(super) fn translate(events: &mut Vec<Event>, mut read_text: impl FnMut() -> Option<String>) {
    events.retain_mut(|event| {
        let Event::Key {
            key,
            pressed: true,
            modifiers,
            ..
        } = event
        else {
            return true;
        };
        let key = *key;
        let command = modifiers.command_only();
        if key == Key::Cut || (key == Key::X && command) || (key == Key::Delete && modifiers.shift)
        {
            *event = Event::Cut;
        } else if key == Key::Copy
            || (key == Key::C && command)
            || (key == Key::Insert && modifiers.ctrl)
        {
            *event = Event::Copy;
        } else if key == Key::Paste
            || (key == Key::V && command)
            || (key == Key::Insert && modifiers.shift)
        {
            let Some(text) = read_text().filter(|text| !text.is_empty()) else {
                return false;
            };
            *event = Event::Paste(text);
        }
        true
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Modifiers;

    fn press(key: Key, modifiers: Modifiers) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    #[test]
    fn copy_cut_and_unrelated_keys_never_read_the_clipboard() {
        let ctrl = Modifiers::CTRL | Modifiers::COMMAND;
        let mut events = vec![
            press(Key::C, ctrl),
            press(Key::X, ctrl),
            press(Key::Insert, ctrl),
            press(Key::Delete, Modifiers::SHIFT),
            press(Key::Copy, Modifiers::NONE),
            press(Key::Cut, Modifiers::NONE),
            press(Key::V, Modifiers::NONE),
            press(Key::V, ctrl | Modifiers::ALT),
            Event::Paste("existing\n".into()),
        ];
        let mut expected = Vec::new();
        for _ in 0..3 {
            expected.extend([Event::Copy, Event::Cut]);
        }
        expected.extend_from_slice(&events[6..]);
        translate(&mut events, || panic!("unexpected clipboard read"));
        assert_eq!(events, expected);
    }

    #[test]
    fn each_paste_reads_once_and_missing_text_does_not_replace_selection() {
        let paste = press(Key::Paste, Modifiers::NONE);
        let mut release = paste.clone();
        if let Event::Key { pressed, .. } = &mut release {
            *pressed = false;
        }
        let mut events = vec![
            paste.clone(),
            release.clone(),
            paste.clone(),
            paste.clone(),
            paste,
        ];
        let mut texts = [Some("A\r\n"), None, Some(""), Some("B\n")].into_iter();
        translate(&mut events, || texts.next().unwrap().map(str::to_owned));
        assert_eq!(
            events,
            [
                Event::Paste("A\r\n".into()),
                release,
                Event::Paste("B\n".into())
            ]
        );
    }
}
