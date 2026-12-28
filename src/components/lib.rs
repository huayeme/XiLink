// The component library implements the widgets restricted by the workspace.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

pub mod controls;
mod icons;
mod theme;
mod three_panel;
mod toast;
mod window;

pub use icons::Icon;
pub use theme::{Appearance, ThemeConfig};
pub use three_panel::{PanelConfig, PanelLimit, PanelRects, RightPanelConfig, ThreePanelLayout};
pub use window::{TitleBar, TitleTool, Window, WindowContent};
