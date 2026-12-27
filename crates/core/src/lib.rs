//! Everything the shell decides without asking Windows. All of it is unit-tested.
pub mod bubble;
pub mod calc;
pub mod config;
pub mod date;
pub mod edit;
pub mod i18n;
pub mod layout;
pub mod quickadd;
pub mod removal;
pub mod search;
pub mod store;
pub mod tasks;
pub mod tray_menu;

pub use desktop_bar_shapes::{color, geom, rect, Rect};

/// Display name and stable identifier for this installation.
pub const APP: &str = "Desktop Bar";
pub const APP_ID: &str = "DesktopBar";
