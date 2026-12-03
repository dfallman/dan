//! The boundary between the editor core and whatever puts it on screen.
//!
//! The core (`editor`, `buffer`, `render::compose`, `input::map_event`) speaks
//! only the types in this module. A frontend translates them to and from its
//! own world: `term` drives a terminal through crossterm, and `gui` (behind the
//! `gui` feature) draws the same `ScreenBuffer` grid into a window with a
//! font and feeds window events in as [`InputEvent`]s.

pub mod event;
pub mod style;
pub mod term;
#[cfg(feature = "gui")]
pub mod gui;

pub use event::{
	InputEvent, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent,
	MouseEventKind,
};
pub use style::{Color, CursorShape, CursorStyle};
