//! The one window.
//!
//! A terminal is not a canvas. It has a fixed number of cells, no wrapping that can be trusted, and a size that can
//! change under a running program. So everything here is decided in cells, in one pure function per frame, and the
//! driver's only job is to write the result and read the keyboard.
//!
//! The shape of a frame:
//!
//! ```text
//! proxtrace  <workspace>                    <address>            <state>
//! ------------------------------------------------ hairline
//! Session  Journal  Policy  Settings
//! ------------------------------------------------ hairline
//! ... body for the current tab ...
//! ------------------------------------------------ hairline
//! tab switch   up down move   u take back the last write   q quit
//! ```
//!
//! Four breakpoints, one accent, and one rule that is enforced by construction rather than by care: no line is ever
//! longer than the window, because every line is built from pieces whose widths add up to the window and every
//! piece is padded or cut to its width before it is written.

pub mod cells;
pub mod drive;
pub mod frame;
pub mod hint;
pub mod layout;
pub mod marquee;
pub mod render;
pub mod view;

pub use drive::{run, run_panel, Key, Panel, Screen};
pub use frame::Frame;
pub use layout::{can_draw, Size, MIN_COLUMNS, MIN_ROWS};
pub use view::{
    AskRow, FeedLine, GrantRow, JournalRow, ModeRow, PolicyRow, RowState, SettingRow, Tab, ToolRow, ToolState, View,
};
