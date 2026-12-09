//! The terminal frontend: crossterm in, ANSI out.
//!
//! Everything that knows about crossterm's types lives here (plus the
//! raw-mode / alt-screen setup in `main` and `guard`). The core hands
//! this module a composed `ScreenBuffer`; this module turns it into escape
//! sequences, and turns crossterm events into [`InputEvent`]s.

pub mod guard;
mod present;

use crossterm::cursor::SetCursorStyle;
use crossterm::event as ct;
use crossterm::style::Color as CtColor;
use crossterm::terminal;
use std::io::{self, Write};

use super::event::{
	InputEvent, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent,
	MouseEventKind,
};
use super::style::{Color, CursorShape, CursorStyle};
use crate::editor::Editor;
use crate::render;
use crate::render::buffer::ScreenBuffer;

pub use present::write_diff;

/// Compose the next frame and write only what changed since the last one.
pub fn render<W: Write>(editor: &mut Editor, w: &mut W) -> io::Result<()> {
	// Ask the tty for its size every frame rather than trusting the last
	// Resize event: a resize that lands between polls must not leave a frame
	// laid out for the old size. Off a tty (tests, pipes) keep the cached size.
	if let Ok((cols, rows)) = terminal::size() {
		editor.terminal_width = cols;
		editor.terminal_height = rows;
	}
	let previous = render::compose_frame(editor);
	let empty;
	let old = match &previous {
		Some(prev) => prev,
		None => {
			// Nothing on screen yet: diff against an empty grid so every
			// cell is painted.
			empty = ScreenBuffer::new(0, 0);
			&empty
		}
	};
	let current = editor
		.last_screen
		.as_ref()
		.expect("compose_frame stores the new frame");
	// Copies the system clipboard didn't take go out through the terminal,
	// with the frame that says "Copied".
	for seq in editor.pending_osc52.drain(..) {
		w.write_all(seq.as_bytes())?;
	}
	write_diff(current, old, w)
}

/// Convert a crossterm event. `None` for events dan has no use for (focus
/// changes, keys it does not model such as media or lock keys).
pub fn convert_event(event: &ct::Event) -> Option<InputEvent> {
	match event {
		ct::Event::Key(key) => Some(InputEvent::Key(KeyEvent::new_with_kind(
			convert_key_code(key.code)?,
			convert_modifiers(key.modifiers),
			match key.kind {
				ct::KeyEventKind::Press => KeyEventKind::Press,
				ct::KeyEventKind::Repeat => KeyEventKind::Repeat,
				ct::KeyEventKind::Release => KeyEventKind::Release,
			},
		))),
		ct::Event::Mouse(me) => Some(InputEvent::Mouse(MouseEvent {
			kind: convert_mouse_kind(me.kind),
			column: me.column,
			row: me.row,
			modifiers: convert_modifiers(me.modifiers),
		})),
		ct::Event::Paste(text) => Some(InputEvent::Paste(text.clone())),
		ct::Event::Resize(w, h) => Some(InputEvent::Resize(*w, *h)),
		ct::Event::FocusGained | ct::Event::FocusLost => None,
	}
}

fn convert_key_code(code: ct::KeyCode) -> Option<KeyCode> {
	Some(match code {
		ct::KeyCode::Backspace => KeyCode::Backspace,
		ct::KeyCode::Enter => KeyCode::Enter,
		ct::KeyCode::Left => KeyCode::Left,
		ct::KeyCode::Right => KeyCode::Right,
		ct::KeyCode::Up => KeyCode::Up,
		ct::KeyCode::Down => KeyCode::Down,
		ct::KeyCode::Home => KeyCode::Home,
		ct::KeyCode::End => KeyCode::End,
		ct::KeyCode::PageUp => KeyCode::PageUp,
		ct::KeyCode::PageDown => KeyCode::PageDown,
		ct::KeyCode::Tab => KeyCode::Tab,
		ct::KeyCode::BackTab => KeyCode::BackTab,
		ct::KeyCode::Delete => KeyCode::Delete,
		ct::KeyCode::Insert => KeyCode::Insert,
		ct::KeyCode::F(n) => KeyCode::F(n),
		ct::KeyCode::Char(c) => KeyCode::Char(c),
		ct::KeyCode::Esc => KeyCode::Esc,
		_ => return None,
	})
}

fn convert_modifiers(m: ct::KeyModifiers) -> KeyModifiers {
	let mut out = KeyModifiers::NONE;
	if m.contains(ct::KeyModifiers::SHIFT) {
		out |= KeyModifiers::SHIFT;
	}
	if m.contains(ct::KeyModifiers::CONTROL) {
		out |= KeyModifiers::CONTROL;
	}
	if m.contains(ct::KeyModifiers::ALT) {
		out |= KeyModifiers::ALT;
	}
	if m.contains(ct::KeyModifiers::SUPER) {
		out |= KeyModifiers::SUPER;
	}
	out
}

fn convert_mouse_button(b: ct::MouseButton) -> MouseButton {
	match b {
		ct::MouseButton::Left => MouseButton::Left,
		ct::MouseButton::Right => MouseButton::Right,
		ct::MouseButton::Middle => MouseButton::Middle,
	}
}

fn convert_mouse_kind(k: ct::MouseEventKind) -> MouseEventKind {
	match k {
		ct::MouseEventKind::Down(b) => MouseEventKind::Down(convert_mouse_button(b)),
		ct::MouseEventKind::Up(b) => MouseEventKind::Up(convert_mouse_button(b)),
		ct::MouseEventKind::Drag(b) => MouseEventKind::Drag(convert_mouse_button(b)),
		ct::MouseEventKind::Moved => MouseEventKind::Moved,
		ct::MouseEventKind::ScrollDown => MouseEventKind::ScrollDown,
		ct::MouseEventKind::ScrollUp => MouseEventKind::ScrollUp,
		ct::MouseEventKind::ScrollLeft => MouseEventKind::ScrollLeft,
		ct::MouseEventKind::ScrollRight => MouseEventKind::ScrollRight,
	}
}

pub(crate) fn to_crossterm_color(c: Color) -> CtColor {
	match c {
		Color::Reset => CtColor::Reset,
		Color::Black => CtColor::Black,
		Color::DarkGrey => CtColor::DarkGrey,
		Color::Red => CtColor::Red,
		Color::DarkRed => CtColor::DarkRed,
		Color::Green => CtColor::Green,
		Color::DarkGreen => CtColor::DarkGreen,
		Color::Yellow => CtColor::Yellow,
		Color::DarkYellow => CtColor::DarkYellow,
		Color::Blue => CtColor::Blue,
		Color::DarkBlue => CtColor::DarkBlue,
		Color::Magenta => CtColor::Magenta,
		Color::DarkMagenta => CtColor::DarkMagenta,
		Color::Cyan => CtColor::Cyan,
		Color::DarkCyan => CtColor::DarkCyan,
		Color::White => CtColor::White,
		Color::Grey => CtColor::Grey,
		Color::Rgb { r, g, b } => CtColor::Rgb { r, g, b },
		Color::AnsiValue(v) => CtColor::AnsiValue(v),
	}
}

pub(crate) fn to_crossterm_cursor(style: CursorStyle) -> SetCursorStyle {
	match (style.shape, style.blink) {
		(CursorShape::Block, false) => SetCursorStyle::SteadyBlock,
		(CursorShape::Block, true) => SetCursorStyle::BlinkingBlock,
		(CursorShape::Bar, false) => SetCursorStyle::SteadyBar,
		(CursorShape::Bar, true) => SetCursorStyle::BlinkingBar,
		(CursorShape::Underscore, false) => SetCursorStyle::SteadyUnderScore,
		(CursorShape::Underscore, true) => SetCursorStyle::BlinkingUnderScore,
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn render_sends_and_drains_osc52() {
		let mut e = Editor::new();
		e.pending_osc52 = vec!["\x1b]52;c;aGk=\x07".into()];
		let mut out: Vec<u8> = Vec::new();
		render(&mut e, &mut out).unwrap();
		let text = String::from_utf8_lossy(&out);
		assert!(text.contains("\x1b]52;c;aGk=\x07"));
		assert!(e.pending_osc52.is_empty());
		let mut again: Vec<u8> = Vec::new();
		render(&mut e, &mut again).unwrap();
		assert!(!String::from_utf8_lossy(&again).contains("\x1b]52"));
	}

	#[test]
	fn key_event_converts_code_mods_and_kind() {
		let ev = ct::Event::Key(ct::KeyEvent::new_with_kind(
			ct::KeyCode::Char('s'),
			ct::KeyModifiers::CONTROL | ct::KeyModifiers::SHIFT,
			ct::KeyEventKind::Release,
		));
		assert_eq!(
			convert_event(&ev),
			Some(InputEvent::Key(KeyEvent::new_with_kind(
				KeyCode::Char('s'),
				KeyModifiers::CONTROL | KeyModifiers::SHIFT,
				KeyEventKind::Release,
			)))
		);
	}

	#[test]
	fn unmodelled_keys_and_focus_are_dropped() {
		let caps = ct::Event::Key(ct::KeyEvent::new(ct::KeyCode::CapsLock, ct::KeyModifiers::NONE));
		assert_eq!(convert_event(&caps), None);
		assert_eq!(convert_event(&ct::Event::FocusGained), None);
	}

	#[test]
	fn mouse_paste_and_resize_convert() {
		let ev = ct::Event::Mouse(ct::MouseEvent {
			kind: ct::MouseEventKind::Drag(ct::MouseButton::Left),
			column: 7,
			row: 3,
			modifiers: ct::KeyModifiers::ALT,
		});
		assert_eq!(
			convert_event(&ev),
			Some(InputEvent::Mouse(MouseEvent {
				kind: MouseEventKind::Drag(MouseButton::Left),
				column: 7,
				row: 3,
				modifiers: KeyModifiers::ALT,
			}))
		);
		assert_eq!(
			convert_event(&ct::Event::Paste("hi".into())),
			Some(InputEvent::Paste("hi".into()))
		);
		assert_eq!(
			convert_event(&ct::Event::Resize(80, 24)),
			Some(InputEvent::Resize(80, 24))
		);
	}

	#[test]
	fn cursor_style_maps_to_crossterm() {
		let bar_blink = CursorStyle {
			shape: CursorShape::Bar,
			blink: true,
		};
		assert_eq!(to_crossterm_cursor(bar_blink), SetCursorStyle::BlinkingBar);
		assert_eq!(
			to_crossterm_cursor(CursorStyle::default()),
			SetCursorStyle::SteadyBlock
		);
	}
}
