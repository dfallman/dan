pub mod history;
pub mod rope;
pub mod merge;
pub mod disk;
pub mod marks;
mod apply;

use std::io;
use std::path::{Path, PathBuf};

use self::history::History;
use self::rope::TextRope;

use crate::sanitize::sanitize_paste;

/// Max file size we'll load into memory. Larger files risk OOM-aborting the
/// process — which would lose every other unsaved buffer — so `from_file`
/// refuses them outright (P3-H).
const MAX_FILE_BYTES: u64 = 1024 * 1024 * 1024; // 1 GiB

/// True if a file of `len` bytes is too large to safely load.
fn is_too_large(len: u64) -> bool {
	len > MAX_FILE_BYTES
}

/// Encode `text` as UTF-16 with a leading byte-order mark, in the requested
/// endianness. Used on save for files opened as UTF-16 (P4-N), since
/// encoding_rs only decodes UTF-16.
fn encode_utf16_with_bom(text: &str, little_endian: bool) -> Vec<u8> {
	let mut out = Vec::with_capacity(2 + text.len() * 2);
	out.extend_from_slice(if little_endian { &[0xFF, 0xFE] } else { &[0xFE, 0xFF] });
	for unit in text.encode_utf16() {
		if little_endian {
			out.extend_from_slice(&unit.to_le_bytes());
		} else {
			out.extend_from_slice(&unit.to_be_bytes());
		}
	}
	out
}

/// A text buffer representing a file or scratch document.
pub struct Buffer {
	/// The text content.
	pub text: TextRope,
	/// Edit history for undo/redo.
	pub history: History,
	/// File path (None for scratch buffers).
	pub file_path: Option<PathBuf>,
	/// Whether the buffer has unsaved changes.
	pub dirty: bool,
	/// Monotonic counter incremented on every mutation. Lets async tasks
	/// (e.g. the formatter) detect that the buffer changed underneath them
	/// while they were running.
	pub version: u64,
	/// Soft-wrap layout cache for this buffer (per-line wrap points).
	pub(crate) wrap_cache: crate::editor::layout::WrapCache,
	/// Merged edit hint since the cache last synced (fine-grained invalidation).
	pub(crate) wrap_edit: crate::editor::layout::WrapEditHint,
	/// The detected byte stream character encoding of the document.
	pub encoding: &'static encoding_rs::Encoding,
	/// Path of the `.swp` crash-recovery file for this buffer, if any.
	pub swp_path: Option<PathBuf>,
	/// Held while this buffer edits its file; see `recovery::SwapLock`.
	pub swap_lock: Option<crate::recovery::SwapLock>,
	/// Cursors / selections for this buffer.
	pub cursors: crate::editor::cursor::CursorSet,
	/// Viewport scroll offset (top visible line) for this buffer.
	pub scroll_y: usize,
	/// Viewport visual row scroll offset (for wrap mode sub-line scrolling).
	pub scroll_vrow: usize,
	/// All current matches as (start_char, end_char) pairs.
	pub search_matches: Vec<(usize, usize)>,
	/// Index of the currently-highlighted match.
	pub search_match_idx: usize,
	/// Saved cursor position before entering search (so Esc can restore).
	pub search_saved_cursor: Option<(usize, usize)>,
	/// Last completed search query (persists across search sessions).
	pub last_search_query: String,
	/// Receiver for the result of an in-flight async formatter run for this buffer.
	pub fmt_rx: Option<std::sync::mpsc::Receiver<Result<String, String>>>,
	/// `Buffer::version` captured when the formatter was spawned. On result
	/// arrival, if the buffer's current version differs the result is
	/// discarded — the user typed during the format and the diff would
	/// otherwise misattribute their keystrokes (R3.3).
	pub fmt_baseline_version: Option<u64>,
	/// True while a formatter run is in flight for this buffer.
	pub is_formatting: bool,
	/// PID of the spawned formatter child (0 = none). Used to kill orphans on exit.
	pub fmt_child_pid: Option<std::sync::Arc<std::sync::atomic::AtomicU32>>,
	/// For unpathed buffers, an editor-assigned monotonic sequence number.
	/// `None` (or `Some(1)` if unset) renders as `[Untitled]`; `Some(n)` for
	/// `n > 1` renders as `[Untitled n]`. Loaded-from-file buffers leave this
	/// `None` since they have a real path. The editor assigns the seq when
	/// it constructs the buffer (Editor::new for the startup scratch,
	/// Editor::push_new_untitled for Command::NewBuffer).
	pub untitled_seq: Option<usize>,
	/// Last-known on-disk stamp of `file_path`. `None` = unknown: the next
	/// check reads the file and compares text.
	pub disk_stamp: Option<disk::DiskStamp>,
	/// Exact decoded file content as last seen on disk. `None` = the file
	/// has never been read or written by us (e.g. a new, unsaved path).
	pub disk_text: Option<TextRope>,
	/// Merge base for external changes: the disk state as the buffer sees
	/// it. After a save this is the buffer text, not the saved bytes, so
	/// on-save transforms (trim, CRLF) never look like user edits.
	pub disk_base: Option<TextRope>,
	/// The file was missing at the last check (reported once).
	pub disk_missing: bool,
	/// An unanswered keep-mine / take-theirs conflict from an external change.
	pub pending_conflict: Option<disk::PendingConflict>,
	/// Gutter marks for lines changed on disk, keyed by buffer line.
	pub change_marks: std::collections::BTreeMap<usize, marks::MarkKind>,
	/// Lines highlighted from the command line (`dan +10-16 file`): first
	/// and last, 0-based, inclusive. Kept aligned with edits like
	/// `change_marks`.
	pub highlight: Option<(usize, usize)>,
	/// Text `change_marks` were last aligned to (see `sync_change_marks`).
	pub(crate) marks_text: Option<TextRope>,
	/// `version` when `change_marks` were last aligned.
	pub(crate) marks_version: u64,
}

impl Buffer {
	/// Create an empty buffer.
	pub fn new() -> Self {
		Self {
			text: TextRope::new(),
			history: History::new(),
			file_path: None,
			dirty: false,
			version: 0,
			wrap_cache: crate::editor::layout::WrapCache::default(),
			wrap_edit: crate::editor::layout::WrapEditHint::None,
			encoding: encoding_rs::UTF_8,
			swp_path: None,
			swap_lock: None,
			cursors: crate::editor::cursor::CursorSet::new(),
			scroll_y: 0,
			scroll_vrow: 0,
			search_matches: Vec::new(),
			search_match_idx: 0,
			search_saved_cursor: None,
			last_search_query: String::new(),
			fmt_rx: None,
			fmt_baseline_version: None,
			is_formatting: false,
			fmt_child_pid: None,
			untitled_seq: None,
			disk_stamp: None,
			disk_text: None,
			disk_base: None,
			disk_missing: false,
			pending_conflict: None,
			change_marks: Default::default(),
			highlight: None,
			marks_text: None,
			marks_version: 0,
		}
	}

	/// Create a buffer from a file, returning the Buffer and its sniffed indentation metrics.
	pub fn from_file(path: &Path) -> io::Result<(Self, Option<bool>, Option<usize>)> {
		let (content, encoding) = disk::read_decoded(path)?;
		let disk_stamp = disk::DiskStamp::of(path).ok();

		// --- Smart Indentation Detection ---
		let mut tabs_count = 0;
		let mut spaces_count = 0;
		let mut space_indents = std::collections::HashMap::new();

		for line in content.lines().take(1000) {
			if line.starts_with('\t') {
				tabs_count += 1;
			} else if line.starts_with(' ') {
				let leading_spaces = line.chars().take_while(|&c| c == ' ').count();
				if leading_spaces > 0 {
					spaces_count += 1;
					*space_indents.entry(leading_spaces).or_insert(0) += 1;
				}
			}
		}

		let mut expand_tab = None;
		let mut tab_width = None;

		if tabs_count > spaces_count {
			expand_tab = Some(false);
		} else if spaces_count > tabs_count {
			expand_tab = Some(true);
			// Find majority vote among valid structural sizes
			let mut best_size = None;
			let mut max_votes = 0;
			for step in [2, 3, 4, 8] {
				let votes = *space_indents.get(&step).unwrap_or(&0);
				if votes > max_votes {
					max_votes = votes;
					best_size = Some(step);
				}
			}
			if let Some(w) = best_size {
				tab_width = Some(w);
			}
		}

		let text = TextRope::from_str(&content);
		let buffer = Self {
			text: text.clone(),
			history: History::new(),
			file_path: Some(crate::utils::absolute_path(path)),
			dirty: false,
			version: 0,
			wrap_cache: crate::editor::layout::WrapCache::default(),
			wrap_edit: crate::editor::layout::WrapEditHint::None,
			encoding,
			swp_path: None,
			swap_lock: None,
			cursors: crate::editor::cursor::CursorSet::new(),
			scroll_y: 0,
			scroll_vrow: 0,
			search_matches: Vec::new(),
			search_match_idx: 0,
			search_saved_cursor: None,
			last_search_query: String::new(),
			fmt_rx: None,
			fmt_baseline_version: None,
			is_formatting: false,
			fmt_child_pid: None,
			untitled_seq: None,
			disk_stamp,
			disk_text: Some(text.clone()),
			disk_base: Some(text),
			disk_missing: false,
			pending_conflict: None,
			change_marks: Default::default(),
			highlight: None,
			marks_text: None,
			marks_version: 0,
		};

		Ok((buffer, expand_tab, tab_width))
	}

	/// Materialise the buffer text and apply on-save transforms
	/// (trim trailing whitespace, line-ending conversion).
	pub fn prepare_save_text(&self, config: &crate::config::Config) -> String {
		let mut text = self.text.to_string_full();

		if config.trim_trailing_whitespace.unwrap_or(false) {
			let mut processed = String::with_capacity(text.len());
			for mut line in text.split_inclusive('\n') {
				let has_nl = line.ends_with('\n');
				let has_cr = line.ends_with("\r\n");
				if has_nl {
					line = if has_cr {
						&line[..line.len() - 2]
					} else {
						&line[..line.len() - 1]
					};
				}
				processed.push_str(line.trim_end_matches([' ', '\t']));
				if has_cr {
					processed.push_str("\r\n");
				} else if has_nl {
					processed.push('\n');
				}
			}
			text = processed;
		}

		if let Some(ref eol) = config.end_of_line {
			let is_crlf = eol.to_lowercase() == "crlf";
			text = text.replace("\r\n", "\n");
			if is_crlf {
				text = text.replace('\n', "\r\n");
			}
		}

		text
	}

	/// After a successful write of `saved` to `path`: remember it as the
	/// on-disk state so our own save is never mistaken for an external edit.
	pub(crate) fn record_saved(&mut self, saved: &str, path: &Path) {
		self.disk_stamp = disk::DiskStamp::of(path).ok();
		self.disk_text = Some(if self.text.eq_str(saved) {
			self.text.clone()
		} else {
			TextRope::from_str(saved)
		});
		self.disk_base = Some(self.text.clone());
		self.disk_missing = false;
		self.pending_conflict = None;
		self.clear_change_marks();
	}

	/// Encode `text` using this buffer's stored encoding. Refuses if the
	/// encoding cannot losslessly represent every character — silently
	/// substituting `?` (encoding_rs's default) would corrupt the user's
	/// file (D4.5).
	fn encode_for_save(&self, text: &str) -> io::Result<Vec<u8>> {
		// encoding_rs is decode-only for UTF-16 (its `encode` silently falls
		// back to UTF-8). Encode UTF-16 by hand so a UTF-16 file opened via its
		// BOM round-trips faithfully instead of being re-encoded to UTF-8 (P4-N).
		if self.encoding == encoding_rs::UTF_16LE {
			return Ok(encode_utf16_with_bom(text, true));
		}
		if self.encoding == encoding_rs::UTF_16BE {
			return Ok(encode_utf16_with_bom(text, false));
		}

		let (encoded_bytes, _, had_unmappable) = self.encoding.encode(text);
		if had_unmappable {
			return Err(io::Error::new(
				io::ErrorKind::InvalidData,
				format!(
					"Save aborted: file contains characters that cannot be represented in {}. \
					 Use Save As to write a UTF-8 copy.",
					self.encoding.name()
				),
			));
		}
		Ok(encoded_bytes.into_owned())
	}

	/// Save the buffer to its current file path. Uses temp-file + rename so
	/// a partial write (disk-full, crash, kill mid-write) cannot corrupt the
	/// on-disk file.
	pub fn save(&mut self, config: &crate::config::Config) -> io::Result<()> {
		if let Some(path) = self.file_path.clone() {
			let text = self.prepare_save_text(config);
			let encoded_bytes = self.encode_for_save(&text)?;
			crate::atomic_io::write(&path, &encoded_bytes)?;
			self.record_saved(&text, &path);

			if let Some(ref swp) = self.swp_path {
				crate::recovery::cleanup_swap(swp);
			}

			self.dirty = false;
			Ok(())
		} else {
			Err(io::Error::other(
				"No file path set for this buffer",
			))
		}
	}

	/// Point crash recovery at `path`: release any previous lock, take this
	/// file's lock, and adopt its swap. If another running dan holds the
	/// lock, the buffer runs without a swap (touching that instance's would
	/// clobber or delete its recovery data) and the holder's PID is returned.
	pub fn claim_swap(&mut self, path: &Path) -> Option<u32> {
		self.swap_lock = None;
		match crate::recovery::lock_file(path) {
			crate::recovery::LockOutcome::HeldBy(pid) => {
				self.swp_path = None;
				Some(pid)
			}
			crate::recovery::LockOutcome::Acquired(lock) => {
				self.swap_lock = lock;
				self.swp_path = Some(crate::recovery::get_swap_path(path));
				None
			}
		}
	}

	/// Save the buffer to a specific path (Save As). Uses the same atomic
	/// temp+rename strategy as `save`.
	pub fn save_to(&mut self, path: &Path, config: &crate::config::Config) -> io::Result<()> {
		let text = self.prepare_save_text(config);
		let encoded_bytes = self.encode_for_save(&text)?;
		crate::atomic_io::write(path, &encoded_bytes)?;
		self.record_saved(&text, path);

		// Drop the swap from this buffer's previous identity (a different file,
		// or an untitled crash-dump path) before adopting the new one.
		if let Some(ref swp) = self.swp_path {
			crate::recovery::cleanup_swap(swp);
		}
		self.file_path = Some(crate::utils::absolute_path(path));
		// Adopt a swap path keyed to the new file so autosave / crash recovery
		// keeps covering this buffer after Save-As (P0-1).
		self.claim_swap(path);

		self.dirty = false;
		Ok(())
	}

	/// Number of lines in the buffer.
	pub fn line_count(&self) -> usize {
		self.text.len_lines()
	}

	/// Get the display name for this buffer. Pathed buffers return the file
	/// basename; unpathed buffers return `[Untitled]` (or `[Untitled n]` when
	/// `untitled_seq` is `Some(n)` with `n > 1`) so multiple new buffers can
	/// be told apart.
	pub fn display_name(&self) -> String {
		self.file_path
			.as_ref()
			.and_then(|p| p.file_name())
			.map(|n| n.to_string_lossy().to_string())
			.unwrap_or_else(|| self.untitled_label())
	}

	/// Get the full path representation for this buffer. Same suffix rule as
	/// `display_name` for unpathed buffers.
	/// `$HOME` is shown as `~` to keep the (absolute) path short.
	pub fn full_path_display(&self) -> String {
		self.file_path
			.as_ref()
			.map(|p| match dirs::home_dir().and_then(|h| p.strip_prefix(h).ok().map(Path::to_path_buf)) {
				Some(rest) => Path::new("~").join(rest).display().to_string(),
				None => p.display().to_string(),
			})
			.unwrap_or_else(|| self.untitled_label())
	}

	fn untitled_label(&self) -> String {
		match self.untitled_seq {
			Some(n) if n > 1 => format!("[Untitled {}]", n),
			_ => "[Untitled]".to_string(),
		}
	}

	// -- Edit operations with history tracking --

	pub(crate) fn note_wrap_edit(&mut self, hint: crate::editor::layout::WrapEditHint) {
		self.wrap_edit = self.wrap_edit.merge(hint);
	}

	/// Insert a character at a char position.
	pub fn insert_char(&mut self, pos: usize, ch: char) {
		self.history.start_group(&self.text);
		let pos = pos.min(self.text.len_chars());
		let line = self.text.char_to_line(pos);
		if ch == '\n' || ch == '\r' {
			self.note_wrap_edit(crate::editor::layout::WrapEditHint::From(line));
		} else {
			self.note_wrap_edit(crate::editor::layout::WrapEditHint::Line(line));
		}
		self.text.insert_char(pos, ch);
		self.mark_mutated();
	}

	/// Insert a string at a char position. The bytes are stored verbatim;
	/// terminal-injection sanitization is a render-layer concern (see
	/// `crate::sanitize` and `ScreenBuffer::put_char`). Callers handling
	/// untrusted external content (paste, drop) must use `insert_paste` instead.
	pub fn insert_str(&mut self, pos: usize, s: &str) {
		self.history.start_group(&self.text);
		let pos = pos.min(self.text.len_chars());
		let line = self.text.char_to_line(pos);
		if s.as_bytes().iter().any(|&b| b == b'\n' || b == b'\r') {
			self.note_wrap_edit(crate::editor::layout::WrapEditHint::From(line));
		} else {
			self.note_wrap_edit(crate::editor::layout::WrapEditHint::Line(line));
		}
		self.text.insert_str(pos, s);
		self.mark_mutated();
	}

	/// Insert externally-sourced text at a char position, sanitizing
	/// terminal-injection vectors before storage. Use this only at paste/drop
	/// entry points; never for buffer-internal text movement. Returns the
	/// number of chars actually inserted (after sanitization).
	pub fn insert_paste(&mut self, pos: usize, s: &str) -> usize {
		let clean = normalize_paste_newlines(&sanitize_paste(s));
		let char_count = clean.chars().count();
		self.history.start_group(&self.text);
		let pos = pos.min(self.text.len_chars());
		let line = self.text.char_to_line(pos);
		if clean.as_bytes().iter().any(|&b| b == b'\n' || b == b'\r') {
			self.note_wrap_edit(crate::editor::layout::WrapEditHint::From(line));
		} else {
			self.note_wrap_edit(crate::editor::layout::WrapEditHint::Line(line));
		}
		self.text.insert_str(pos, &clean);
		self.mark_mutated();
		char_count
	}

	/// Delete a single character at a char position.
	pub fn delete_char(&mut self, pos: usize) {
		if pos < self.text.len_chars() {
			self.history.start_group(&self.text);
			let ch = self.text.char_at(pos);
			let line = self.text.char_to_line(pos);
			if ch == '\n' || ch == '\r' {
				self.note_wrap_edit(crate::editor::layout::WrapEditHint::From(line));
			} else {
				self.note_wrap_edit(crate::editor::layout::WrapEditHint::Line(line));
			}
			self.text.remove(pos..pos + 1);
			self.mark_mutated();
		}
	}

	/// Delete a range of characters.
	pub fn delete_range(&mut self, start: usize, end: usize) {
		if start < end && end <= self.text.len_chars() {
			self.history.start_group(&self.text);
			let start_line = self.text.char_to_line(start);
			let end_line = self.text.char_to_line(end - 1);
			if start_line != end_line {
				self.note_wrap_edit(crate::editor::layout::WrapEditHint::From(start_line));
			} else {
				self.note_wrap_edit(crate::editor::layout::WrapEditHint::Line(start_line));
			}
			self.text.remove(start..end);
			self.mark_mutated();
		}
	}

	/// Replace the entire buffer text in one undo group. Prefer this over
	/// `delete_range(0, len) + insert_str(0, …)` for whole-document transforms
	/// so the new content can be built with `RopeBuilder` / `TextRope::from_builder`
	/// without an intermediate full-document `String`.
	pub fn replace_text(&mut self, new: crate::buffer::rope::TextRope) {
		self.history.start_group(&self.text);
		self.note_wrap_edit(crate::editor::layout::WrapEditHint::All);
		self.text.replace_with(new);
		self.mark_mutated();
	}

	/// Commit pending edits as an undo group.
	pub fn commit_edits(&mut self) {
		self.history.commit();
	}

	/// Length of a line excluding its trailing newline.
	fn line_len_no_newline(&self, line: usize) -> usize {
		let len = self.text.line_len_chars(line);
		if len > 0 {
			let start = self.text.line_to_char(line);
			if self.text.char_at(start + len - 1) == '\n' {
				return len - 1;
			}
		}
		len
	}

	/// Clamp this buffer's cursors (head + anchor) so they never point past the
	/// end of the document. Required after any operation that can shrink the
	/// buffer — including the async formatter applying a result with fewer lines
	/// than the buffer had. Without it a stale cursor reaches `line_slice` and
	/// panics ("index past end of Rope"). Operates on the buffer itself so it
	/// works for buffers that are not the editor's active one.
	pub(crate) fn clamp_cursors(&mut self) {
		let max_line = self.text.len_lines().saturating_sub(1);

		// Cursor is Copy: read both endpoints out, clamp against the text, then
		// write them back — avoids borrowing `self.text` and `self.cursors` at once.
		let mut head = self.cursors.primary().head;
		if head.line > max_line {
			head.line = max_line;
		}
		let head_len = self.line_len_no_newline(head.line);
		if head.col > head_len {
			head.set_col(head_len);
		}

		let mut anchor = self.cursors.primary().anchor;
		if anchor.line > max_line {
			anchor.line = max_line;
		}
		let anchor_len = self.line_len_no_newline(anchor.line);
		if anchor.col > anchor_len {
			anchor.set_col(anchor_len);
		}

		let sel = self.cursors.primary_mut();
		sel.head = head;
		sel.anchor = anchor;
	}

	/// Undo the last edit group.
	pub fn undo(&mut self) {
		if let Some(restored) = self.history.undo(self.text.clone()) {
			self.note_wrap_edit(crate::editor::layout::WrapEditHint::All);
			self.text = restored;
			self.mark_mutated();
		}
	}

	/// Redo the last undone edit group.
	pub fn redo(&mut self) {
		if let Some(restored) = self.history.redo(self.text.clone()) {
			self.note_wrap_edit(crate::editor::layout::WrapEditHint::All);
			self.text = restored;
			self.mark_mutated();
		}
	}

	/// Sync the soft-wrap cache with edits since the last sync.
	pub(crate) fn sync_wrap_cache(&mut self) {
		let version = self.version;
		let hint = std::mem::take(&mut self.wrap_edit);
		self.wrap_cache.apply_edit(version, hint);
	}

	/// Mark a content mutation: bumps the dirty flag and the version
	/// counter. Centralised so async tasks can detect "buffer changed
	/// underneath me" via `Buffer::version`. Crate-public for call sites
	/// that mutate `self.text` directly (e.g. line-swap in `editing.rs`).
	#[inline]
	pub(crate) fn mark_mutated(&mut self) {
		self.dirty = true;
		self.version = self.version.wrapping_add(1);
	}
}

/// Convert every line break in pasted text to `\n`, the same break Enter
/// inserts. Terminals send bracketed-paste newlines as bare `\r`, and web
/// clipboards can carry `\r\n` or U+2028/U+2029. Ropey counts all of these
/// as line breaks, so without this a paste looks right in dan but saves as
/// one line for every other tool.
fn normalize_paste_newlines(s: &str) -> String {
	let mut out = String::with_capacity(s.len());
	let mut chars = s.chars().peekable();
	while let Some(ch) = chars.next() {
		match ch {
			'\r' => {
				if chars.peek() == Some(&'\n') {
					chars.next();
				}
				out.push('\n');
			}
			'\u{2028}' | '\u{2029}' => out.push('\n'),
			_ => out.push(ch),
		}
	}
	out
}

impl Default for Buffer {
	fn default() -> Self {
		Self::new()
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn rejects_files_over_size_cap() {
		// P3-H: loading a multi-GB file can OOM-abort the process and lose every
		// other unsaved buffer. from_file refuses anything over the cap.
		assert!(!is_too_large(0));
		assert!(!is_too_large(MAX_FILE_BYTES));
		assert!(is_too_large(MAX_FILE_BYTES + 1));
	}

	#[test]
	fn opens_and_round_trips_utf16le_with_bom() {
		// P4-N: a UTF-16 file is full of NUL bytes for ASCII content and was
		// wrongly rejected by the NUL binary heuristic. It must open and, on
		// save, round-trip to the same bytes (no silent re-encode to UTF-8).
		let mut tmp = std::env::temp_dir();
		tmp.push(format!("dan_p4n_{}.txt", std::process::id()));
		let mut bytes = vec![0xFF, 0xFE]; // UTF-16LE BOM
		for u in "hi".encode_utf16() {
			bytes.extend_from_slice(&u.to_le_bytes());
		}
		std::fs::write(&tmp, &bytes).unwrap();

		let (buf, _, _) = Buffer::from_file(&tmp).unwrap();
		assert_eq!(buf.text.to_string_full(), "hi");
		assert_eq!(buf.encoding, encoding_rs::UTF_16LE);

		let cfg = crate::config::Config::default();
		let out = buf.encode_for_save(&buf.prepare_save_text(&cfg)).unwrap();
		assert_eq!(out, bytes, "UTF-16LE save must round-trip BOM + code units");
		std::fs::remove_file(&tmp).ok();
	}

	fn temp_path(name: &str) -> std::path::PathBuf {
		let mut p = std::env::temp_dir();
		p.push(format!("dan_disk_{}_{}", std::process::id(), name));
		p
	}

	#[test]
	fn from_file_records_disk_state() {
		let p = temp_path("record.txt");
		std::fs::write(&p, "one\ntwo\n").unwrap();
		let (buf, _, _) = Buffer::from_file(&p).unwrap();
		assert!(buf.disk_base.as_ref().unwrap().eq_str("one\ntwo\n"));
		assert_eq!(buf.disk_stamp, Some(disk::DiskStamp::of(&p).unwrap()));
		assert!(!buf.disk_missing);
		std::fs::remove_file(&p).ok();
	}

	#[test]
	fn save_updates_disk_state() {
		let p = temp_path("save.txt");
		std::fs::write(&p, "one\n").unwrap();
		let (mut buf, _, _) = Buffer::from_file(&p).unwrap();
		buf.insert_str(0, "zero\n");
		buf.save(&crate::config::Config::default()).unwrap();
		assert!(buf.disk_base.as_ref().unwrap().eq_str("zero\none\n"));
		assert_eq!(buf.disk_stamp, Some(disk::DiskStamp::of(&p).unwrap()));
		std::fs::remove_file(&p).ok();
	}

	#[test]
	fn read_decoded_rejects_binary() {
		let p = temp_path("bin.dat");
		std::fs::write(&p, b"ab\0cd").unwrap();
		let err = disk::read_decoded(&p).unwrap_err();
		assert_eq!(err.kind(), io::ErrorKind::InvalidData);
		std::fs::remove_file(&p).ok();
	}

	#[test]
	fn disk_stamp_changes_with_size() {
		let p = temp_path("stamp.txt");
		std::fs::write(&p, "a").unwrap();
		let before = disk::DiskStamp::of(&p).unwrap();
		std::fs::write(&p, "ab").unwrap();
		assert_ne!(before, disk::DiskStamp::of(&p).unwrap());
		std::fs::remove_file(&p).ok();
	}

	#[test]
	fn insert_str_preserves_c0_bytes() {
		// D4.8 regression: storage layer must not silently sanitize.
		// `insert_str` is the literal-insert API and must round-trip every byte.
		let mut b = Buffer::new();
		b.insert_str(0, "before\x01after");
		assert_eq!(b.text.to_string_full(), "before\x01after");
	}

	#[test]
	fn insert_str_preserves_esc_byte() {
		let mut b = Buffer::new();
		b.insert_str(0, "x\x1by");
		assert_eq!(b.text.to_string_full(), "x\x1by");
	}

	#[test]
	fn insert_paste_sanitizes_esc() {
		// `insert_paste` is the only API that mutates external content.
		let mut b = Buffer::new();
		let n = b.insert_paste(0, "x\x1by");
		assert_eq!(n, 3);
		// ESC becomes '^' per sanitize.rs; the contract is "no ESC in storage".
		assert!(!b.text.to_string_full().contains('\x1b'));
	}

	#[test]
	fn insert_paste_normalizes_bare_cr_to_lf() {
		// Terminals deliver bracketed-paste newlines as bare `\r`. Ropey treats
		// `\r` as a line break, so the paste *looked* multi-line but saved as
		// one line everywhere else; Enter at a line start then produced an
		// invisible `\r\n` pair.
		let mut b = Buffer::new();
		b.insert_paste(0, "fn a() {\r\tx\r}\r");
		assert_eq!(b.text.to_string_full(), "fn a() {\n\tx\n}\n");
	}

	#[test]
	fn insert_paste_normalizes_crlf_and_unicode_breaks() {
		let mut b = Buffer::new();
		let n = b.insert_paste(0, "a\r\nb\u{2028}c\u{2029}d");
		assert_eq!(b.text.to_string_full(), "a\nb\nc\nd");
		assert_eq!(n, 7);
	}

	#[test]
	fn version_increments_on_each_mutation() {
		// R3.3 regression: the formatter race detector relies on every
		// mutation bumping `Buffer::version`.
		let mut b = Buffer::new();
		assert_eq!(b.version, 0);

		b.insert_str(0, "hello");
		assert_eq!(b.version, 1);

		b.insert_char(5, '!');
		assert_eq!(b.version, 2);

		b.insert_paste(0, "x");
		assert_eq!(b.version, 3);

		b.delete_char(0);
		assert_eq!(b.version, 4);

		b.delete_range(0, 1);
		assert_eq!(b.version, 5);
	}

	#[test]
	fn wrap_cache_invalidates_only_edited_line() {
		use crate::editor::layout::WrapOptions;
		let mut b = Buffer::new();
		b.insert_str(0, &format!("{}\n{}\n", "a".repeat(30), "b".repeat(30)));
		b.sync_wrap_cache();
		let opts = WrapOptions::new(4, 10);
		let line0 = b.text.line(0);
		let line1 = b.text.line(1);
		let _ = b.wrap_cache.wrap_points_cached(0, &line0, opts);
		let _ = b.wrap_cache.wrap_points_cached(1, &line1, opts);
		assert!(b.wrap_cache.lines_cached(0));
		assert!(b.wrap_cache.lines_cached(1));

		// Edit line 0 only — line 1 cache must survive sync.
		b.insert_char(0, 'X');
		b.sync_wrap_cache();
		assert!(!b.wrap_cache.lines_cached(0));
		assert!(b.wrap_cache.lines_cached(1));
	}

	#[test]
	fn save_refuses_when_encoding_cannot_represent_content() {
		// D4.5 regression: encoding_rs replaces unmappable chars with '?'
		// silently. We must refuse the save instead.
		let mut b = Buffer::new();
		b.encoding = encoding_rs::WINDOWS_1252;
		let mut tmp = std::env::temp_dir();
		tmp.push(format!("dan_d45_test_{}.txt", std::process::id()));
		b.file_path = Some(tmp.clone());

		// '🌍' is not representable in Windows-1252.
		b.insert_str(0, "hello 🌍");

		let cfg = crate::config::Config::default();
		let result = b.save(&cfg);
		assert!(result.is_err(), "save should refuse unmappable chars");
		assert!(!tmp.exists(), "no file should be written when save refuses");
	}

	#[test]
	fn save_to_sets_swap_path() {
		// P0-1: after Save-As a buffer must get a swp_path so autosave / crash
		// recovery covers it (previously only open_file ever set swp_path).
		let mut b = Buffer::new();
		b.insert_str(0, "hello");
		let mut tmp = std::env::temp_dir();
		tmp.push(format!("dan_p01_saveto_{}.txt", std::process::id()));
		let cfg = crate::config::Config::default();
		b.save_to(&tmp, &cfg).unwrap();
		assert_eq!(b.swp_path, Some(crate::recovery::get_swap_path(&tmp)));
		std::fs::remove_file(&tmp).ok();
		if let Some(swp) = &b.swp_path {
			std::fs::remove_file(swp).ok();
		}
	}

	#[test]
	fn save_succeeds_when_encoding_can_represent_content() {
		let mut b = Buffer::new();
		b.encoding = encoding_rs::WINDOWS_1252;
		let mut tmp = std::env::temp_dir();
		tmp.push(format!("dan_d45_ok_{}.txt", std::process::id()));
		b.file_path = Some(tmp.clone());
		b.insert_str(0, "hello world");

		let cfg = crate::config::Config::default();
		assert!(b.save(&cfg).is_ok());
		let written = std::fs::read(&tmp).unwrap();
		assert_eq!(written, b"hello world");
		std::fs::remove_file(&tmp).unwrap();
	}

	#[test]
	fn version_unchanged_by_non_mutating_calls() {
		let mut b = Buffer::new();
		b.insert_str(0, "abc");
		let v = b.version;

		// Reading text should not bump version.
		let _ = b.text.to_string_full();
		let _ = b.line_count();
		let _ = b.display_name();
		assert_eq!(b.version, v);

		// Out-of-range deletes are silent no-ops; version must not bump.
		b.delete_char(999);
		b.delete_range(50, 60);
		assert_eq!(b.version, v);
	}
}
