//! Input events, independent of any frontend.
//!
//! Names follow crossterm's so the key-mapping code reads the same, but these
//! are dan's own types: a frontend converts its native events into them and
//! hands them to `input::handle_event`.

use std::ops::{BitOr, BitOrAssign};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InputEvent {
	Key(KeyEvent),
	Mouse(MouseEvent),
	/// A paste delivered as one block of text (one undo step).
	Paste(String),
	/// The drawable area changed to this many columns and rows.
	Resize(u16, u16),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KeyCode {
	Backspace,
	Enter,
	Left,
	Right,
	Up,
	Down,
	Home,
	End,
	PageUp,
	PageDown,
	Tab,
	/// Shift+Tab.
	BackTab,
	Delete,
	Insert,
	/// Function key `F(n)`.
	F(u8),
	Char(char),
	Esc,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct KeyModifiers(u8);

impl KeyModifiers {
	pub const NONE: Self = Self(0);
	pub const SHIFT: Self = Self(1);
	pub const CONTROL: Self = Self(1 << 1);
	pub const ALT: Self = Self(1 << 2);
	/// ⌘ on macOS, the Windows key elsewhere.
	pub const SUPER: Self = Self(1 << 3);

	/// True if every modifier in `other` is held.
	pub const fn contains(self, other: Self) -> bool {
		self.0 & other.0 == other.0
	}
}

impl BitOr for KeyModifiers {
	type Output = Self;
	fn bitor(self, rhs: Self) -> Self {
		Self(self.0 | rhs.0)
	}
}

impl BitOrAssign for KeyModifiers {
	fn bitor_assign(&mut self, rhs: Self) {
		self.0 |= rhs.0;
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KeyEventKind {
	Press,
	Repeat,
	Release,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct KeyEvent {
	pub code: KeyCode,
	pub modifiers: KeyModifiers,
	pub kind: KeyEventKind,
}

impl KeyEvent {
	#[cfg(test)]
	pub const fn new(code: KeyCode, modifiers: KeyModifiers) -> Self {
		Self::new_with_kind(code, modifiers, KeyEventKind::Press)
	}

	pub const fn new_with_kind(code: KeyCode, modifiers: KeyModifiers, kind: KeyEventKind) -> Self {
		Self {
			code,
			modifiers,
			kind,
		}
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MouseButton {
	Left,
	Right,
	Middle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MouseEventKind {
	Down(MouseButton),
	Up(MouseButton),
	Drag(MouseButton),
	Moved,
	ScrollDown,
	ScrollUp,
	ScrollLeft,
	ScrollRight,
}

/// A mouse event at a cell position (`column`, `row`), not pixels: a windowed
/// frontend converts pixel coordinates using its cell size first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MouseEvent {
	pub kind: MouseEventKind,
	pub column: u16,
	pub row: u16,
	pub modifiers: KeyModifiers,
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn modifiers_contains_and_combine() {
		let cs = KeyModifiers::CONTROL | KeyModifiers::SHIFT;
		assert!(cs.contains(KeyModifiers::CONTROL));
		assert!(cs.contains(KeyModifiers::SHIFT));
		assert!(cs.contains(KeyModifiers::CONTROL | KeyModifiers::SHIFT));
		assert!(!cs.contains(KeyModifiers::ALT));
		assert!(cs.contains(KeyModifiers::NONE));
		let mut m = KeyModifiers::NONE;
		m |= KeyModifiers::ALT;
		assert_eq!(m, KeyModifiers::ALT);
	}
}
