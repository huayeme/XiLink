include!(concat!(env!("OUT_DIR"), "/defaults.rs"));
pub(crate) use setting;

mod about;
mod appearance;
pub use about::{action_row, bullet, product_identity, settings_card, version_row};
mod buttons;
mod data;
mod fields;
mod filter;
mod forms;
mod input;
mod labels;
mod navigation;
mod panels;
mod schedule;
mod selectors;
mod status;

pub use crate::theme::{
    field_height, COMPACT_GAP, COMPACT_ROW_HEIGHT, COMPACT_SELECT_WIDTH, CONTROL_WIDTH, INLINE_GAP,
    ROW_GAP, SECTION_GAP,
};
pub use appearance::appearance_picker;
pub use buttons::{switch, Button, ButtonResponse, ButtonVariant, IconButton, TOOL_SIZE};
pub use data::{data_editor, data_header, DataEditor, DataHeader, DataView};
pub use fields::{
    barless_scroll_area, path_field, scroll_area, validation_message, vertical_scroll_area,
    TextField,
};
pub use filter::{filter_choice_row, filter_rule_row, FilterRuleOutcome, FilterRuleProps};
pub use forms::{
    divider, form_divider, form_group, form_heading, form_row, positive_number_row, switch_row,
    CompactForm, NumberEdit,
};
pub use input::{prepare_input, Composition};
pub use labels::{compact_heading, field_label, heading, label, notice, secondary, title};
pub use navigation::{navigation_dialog, NavigationPage};
pub use panels::{empty_state, panel, split_status_bar};
pub use schedule::{schedule_item_card, ScheduleItemOutcome, ScheduleItemProps};
pub use selectors::{choice, combo_box, dropdown_value, editable_combo};
pub use status::{status, transfer_stats, TransferRow};

pub(crate) use crate::theme::{body_font, muted};
use buttons::switch_in_rect;
pub(crate) use buttons::{button_activated, tool_background, TOOL_ICON_SIZE};
use fields::{field_outline, invalid_outline, reveal_on_focus, validation_hint};
pub(crate) use labels::{centered_label, icon_label, paint_centered_text};
use panels::modal;

fn allocate_control(ui: &mut egui::Ui, size: egui::Vec2) -> (egui::Id, egui::Rect) {
    let (id, space) = ui.allocate_space(size);
    (id, ui.layout().align_size_within_rect(size, space))
}
