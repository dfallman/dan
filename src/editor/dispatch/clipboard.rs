//! Clipboard command handlers.
use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;

use crate::editor::Editor;

/// The most text sent through OSC 52, in bytes: the same cap as Dantty's
/// Seatbelt `pbcopy`.
const OSC52_MAX_BYTES: usize = 1_000_000;

/// Where a copy ended up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ClipboardWrite {
	/// The system clipboard took it.
	System,
	/// Queued for the terminal as OSC 52.
	Terminal,
	/// Only dan's own clipboard has it.
	Internal,
	/// Over the OSC 52 cap, so only dan's own clipboard has it.
	TooLarge,
}

impl ClipboardWrite {
	/// The status line for a copy, given what it says when the copy reached
	/// the clipboard (for example "Copied").
	pub(crate) fn status(self, done: &str) -> String {
		match self {
			ClipboardWrite::System | ClipboardWrite::Terminal => done.to_string(),
			ClipboardWrite::Internal => format!("{done} (clipboard unavailable)"),
			ClipboardWrite::TooLarge => "Too large to copy to the clipboard here".to_string(),
		}
	}
}

impl Editor {
	/// The one copy path: dan's own clipboard always gets the text, then the
	/// system clipboard, then (in the terminal) OSC 52.
	pub(crate) fn set_clipboard(&mut self, text: String) -> ClipboardWrite {
		self.internal_clipboard = text;
		if self.system_clipboard_took() {
			return ClipboardWrite::System;
		}
		if !self.osc52_clipboard {
			return ClipboardWrite::Internal;
		}
		let text = &self.internal_clipboard;
		if text.len() > OSC52_MAX_BYTES {
			return ClipboardWrite::TooLarge;
		}
		let seq = format!("\x1b]52;c;{}\x07", STANDARD.encode(text.as_bytes()));
		self.pending_osc52.push(seq);
		ClipboardWrite::Terminal
	}

	/// Whether the system clipboard now holds `internal_clipboard`. The text
	/// is read back because a sandbox that denies the pasteboard can let
	/// `set_text` report success without anything reaching it.
	fn system_clipboard_took(&mut self) -> bool {
		#[cfg(test)]
		if self.test_system_clipboard_ok {
			return true;
		}
		let text = &self.internal_clipboard;
		let Some(clip) = &mut self.sys_clipboard else {
			return false;
		};
		clip.set_text(text.clone()).is_ok() && clip.get_text().is_ok_and(|got| got == *text)
	}

	pub(crate) fn cmd_copy(&mut self) {
		if let Some(text) = self.get_selected_text() {
			let res = self.set_clipboard(text);
			self.set_status(res.status("Copied"));
		} else {
			// Copy current line if no selection
			let c = self.buffer().cursors.cursor();
			let text = self.buffer().text.line(c.line).to_string();
			let res = self.set_clipboard(text);
			self.set_status(res.status("Copied line"));
		}
	}

	pub(crate) fn cmd_cut(&mut self) {
		if self.has_selection() {
			let res = self.get_selected_text().map(|text| self.set_clipboard(text));
			self.delete_selection_if_active();
			self.set_status(res.unwrap_or(ClipboardWrite::System).status("Cut"));
		} else {
			// Cut current line if no selection. `execute` already did the
			// undo bookkeeping for Cut, which groups like DeleteLine.
			let res = self.delete_line_to_clipboard();
			self.set_status(res.unwrap_or(ClipboardWrite::System).status("Cut line"));
		}
	}

	pub(crate) fn cmd_paste(&mut self) {
		// Skip if this was triggered by a Ctrl+V key event that
		// accompanied a bracketed paste we already handled.
		if self.suppress_next_paste {
			self.suppress_next_paste = false;
			return;
		}

		let mut text = String::new();
		if let Some(clip) = &mut self.sys_clipboard {
			if let Ok(sys_text) = clip.get_text() {
				if !sys_text.is_empty() {
					text = sys_text;
				}
			}
		}
		if text.is_empty() {
			text = self.internal_clipboard.clone();
		}

		if !text.is_empty() {
			self.paste_text(&text);
		}
	}

	/// Insert externally-sourced text into whichever field currently has
	/// focus (document buffer or a prompt). Always sanitizes at the paste
	/// boundary so clipboard content cannot inject terminal escapes.
	pub(crate) fn paste_text(&mut self, text: &str) {
		use crate::editor::mode::Mode;
		use crate::sanitize::sanitize_prompt_paste;

		match self.mode {
			Mode::Editing => {
				self.delete_selection_if_active();
				let pos = self.cursor_char_pos();
				let char_count = self.buffer_mut().insert_paste(pos, text);
				let new_pos = pos + char_count;
				let new_line = self.buffer().text.char_to_line(new_pos);
				let new_col = new_pos - self.buffer().text.line_to_char(new_line);
				self.buffer_mut().cursors.set_cursor(new_line, new_col);
				self.set_status("Pasted");
			}
			Mode::Searching => {
				let clean = sanitize_prompt_paste(text);
				if clean.is_empty() {
					return;
				}
				let mut chars: Vec<char> = self.search_query.chars().collect();
				for ch in clean.chars() {
					chars.insert(self.prompt_cursor, ch);
					self.prompt_cursor += 1;
				}
				self.search_query = chars.into_iter().collect();
				self.refresh_search_matches();
			}
			Mode::GoToLine => {
				let clean = sanitize_prompt_paste(text);
				for ch in clean.chars() {
					self.cmd_go_to_line_insert_char(ch);
				}
			}
			Mode::SaveAs => {
				let clean = sanitize_prompt_paste(text);
				if clean.is_empty() {
					return;
				}
				super::prompts::prompt_insert_str(
					&mut self.save_as_input,
					&mut self.prompt_cursor,
					&clean,
				);
			}
			Mode::ReplacingWith => {
				let clean = sanitize_prompt_paste(text);
				if clean.is_empty() {
					return;
				}
				super::prompts::prompt_insert_str(
					&mut self.replace_with,
					&mut self.prompt_cursor,
					&clean,
				);
			}
			Mode::Palette => {
				let clean = sanitize_prompt_paste(text);
				if clean.is_empty() {
					return;
				}
				self.ensure_project_indexer_started();
				self.palette.insert_str(&clean);
			}
			// Confirm / step dialogs: no text field — ignore.
			Mode::ConfirmQuit
			| Mode::ConfirmOverwrite
			| Mode::ReplacingStep
			| Mode::RecoverSwap
			| Mode::ConfirmExternalConflict => {}
		}
	}
}

#[cfg(test)]
mod tests {
	use crate::buffer::rope::TextRope;
	use crate::editor::commands::Command;
	use crate::editor::Editor;

	/// One line, no trailing newline, cursor at its start, no selection.
	fn editor_with(text: &str) -> Editor {
		let mut e = Editor::new();
		e.buffer_mut().text = TextRope::from_str(text);
		e.buffer_mut().cursors.set_cursor(0, 0);
		e
	}

	fn status(e: &Editor) -> &str {
		e.status_msg.as_deref().unwrap_or("")
	}

	#[test]
	fn copy_without_system_clipboard_queues_osc52() {
		let mut e = editor_with("héllo");
		e.osc52_clipboard = true;
		e.execute(Command::Copy);
		assert_eq!(e.pending_osc52, vec!["\x1b]52;c;aMOpbGxv\x07".to_string()]);
		assert_eq!(e.internal_clipboard, "héllo");
		assert_eq!(status(&e), "Copied line");
	}

	#[test]
	fn copy_selection_without_system_clipboard_queues_osc52() {
		let mut e = editor_with("héllo");
		e.osc52_clipboard = true;
		e.execute(Command::SelectAll);
		e.execute(Command::Copy);
		assert_eq!(e.pending_osc52, vec!["\x1b]52;c;aMOpbGxv\x07".to_string()]);
		assert_eq!(status(&e), "Copied");
	}

	#[test]
	fn copy_with_osc52_off_queues_nothing() {
		let mut e = editor_with("héllo");
		e.execute(Command::Copy);
		assert!(e.pending_osc52.is_empty());
		assert_eq!(e.internal_clipboard, "héllo");
		assert_eq!(status(&e), "Copied line (clipboard unavailable)");
	}

	#[test]
	fn copy_with_working_system_clipboard_queues_nothing() {
		let mut e = editor_with("héllo");
		e.osc52_clipboard = true;
		e.test_system_clipboard_ok = true;
		e.execute(Command::Copy);
		assert!(e.pending_osc52.is_empty());
		assert_eq!(e.internal_clipboard, "héllo");
		assert_eq!(status(&e), "Copied line");
	}

	#[test]
	fn cut_line_queues_osc52() {
		// Command::Cut with no selection goes through the delete-line path in editing.rs.
		let mut e = editor_with("héllo");
		e.osc52_clipboard = true;
		e.execute(Command::Cut);
		assert_eq!(e.pending_osc52, vec!["\x1b]52;c;aMOpbGxv\x07".to_string()]);
		assert_eq!(e.buffer().text.to_string_full(), "");
		assert_eq!(status(&e), "Cut line");
	}

	#[test]
	fn cut_selection_queues_osc52() {
		let mut e = editor_with("héllo");
		e.osc52_clipboard = true;
		e.execute(Command::SelectAll);
		e.execute(Command::Cut);
		assert_eq!(e.pending_osc52, vec!["\x1b]52;c;aMOpbGxv\x07".to_string()]);
		assert_eq!(status(&e), "Cut");
	}

	#[test]
	fn copy_over_cap_queues_nothing_and_says_so() {
		let big = "x".repeat(1_000_001);
		let mut e = editor_with(&big);
		e.osc52_clipboard = true;
		e.execute(Command::Copy);
		assert!(e.pending_osc52.is_empty());
		assert_eq!(e.internal_clipboard, big);
		assert_eq!(status(&e), "Too large to copy to the clipboard here");
	}

	#[test]
	fn copy_at_cap_still_queues() {
		let text = "x".repeat(1_000_000);
		let mut e = editor_with(&text);
		e.osc52_clipboard = true;
		e.execute(Command::Copy);
		assert_eq!(e.pending_osc52.len(), 1);
	}

	#[test]
	fn copy_path_queues_osc52() {
		let mut e = editor_with("x");
		e.osc52_clipboard = true;
		e.buffer_mut().file_path = Some(std::path::PathBuf::from("/nonexistent/dir/é.txt"));
		e.execute(Command::CopyPathAbs);
		assert_eq!(e.internal_clipboard, "/nonexistent/dir/é.txt");
		assert_eq!(e.pending_osc52.len(), 1);
		assert_eq!(status(&e), "Copied: /nonexistent/dir/é.txt");
	}
}
