//! Command dispatch — `Editor::execute` and domain handlers.
//!
//! Split from a single match into domain modules (motion, editing, clipboard,
//! search, replace, prompts, file, palette_buffers, toggles, transforms).

mod clipboard;
mod editing;
mod file;
mod motion;
mod mouse;
mod palette_buffers;
pub(super) mod prompts;
mod replace;
mod search;
mod toggles;
mod transforms;

use crate::editor::external::Resolution;
use super::commands::{Command, EditAction};
use super::Editor;

impl Editor {
	/// Execute a command.
	pub fn execute(&mut self, cmd: Command) {
		// Paste into a prompt (search, palette, go-to-line) fills the prompt,
		// not the document, so a read-only view still allows it.
		let prompt_paste = matches!(cmd, Command::Paste | Command::InsertString(_))
			&& self.mode != super::mode::Mode::Editing;
		if self.read_only && cmd.is_edit() && !prompt_paste {
			self.set_status("Read-only");
			return;
		}

		let action = match &cmd {
			Command::InsertChar(ch) if ch.is_whitespace() || ch.is_ascii_punctuation() => EditAction::Whitespace,
			Command::InsertChar(_) | Command::InsertTab | Command::Paste | Command::Dedent | Command::InsertString(_) => EditAction::Insert,
			Command::InsertNewline => EditAction::Whitespace,
			Command::DeleteBackward | Command::DeleteForward | Command::DeleteLine | Command::Cut => EditAction::Delete,
			_ => EditAction::Other,
		};

		if action != self.last_edit_action || action == EditAction::Other {
			self.buffer_mut().commit_edits();
		}
		self.last_edit_action = action;

		// Wheel / Ctrl+↑↓ pan pins the viewport so render won't yank back to
		// the selection head. Any other real command (including Shift+arrow
		// select) clears the pin so the cursor stays visible again. Noop is
		// ignored so release/noise events don't accidentally unpin.
		match cmd {
			Command::ScrollViewportUp | Command::ScrollViewportDown => {
				self.pin_viewport = true;
			}
			// Hover is noise too: it must not unpin a wheel-panned viewport.
			// Nor does Esc, which sends ClearHighlight on every press.
			Command::Noop | Command::MouseMove { .. } | Command::ClearHighlight => {}
			_ => {
				self.pin_viewport = false;
			}
		}

		match cmd {
			Command::MoveLeft => self.cmd_move_left(),
			Command::MoveRight => self.cmd_move_right(),
			Command::MoveUp => self.cmd_move_up(),
			Command::MoveDown => self.cmd_move_down(),
			Command::MoveLineStart => self.cmd_move_line_start(),
			Command::MoveLineEnd => self.cmd_move_line_end(),
			Command::MoveLogicalLineStart => self.cmd_move_logical_line_start(),
			Command::MoveLogicalLineEnd => self.cmd_move_logical_line_end(),
			Command::MoveWordForward => self.cmd_move_word_forward(),
			Command::MoveWordBackward => self.cmd_move_word_backward(),
			Command::SwapLineUp => self.cmd_swap_line_up(),
			Command::SwapLineDown => self.cmd_swap_line_down(),
			Command::MoveBufferTop => self.cmd_move_buffer_top(),
			Command::MoveBufferBottom => self.cmd_move_buffer_bottom(),
			Command::PageUp => self.cmd_page_up(),
			Command::PageDown => self.cmd_page_down(),
			Command::ScrollViewportUp => self.cmd_scroll_viewport_up(),
			Command::ScrollViewportDown => self.cmd_scroll_viewport_down(),
			Command::MoveFastUp => self.cmd_move_fast_up(),
			Command::MoveFastDown => self.cmd_move_fast_down(),
			Command::SelectLeft => self.cmd_select_left(),
			Command::SelectRight => self.cmd_select_right(),
			Command::SelectUp => self.cmd_select_up(),
			Command::SelectDown => self.cmd_select_down(),
			Command::SelectWordForward => self.cmd_select_word_forward(),
			Command::SelectWordBackward => self.cmd_select_word_backward(),
			Command::SelectLineStart => self.cmd_select_line_start(),
			Command::SelectLineEnd => self.cmd_select_line_end(),
			Command::SelectLogicalLineStart => self.cmd_select_logical_line_start(),
			Command::SelectLogicalLineEnd => self.cmd_select_logical_line_end(),
			Command::SelectAll => self.cmd_select_all(),
			Command::MouseDown { col, row, extend } => self.cmd_mouse_down(col, row, extend),
			Command::MouseDrag { col, row } => self.cmd_mouse_drag(col, row),
			Command::MouseUp { col, row } => self.cmd_mouse_up(col, row),
			Command::MouseMove { col, row } => self.cmd_mouse_move(col, row),
			Command::InsertChar(ch) => self.cmd_insert_char(ch),
			Command::InsertString(s) => self.cmd_insert_string(s),
			Command::InsertNewline => self.cmd_insert_newline(),
			Command::InsertTab => self.cmd_insert_tab(),
			Command::Dedent => self.cmd_dedent(),
			Command::DeleteBackward => self.cmd_delete_backward(),
			Command::DeleteForward => self.cmd_delete_forward(),
			Command::DeleteLine => self.cmd_delete_line(),
			Command::DuplicateLineOrSelection => self.cmd_duplicate_line_or_selection(),
			Command::Undo => self.cmd_undo(),
			Command::Redo => self.cmd_redo(),
			Command::Copy => self.cmd_copy(),
			Command::Cut => self.cmd_cut(),
			Command::Paste => self.cmd_paste(),
			Command::SearchForward => self.cmd_search_forward(),
			Command::SearchInsertChar(ch) => self.cmd_search_insert_char(ch),
			Command::SearchDeleteChar => self.cmd_search_delete_char(),
			Command::SearchConfirm => self.cmd_search_confirm(),
			Command::SearchCancel => self.cmd_search_cancel(),
			Command::SearchConvertToReplace => self.cmd_search_convert_to_replace(),
			Command::SearchNext => self.cmd_search_next(),
			Command::SearchPrev => self.cmd_search_prev(),
			Command::ReplaceInsertChar(ch) => self.cmd_replace_insert_char(ch),
			Command::ReplaceDeleteChar => self.cmd_replace_delete_char(),
			Command::ReplaceWithConfirm => self.cmd_replace_with_confirm(),
			Command::ReplaceActionYes => self.cmd_replace_action_yes(),
			Command::ReplaceActionNo => self.cmd_replace_action_no(),
			Command::ReplaceActionAll => self.cmd_replace_action_all(),
			Command::ReplaceCancel => self.cmd_replace_cancel(),
			Command::GoToLineOpen => self.cmd_go_to_line_open(),
			Command::GoToLineInsertChar(ch) => self.cmd_go_to_line_insert_char(ch),
			Command::GoToLineDeleteChar => self.cmd_go_to_line_delete_char(),
			Command::GoToLineConfirm => self.cmd_go_to_line_confirm(),
			Command::GoToLineCancel => self.cmd_go_to_line_cancel(),
			Command::SaveAsOpen => self.cmd_save_as_open(),
			Command::SaveAsInsertChar(ch) => self.cmd_save_as_insert_char(ch),
			Command::SaveAsDeleteChar => self.cmd_save_as_delete_char(),
			Command::PromptCursorLeft => self.cmd_prompt_cursor_left(),
			Command::PromptCursorRight => self.cmd_prompt_cursor_right(),
			Command::SaveAsConfirm => self.cmd_save_as_confirm(),
			Command::SaveAsCancel => self.cmd_save_as_cancel(),
			Command::ConfirmOverwrite => self.cmd_confirm_overwrite(),
			Command::CancelOverwrite => self.cmd_cancel_overwrite(),
			Command::Save => self.cmd_save(),
			Command::Quit => self.cmd_quit(),
			Command::ForceQuit => self.cmd_force_quit(),
			Command::ForceQuitAll => self.cmd_force_quit_all(),
			Command::SaveAndQuit => self.cmd_save_and_quit(),
			Command::CancelQuit => self.cmd_cancel_quit(),
			Command::RecoverSwapAccept => self.cmd_recover_swap_accept(),
			Command::RecoverSwapDecline => self.cmd_recover_swap_decline(),
			Command::RecoverSwapLater => self.cmd_recover_swap_later(),
			Command::ExternalKeepMine => self.cmd_external_resolve(Resolution::Mine),
			Command::ExternalTakeTheirs => self.cmd_external_resolve(Resolution::Theirs),
			Command::ExternalDecideLater => self.cmd_external_resolve(Resolution::Later),
			Command::CopyPathAbs => self.cmd_copy_path_abs(),
			Command::CopyPathRel => self.cmd_copy_path_rel(),
			Command::RevealInFinder => self.cmd_reveal_in_finder(),
			Command::OpenContainingFolder => self.cmd_open_containing_folder(),
			Command::ShowBufferInfo => self.cmd_show_buffer_info(),
			Command::ClearChangeMarks => self.cmd_clear_change_marks(),
			Command::ClearHighlight => self.cmd_clear_highlight(),
			Command::PaletteOpen => self.cmd_palette_open(),
			Command::PaletteCancel => self.cmd_palette_cancel(),
			Command::PaletteInsertChar(ch) => self.cmd_palette_insert_char(ch),
			Command::PaletteDeleteChar => self.cmd_palette_delete_char(),
			Command::PaletteUp => self.cmd_palette_up(),
			Command::PaletteDown => self.cmd_palette_down(),
			Command::PalettePageUp => self.cmd_palette_page_up(),
			Command::PalettePageDown => self.cmd_palette_page_down(),
			Command::PaletteConfirm => self.cmd_palette_confirm(),
			Command::PaletteClick { col, row } => self.cmd_palette_click(col, row),
			Command::PaletteCloseBuffer => self.cmd_palette_close_buffer(),
			Command::PaletteClosePromptSave => self.cmd_palette_close_prompt_save(),
			Command::PaletteClosePromptDiscard => self.cmd_palette_close_prompt_discard(),
			Command::PaletteClosePromptCancel => self.cmd_palette_close_prompt_cancel(),
			Command::NewBuffer => self.cmd_new_buffer(),
			Command::OpenFilePicker => self.cmd_open_file_picker(),
			Command::ReloadBuffer => self.cmd_reload_buffer(),
			Command::CloseBuffer => self.cmd_close_buffer(),
			Command::CloseOthers => self.cmd_close_others(),
			Command::CloseAll => self.cmd_close_all(),
			Command::SaveAll => self.cmd_save_all(),
			Command::ShowRecentFiles => self.cmd_show_recent_files(),
			Command::ToggleHelp => self.cmd_toggle_help(),
			Command::ToggleWrap => self.cmd_toggle_wrap(),
			Command::ToggleWhitespace => self.cmd_toggle_whitespace(),
			Command::FormatDocument => self.cmd_format_document(),
			Command::ToggleComment => self.cmd_toggle_comment(),
			Command::ToggleSyntax => self.cmd_toggle_syntax(),
			Command::ToggleLineNumbers => self.cmd_toggle_line_numbers(),
			Command::ReloadConfiguration => self.cmd_reload_configuration(),
			Command::ShowVersion => self.cmd_show_version(),
			Command::IndentSpaces => self.cmd_indent_spaces(),
			Command::IndentTabs => self.cmd_indent_tabs(),
			Command::TabWidth(w) => self.cmd_tab_width(w),
			Command::LineEndingsLF => self.cmd_line_endings_l_f(),
			Command::LineEndingsCRLF => self.cmd_line_endings_c_r_l_f(),
			Command::TrimTrailingWhitespaceNow => self.cmd_trim_trailing_whitespace_now(),
			Command::ConvertTabsToSpaces => self.cmd_convert_tabs_to_spaces(),
			Command::ConvertSpacesToTabs => self.cmd_convert_spaces_to_tabs(),
			Command::SortLinesAsc => self.cmd_sort_lines_asc(),
			Command::SortLinesDesc => self.cmd_sort_lines_desc(),
			Command::DedupAdjacent => self.cmd_dedup_adjacent(),
			Command::ConvertUpper => self.cmd_convert_upper(),
			Command::ConvertLower => self.cmd_convert_lower(),
			Command::ConvertTitle => self.cmd_convert_title(),
			Command::ReverseSelection => self.cmd_reverse_selection(),
			Command::Noop => {}
		}
	}
}

#[cfg(test)]
mod read_only_tests {
	use super::super::Editor;
	use crate::editor::commands::Command;

	fn read_only_editor(text: &str) -> Editor {
		let mut e = Editor::new();
		e.terminal_width = 80;
		e.terminal_height = 24;
		e.execute(Command::InsertString(text.into()));
		e.buffer_mut().dirty = false;
		e.execute(Command::MoveBufferTop);
		e.read_only = true;
		e
	}

	#[test]
	fn edit_commands_leave_buffer_unchanged() {
		let refused = [
			Command::InsertChar('x'), Command::InsertString("yy".into()),
			Command::InsertNewline, Command::InsertTab, Command::Dedent,
			Command::DeleteBackward, Command::DeleteForward, Command::DeleteLine,
			Command::DuplicateLineOrSelection, Command::SwapLineUp, Command::SwapLineDown,
			Command::Cut, Command::Paste, Command::Undo, Command::Redo,
			Command::ToggleComment, Command::FormatDocument,
			Command::LineEndingsLF, Command::LineEndingsCRLF,
			Command::TrimTrailingWhitespaceNow, Command::ConvertTabsToSpaces,
			Command::ConvertSpacesToTabs, Command::SortLinesAsc, Command::SortLinesDesc,
			Command::DedupAdjacent, Command::ConvertUpper, Command::ConvertLower,
			Command::ConvertTitle, Command::ReverseSelection,
		];
		for cmd in refused {
			let mut e = read_only_editor("b \na\na\n\tc\n");
			let before = e.buffer().text.to_string_full();
			e.execute(Command::SelectAll);
			e.execute(cmd.clone());
			assert_eq!(e.buffer().text.to_string_full(), before, "{cmd:?} changed the text");
			assert!(!e.buffer().dirty, "{cmd:?} dirtied the buffer");
			assert_eq!(e.status_msg.as_deref(), Some("Read-only"), "{cmd:?}");
		}
	}

	#[test]
	fn save_new_buffer_and_replace_are_refused() {
		for cmd in [Command::Save, Command::SaveAsOpen, Command::SaveAll,
			Command::SaveAndQuit, Command::NewBuffer] {
			let mut e = read_only_editor("a\n");
			let (mode, buffers) = (e.mode, e.buffers.len());
			e.execute(cmd.clone());
			assert_eq!(e.mode, mode, "{cmd:?} changed mode");
			assert_eq!(e.buffers.len(), buffers, "{cmd:?}");
			assert!(!e.should_quit, "{cmd:?}");
		}
		let mut e = read_only_editor("a\n");
		e.execute(Command::SearchForward);
		e.execute(Command::SearchInsertChar('a'));
		e.execute(Command::SearchConvertToReplace);
		assert_eq!(e.status_msg.as_deref(), Some("Read-only"));
		assert_ne!(e.mode, crate::editor::mode::Mode::ReplacingWith);
	}

	#[test]
	fn viewing_commands_still_work() {
		let mut e = read_only_editor("one\ntwo\n");
		e.execute(Command::MoveDown);
		assert_eq!(e.buffer().cursors.cursor().line, 1);
		e.execute(Command::SelectAll);
		assert!(e.has_selection());
		let wrap = e.config.wrap_lines;
		e.execute(Command::ToggleWrap);
		assert_ne!(e.config.wrap_lines, wrap);
		e.execute(Command::TabWidth(8));
		assert_eq!(e.config.tab_width, 8);
	}

	#[test]
	fn paste_into_prompts_still_works() {
		let mut e = read_only_editor("abc\n");
		e.execute(Command::SearchForward);
		e.execute(Command::InsertString("ab".into()));
		assert_eq!(e.search_query, "ab");
		e.execute(Command::SearchCancel);

		e.execute(Command::PaletteOpen);
		e.execute(Command::InsertString("rel".into()));
		assert_eq!(e.palette.query, "rel");
		e.execute(Command::PaletteCancel);

		assert_eq!(e.buffer().text.to_string_full(), "abc\n");
	}

	#[test]
	fn bracketed_paste_into_document_is_refused() {
		let mut e = read_only_editor("abc\n");
		crate::input::handle_event(&mut e, &crate::frontend::InputEvent::Paste("zz".into()));
		assert_eq!(e.buffer().text.to_string_full(), "abc\n");
		assert_eq!(e.status_msg.as_deref(), Some("Read-only"));
	}

	#[test]
	fn quit_exits_without_prompt() {
		let mut e = read_only_editor("a\n");
		e.execute(Command::Quit);
		assert!(e.should_quit);
	}
}

#[cfg(test)]
mod highlight_tests {
	use super::super::Editor;
	use crate::editor::commands::Command;
	use crate::editor::mode::Mode;
	use crate::frontend::{InputEvent, KeyCode, KeyEvent, KeyModifiers};

	fn marked() -> Editor {
		let mut e = Editor::new();
		e.terminal_width = 80;
		e.terminal_height = 24;
		e.execute(Command::InsertString("a\nb\nc\nd\n".into()));
		e.execute(Command::MoveBufferTop);
		e.buffer_mut().set_highlight(1, 2);
		e.clear_status();
		e
	}
	fn esc() -> InputEvent {
		InputEvent::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))
	}

	#[test]
	fn esc_clears_highlight() {
		let mut e = marked();
		crate::input::handle_event(&mut e, &esc());
		assert_eq!(e.buffer().highlight, None);
	}

	#[test]
	fn esc_in_search_keeps_highlight() {
		let mut e = marked();
		e.execute(Command::SearchForward);
		assert_eq!(e.mode, Mode::Searching);
		crate::input::handle_event(&mut e, &esc());
		assert_eq!(e.mode, Mode::Editing);
		assert_eq!(e.buffer().highlight, Some((1, 2)));
	}

	#[test]
	fn esc_keeps_a_scrolled_view_pinned() {
		let mut e = marked();
		e.buffer_mut().clear_highlight();
		e.execute(Command::ScrollViewportDown);
		assert!(e.pin_viewport);
		crate::input::handle_event(&mut e, &esc());
		assert!(e.pin_viewport, "Esc must not snap the view back to the cursor");
	}

	#[test]
	fn palette_clear_highlight() {
		let mut e = marked();
		e.execute(Command::ClearHighlight);
		assert_eq!(e.buffer().highlight, None);
		// With nothing to clear, it says nothing.
		e.execute(Command::ClearHighlight);
		assert_eq!(e.status_msg, None);
	}

	#[test]
	fn clear_highlight_allowed_read_only() {
		let mut e = marked();
		e.read_only = true;
		e.execute(Command::ClearHighlight);
		assert_eq!(e.buffer().highlight, None);
		assert_ne!(e.status_msg.as_deref(), Some("Read-only"));
	}

	#[test]
	fn clear_highlight_is_in_the_palette() {
		use crate::palette::items::{action_registry, action_to_command, PaletteItem};
		let found = action_registry().into_iter().any(|item| matches!(item,
			PaletteItem::Action { id, ref label, .. }
				if label == "Clear highlight" && action_to_command(id) == Command::ClearHighlight));
		assert!(found);
	}
}
