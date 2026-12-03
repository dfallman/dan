//! Paint a `ScreenBuffer` into a pixel framebuffer.
//!
//! Like the terminal frontend, this only redraws what changed: any row with a
//! changed cell (or the cursor entering or leaving it) is repainted whole,
//! backgrounds first and glyphs second, so wide glyphs and italic overhang
//! land on top of their neighbours' backgrounds.

use crate::frontend::{Color, CursorShape, CursorStyle};
use crate::render::buffer::{Cell, ScreenBuffer};

use super::font::Fonts;

/// Pixels as 0x00RRGGBB, the format softbuffer presents.
pub struct Canvas {
	pub width: u32,
	pub height: u32,
	pub pixels: Vec<u32>,
}

impl Canvas {
	pub fn new(width: u32, height: u32) -> Self {
		Self {
			width,
			height,
			pixels: vec![0; (width as usize) * (height as usize)],
		}
	}

	pub(super) fn fill_rect(&mut self, x: i64, y: i64, w: i64, h: i64, color: u32) {
		let (x0, x1, y0, y1) = self.clip(x, y, w, h);
		for row in y0..y1 {
			let base = row * self.width as usize;
			self.pixels[base + x0..base + x1].fill(color);
		}
	}

	/// Mix `color` over the rectangle with coverage `alpha` (0–255).
	pub(super) fn blend_rect(&mut self, x: i64, y: i64, w: i64, h: i64, color: u32, alpha: u8) {
		let (x0, x1, y0, y1) = self.clip(x, y, w, h);
		for row in y0..y1 {
			let base = row * self.width as usize;
			for p in &mut self.pixels[base + x0..base + x1] {
				*p = blend(*p, color, alpha);
			}
		}
	}

	/// The rectangle's column and row ranges, clipped to the canvas.
	fn clip(&self, x: i64, y: i64, w: i64, h: i64) -> (usize, usize, usize, usize) {
		let x0 = x.clamp(0, self.width as i64) as usize;
		let x1 = (x + w).clamp(0, self.width as i64) as usize;
		let y0 = y.clamp(0, self.height as i64) as usize;
		let y1 = (y + h).clamp(0, self.height as i64) as usize;
		(x0, x1, y0, y1)
	}
}

/// Colours a frontend without a terminal palette needs to resolve
/// `Color::Reset` and the 16 named ANSI colours.
pub struct Palette {
	pub fg: u32,
	pub bg: u32,
	ansi: [u32; 16],
}

impl Palette {
	/// A palette in the spirit of One Half, which the default syntax themes
	/// use, tuned so the editor chrome reads well in each mode.
	pub fn new(light: bool) -> Self {
		if light {
			Self {
				fg: 0x383a42,
				bg: 0xfafafa,
				ansi: [
					0x383a42, 0xe45649, 0x50a14f, 0xc18401, 0x0184bc, 0xa626a4, 0x0997b3, 0xa0a1a7,
					0x696c77, 0xf2a49d, 0xb4dcb3, 0xf3e1a0, 0x5a95f5, 0xd9a8e6, 0xa8dce7, 0xffffff,
				],
			}
		} else {
			Self {
				fg: 0xdcdfe4,
				bg: 0x282c34,
				ansi: [
					0x1d1f23, 0xe06c75, 0x98c379, 0xd19a66, 0x61afef, 0xc678dd, 0x56b6c2, 0xabb2bf,
					0x5c6370, 0xef7b84, 0xa8d38a, 0xe5c07b, 0x74b9f2, 0xd38ae6, 0x6cc6d1, 0xe6e9ee,
				],
			}
		}
	}

	/// Resolve a colour. `Reset` means the default foreground or background.
	pub fn rgb(&self, color: Color, is_fg: bool) -> u32 {
		match color {
			Color::Reset => {
				if is_fg {
					self.fg
				} else {
					self.bg
				}
			}
			Color::Black => self.ansi[0],
			Color::DarkRed => self.ansi[1],
			Color::DarkGreen => self.ansi[2],
			Color::DarkYellow => self.ansi[3],
			Color::DarkBlue => self.ansi[4],
			Color::DarkMagenta => self.ansi[5],
			Color::DarkCyan => self.ansi[6],
			Color::Grey => self.ansi[7],
			Color::DarkGrey => self.ansi[8],
			Color::Red => self.ansi[9],
			Color::Green => self.ansi[10],
			Color::Yellow => self.ansi[11],
			Color::Blue => self.ansi[12],
			Color::Magenta => self.ansi[13],
			Color::Cyan => self.ansi[14],
			Color::White => self.ansi[15],
			Color::Rgb { r, g, b } => pack(r, g, b),
			Color::AnsiValue(n) => self.ansi_256(n),
		}
	}

	/// The xterm 256-colour table: 16 named colours, a 6×6×6 cube, and a
	/// 24-step grey ramp.
	fn ansi_256(&self, n: u8) -> u32 {
		match n {
			0..=15 => self.ansi[n as usize],
			16..=231 => {
				let i = n - 16;
				let level = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
				pack(level(i / 36), level((i / 6) % 6), level(i % 6))
			}
			232..=255 => {
				let v = 8 + (n - 232) * 10;
				pack(v, v, v)
			}
		}
	}
}

fn pack(r: u8, g: u8, b: u8) -> u32 {
	((r as u32) << 16) | ((g as u32) << 8) | b as u32
}

/// Mix `over` onto `under` with coverage `alpha` (0–255), per channel.
fn blend(under: u32, over: u32, alpha: u8) -> u32 {
	if alpha == 255 {
		return over;
	}
	if alpha == 0 {
		return under;
	}
	let a = alpha as u32;
	let mix = |shift: u32| {
		let u = (under >> shift) & 0xff;
		let o = (over >> shift) & 0xff;
		((o * a + u * (255 - a) + 127) / 255) << shift
	};
	mix(16) | mix(8) | mix(0)
}

/// Where the grid sits in the canvas and how to draw the cursor.
pub struct Layout {
	/// Blank margin around the grid, in pixels.
	pub pad: u32,
	/// Cursor colour; `None` uses the default foreground.
	pub cursor_color: Option<u32>,
	/// When the window is unfocused the block cursor is drawn hollow.
	pub focused: bool,
	/// False in the off half of a blink, or while IME composition text
	/// stands in for the cursor. An unfocused window's hollow cursor is drawn
	/// regardless.
	pub cursor_on: bool,
}

/// Remembers what was drawn last so the next frame only repaints changes.
#[derive(Default)]
pub struct Painter {
	/// Cursor row drawn last frame, so moving the cursor repaints the row it
	/// left.
	last_cursor_row: Option<u16>,
	last_focused: bool,
	/// Repaint everything next frame (after a resize or a font change).
	full: bool,
}

impl Painter {
	pub fn invalidate(&mut self) {
		self.full = true;
	}

	/// Paint `screen`, redrawing only rows that differ from `previous`.
	/// Returns true if anything was drawn.
	pub fn paint(
		&mut self,
		canvas: &mut Canvas,
		fonts: &mut Fonts,
		palette: &Palette,
		layout: &Layout,
		screen: &ScreenBuffer,
		previous: Option<&ScreenBuffer>,
	) -> bool {
		let same_size = previous.is_some_and(|p| p.width == screen.width && p.height == screen.height);
		let full = self.full || !same_size || self.last_focused != layout.focused;
		self.full = false;
		self.last_focused = layout.focused;

		if full {
			canvas.pixels.fill(palette.bg);
		}

		let cursor_row = (!screen.hide_cursor).then_some(screen.term_cursor_y);
		let width = screen.width as usize;
		let mut drew = full;
		for y in 0..screen.height {
			let start = y as usize * width;
			let row = &screen.grid[start..start + width];
			let changed = full
				|| previous.is_none_or(|p| p.grid[start..start + width] != *row)
				|| cursor_row == Some(y)
				|| self.last_cursor_row == Some(y);
			if changed {
				self.paint_row(canvas, fonts, palette, layout, screen, y);
				drew = true;
			}
		}
		self.last_cursor_row = cursor_row;
		drew
	}

	fn paint_row(
		&self,
		canvas: &mut Canvas,
		fonts: &mut Fonts,
		palette: &Palette,
		layout: &Layout,
		screen: &ScreenBuffer,
		y: u16,
	) {
		let (cw, ch) = (fonts.cell_w as i64, fonts.cell_h as i64);
		let pad = layout.pad as i64;
		let top = pad + y as i64 * ch;
		let width = screen.width as usize;
		let row = &screen.grid[y as usize * width..(y as usize + 1) * width];

		// Backgrounds, including the margin to the right of the last cell.
		for (x, cell) in row.iter().enumerate() {
			let left = pad + x as i64 * cw;
			canvas.fill_rect(left, top, cw, ch, palette.rgb(cell.bg, false));
		}
		let grid_right = pad + width as i64 * cw;
		canvas.fill_rect(grid_right, top, canvas.width as i64 - grid_right, ch, palette.bg);

		// Glyphs, clipped to this row so nothing is left behind in rows that
		// are not repainted.
		for (x, cell) in row.iter().enumerate() {
			if cell.wide_cont {
				continue;
			}
			let left = pad + x as i64 * cw;
			let fg = cell_fg(cell, palette);
			draw_cell_glyph(canvas, fonts, cell, left, top, ch, fg);
			if cell.underline {
				let thickness = (ch / 16).max(1);
				let uy = top + fonts.baseline as i64 + thickness;
				canvas.fill_rect(left, uy, cw, thickness, fg);
			}
		}

		if !screen.hide_cursor && screen.term_cursor_y == y && (layout.cursor_on || !layout.focused) {
			let x = screen.term_cursor_x as usize;
			if x < width {
				self.paint_cursor(canvas, fonts, palette, layout, &row[x], screen.cursor_style, pad + x as i64 * cw, top);
			}
		}
	}

	#[allow(clippy::too_many_arguments)]
	fn paint_cursor(
		&self,
		canvas: &mut Canvas,
		fonts: &mut Fonts,
		palette: &Palette,
		layout: &Layout,
		cell: &Cell,
		style: CursorStyle,
		left: i64,
		top: i64,
	) {
		let (cw, ch) = (fonts.cell_w as i64, fonts.cell_h as i64);
		let color = layout.cursor_color.unwrap_or(palette.fg);
		let stroke = (cw / 8).max(2);
		if !layout.focused {
			// Hollow box: the window does not have the keyboard.
			canvas.fill_rect(left, top, cw, 1, color);
			canvas.fill_rect(left, top + ch - 1, cw, 1, color);
			canvas.fill_rect(left, top, 1, ch, color);
			canvas.fill_rect(left + cw - 1, top, 1, ch, color);
			return;
		}
		match style.shape {
			CursorShape::Block => {
				// Inverted cell: cursor colour behind, cell background as ink.
				canvas.fill_rect(left, top, cw, ch, color);
				let ink = palette.rgb(cell.bg, false);
				draw_cell_glyph(canvas, fonts, cell, left, top, ch, ink);
			}
			CursorShape::Bar => canvas.fill_rect(left, top, stroke, ch, color),
			CursorShape::Underscore => canvas.fill_rect(left, top + ch - stroke, cw, stroke, color),
		}
	}
}

/// Draw IME composition text over the grid at the cursor: underlined, with a
/// bar after it where the next character will go. The text is not part of the
/// buffer yet, so it is painted on top and erased by the next repaint.
pub fn paint_preedit(canvas: &mut Canvas, fonts: &mut Fonts, palette: &Palette, layout: &Layout, screen: &ScreenBuffer, text: &str) {
	use unicode_width::UnicodeWidthChar;
	let (cw, ch) = (fonts.cell_w as i64, fonts.cell_h as i64);
	let pad = layout.pad as i64;
	let y = screen.term_cursor_y as usize;
	let width = screen.width as usize;
	if y >= screen.height as usize {
		return;
	}
	let row = &screen.grid[y * width..(y + 1) * width];
	let top = pad + y as i64 * ch;
	let ink = palette.fg;
	let mut x = screen.term_cursor_x as usize;
	let start = x;
	for c in text.chars() {
		let w = c.width().unwrap_or(0).max(1);
		if x + w > width {
			break;
		}
		let left = pad + x as i64 * cw;
		canvas.fill_rect(left, top, cw * w as i64, ch, palette.rgb(row[x].bg, false));
		let cell = Cell { ch: c, ..Cell::default() };
		draw_cell_glyph(canvas, fonts, &cell, left, top, ch, ink);
		x += w;
	}
	let thickness = (ch / 16).max(1);
	let left = pad + start as i64 * cw;
	canvas.fill_rect(left, top + fonts.baseline as i64 + thickness, (x - start) as i64 * cw, thickness, ink);
	let color = layout.cursor_color.unwrap_or(palette.fg);
	canvas.fill_rect(pad + x as i64 * cw, top, (cw / 8).max(2), ch, color);
}

/// A cell's ink colour. Sanitized control characters are flagged in magenta,
/// matching the terminal frontend.
fn cell_fg(cell: &Cell, palette: &Palette) -> u32 {
	if cell.sanitized {
		palette.rgb(Color::Magenta, true)
	} else {
		palette.rgb(cell.fg, true)
	}
}

fn draw_cell_glyph(canvas: &mut Canvas, fonts: &mut Fonts, cell: &Cell, left: i64, top: i64, row_h: i64, ink: u32) {
	if cell.ch == ' ' || super::boxdraw::draw(canvas, cell.ch, left, top, fonts.cell_w as i64, row_h, ink) {
		return;
	}
	let bold = cell.bold || cell.sanitized;
	let clip_top = top.max(0);
	let clip_bottom = (top + row_h).min(canvas.height as i64);
	let canvas_w = canvas.width as i64;
	for img in fonts.glyph(cell.ch, bold, cell.italic) {
		let gx = left + img.left as i64;
		let gy = top + img.top as i64;
		for iy in 0..img.height as i64 {
			let py = gy + iy;
			if py < clip_top || py >= clip_bottom {
				continue;
			}
			let row_base = py as usize * canvas.width as usize;
			for ix in 0..img.width as i64 {
				let px = gx + ix;
				if px < 0 || px >= canvas_w {
					continue;
				}
				let i = (iy * img.width as i64 + ix) as usize;
				let dst = &mut canvas.pixels[row_base + px as usize];
				if img.color {
					let p = &img.data[i * 4..i * 4 + 4];
					*dst = blend(*dst, pack(p[0], p[1], p[2]), p[3]);
				} else {
					*dst = blend(*dst, ink, img.data[i]);
				}
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn blend_endpoints_and_midpoint() {
		assert_eq!(blend(0x000000, 0xffffff, 0), 0x000000);
		assert_eq!(blend(0x000000, 0xffffff, 255), 0xffffff);
		assert_eq!(blend(0x000000, 0xff0000, 128), 0x800000);
	}

	#[test]
	fn ansi_256_cube_and_greys() {
		let p = Palette::new(false);
		assert_eq!(p.rgb(Color::AnsiValue(16), true), 0x000000);
		assert_eq!(p.rgb(Color::AnsiValue(231), true), 0xffffff);
		assert_eq!(p.rgb(Color::AnsiValue(254), true), 0xe4e4e4);
		assert_eq!(p.rgb(Color::AnsiValue(1), true), p.rgb(Color::DarkRed, true));
	}

	#[test]
	fn reset_uses_default_fg_and_bg() {
		let p = Palette::new(true);
		assert_eq!(p.rgb(Color::Reset, true), p.fg);
		assert_eq!(p.rgb(Color::Reset, false), p.bg);
	}
}
