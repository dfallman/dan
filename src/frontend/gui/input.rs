//! Turn winit keyboard and mouse input into dan's [`InputEvent`]s.
//!
//! Kept free of window state so the rules can be tested directly.

use winit::event::{ElementState, MouseScrollDelta};
use winit::keyboard::{Key, ModifiersState, NamedKey};

use crate::frontend::{InputEvent, KeyCode, KeyEvent, KeyModifiers, MouseEventKind};

/// Convert one key press. Releases produce nothing (the core ignores them).
///
/// `macos` applies Mac conventions: ⌘ acts as Ctrl (⌘S saves the way Ctrl+S
/// does in the terminal), and Option+key types the character it composes.
/// Elsewhere Alt+key is a shortcut, as in a terminal. A key can yield
/// several events when the platform delivers composed text (a dead key
/// followed by a letter).
pub fn convert_key(
	key: &Key,
	text: Option<&str>,
	state: ElementState,
	mods: ModifiersState,
	macos: bool,
) -> Vec<InputEvent> {
	if state != ElementState::Pressed {
		return Vec::new();
	}
	let mut m = convert_modifiers(mods);
	if macos && m.contains(KeyModifiers::SUPER) {
		m = without(m, KeyModifiers::SUPER) | KeyModifiers::CONTROL;
	}
	let ctrl = m.contains(KeyModifiers::CONTROL);
	let alt = m.contains(KeyModifiers::ALT);

	let key_event = |code| vec![InputEvent::Key(KeyEvent::new_with_kind(code, m, crate::frontend::KeyEventKind::Press))];

	match key {
		Key::Named(named) => match named_key_code(*named, m.contains(KeyModifiers::SHIFT)) {
			Some(code) => key_event(code),
			None => Vec::new(),
		},
		Key::Character(s) => {
			// AltGr on Windows and Linux reports Ctrl+Alt but types a
			// character (`@`, `{` on many layouts): treat that as text.
			let altgr_text = ctrl && alt && text.is_some_and(is_printable);
			let option_text = macos && alt && text.is_some_and(is_printable);
			if (ctrl || alt) && !altgr_text && !option_text {
				// A shortcut. Use the key's own character, lowercased, so
				// Ctrl+Shift+G arrives as 'g' + Shift as a terminal sends it.
				let Some(c) = single_char(s) else {
					return Vec::new();
				};
				key_event(KeyCode::Char(c.to_ascii_lowercase()))
			} else {
				// Typing. The platform's text already reflects Shift, Option
				// and AltGr (Option+2 types `@` on a Swedish Mac layout), so
				// those modifiers must not turn it into a shortcut.
				let typed = text.filter(|t| is_printable(t)).unwrap_or(s.as_str());
				let mods = without(without(m, KeyModifiers::ALT), KeyModifiers::CONTROL);
				typed
					.chars()
					.filter(|c| !c.is_control())
					.map(|c| {
						InputEvent::Key(KeyEvent::new_with_kind(
							KeyCode::Char(c),
							mods,
							crate::frontend::KeyEventKind::Press,
						))
					})
					.collect()
			}
		}
		_ => Vec::new(),
	}
}

fn named_key_code(named: NamedKey, shift: bool) -> Option<KeyCode> {
	Some(match named {
		NamedKey::Enter => KeyCode::Enter,
		NamedKey::Tab if shift => KeyCode::BackTab,
		NamedKey::Tab => KeyCode::Tab,
		NamedKey::Space => KeyCode::Char(' '),
		NamedKey::Backspace => KeyCode::Backspace,
		NamedKey::Delete => KeyCode::Delete,
		NamedKey::Insert => KeyCode::Insert,
		NamedKey::Escape => KeyCode::Esc,
		NamedKey::ArrowLeft => KeyCode::Left,
		NamedKey::ArrowRight => KeyCode::Right,
		NamedKey::ArrowUp => KeyCode::Up,
		NamedKey::ArrowDown => KeyCode::Down,
		NamedKey::Home => KeyCode::Home,
		NamedKey::End => KeyCode::End,
		NamedKey::PageUp => KeyCode::PageUp,
		NamedKey::PageDown => KeyCode::PageDown,
		NamedKey::F1 => KeyCode::F(1),
		NamedKey::F2 => KeyCode::F(2),
		NamedKey::F3 => KeyCode::F(3),
		NamedKey::F4 => KeyCode::F(4),
		NamedKey::F5 => KeyCode::F(5),
		NamedKey::F6 => KeyCode::F(6),
		NamedKey::F7 => KeyCode::F(7),
		NamedKey::F8 => KeyCode::F(8),
		NamedKey::F9 => KeyCode::F(9),
		NamedKey::F10 => KeyCode::F(10),
		NamedKey::F11 => KeyCode::F(11),
		NamedKey::F12 => KeyCode::F(12),
		_ => return None,
	})
}

pub fn convert_modifiers(m: ModifiersState) -> KeyModifiers {
	let mut out = KeyModifiers::NONE;
	if m.shift_key() {
		out |= KeyModifiers::SHIFT;
	}
	if m.control_key() {
		out |= KeyModifiers::CONTROL;
	}
	if m.alt_key() {
		out |= KeyModifiers::ALT;
	}
	if m.super_key() {
		out |= KeyModifiers::SUPER;
	}
	out
}

fn without(m: KeyModifiers, remove: KeyModifiers) -> KeyModifiers {
	let mut out = KeyModifiers::NONE;
	for flag in [
		KeyModifiers::SHIFT,
		KeyModifiers::CONTROL,
		KeyModifiers::ALT,
		KeyModifiers::SUPER,
	] {
		if m.contains(flag) && !remove.contains(flag) {
			out |= flag;
		}
	}
	out
}

fn single_char(s: &str) -> Option<char> {
	let mut chars = s.chars();
	let c = chars.next()?;
	chars.next().is_none().then_some(c)
}

fn is_printable(s: &str) -> bool {
	!s.is_empty() && s.chars().all(|c| !c.is_control())
}

/// The cell under a pixel position, clamped to the grid. `pad` is the blank
/// margin around the grid, in pixels.
pub fn pixel_to_cell(x: f64, y: f64, pad: u32, cell_w: u32, cell_h: u32, cols: u16, rows: u16) -> (u16, u16) {
	let to_index = |p: f64, cell: u32, count: u16| -> u16 {
		let rel = (p - pad as f64).max(0.0) / cell.max(1) as f64;
		(rel as u64).min(count.saturating_sub(1) as u64) as u16
	};
	(to_index(x, cell_w, cols), to_index(y, cell_h, rows))
}

/// Turns wheel and trackpad deltas into whole scroll steps. Trackpads report
/// pixels in small increments; those add up until they make a step.
#[derive(Default)]
pub struct WheelAccumulator {
	pending: f64,
}

impl WheelAccumulator {
	/// Each step scrolls the viewport by the core's scroll amount (a few
	/// lines), so a trackpad step needs `pixels_per_step` of travel.
	pub fn steps(&mut self, delta: MouseScrollDelta, pixels_per_step: f64) -> Vec<MouseEventKind> {
		let amount = match delta {
			MouseScrollDelta::LineDelta(_, y) => y as f64,
			MouseScrollDelta::PixelDelta(p) => p.y / pixels_per_step.max(1.0),
		};
		self.pending += amount;
		let whole = self.pending.trunc();
		self.pending -= whole;
		let kind = if whole > 0.0 {
			MouseEventKind::ScrollUp
		} else {
			MouseEventKind::ScrollDown
		};
		vec![kind; whole.abs() as usize]
	}
}

/// What a mouse button change means for dan. Only the left button is used.
pub fn is_left(button: winit::event::MouseButton) -> bool {
	button == winit::event::MouseButton::Left
}

#[cfg(test)]
mod tests {
	use super::*;
	use winit::dpi::PhysicalPosition;
	use winit::keyboard::SmolStr;

	fn ch(c: &str) -> Key {
		Key::Character(SmolStr::new(c))
	}

	fn keys(events: Vec<InputEvent>) -> Vec<(KeyCode, KeyModifiers)> {
		events
			.into_iter()
			.map(|e| match e {
				InputEvent::Key(k) => (k.code, k.modifiers),
				other => panic!("expected a key, got {other:?}"),
			})
			.collect()
	}

	const P: ElementState = ElementState::Pressed;

	#[test]
	fn plain_and_shifted_typing() {
		assert_eq!(
			keys(convert_key(&ch("a"), Some("a"), P, ModifiersState::empty(), false)),
			vec![(KeyCode::Char('a'), KeyModifiers::NONE)]
		);
		assert_eq!(
			keys(convert_key(&ch("A"), Some("A"), P, ModifiersState::SHIFT, false)),
			vec![(KeyCode::Char('A'), KeyModifiers::SHIFT)]
		);
	}

	#[test]
	fn releases_produce_nothing() {
		assert!(convert_key(&ch("a"), Some("a"), ElementState::Released, ModifiersState::empty(), false).is_empty());
	}

	#[test]
	fn ctrl_shortcuts_lowercase_the_key() {
		let mods = ModifiersState::CONTROL | ModifiersState::SHIFT;
		assert_eq!(
			keys(convert_key(&ch("G"), None, P, mods, false)),
			vec![(KeyCode::Char('g'), KeyModifiers::CONTROL | KeyModifiers::SHIFT)]
		);
	}

	#[test]
	fn command_maps_to_ctrl_when_asked() {
		assert_eq!(
			keys(convert_key(&ch("s"), Some("s"), P, ModifiersState::SUPER, true)),
			vec![(KeyCode::Char('s'), KeyModifiers::CONTROL)]
		);
		// Not on other platforms: Super+S types nothing special.
		assert_eq!(
			keys(convert_key(&ch("s"), Some("s"), P, ModifiersState::SUPER, false)),
			vec![(KeyCode::Char('s'), KeyModifiers::SUPER)]
		);
		// Alt+letter off macOS is a shortcut, not text.
		assert_eq!(
			keys(convert_key(&ch("f"), Some("f"), P, ModifiersState::ALT, false)),
			vec![(KeyCode::Char('f'), KeyModifiers::ALT)]
		);
	}

	#[test]
	fn option_text_is_typed_not_a_shortcut() {
		// Option+2 on a Swedish Mac layout types '@'.
		assert_eq!(
			keys(convert_key(&ch("@"), Some("@"), P, ModifiersState::ALT, true)),
			vec![(KeyCode::Char('@'), KeyModifiers::NONE)]
		);
	}

	#[test]
	fn altgr_text_is_typed() {
		let mods = ModifiersState::CONTROL | ModifiersState::ALT;
		assert_eq!(
			keys(convert_key(&ch("{"), Some("{"), P, mods, false)),
			vec![(KeyCode::Char('{'), KeyModifiers::NONE)]
		);
	}

	#[test]
	fn named_keys_and_backtab() {
		assert_eq!(
			keys(convert_key(&Key::Named(NamedKey::ArrowLeft), None, P, ModifiersState::ALT, true)),
			vec![(KeyCode::Left, KeyModifiers::ALT)]
		);
		assert_eq!(
			keys(convert_key(&Key::Named(NamedKey::Tab), None, P, ModifiersState::SHIFT, false)),
			vec![(KeyCode::BackTab, KeyModifiers::SHIFT)]
		);
		assert_eq!(
			keys(convert_key(&Key::Named(NamedKey::Space), Some(" "), P, ModifiersState::empty(), false)),
			vec![(KeyCode::Char(' '), KeyModifiers::NONE)]
		);
	}

	#[test]
	fn composed_text_types_each_char() {
		assert_eq!(
			keys(convert_key(&ch("e"), Some("´e"), P, ModifiersState::empty(), false)),
			vec![
				(KeyCode::Char('´'), KeyModifiers::NONE),
				(KeyCode::Char('e'), KeyModifiers::NONE)
			]
		);
	}

	#[test]
	fn pixel_to_cell_clamps_to_grid() {
		assert_eq!(pixel_to_cell(0.0, 0.0, 4, 10, 20, 80, 24), (0, 0));
		assert_eq!(pixel_to_cell(4.0 + 25.0, 4.0 + 41.0, 4, 10, 20, 80, 24), (2, 2));
		assert_eq!(pixel_to_cell(1e6, 1e6, 4, 10, 20, 80, 24), (79, 23));
	}

	#[test]
	fn wheel_accumulates_trackpad_pixels() {
		let mut w = WheelAccumulator::default();
		let px = |y| MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, y));
		assert!(w.steps(px(10.0), 30.0).is_empty());
		assert!(w.steps(px(10.0), 30.0).is_empty());
		assert_eq!(w.steps(px(10.0), 30.0), vec![MouseEventKind::ScrollUp]);
		assert_eq!(
			w.steps(MouseScrollDelta::LineDelta(0.0, -2.0), 30.0),
			vec![MouseEventKind::ScrollDown, MouseEventKind::ScrollDown]
		);
	}
}
