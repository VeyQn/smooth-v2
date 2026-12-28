//! Everything the shell decides without asking Windows. All of it is unit-tested.
pub mod agents;
pub mod arrange;
pub mod bubble;
pub mod calc;
pub mod codes;
pub mod config;
pub mod date;
pub mod dock;
pub mod edit;
pub mod feeds;
pub mod i18n;
pub mod ics;
pub mod layout;
pub mod looks;
pub mod preset;
pub mod quickadd;
pub mod removal;
pub mod search;
pub mod stash;
pub mod store;
pub mod tasks;
pub mod toast;
pub mod tray_menu;
pub mod usage;

pub use desktop_bar_shapes::{color, geom, rect, Rect};

/// Display name and stable identifier for this installation.
pub const APP: &str = "Desktop Bar";
pub const APP_ID: &str = "DesktopBar";
