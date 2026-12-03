use crate::frontend::{Color, CursorStyle};
use unicode_width::UnicodeWidthChar;

use crate::sanitize::sanitize_char;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Cell {
	pub ch: char,
	pub fg: Color,
	pub bg: Color,
	pub underline: bool,
	pub bold: bool,
	pub italic: bool,
	/// True if this cell contains a sanitized control character
	pub sanitized: bool,
	/// True if this cell is the trailing half of a wide (width-2) grapheme
	/// written into the previous column. Never printed to the terminal —
	/// the wide char already advanced the cursor past this column.
	pub wide_cont: bool,
}

impl Default for Cell {
	fn default() -> Self {
		Self {
			ch: ' ',
			fg: Color::Reset,
			bg: Color::Reset,
			underline: false,
			bold: false,
			italic: false,
			sanitized: false,
			wide_cont: false,
		}
	}
}

/// Terminal columns occupied by a single `char` when printed.
/// Tabs are always 1 here — callers expand tabs into multiple cells.
pub(crate) fn cell_print_width(ch: char) -> u16 {
	match ch {
		'\t' => 1,
		c => match UnicodeWidthChar::width(c) {
			Some(0) | None => 0,
			Some(n) => (n as u16).max(1),
		},
	}
}

pub struct ScreenBuffer {
	pub width: u16,
	pub height: u16,
	pub grid: Vec<Cell>,

	pub cursor_x: u16,
	pub cursor_y: u16,

	pub fg: Color,
	pub bg: Color,
	pub underline: bool,
	pub bold: bool,
	pub italic: bool,

	pub hide_cursor: bool,
	pub term_cursor_x: u16,
	pub term_cursor_y: u16,
	pub cursor_style: CursorStyle,
}

impl ScreenBuffer {
	pub fn new(width: u16, height: u16) -> Self {
		Self {
			width,
			height,
			grid: vec![Cell::default(); (width as usize) * (height as usize)],
			cursor_x: 0,
			cursor_y: 0,
			fg: Color::Reset,
			bg: Color::Reset,
			underline: false,
			bold: false,
			italic: false,
			hide_cursor: false,
			term_cursor_x: 0,
			term_cursor_y: 0,
			cursor_style: CursorStyle::default(),
		}
	}



	pub fn set_fg(&mut self, fg: Color) {
		self.fg = fg;
	}
	pub fn set_bg(&mut self, bg: Color) {
		self.bg = bg;
	}

	pub fn set_underline(&mut self, underline: bool) {
		self.underline = underline;
	}

	pub fn set_bold(&mut self, bold: bool) {
		self.bold = bold;
	}

	/// Clear text attributes (bold/italic/underline) to off. Gutter, padding,
	/// and other "plain" cells must call this before writing: the buffer carries
	/// sticky attribute state, so syntax styling from the previous line's text
	/// (e.g. an italic comment) leaks in otherwise — italic line numbers being
	/// the classic symptom.
	pub fn clear_attrs(&mut self) {
		self.bold = false;
		self.italic = false;
		self.underline = false;
	}

	pub fn mov_to(&mut self, x: u16, y: u16) {
		self.cursor_x = x;
		self.cursor_y = y;
	}

	pub fn put_char(&mut self, ch: char) {
		let (sanitized_ch, was_sanitized) = sanitize_char(ch);
		let w = cell_print_width(sanitized_ch);
		// Zero-width (combining marks, variation selectors): do not consume a
		// column. Skipping avoids desync; terminals attach these to the prior
		// base character when present in the output stream as a grapheme.
		if w == 0 {
			return;
		}

		if self.cursor_y < self.height && self.cursor_x < self.width {
			let row_base = (self.cursor_y as usize) * (self.width as usize);
			let x = self.cursor_x as usize;
			let idx = row_base + x;
			if idx < self.grid.len() {
				self.grid[idx] = Cell {
					ch: sanitized_ch,
					fg: self.fg,
					bg: self.bg,
					underline: self.underline,
					bold: self.bold,
					italic: self.italic,
					sanitized: was_sanitized,
					wide_cont: false,
				};
			}
			// Reserve the trailing column(s) of a wide glyph so layout and the
			// grid agree. Diff skips these cells when printing.
			for dx in 1..w as usize {
				let cx = x + dx;
				if cx >= self.width as usize {
					break;
				}
				let cidx = row_base + cx;
				if cidx < self.grid.len() {
					self.grid[cidx] = Cell {
						ch: ' ',
						fg: self.fg,
						bg: self.bg,
						underline: self.underline,
						bold: self.bold,
						italic: self.italic,
						sanitized: false,
						wide_cont: true,
					};
				}
			}
		}
		self.cursor_x = self.cursor_x.saturating_add(w);
	}

	pub fn put_str(&mut self, s: &str) {
		for ch in s.chars() {
			self.put_char(ch);
		}
	}

	/// Mute cells outside `rect` (x, y, width, height) — used to dim the editor
	/// behind the command palette modal.
	pub fn dim_outside_rect(&mut self, rect: (u16, u16, u16, u16), dim_fg: Color) {
		let (rx, ry, rw, rh) = rect;
		let x_end = rx.saturating_add(rw);
		let y_end = ry.saturating_add(rh);
		for cy in 0..self.height {
			for cx in 0..self.width {
				if cx >= rx && cx < x_end && cy >= ry && cy < y_end {
					continue;
				}
				let idx = (cy as usize) * (self.width as usize) + (cx as usize);
				let cell = &mut self.grid[idx];
				cell.fg = dim_fg;
				cell.bold = false;
				cell.italic = false;
				cell.underline = false;
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn put_char_ascii_advances_one() {
		let mut s = ScreenBuffer::new(10, 1);
		s.put_char('a');
		s.put_char('b');
		assert_eq!(s.cursor_x, 2);
		assert_eq!(s.grid[0].ch, 'a');
		assert_eq!(s.grid[1].ch, 'b');
		assert!(!s.grid[0].wide_cont);
		assert!(!s.grid[1].wide_cont);
	}

	#[test]
	fn put_char_emoji_reserves_continuation() {
		let mut s = ScreenBuffer::new(10, 1);
		s.put_char('✅');
		assert_eq!(s.cursor_x, 2, "emoji must advance two columns");
		assert_eq!(s.grid[0].ch, '✅');
		assert!(!s.grid[0].wide_cont);
		assert!(s.grid[1].wide_cont, "trailing half must be marked");
		assert_eq!(s.grid[1].ch, ' ');
		s.put_char('x');
		assert_eq!(s.cursor_x, 3);
		assert_eq!(s.grid[2].ch, 'x');
	}

	#[test]
	fn put_char_cjk_reserves_continuation() {
		let mut s = ScreenBuffer::new(10, 1);
		s.put_char('中');
		assert_eq!(s.cursor_x, 2);
		assert!(s.grid[1].wide_cont);
	}

	#[test]
	fn put_str_with_emoji_keeps_columns_aligned() {
		let mut s = ScreenBuffer::new(20, 1);
		s.put_str("✅|❌|ok");
		// ✅(2) +(1) ❌(2) +(1) o(1) k(1) = 8
		assert_eq!(s.cursor_x, 8);
		assert_eq!(s.grid[0].ch, '✅');
		assert!(s.grid[1].wide_cont);
		assert_eq!(s.grid[2].ch, '|');
		assert_eq!(s.grid[3].ch, '❌');
		assert!(s.grid[4].wide_cont);
		assert_eq!(s.grid[5].ch, '|');
		assert_eq!(s.grid[6].ch, 'o');
		assert_eq!(s.grid[7].ch, 'k');
	}
}
