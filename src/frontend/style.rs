//! Colours and cursor shapes, independent of any frontend.

/// A cell colour.
///
/// The named variants are the 16 classic ANSI colours, so a terminal can
/// render them in the user's own palette. A frontend without a palette maps
/// them to fixed RGB values. `Reset` means "the frontend's default colour" for
/// whichever layer (foreground or background) it is used on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Color {
	Reset,
	Black,
	DarkGrey,
	Red,
	DarkRed,
	Green,
	DarkGreen,
	Yellow,
	DarkYellow,
	Blue,
	DarkBlue,
	Magenta,
	DarkMagenta,
	Cyan,
	DarkCyan,
	White,
	Grey,
	Rgb { r: u8, g: u8, b: u8 },
	/// An index into the 256-colour ANSI palette.
	AnsiValue(u8),
}

/// The shape of the text cursor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorShape {
	Block,
	Bar,
	Underscore,
}

/// The text cursor's shape and whether it blinks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CursorStyle {
	pub shape: CursorShape,
	pub blink: bool,
}

impl Default for CursorStyle {
	fn default() -> Self {
		Self {
			shape: CursorShape::Block,
			blink: false,
		}
	}
}
