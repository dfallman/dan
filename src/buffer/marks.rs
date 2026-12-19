//! Gutter marks for lines changed on disk, and the highlighted line range
//! a file can be opened with, kept aligned with the text as the user edits.

use std::collections::BTreeMap;

use super::rope::TextRope;
use super::Buffer;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkKind {
	/// Changed by another program.
	External,
	/// Changed on disk and in the buffer; the user deferred the choice.
	Conflict,
}

/// `old_lines` lines starting at `start` (pre-edit coordinates) became
/// `new_lines` lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineEdit {
	pub start: usize,
	pub old_lines: usize,
	pub new_lines: usize,
}

/// Where pre-edit `line` lands after `edits` (ascending, non-overlapping,
/// pre-edit coordinates). The flag is true when the line was inside a
/// replaced range; it is then clamped into the replacement.
pub fn map_line(edits: &[LineEdit], line: usize) -> (usize, bool) {
	let mut delta: isize = 0;
	for e in edits {
		if line < e.start {
			break;
		}
		if line < e.start + e.old_lines {
			let new_start = (e.start as isize + delta) as usize;
			let offset = (line - e.start).min(e.new_lines.saturating_sub(1));
			return (new_start + offset, true);
		}
		delta += e.new_lines as isize - e.old_lines as isize;
	}
	((line as isize + delta) as usize, false)
}

/// Where an arbitrary edit changed the text, found by comparing the old
/// and new text from both ends: `(p, old_mid_end, new_mid_end)`. Lines
/// before `p` are unchanged, old lines from `old_mid_end` on are new lines
/// from `new_mid_end` on, and old `p..old_mid_end` became new
/// `p..new_mid_end`.
fn diff_span(old: &TextRope, new: &TextRope) -> (usize, usize, usize) {
	let (on, nn) = (old.len_lines(), new.len_lines());
	// Find the changed byte span first (memcmp speed), then settle the
	// line boundaries with a line compare or two at each edge.
	let (pb, sb) = old.common_affix_bytes(new);
	let mut p = old.byte_to_line(pb).min(nn);
	while p < on && p < nn && old.line_slice(p) == new.line_slice(p) {
		p += 1;
	}
	// Lines that start strictly inside the common suffix are identical.
	let mut s = (on - 1 - old.byte_to_line(old.len_bytes() - sb)).min(on - p).min(nn - p);
	while s < on - p && s < nn - p && old.line_slice(on - 1 - s) == new.line_slice(nn - 1 - s) {
		s += 1;
	}
	(p, on - s, nn - s)
}

/// Re-align marks after an arbitrary edit (typing, undo, line moves,
/// formatter) by comparing the old and new text from both ends. Marks in
/// the changed middle survive only if it kept its line count.
pub fn remap_by_diff(
	marks: &BTreeMap<usize, MarkKind>,
	old: &TextRope,
	new: &TextRope,
) -> BTreeMap<usize, MarkKind> {
	let (p, old_mid_end, new_mid_end) = diff_span(old, new);
	let same_len = old_mid_end - p == new_mid_end - p;
	marks
		.iter()
		.filter_map(|(&line, &kind)| {
			if line < p {
				Some((line, kind))
			} else if line >= old_mid_end {
				Some((line + new_mid_end - old_mid_end, kind))
			} else if same_len {
				Some((line, kind))
			} else {
				None
			}
		})
		.collect()
}

/// Re-align a highlighted line range (first and last line, inclusive)
/// after an arbitrary edit. Unlike a mark, the range keeps covering the
/// passage when lines are added or removed inside it. The changed span
/// runs from the first change to the last, so an end inside it is never
/// snapped out to the span's edges, which could stretch the range over
/// untouched lines between two distant edits. `None` when every line of
/// the range was deleted.
pub fn remap_range_by_diff(
	range: (usize, usize),
	old: &TextRope,
	new: &TextRope,
) -> Option<(usize, usize)> {
	let (p, old_mid_end, new_mid_end) = diff_span(old, new);
	if old_mid_end - p == new_mid_end - p {
		// The changed span kept its line count: lines stay where they are.
		return Some(range);
	}
	let (start, end) = range;
	let in_mid = |line: usize| line >= p && line < old_mid_end;
	let shift = |line: usize| line + new_mid_end - old_mid_end;
	// Nothing of the changed span survives: lines in it are gone.
	let span_deleted = new_mid_end == p;
	let last_in_span = new_mid_end.saturating_sub(1);
	if in_mid(start) && in_mid(end) {
		if span_deleted {
			return None;
		}
		// Both ends inside: keep the passage's length, inside the span.
		let first = start.min(last_in_span);
		return Some((first, (first + (end - start)).min(last_in_span)));
	}
	let start = if start < p {
		start
	} else if start >= old_mid_end {
		shift(start)
	} else if span_deleted {
		p
	} else {
		start.min(last_in_span)
	};
	let end = if end < p {
		end
	} else if end >= old_mid_end {
		shift(end)
	} else if span_deleted {
		p.checked_sub(1)?
	} else {
		(end + new_mid_end).saturating_sub(old_mid_end).clamp(p, last_in_span)
	};
	(start <= end).then_some((start, end))
}

impl Buffer {
	/// Bring `change_marks` and `highlight` in line with edits made since
	/// they were last aligned. Cheap when nothing changed or there are no
	/// marks.
	pub(crate) fn sync_change_marks(&mut self) {
		if self.marks_version == self.version {
			return;
		}
		if let Some(old) = self.marks_text.as_ref() {
			if !self.change_marks.is_empty() {
				self.change_marks = remap_by_diff(&self.change_marks, old, &self.text);
			}
			if let Some(range) = self.highlight {
				self.highlight = remap_range_by_diff(range, old, &self.text);
			}
		}
		self.marks_aligned();
	}

	/// Record the current text as the one `change_marks` and `highlight`
	/// refer to.
	pub(crate) fn marks_aligned(&mut self) {
		self.marks_text = if self.change_marks.is_empty() && self.highlight.is_none() {
			None
		} else {
			Some(self.text.clone())
		};
		self.marks_version = self.version;
	}

	pub fn clear_change_marks(&mut self) {
		self.change_marks.clear();
		self.marks_aligned();
	}

	/// Highlight lines `first..=last` (0-based, in either order), clamped to
	/// the buffer.
	pub fn set_highlight(&mut self, first: usize, last: usize) {
		self.sync_change_marks();
		let max = self.line_count().saturating_sub(1);
		let (a, b) = (first.min(max), last.min(max));
		self.highlight = Some((a.min(b), a.max(b)));
		self.marks_aligned();
	}

	pub fn clear_highlight(&mut self) {
		self.highlight = None;
		self.marks_aligned();
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn marks(lines: &[usize]) -> BTreeMap<usize, MarkKind> {
		lines.iter().map(|&l| (l, MarkKind::External)).collect()
	}
	fn keys(m: &BTreeMap<usize, MarkKind>) -> Vec<usize> {
		m.keys().copied().collect()
	}
	fn remap(ls: &[usize], old: &str, new: &str) -> Vec<usize> {
		keys(&remap_by_diff(&marks(ls), &TextRope::from_str(old), &TextRope::from_str(new)))
	}

	fn range(r: (usize, usize), old: &str, new: &str) -> Option<(usize, usize)> {
		remap_range_by_diff(r, &TextRope::from_str(old), &TextRope::from_str(new))
	}

	#[test]
	fn lines_inserted_above_shift_range() {
		assert_eq!(range((1, 2), "a\nb\nc\nd\n", "x\ny\na\nb\nc\nd\n"), Some((3, 4)));
	}

	#[test]
	fn newline_inside_range_grows_it() {
		assert_eq!(range((1, 2), "a\nb\nc\nd\n", "a\nb\nb2\nc\nd\n"), Some((1, 3)));
	}

	#[test]
	fn deleting_every_marked_line_drops_range() {
		assert_eq!(range((1, 2), "a\nb\nc\nd\n", "a\nd\n"), None);
	}

	#[test]
	fn edits_above_and_below_dont_swallow_the_file() {
		// One line added after line 2 and one after line 90 of 100: the diff
		// sees one span from 3 to 91, and the passage must not grow to it.
		let old: String = (0..100).map(|i| format!("{i}\n")).collect();
		let mut lines: Vec<String> = (0..100).map(|i| format!("{i}\n")).collect();
		lines.insert(91, "new\n".into());
		lines.insert(3, "new\n".into());
		let new: String = lines.concat();
		let (a, b) = range((10, 12), &old, &new).unwrap();
		assert!(b - a <= 3 && (10..=11).contains(&a), "got ({a}, {b})");
	}

	#[test]
	fn edit_below_leaves_range() {
		assert_eq!(range((1, 2), "a\nb\nc\nd\n", "a\nb\nc\nd\ne\n"), Some((1, 2)));
	}

	#[test]
	fn clear_change_marks_keeps_highlight() {
		let mut b = Buffer::new();
		b.text = TextRope::from_str("a\nb\nc\nd\n");
		b.change_marks.insert(1, MarkKind::External);
		b.set_highlight(1, 2);
		b.clear_change_marks();
		assert!(b.change_marks.is_empty());
		assert_eq!(b.highlight, Some((1, 2)));
	}

	#[test]
	fn highlight_follows_edits_through_sync() {
		let mut b = Buffer::new();
		b.text = TextRope::from_str("a\nb\nc\nd\n");
		b.set_highlight(2, 3);
		b.text = TextRope::from_str("x\na\nb\nc\nd\n");
		b.version += 1;
		b.sync_change_marks();
		assert_eq!(b.highlight, Some((3, 4)));
	}

	#[test]
	fn highlight_follows_disk_changes() {
		use crate::buffer::merge::Change;
		let mut b = Buffer::new();
		b.text = TextRope::from_str("a\nb\nc\nd\n");
		b.set_highlight(2, 3);
		// Another program adds a line at the top.
		b.apply_disk_changes(&[Change { mine: 0..0, theirs: "x\n".into() }], MarkKind::External);
		assert_eq!(b.highlight, Some((3, 4)));
	}

	#[test]
	fn disk_change_deleting_the_passage_clears_it() {
		use crate::buffer::merge::Change;
		let mut b = Buffer::new();
		b.text = TextRope::from_str("a\nb\nc\nd\n");
		b.set_highlight(1, 2);
		// Another program deletes "b\nc\n" (chars 2..6).
		b.apply_disk_changes(&[Change { mine: 2..6, theirs: String::new() }], MarkKind::External);
		assert_eq!(b.highlight, None);
	}

	#[test]
	fn set_highlight_clamps_and_orders() {
		let mut b = Buffer::new();
		b.text = TextRope::from_str("a\nb\nc");
		b.set_highlight(9, 1);
		assert_eq!(b.highlight, Some((1, 2)));
	}

	#[test]
	fn edit_below_leaves_marks() {
		assert_eq!(remap(&[1], "a\nb\nc\n", "a\nb\nc\nd\n"), vec![1]);
	}

	#[test]
	fn lines_added_above_shift_marks() {
		assert_eq!(remap(&[1], "a\nb\nc\n", "x\ny\na\nb\nc\n"), vec![3]);
	}

	#[test]
	fn same_line_count_edit_keeps_mark() {
		assert_eq!(remap(&[1], "a\nb\nc\n", "a\nbXYZ\nc\n"), vec![1]);
	}

	#[test]
	fn deleting_the_marked_line_drops_it() {
		assert_eq!(remap(&[1, 2], "a\nb\nc\n", "a\nc\n"), vec![1]);
	}

	#[test]
	fn map_line_shifts_and_clamps() {
		let edits = [LineEdit { start: 2, old_lines: 2, new_lines: 5 }];
		assert_eq!(map_line(&edits, 1), (1, false));
		assert_eq!(map_line(&edits, 3), (3, true));
		assert_eq!(map_line(&edits, 4), (7, false));
		let shrink = [LineEdit { start: 2, old_lines: 3, new_lines: 1 }];
		assert_eq!(map_line(&shrink, 4), (2, true));
		let insert = [LineEdit { start: 2, old_lines: 0, new_lines: 2 }];
		assert_eq!(map_line(&insert, 2), (4, false));
	}

	#[test]
	fn buffer_marks_follow_undo() {
		let mut b = Buffer::new();
		b.insert_str(0, "a\nb\nc\n");
		b.commit_edits();
		b.change_marks = marks(&[1]);
		b.marks_aligned();
		b.insert_str(0, "x\n");
		b.commit_edits();
		b.sync_change_marks();
		assert_eq!(keys(&b.change_marks), vec![2]);
		b.undo();
		b.sync_change_marks();
		assert_eq!(keys(&b.change_marks), vec![1]);
	}

	#[test]
	fn record_saved_clears_marks() {
		let p = std::env::temp_dir().join(format!("dan_marks_{}_save.txt", std::process::id()));
		let mut b = Buffer::new();
		b.insert_str(0, "a\n");
		b.change_marks = marks(&[0]);
		b.marks_aligned();
		b.record_saved("a\n", &p);
		assert!(b.change_marks.is_empty());
	}
}
