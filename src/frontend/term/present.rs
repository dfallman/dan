//! Write a `ScreenBuffer` to a terminal as ANSI, sending only changed cells.

use crossterm::{
	cursor,
	style::{self, Attribute, SetAttribute, SetBackgroundColor, SetForegroundColor},
	QueueableCommand,
};
use std::io::{self, Write};

use super::{to_crossterm_color, to_crossterm_cursor};
use crate::frontend::Color;
use crate::render::buffer::{cell_print_width, ScreenBuffer};

/// Write the cells of `screen` that differ from `old`, then place the cursor.
/// An `old` of a different size (or the empty 0x0 grid) repaints everything.
#[allow(unused_assignments)]
pub fn write_diff<W: Write>(screen: &ScreenBuffer, old: &ScreenBuffer, w: &mut W) -> io::Result<()> {
	// Assemble the entire frame into a local Vec before writing to `w`.
	// A worst-case repaint on a typical terminal (e.g. 100x30 with RGB
	// colours and per-cell style changes) is ~190 KB — well past the
	// 64 KB capacity of the outer BufWriter. Queueing directly to `w`
	// would trigger mid-frame auto-flushes, sending a partial frame to
	// the terminal and showing the user incomplete renders. In release
	// builds the main loop drives renders many times per second, so the
	// partial-frame windows pile up into visible corruption ("rendering
	// broken when editing"). Assembling the frame in a Vec and writing
	// it once with `write_all` makes each frame an atomic transfer.
	let mut buf: Vec<u8> = Vec::with_capacity(
		(screen.width as usize) * (screen.height as usize) * 8 + 256,
	);
	let frame = &mut buf;

	// Diagnostic dump. When DAN_RENDER_LOG is set, every frame is
	// appended to that file as a delimited record: header, grid dump,
	// raw ANSI bytes. Lets the user share a reproduction.
	let log_path = std::env::var("DAN_RENDER_LOG").ok();
	let mut grid_dump = String::new();
	if log_path.is_some() {
		use std::fmt::Write as _;
		let _ = writeln!(grid_dump, "--- FRAME {}x{} ---", screen.width, screen.height);
		for y in 0..screen.height {
			let mut row = String::new();
			for x in 0..screen.width {
				let idx = (y as usize) * (screen.width as usize) + (x as usize);
				row.push(screen.grid[idx].ch);
			}
			let _ = writeln!(grid_dump, "{:3}|{}|", y, row);
		}
	}

	let mut last_fg = Color::Reset;
	let mut last_bg = Color::Reset;
	let mut last_bold = false;
	let mut last_underline = false;
	let mut last_italic = false;

	let mut current_x: Option<u16> = None;
	let mut current_y: Option<u16> = None;

	// Force reset style at the start just in case terminal state is dirty
	frame.queue(SetForegroundColor(to_crossterm_color(Color::Reset)))?;
	frame.queue(SetBackgroundColor(to_crossterm_color(Color::Reset)))?;
	frame.queue(SetAttribute(Attribute::Reset))?;

	for y in 0..screen.height {
		let mut changed_run = false;
		let mut x: u16 = 0;
		while x < screen.width {
			let idx = (y as usize) * (screen.width as usize) + (x as usize);
			let new_cell = &screen.grid[idx];
			let old_cell = if screen.width == old.width && screen.height == old.height {
				Some(&old.grid[idx])
			} else {
				None
			};

			// Continuation columns are covered by the preceding wide
			// glyph. Never Print them — a space here would overwrite the
			// right half of the emoji. Also never re-Print the primary
			// glyph from here: the primary cell is visited first (LTR),
			// and re-emitting on cont-change was double-painting every
			// emoji whenever active-row / selection restyled the line
			// (terminals are ~10× slower at emoji than ASCII).
			if new_cell.wide_cont {
				x = x.saturating_add(1);
				continue;
			}

			if let Some(old_c) = old_cell {
				if new_cell == old_c {
					changed_run = false;
					x = x.saturating_add(1);
					continue;
				}
			}

			if !changed_run || current_x != Some(x) || current_y != Some(y) {
				frame.queue(cursor::MoveTo(x, y))?;
				current_x = Some(x);
				current_y = Some(y);
				changed_run = true;
			}

			if new_cell.fg != last_fg {
				frame.queue(SetForegroundColor(to_crossterm_color(new_cell.fg)))?;
				last_fg = new_cell.fg;
			}
			if new_cell.bg != last_bg {
				frame.queue(SetBackgroundColor(to_crossterm_color(new_cell.bg)))?;
				last_bg = new_cell.bg;
			}

			if new_cell.bold != last_bold {
				if new_cell.bold {
					frame.queue(SetAttribute(Attribute::Bold))?;
				} else {
					frame.queue(SetAttribute(Attribute::NormalIntensity))?;
				}
				last_bold = new_cell.bold;
			}
			if new_cell.underline != last_underline {
				if new_cell.underline {
					frame.queue(SetAttribute(Attribute::Underlined))?;
				} else {
					frame.queue(SetAttribute(Attribute::NoUnderline))?;
				}
				last_underline = new_cell.underline;
			}

			if new_cell.italic != last_italic {
				if new_cell.italic {
					frame.queue(SetAttribute(Attribute::Italic))?;
				} else {
					frame.queue(SetAttribute(Attribute::NoItalic))?;
				}
				last_italic = new_cell.italic;
			}

			// Highlight sanitized (control char) cells differently
			if new_cell.sanitized {
				// Use purple foreground to indicate sanitized content
				if last_fg != Color::Magenta {
					frame.queue(SetForegroundColor(to_crossterm_color(Color::Magenta)))?;
					last_fg = Color::Magenta;
				}
				// Also bold to make it more visible
				if !new_cell.bold {
					frame.queue(SetAttribute(Attribute::Bold))?;
					last_bold = true;
				}
			}

			let print_w = cell_print_width(new_cell.ch).max(1);
			frame.queue(style::Print(new_cell.ch))?;
			// Terminal advances by the glyph's display width, not by 1.
			// Skip continuation columns in the scan so we don't revisit them.
			current_x = Some(x.saturating_add(print_w));
			x = x.saturating_add(print_w);
		}
	}

	if screen.hide_cursor {
		frame.queue(cursor::Hide)?;
	} else {
		frame.queue(cursor::MoveTo(screen.term_cursor_x, screen.term_cursor_y))?;
		frame.queue(to_crossterm_cursor(screen.cursor_style))?;
		frame.queue(cursor::Show)?;
	}

	// Single write — outer BufWriter still sees one slice, and even if
	// that slice exceeds its capacity, `BufWriter::write_all` bypasses
	// the buffer and writes the full payload to the underlying stdout
	// in one syscall. Either way the terminal receives the frame
	// atomically.
	w.write_all(&buf)?;
	w.flush()?;

	if let Some(path) = log_path {
		use std::io::Write as _;
		if let Ok(mut f) = std::fs::OpenOptions::new()
			.create(true).append(true).open(&path)
		{
			let _ = f.write_all(grid_dump.as_bytes());
			let _ = writeln!(f, "--- BYTES ({} bytes) ---", buf.len());
			// Escape the raw ANSI for readability: ESC → "\\e", other
			// control chars → "\\xNN", printable chars verbatim.
			let mut escaped = String::with_capacity(buf.len() * 2);
			for &b in &buf {
				match b {
					0x1b => escaped.push_str("\\e"),
					b'\n' => escaped.push_str("\\n\n"),
					0x20..=0x7e => escaped.push(b as char),
					_ => {
						use std::fmt::Write as _;
						let _ = write!(escaped, "\\x{:02x}", b);
					}
				}
			}
			let _ = f.write_all(escaped.as_bytes());
			let _ = writeln!(f);
			let _ = writeln!(f, "--- END FRAME ---\n");
		}
	}

	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn diff_skips_printing_wide_continuation() {
		let mut s = ScreenBuffer::new(6, 1);
		s.hide_cursor = true; // avoid cursor Show/Hide noise in the byte stream
		s.put_str("✅x");
		let empty = ScreenBuffer::new(0, 0);
		let mut out = Vec::new();
		write_diff(&s, &empty, &mut out).unwrap();
		// Count how many times we Print a space: continuation cells must not
		// be printed. The grid has a space at col 1 (wide_cont) — if diff
		// wrongly emitted it, we'd see an extra U+0020 between ✅ and x.
		let text = String::from_utf8_lossy(&out);
		assert!(text.contains('✅'));
		assert!(text.contains('x'));
		let emoji_pos = text.find('✅').unwrap();
		let x_pos = text.find('x').unwrap();
		assert!(x_pos > emoji_pos);
		let between = &text[emoji_pos + '✅'.len_utf8()..x_pos];
		assert!(
			!between.contains(' '),
			"continuation space must not be printed between emoji and next char; got {between:?}"
		);
	}

	#[test]
	fn diff_prints_each_emoji_once_on_style_change() {
		// Active-row / selection restyles both the primary and wide_cont
		// cells. Diff must Print the emoji once, not twice.
		let mut old = ScreenBuffer::new(8, 1);
		old.hide_cursor = true;
		old.put_str("✅❌");

		let mut new = ScreenBuffer::new(8, 1);
		new.hide_cursor = true;
		new.set_bg(Color::DarkGrey);
		new.put_str("✅❌");

		let mut out = Vec::new();
		write_diff(&new, &old, &mut out).unwrap();
		let text = String::from_utf8_lossy(&out);
		assert_eq!(text.matches('✅').count(), 1, "double-painted ✅: {text:?}");
		assert_eq!(text.matches('❌').count(), 1, "double-painted ❌: {text:?}");
	}
}
