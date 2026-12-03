//! Box-drawing and block characters, drawn as shapes that fill their cell.
//!
//! A font draws these to its own line height, which is shorter than dan's
//! cells (the line spacing adds room between rows), so a column of `│` or of
//! the scrollbar's `█` would show a gap at every row. Drawing them here makes
//! lines meet across rows and columns, as they do in a terminal.

use super::paint::Canvas;

/// Arm weights for one box-drawing character: up, down, left, right, where 0
/// is no arm, 1 a light line, and 2 a heavy one.
type Arms = [u8; 4];

/// Draw `ch` into the cell at (`left`, `top`) and return true, or return
/// false when it is not a character this module draws (the font draws it).
pub fn draw(canvas: &mut Canvas, ch: char, left: i64, top: i64, w: i64, h: i64, ink: u32) -> bool {
	let code = ch as u32;
	if let Some(arms) = arms(code) {
		draw_lines(canvas, arms, left, top, w, h, ink);
		return true;
	}
	if (0x2580..=0x259f).contains(&code) {
		draw_block(canvas, code, left, top, w, h, ink);
		return true;
	}
	false
}

/// The arms of the solid single-line characters. Dashed and double lines are
/// left to the font: dashes are meant to have gaps, and doubles are rare.
fn arms(code: u32) -> Option<Arms> {
	// U+250C–254B in Unicode order.
	const JOINS: [Arms; 64] = [
		[0, 1, 0, 1], [0, 1, 0, 2], [0, 2, 0, 1], [0, 2, 0, 2], // ┌ ┍ ┎ ┏
		[0, 1, 1, 0], [0, 1, 2, 0], [0, 2, 1, 0], [0, 2, 2, 0], // ┐ ┑ ┒ ┓
		[1, 0, 0, 1], [1, 0, 0, 2], [2, 0, 0, 1], [2, 0, 0, 2], // └ ┕ ┖ ┗
		[1, 0, 1, 0], [1, 0, 2, 0], [2, 0, 1, 0], [2, 0, 2, 0], // ┘ ┙ ┚ ┛
		[1, 1, 0, 1], [1, 1, 0, 2], [2, 1, 0, 1], [1, 2, 0, 1], // ├ ┝ ┞ ┟
		[2, 2, 0, 1], [2, 1, 0, 2], [1, 2, 0, 2], [2, 2, 0, 2], // ┠ ┡ ┢ ┣
		[1, 1, 1, 0], [1, 1, 2, 0], [2, 1, 1, 0], [1, 2, 1, 0], // ┤ ┥ ┦ ┧
		[2, 2, 1, 0], [2, 1, 2, 0], [1, 2, 2, 0], [2, 2, 2, 0], // ┨ ┩ ┪ ┫
		[0, 1, 1, 1], [0, 1, 2, 1], [0, 1, 1, 2], [0, 1, 2, 2], // ┬ ┭ ┮ ┯
		[0, 2, 1, 1], [0, 2, 2, 1], [0, 2, 1, 2], [0, 2, 2, 2], // ┰ ┱ ┲ ┳
		[1, 0, 1, 1], [1, 0, 2, 1], [1, 0, 1, 2], [1, 0, 2, 2], // ┴ ┵ ┶ ┷
		[2, 0, 1, 1], [2, 0, 2, 1], [2, 0, 1, 2], [2, 0, 2, 2], // ┸ ┹ ┺ ┻
		[1, 1, 1, 1], [1, 1, 2, 1], [1, 1, 1, 2], [1, 1, 2, 2], // ┼ ┽ ┾ ┿
		[2, 1, 1, 1], [1, 2, 1, 1], [2, 2, 1, 1], [2, 1, 2, 1], // ╀ ╁ ╂ ╃
		[2, 1, 1, 2], [1, 2, 2, 1], [1, 2, 1, 2], [2, 1, 2, 2], // ╄ ╅ ╆ ╇
		[1, 2, 2, 2], [2, 2, 2, 1], [2, 2, 1, 2], [2, 2, 2, 2], // ╈ ╉ ╊ ╋
	];
	// U+2574–257F: half lines and mixed-weight straights.
	const ENDS: [Arms; 12] = [
		[0, 0, 1, 0], [1, 0, 0, 0], [0, 0, 0, 1], [0, 1, 0, 0], // ╴ ╵ ╶ ╷
		[0, 0, 2, 0], [2, 0, 0, 0], [0, 0, 0, 2], [0, 2, 0, 0], // ╸ ╹ ╺ ╻
		[0, 0, 1, 2], [1, 2, 0, 0], [0, 0, 2, 1], [2, 1, 0, 0], // ╼ ╽ ╾ ╿
	];
	Some(match code {
		0x2500 => [0, 0, 1, 1],
		0x2501 => [0, 0, 2, 2],
		0x2502 => [1, 1, 0, 0],
		0x2503 => [2, 2, 0, 0],
		0x250c..=0x254b => JOINS[(code - 0x250c) as usize],
		// Rounded corners ╭ ╮ ╯ ╰, drawn square.
		0x256d => [0, 1, 0, 1],
		0x256e => [0, 1, 1, 0],
		0x256f => [1, 0, 1, 0],
		0x2570 => [1, 0, 0, 1],
		0x2574..=0x257f => ENDS[(code - 0x2574) as usize],
		_ => return None,
	})
}

fn draw_lines(canvas: &mut Canvas, [up, down, left_arm, right_arm]: Arms, x: i64, y: i64, w: i64, h: i64, ink: u32) {
	let light = (w / 8).max(1);
	let thick = |weight: u8| if weight == 2 { light * 2 } else { light };
	// Line centres, chosen so a line in the next cell lands on the same
	// pixels whatever the cell size.
	let cx = x + w / 2;
	let cy = y + h / 2;
	// Arms run to the far side of the thickest crossing line, so joins have
	// no notch.
	let vt = thick(up.max(down));
	let ht = thick(left_arm.max(right_arm));
	let (vx0, hy0) = (cx - vt / 2, cy - ht / 2);
	if up > 0 {
		let t = thick(up);
		canvas.fill_rect(cx - t / 2, y, t, hy0 + ht - y, ink);
	}
	if down > 0 {
		let t = thick(down);
		canvas.fill_rect(cx - t / 2, hy0, t, y + h - hy0, ink);
	}
	if left_arm > 0 {
		let t = thick(left_arm);
		canvas.fill_rect(x, cy - t / 2, vx0 + vt - x, t, ink);
	}
	if right_arm > 0 {
		let t = thick(right_arm);
		canvas.fill_rect(vx0, cy - t / 2, x + w - vx0, t, ink);
	}
}

/// U+2580–259F: halves, eighths, shades, and quadrants.
fn draw_block(canvas: &mut Canvas, code: u32, x: i64, y: i64, w: i64, h: i64, ink: u32) {
	let eighth_h = |n: i64| h * n / 8;
	let eighth_w = |n: i64| w * n / 8;
	let (hw, hh) = (w / 2, h / 2);
	// Quadrants as bits: upper-left, upper-right, lower-left, lower-right.
	let quads = |c: &mut Canvas, ul: bool, ur: bool, ll: bool, lr: bool| {
		if ul {
			c.fill_rect(x, y, hw, hh, ink);
		}
		if ur {
			c.fill_rect(x + hw, y, w - hw, hh, ink);
		}
		if ll {
			c.fill_rect(x, y + hh, hw, h - hh, ink);
		}
		if lr {
			c.fill_rect(x + hw, y + hh, w - hw, h - hh, ink);
		}
	};
	match code {
		0x2580 => canvas.fill_rect(x, y, w, hh, ink),
		// ▁ … ▇ lower eighths, █ full.
		0x2581..=0x2588 => {
			let n = (code - 0x2580) as i64;
			let top = y + h - eighth_h(n);
			canvas.fill_rect(x, top, w, y + h - top, ink);
		}
		// ▉ … ▏ left seven-eighths down to one eighth.
		0x2589..=0x258f => {
			let n = (0x2590 - code) as i64;
			canvas.fill_rect(x, y, eighth_w(n).max(1), h, ink);
		}
		0x2590 => canvas.fill_rect(x + hw, y, w - hw, h, ink),
		// ░ ▒ ▓ as flat tints: a dither pattern shimmers when scaled.
		0x2591 => canvas.blend_rect(x, y, w, h, ink, 64),
		0x2592 => canvas.blend_rect(x, y, w, h, ink, 128),
		0x2593 => canvas.blend_rect(x, y, w, h, ink, 192),
		0x2594 => canvas.fill_rect(x, y, w, eighth_h(1).max(1), ink),
		0x2595 => {
			let bw = eighth_w(1).max(1);
			canvas.fill_rect(x + w - bw, y, bw, h, ink);
		}
		0x2596 => quads(canvas, false, false, true, false),
		0x2597 => quads(canvas, false, false, false, true),
		0x2598 => quads(canvas, true, false, false, false),
		0x2599 => quads(canvas, true, false, true, true),
		0x259a => quads(canvas, true, false, false, true),
		0x259b => quads(canvas, true, true, true, false),
		0x259c => quads(canvas, true, true, false, true),
		0x259d => quads(canvas, false, true, false, false),
		0x259e => quads(canvas, false, true, true, false),
		0x259f => quads(canvas, false, true, true, true),
		_ => {}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	const INK: u32 = 0xffffff;

	fn cell(ch: char) -> Canvas {
		let mut c = Canvas::new(10, 20);
		assert!(draw(&mut c, ch, 0, 0, 10, 20, INK), "{ch} should be drawn here");
		c
	}

	fn column(c: &Canvas, x: u32) -> Vec<bool> {
		(0..c.height).map(|y| c.pixels[(y * c.width + x) as usize] == INK).collect()
	}

	fn row(c: &Canvas, y: u32) -> Vec<bool> {
		(0..c.width).map(|x| c.pixels[(y * c.width + x) as usize] == INK).collect()
	}

	#[test]
	fn vertical_line_spans_the_full_cell_height() {
		// The gap this module exists to close: top and bottom rows are inked.
		let c = cell('│');
		assert!(column(&c, 5).iter().all(|&p| p));
		assert!(!column(&c, 0)[0]);
	}

	#[test]
	fn horizontal_line_spans_the_full_cell_width() {
		let c = cell('─');
		assert!(row(&c, 10).iter().all(|&p| p));
	}

	#[test]
	fn corner_reaches_only_its_two_edges() {
		let c = cell('┌');
		assert!(row(&c, 10)[9], "right arm reaches the right edge");
		assert!(!row(&c, 10)[0], "no left arm");
		assert!(column(&c, 5)[19], "down arm reaches the bottom");
		assert!(!column(&c, 5)[0], "no up arm");
	}

	#[test]
	fn full_block_fills_every_pixel() {
		let c = cell('█');
		assert!(c.pixels.iter().all(|&p| p == INK));
	}

	#[test]
	fn lower_half_and_left_quarter() {
		let c = cell('▄');
		assert!(!column(&c, 0)[9] && column(&c, 0)[10] && column(&c, 0)[19]);
		let c = cell('▎');
		assert!(row(&c, 0)[1] && !row(&c, 0)[3]);
	}

	#[test]
	fn every_table_entry_draws_something() {
		for code in (0x2500..=0x257f).chain(0x2580..=0x259f) {
			let ch = char::from_u32(code).unwrap();
			let mut c = Canvas::new(10, 20);
			if draw(&mut c, ch, 0, 0, 10, 20, INK) {
				assert!(c.pixels.iter().any(|&p| p != 0), "{ch} drew nothing");
			}
		}
	}

	#[test]
	fn text_and_double_lines_are_left_to_the_font() {
		let mut c = Canvas::new(10, 20);
		for ch in ['a', '═', '┄', ' '] {
			assert!(!draw(&mut c, ch, 0, 0, 10, 20, INK));
		}
	}
}
