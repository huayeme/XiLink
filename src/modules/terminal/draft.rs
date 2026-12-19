use super::{
    format_choice,
    serial::{Connection, SendProgress},
    HEADER_TOOLS,
};
use crate::core::config::{DisplayMode, SerialPreferences};
use crate::core::events::Notices;
use crate::modules::terminal_log::{parse_hex, validate_hex, HexError};
use eframe::egui;
use std::collections::VecDeque;
use xilink_i18n::tr;
use xilink_ui::{controls, Icon, ThemeConfig};

pub(super) const MAX_PAYLOAD_BYTES: usize = 256 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PayloadError {
    Utf8Limit,
    HexLimit,
    HexTextLimit,
    EmptyText,
    EmptyHex,
    Hex(HexError),
}

impl PayloadError {
    fn message(self) -> &'static str {
        match self {
            Self::Utf8Limit => tr!(draft.utf8_limit),
            Self::HexLimit => tr!(draft.hex_limit),
            Self::HexTextLimit => tr!(draft.hex_text_limit),
            Self::EmptyText => tr!(draft.enter_text),
            Self::EmptyHex => tr!(draft.enter_hex),
            Self::Hex(HexError::InvalidDigit) => tr!(draft.invalid_hex),
            Self::Hex(HexError::OddLength) => tr!(draft.odd_hex),
        }
    }

    fn is_limit(self) -> bool {
        matches!(self, Self::Utf8Limit | Self::HexLimit | Self::HexTextLimit)
    }
}

struct SendDraft {
    text: String,
    format: DisplayMode,
    append_crlf: bool,
    progress: SendProgress,
    total: usize,
}

impl SendDraft {
    fn unconfirmed(&self) -> String {
        tr!(
            draft.interrupted,
            accepted = self.progress.accepted(),
            total = self.total
        )
    }

    fn matches(&self, text: &str, format: DisplayMode, append_crlf: bool) -> bool {
        self.text == text && self.format == format && self.append_crlf == append_crlf
    }
}

#[derive(Default)]
pub(super) struct Draft {
    tx_text: String,
    tx_validation: Option<(DisplayMode, Result<(), PayloadError>)>,
    composition: controls::Composition,
    pending_draft: Option<SendDraft>,
    recoverable_drafts: VecDeque<SendDraft>,
}

impl Draft {
    pub(super) fn composing(&self) -> bool {
        self.composition.preview().is_some()
    }

    pub(super) fn drained(&mut self) {
        self.pending_draft = None;
    }

    pub(super) fn interrupted(&mut self, prefs: SerialPreferences) -> Option<String> {
        let draft = self.pending_draft.take()?;
        let warning = draft.unconfirmed();
        if !draft.matches(&self.tx_text, prefs.send_format, prefs.append_crlf) {
            self.recoverable_drafts.push_back(draft);
        }
        Some(warning)
    }

    pub(super) fn send_data(
        &mut self,
        connection: &Connection,
        app_tx: &Notices,
        prefs: SerialPreferences,
    ) {
        if self.send_pending() {
            return;
        }
        if self.composing() {
            return app_tx.error(tr!(draft.confirm_ime));
        }
        if let Some(reason) = connection.send_unavailable() {
            return app_tx.error(reason);
        }
        let bytes = match Self::decode_payload(&self.tx_text, prefs.send_format, prefs.append_crlf)
        {
            Ok(bytes) => bytes,
            Err(error) => return app_tx.error(error.message()),
        };
        let total = bytes.len();
        match connection.send(bytes) {
            Ok(progress) => {
                self.pending_draft = Some(SendDraft {
                    text: self.tx_text.clone(),
                    format: prefs.send_format,
                    append_crlf: prefs.append_crlf,
                    progress,
                    total,
                })
            }
            Err(reason) => app_tx.error(reason),
        }
    }

    pub(super) fn draft_validation(&mut self, format: DisplayMode) -> Result<(), PayloadError> {
        if let Some((mode, result)) = self.tx_validation {
            if mode == format {
                return result;
            }
        }
        let result = Self::validate_payload(&self.tx_text, format);
        self.tx_validation = Some((format, result));
        result
    }

    pub(super) fn replace_draft(&mut self, text: String) {
        self.tx_text = text;
        self.tx_validation = None;
    }

    pub(super) fn validate_payload(content: &str, format: DisplayMode) -> Result<(), PayloadError> {
        match format {
            DisplayMode::Ascii if content.len() > MAX_PAYLOAD_BYTES => Err(PayloadError::Utf8Limit),
            DisplayMode::Hex if content.len() > MAX_PAYLOAD_BYTES * 4 => {
                Err(PayloadError::HexTextLimit)
            }
            DisplayMode::Hex
                if content.len() > MAX_PAYLOAD_BYTES * 2
                    && content.bytes().filter(u8::is_ascii_hexdigit).count()
                        > MAX_PAYLOAD_BYTES * 2 =>
            {
                Err(PayloadError::HexLimit)
            }
            DisplayMode::Ascii if content.is_empty() => Err(PayloadError::EmptyText),
            DisplayMode::Hex if content.trim().is_empty() => Err(PayloadError::EmptyHex),
            DisplayMode::Hex => validate_hex(content).map_err(PayloadError::Hex),
            DisplayMode::Ascii => Ok(()),
        }
    }

    pub(super) fn decode_payload(
        content: &str,
        format: DisplayMode,
        append_crlf: bool,
    ) -> Result<Vec<u8>, PayloadError> {
        Self::validate_payload(content, format)?;
        let mut bytes = match format {
            DisplayMode::Ascii => content.as_bytes().to_vec(),
            DisplayMode::Hex => parse_hex(content).map_err(PayloadError::Hex)?,
        };
        if append_crlf {
            bytes.extend_from_slice(b"\r\n");
        }
        Ok(bytes)
    }

    pub(super) fn send_pending(&self) -> bool {
        self.pending_draft.is_some()
    }

    pub(super) fn has_recoverable_draft(&self) -> bool {
        !self.recoverable_drafts.is_empty()
    }

    pub(super) fn restore_draft(&mut self, prefs: &mut SerialPreferences) {
        if self.tx_text.is_empty() && !self.composing() {
            if let Some(draft) = self.recoverable_drafts.pop_front() {
                self.replace_draft(draft.text);
                prefs.send_format = draft.format;
                prefs.append_crlf = draft.append_crlf;
            }
        }
    }

    pub(super) fn show(
        &mut self,
        connection: &Connection,
        ui: &mut egui::Ui,
        t: &ThemeConfig,
        tx: &Notices,
        prefs: &mut SerialPreferences,
    ) {
        let restore = self
            .has_recoverable_draft()
            .then(|| controls::Button::new(t, tr!(draft.restore)).id("restore-draft"));
        let header = controls::data_header(
            ui,
            t,
            Icon::Send,
            (tr!(draft.title), tr!(draft.send)),
            HEADER_TOOLS,
            restore.as_ref(),
            |ui| {
                format_choice(ui, t, "tx", &mut prefs.send_format);
            },
        );
        let input = ui.available_rect_before_wrap();
        if !input.is_positive() {
            return;
        }

        let hex = prefs.send_format == DisplayMode::Hex;
        let hint = if input.width() < 300. {
            if hex {
                tr!(draft.short_hex)
            } else {
                tr!(draft.short_text)
            }
        } else if hex {
            tr!(draft.hint_hex)
        } else {
            tr!(draft.hint_text)
        };
        let previous_error = self.tx_validation.and_then(|(_, result)| result.err());
        let (response, shortcut) = controls::DataEditor {
            id: ui.make_persistent_id("tx_text"),
            hint,
            submit_on_ctrl_enter: true,
        }
        .show(ui, t, input, &mut self.tx_text, &mut self.composition);
        if response.changed() {
            self.tx_validation = None;
        }
        let validation = self.draft_validation(prefs.send_format).err();
        let invalid = !self.tx_text.is_empty() && validation.is_some();
        if let Some(error) = validation.filter(|_| invalid) {
            header.show_error(ui, t, error.message());
            if error.is_limit() && previous_error != Some(error) && !shortcut {
                tx.error(error.message());
                ui.ctx().request_repaint();
            }
        }
        let pending = self.send_pending();
        let disabled_reason = if pending {
            Some(tr!(draft.draining))
        } else if self.composing() {
            Some(tr!(draft.confirm_ime))
        } else if invalid {
            validation.map(PayloadError::message)
        } else {
            connection
                .send_unavailable()
                .or(validation.map(PayloadError::message))
        };
        let can_send = disabled_reason.is_none();
        let button_text = if pending {
            tr!(draft.sending)
        } else {
            tr!(draft.send)
        };
        let mut button = controls::Button::new(t, button_text)
            .id("send")
            .variant(controls::ButtonVariant::Primary)
            .enabled(can_send)
            .loading(pending);
        if let Some(reason) = disabled_reason {
            button = button.tooltip(reason);
        }
        let response = button.at(ui, header.actions);
        if let Some(reason) = disabled_reason {
            if shortcut {
                tx.error(reason);
            }
        } else if shortcut || response.clicked() {
            self.send_data(connection, tx, *prefs);
        }
        if let Some(restore) = restore.filter(|_| !invalid) {
            let can_restore = self.tx_text.is_empty() && !self.composing();
            let hint = if can_restore {
                self.recoverable_drafts
                    .front()
                    .map_or_else(String::new, SendDraft::unconfirmed)
            } else {
                tr!(draft.clear_first).to_owned()
            };
            header.accessory(ui, |ui| {
                if restore
                    .enabled(can_restore)
                    .tooltip(&hint)
                    .show(ui)
                    .clicked()
                {
                    self.restore_draft(prefs);
                }
            });
        }
    }
}

#[cfg(test)]
impl Draft {
    pub(super) fn with_text(text: String) -> Self {
        Self {
            tx_text: text,
            ..Self::default()
        }
    }
    pub(super) fn text(&self) -> &str {
        self.composition.preview().unwrap_or(&self.tx_text)
    }
    pub(super) fn baseline(&self) -> Option<&str> {
        self.composing().then_some(&self.tx_text)
    }
    pub(super) fn progress(&self) -> SendProgress {
        self.pending_draft.as_ref().unwrap().progress.clone()
    }
}

#[test]
fn draft_validation_tracks_edits_format_restore_and_send_limits() {
    let mut terminal = Draft::default();
    let mut prefs = SerialPreferences::default();
    terminal.replace_draft("AB Z0".into());
    assert!(terminal.draft_validation(prefs.send_format).is_ok());
    prefs.send_format = DisplayMode::Hex;
    assert_eq!(
        terminal.draft_validation(prefs.send_format),
        Err(PayloadError::Hex(HexError::InvalidDigit))
    );
    terminal.replace_draft("AB 0".into());
    assert_eq!(
        terminal.draft_validation(prefs.send_format),
        Err(PayloadError::Hex(HexError::OddLength))
    );
    terminal.replace_draft(String::new());
    assert!(terminal.draft_validation(prefs.send_format).is_err());
    terminal.recoverable_drafts.push_back(SendDraft {
        text: "ab\u{3000}12".into(),
        format: DisplayMode::Hex,
        append_crlf: true,
        progress: SendProgress::default(),
        total: 4,
    });
    terminal.restore_draft(&mut prefs);
    assert!(terminal.draft_validation(prefs.send_format).is_ok());
    assert_eq!(
        Draft::decode_payload(&terminal.tx_text, prefs.send_format, prefs.append_crlf).unwrap(),
        [0xab, 0x12, 13, 10]
    );
    terminal.replace_draft("ab ".repeat(MAX_PAYLOAD_BYTES));
    assert!(terminal.draft_validation(prefs.send_format).is_ok());
    terminal.replace_draft("ab ".repeat(MAX_PAYLOAD_BYTES + 1));
    assert!(terminal.draft_validation(prefs.send_format).is_err());
    assert!(Draft::decode_payload(&terminal.tx_text, DisplayMode::Hex, false).is_err());
}
