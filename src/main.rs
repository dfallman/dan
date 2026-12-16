// SPDX-License-Identifier: GPL-3.0-or-later

/*
 * Dan -- a fast, friendly, and zero-fuss terminal text editor.
 * Copyright (C) 2026 Daniel Fallman
 *
 * This program is free software: you can redistribute it and/or modify
 * it under the terms of the GNU General Public License as published by
 * the Free Software Foundation, either version 3 of the License, or
 * (at your option) any later version.
 *
 * This program is distributed in the hope that it will be useful,
 * but WITHOUT ANY WARRANTY; without even the implied warranty of
 * MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
 * GNU General Public License for more details.
 *
 * You should have received a copy of the GNU General Public License
 * along with this program.  If not, see <https://www.gnu.org/licenses/>.
*/
	
mod buffer;
mod config;
mod atomic_io;
mod crash;
mod editor;
mod frontend;
mod input;
mod palette;
pub mod recovery;
mod render;
mod sanitize;
mod syntax;
mod theme_detect;
pub mod ui;
mod utils;

use crossterm::event;

use std::env;
use std::io::{self, BufWriter};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use crate::editor::Editor;

/// Version from Cargo.toml (set by scripts/release.sh).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Short git hash (embedded at compile time by build.rs).
pub const GIT_HASH: &str = env!("GIT_HASH");

/// Register handlers for SIGTERM, SIGHUP, SIGQUIT, and SIGINT that flip the
/// returned flag. The main loop polls this flag and triggers a graceful
/// shutdown, ensuring the terminal is restored from raw mode + alt screen
/// instead of being stranded after `kill` / SSH drop / parent-process exit.
/// On non-Unix the returned flag is never flipped.
fn install_signal_shutdown_flag() -> io::Result<Arc<AtomicBool>> {
	let flag = Arc::new(AtomicBool::new(false));
	#[cfg(unix)]
	{
		use signal_hook::consts::{SIGHUP, SIGINT, SIGQUIT, SIGTERM};
		signal_hook::flag::register(SIGTERM, Arc::clone(&flag))?;
		signal_hook::flag::register(SIGHUP, Arc::clone(&flag))?;
		signal_hook::flag::register(SIGQUIT, Arc::clone(&flag))?;
		signal_hook::flag::register(SIGINT, Arc::clone(&flag))?;
	}
	Ok(flag)
}

/// How long the main loop gets to honour a shutdown request before the watchdog
/// terminates the process itself.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(2);

/// How long the watchdog waits for the buffer rescue + terminal restore before
/// exiting anyway. Bounded so a restore that itself blocks cannot strand us.
const RESCUE_BUDGET: Duration = Duration::from_secs(2);

/// Force-exit if the main loop does not honour a shutdown request.
///
/// The signal handlers only flip an `AtomicBool` that `run_loop` polls, so a
/// main loop that is wedged never sees it: the process ignores SIGTERM/SIGHUP,
/// spins at 100% CPU, and can only be killed with SIGKILL — typically after the
/// terminal it was attached to is already gone. That turns any editor hang into
/// an orphaned CPU-burning process, so a graceful-shutdown flag alone is not
/// enough. This thread is the backstop: if the flag is still set once the grace
/// period elapses, the loop is not coming back, and we rescue unsaved buffers,
/// restore the terminal, and exit without it.
#[cfg(unix)]
fn spawn_shutdown_watchdog(flag: Arc<AtomicBool>) {
	// Only trust POLLHUP on fd 0 when it is the terminal crossterm reads from.
	// On a piped stdin, hang-up just means the writer closed — not a reason
	// to quit.
	let stdin_is_tty = unsafe { libc::isatty(libc::STDIN_FILENO) } == 1;
	std::thread::spawn(move || loop {
		if !flag.load(Ordering::Relaxed) {
			if stdin_is_tty && tty_hung_up() {
				// Terminal vanished without a signal reaching us. Treat it
				// exactly like SIGHUP: request shutdown, and force-exit below
				// if the main loop is wedged (see `tty_hung_up`).
				flag.store(true, Ordering::Relaxed);
				continue;
			}
			std::thread::sleep(Duration::from_millis(100));
			continue;
		}

		// Shutdown requested. A healthy main loop exits well inside the grace
		// period and takes this thread down with the process; if we are still
		// running when it elapses, it is wedged.
		std::thread::sleep(SHUTDOWN_GRACE);

		// Every step that can block goes on a helper thread, and this thread only
		// ever waits on it with a timeout. Writing to the terminal is itself a
		// blocking operation — if the tty has stopped draining (XOFF, a frozen
		// or disconnected terminal emulator), a write to it never returns — so
		// reporting *before* exiting would be exactly the way to never exit.
		let (tx, rx) = std::sync::mpsc::channel();
		std::thread::spawn(move || {
			let rescued = crate::crash::dump();
			emergency_terminal_restore();

			let mut msg = String::from(
				"\r\ndan: main loop unresponsive to shutdown signal; forcing exit.\r\n",
			);
			for p in &rescued {
				msg.push_str(&format!("dan: rescued unsaved buffer to {}\r\n", p.display()));
			}
			write_fd(2, msg.as_bytes());

			let _ = tx.send(());
		});
		let _ = rx.recv_timeout(RESCUE_BUDGET);

		// Unconditional: whether the helper finished, is still writing to a dead
		// terminal, or died, the process goes now. `_exit(2)` runs no atexit
		// handlers and flushes no stdio — the wedged thread may hold the stdout
		// lock, and blocking on it here would defeat the point.
		signal_hook::low_level::exit(1);
	});
}

#[cfg(not(unix))]
fn spawn_shutdown_watchdog(_flag: Arc<AtomicBool>) {}

/// True once the controlling terminal behind fd 0 has hung up.
///
/// When the terminal goes away (window closed, SSH drop, tmux pane killed)
/// `read(2)` on the tty returns EOF/`EIO`. crossterm 0.29's mio event source
/// (`event/source/unix/mio.rs`, `try_read`) only breaks its read loop on
/// `WouldBlock`/`Interrupted`; EOF and `EIO` fall through and it re-issues
/// `read` forever, so `event::poll` never returns and the main thread spins at
/// 100% CPU. The main loop can't detect that itself — it is stuck inside
/// `poll` — and the signal path only helps when SIGHUP is actually delivered
/// (not when dan is backgrounded, suspended, or the multiplexer just closes
/// the master fd). So the watchdog probes the tty with a zero-timeout
/// `poll(2)` instead: a hung-up pty reports `POLLHUP` immediately.
#[cfg(unix)]
fn tty_hung_up() -> bool {
	let mut pfd = libc::pollfd {
		fd: libc::STDIN_FILENO,
		events: libc::POLLIN,
		revents: 0,
	};
	let r = unsafe { libc::poll(&mut pfd, 1, 0) };
	r > 0 && (pfd.revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL)) != 0
}

/// Undo raw mode, the alternate screen, mouse capture and bracketed paste from
/// a thread that cannot trust the main thread to still be alive.
#[cfg(unix)]
fn emergency_terminal_restore() {
	let mut restore = String::from(concat!(
		"\x1b[?2004l", // bracketed paste off
		"\x1b[?1000l",
		"\x1b[?1002l",
		"\x1b[?1003l",
		"\x1b[?1006l", // mouse reporting off
		"\x1b[0m",     // reset colours + attributes
		"\x1b[?25h",   // show cursor
	));
	if crate::frontend::term::guard::cursor_color_was_applied() {
		restore.push_str("\x1b]112\x07");
	}
	restore.push_str("\x1b[?1049l"); // leave alternate screen
	write_fd(1, restore.as_bytes());
	let _ = crossterm::terminal::disable_raw_mode();
}

/// `write(2)` straight to a file descriptor, bypassing Rust's buffered and
/// mutex-guarded stdio handles — the wedged main thread may be holding them.
#[cfg(unix)]
fn write_fd(fd: std::os::fd::RawFd, mut bytes: &[u8]) {
	use std::io::Write;
	use std::mem::ManuallyDrop;
	use std::os::fd::FromRawFd;

	// ManuallyDrop: this File only borrows the fd; dropping it would close
	// stdout/stderr out from under the process.
	let mut f = ManuallyDrop::new(unsafe { std::fs::File::from_raw_fd(fd) });
	while !bytes.is_empty() {
		match f.write(bytes) {
			Ok(0) => break,
			Ok(n) => bytes = &bytes[n..],
			Err(ref e) if e.kind() == io::ErrorKind::Interrupted => {}
			Err(_) => break,
		}
	}
}

fn main() -> io::Result<()> {
	let args: Vec<String> = env::args().collect();

	// Handle version flags: -v, --v, --version
	if args.len() > 1 {
		let flag = args[1].as_str();
		if matches!(flag, "-v" | "--v" | "--version") {
			println!("dan {} ({})", VERSION, GIT_HASH);
			return Ok(());
		}
	}

	let cli = parse_args(&args[1..]);

	// `dan --gui [file]` opens a window instead of using the terminal.
	#[cfg(feature = "gui")]
	if cli.gui {
		let shutdown_signal = install_signal_shutdown_flag()?;
		return frontend::gui::run(cli, shutdown_signal);
	}
	// Without the feature, say so rather than open a file named "--gui".
	#[cfg(not(feature = "gui"))]
	if cli.gui {
		eprintln!(
			"dan: this build doesn't include window mode. The macOS downloads and Homebrew have it; \
			 elsewhere, build from source with: cargo build --release --features gui"
		);
		std::process::exit(2);
	}

	let mut editor = Editor::new();
	// In a terminal, a copy the system clipboard can't take (SSH, sandboxes)
	// goes through the terminal as OSC 52. Window mode leaves this off.
	editor.osc52_clipboard = true;
	// Size the editor before opening files: anything that lays out text
	// before the first frame (wrapping, jump-to-line) needs the real size.
	if let Ok((cols, rows)) = crossterm::terminal::size() {
		editor.terminal_width = cols;
		editor.terminal_height = rows;
	}

	if let Err(msg) = open_from_args(&mut editor, &cli) {
		eprintln!("{msg}");
		std::process::exit(1);
	}

	// Install signal handlers BEFORE entering raw mode so a signal arriving
	// during the next few statements still trips the cleanup path.
	let shutdown_signal = install_signal_shutdown_flag()?;

	// Backstop the flag: a wedged main loop never polls it, and would otherwise
	// survive SIGTERM/SIGHUP and spin at 100% CPU until SIGKILLed.
	spawn_shutdown_watchdog(Arc::clone(&shutdown_signal));

	// Install the panic hook BEFORE enable_raw_mode so a panic between
	// raw-mode-on and the first hook installation can no longer strand
	// the terminal. The hook's disable_raw_mode / LeaveAlternateScreen
	// calls are wrapped in `let _ =` and are no-ops if those modes were
	// never entered, so installing early is safe.
	let default_panic_hook = std::panic::take_hook();
	std::panic::set_hook(Box::new(move |panic_info| {
		// Rescue unsaved buffers to their swap files BEFORE anything else, so a
		// secondary failure during terminal restore can't cost the user's work.
		let rescued = crate::crash::dump();

		let mut stdout = io::stdout();
		let _ = crossterm::ExecutableCommand::execute(
			&mut stdout,
			crossterm::event::DisableBracketedPaste,
		);
		let _ = crossterm::ExecutableCommand::execute(
			&mut stdout,
			crossterm::event::DisableMouseCapture,
		);
		let _ = crossterm::ExecutableCommand::execute(&mut stdout, crossterm::style::ResetColor);
		let _ = crossterm::ExecutableCommand::execute(
			&mut stdout,
			crossterm::style::SetAttribute(crossterm::style::Attribute::Reset),
		);
		let _ = crossterm::ExecutableCommand::execute(&mut stdout, crossterm::cursor::Show);
		let _ = crossterm::ExecutableCommand::execute(
			&mut stdout,
			crossterm::cursor::SetCursorStyle::DefaultUserShape,
		);
		if crate::frontend::term::guard::cursor_color_was_applied() {
			use std::io::Write;
			let _ = stdout.write_all(b"\x1b]112\x07");
			let _ = stdout.flush();
		}
		let _ = crossterm::ExecutableCommand::execute(
			&mut stdout,
			crossterm::terminal::LeaveAlternateScreen,
		);
		let _ = crossterm::terminal::disable_raw_mode();
		default_panic_hook(panic_info);

		if !rescued.is_empty() {
			eprintln!("\ndan: rescued {} unsaved buffer(s) before exiting:", rescued.len());
			for p in &rescued {
				eprintln!("  {}", p.display());
			}
			eprintln!("Reopen the affected file(s) to recover, or inspect the .swp directly.");
		}
	}));

	// Set up terminal (restored automatically by TerminalGuard on drop).
	let mut terminal = frontend::term::guard::TerminalGuard::enter(editor.config.mouse)?;
	if let Some(rgb) = editor.config.cursor_color_rgb() {
		terminal.apply_cursor_color(rgb)?;
	}
	let writer = terminal.writer_mut();

	// Flush stray OSC replies before the first frame.
	//
	// When theme detection sends OSC 10/11 (via terminal-colorsaurus), some
	// terminals answer DA1 before the colour replies. colorsaurus may then
	// treat the terminal as unsupported while late replies still land in
	// stdin; crossterm would parse them as typed keys. Drain whenever we
	// attempted OSC — success or failure — stopping after a short quiet gap.
	if editor.osc_attempted {
		while event::poll(Duration::from_millis(20))? {
			let _ = event::read()?;
		}
	}

	// Main loop
	let result = run_loop(&mut editor, writer, &shutdown_signal);

	finish_session(&mut editor);

	result
}

/// What the command line asked for. The version flags are handled before
/// this, in `main`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct CliArgs {
	/// `--gui`: open a window instead of using the terminal.
	pub gui: bool,
	/// `--read-only`: nothing can be edited or saved this session.
	pub read_only: bool,
	/// The file to open, if any.
	pub file: Option<String>,
}

/// Parse the arguments after the program name. `--gui` and `--read-only`
/// count wherever they appear, before or after the file, so a misplaced
/// `--read-only` can't silently open the file editable. The first other
/// argument is the file, and later ones are ignored. `--` ends the flags:
/// the argument after it is the file, whatever it looks like. An unknown
/// `--flag` is taken as a file name, as it always was.
pub(crate) fn parse_args(args: &[String]) -> CliArgs {
	let mut cli = CliArgs::default();
	let mut it = args.iter();
	while let Some(arg) = it.next() {
		match arg.as_str() {
			"--gui" => cli.gui = true,
			"--read-only" => cli.read_only = true,
			"--" => {
				if cli.file.is_none() {
					cli.file = it.next().cloned();
				}
				break;
			}
			_ => {
				if cli.file.is_none() {
					cli.file = Some(arg.clone());
				}
			}
		}
	}
	cli
}

/// Open the file the command line names, or greet the user with the palette
/// when there is none. Shared by every frontend. `Err` carries the message
/// to show before exiting.
pub(crate) fn open_from_args(editor: &mut Editor, cli: &CliArgs) -> Result<(), String> {
	editor.read_only = cli.read_only;
	if let Some(arg) = cli.file.as_deref() {
		let path = Path::new(arg);
		if path.exists() {
			if let Err(e) = editor.open_file(path) {
				return Err(format!("dan: Could not open '{}': {}", path.display(), e));
			}
		} else if cli.read_only {
			// Nothing to view, and a read-only session can't create it.
			return Err(format!("dan: Could not open '{}': no such file", path.display()));
		} else {
			// Create a new buffer with the target path for saving. Stored
			// absolute so identity checks and the recent list don't depend
			// on the directory dan was launched from.
			editor.buffer_mut().file_path = Some(crate::utils::absolute_path(path));
			editor.config.apply_editorconfig(path); // Apply layout rules perfectly even for new files!
			editor.set_status(format!("[New File] {}", arg));
			// Swap + lock keyed to the target so autosave / crash recovery
			// cover edits to a not-yet-existing file (P0-1), and a swap left
			// by a crash before its first save is offered, not overwritten.
			editor.attach_swap(path);
		}
	} else {
		// No file argument: greet the user with the palette open. The startup
		// scratch [Untitled] is still there as a placeholder, but it's hidden
		// behind the palette and gets auto-disposed as soon as the user picks
		// a file or "New buffer" — so they never see a stray buffer they
		// didn't ask for.
		editor.set_status("dan's text editor | ^Q to quit");
		editor.execute(crate::editor::commands::Command::PaletteOpen);
	}
	Ok(())
}

/// End-of-session cleanup shared by every frontend, once the loop has ended.
fn finish_session(editor: &mut Editor) {
	editor.shutdown_async_work();

	// Flush recent-files to disk on shutdown — synchronous so the write
	// definitely completes before the process exits.
	if editor.recent_files_dirty {
		let snap: Vec<_> = editor.recent_files.iter().cloned().collect();
		crate::palette::index::save_recent_files(&snap);
	}

	// Clean up untitled crash-dump swaps on a clean exit: they can never be
	// auto-offered for recovery (no originating file to key on), so leaving them
	// behind would only litter $TMPDIR. File-backed swaps are intentionally left
	// for the save/discard paths to manage.
	for buf in &editor.buffers {
		if buf.file_path.is_none() {
			if let Some(ref swp) = buf.swp_path {
				crate::recovery::cleanup_swap(swp);
			}
		}
	}
}

fn run_loop(
	editor: &mut Editor,
	writer: &mut BufWriter<io::Stdout>,
	shutdown_signal: &Arc<AtomicBool>,
) -> io::Result<()> {
	loop {
		// A SIGTERM/SIGHUP/SIGQUIT triggers graceful shutdown via the
		// existing terminal-restoration path in `main`. Flush swaps first and
		// skip the render: the periodic swap can be 5 s stale, and after a
		// SIGHUP the TTY is gone, so a render would error out of the loop.
		if shutdown_signal.load(Ordering::Relaxed) {
			editor.flush_swaps_now();
			editor.should_quit = true;
			break;
		}

		frontend::term::render(editor, writer)?;

		if editor.should_quit {
			break;
		}

		// Wait for an event, polling async tasks continuously.
		// Tight 25 ms poll while a formatter task is in flight (we want its
		// result rendered as soon as it lands); 200 ms while the project
		// indexer is walking; otherwise relax to 500 ms so an idle editor isn't
		// waking the CPU 40×/sec. Autosave (5 s cadence) is unaffected;
		// keystrokes are delivered immediately because `event::poll` returns as
		// soon as stdin is readable.
		let evt = loop {
			if shutdown_signal.load(Ordering::Relaxed) {
				editor.flush_swaps_now();
				editor.should_quit = true;
				return Ok(());
			}
			let did_work = editor.poll_async_tasks();
			// A "scrolling" scrollbar that has just expired needs one more
			// frame to vanish, without waiting for the next keystroke.
			let now = std::time::Instant::now();
			if did_work || editor.scrollbar_needs_redraw(now) {
				frontend::term::render(editor, writer)?;
			}

			let any_formatting = editor.buffers.iter().any(|b| b.fmt_rx.is_some());
			let indexing = editor.project_index_rx.is_some();
			let mut poll_timeout = if any_formatting {
				Duration::from_millis(25)
			} else if indexing {
				Duration::from_millis(200)
			} else {
				Duration::from_millis(500)
			};
			// Wake exactly when the scrollbar's auto-hide window closes.
			if let Some(left) = editor.scrollbar_hide_in(now) {
				poll_timeout = poll_timeout.min(left.max(Duration::from_millis(10)));
			}
			if event::poll(poll_timeout)? {
				break event::read()?;
			}
		};

		if let Some(evt) = frontend::term::convert_event(&evt) {
			input::handle_event(editor, &evt);
		}

		// Drain extra buffered events with a 5ms micro-timeout so a burst
		// of key events (fast typing, continuous scrolling) collapses into
		// one render pass.
		while event::poll(Duration::from_millis(5))? {
			if let Some(evt) = frontend::term::convert_event(&event::read()?) {
				input::handle_event(editor, &evt);
			}
		}

		// Refresh the crash registry so the panic hook can rescue the latest
		// dirty-buffer state if the next iteration panics (P0-2).
		editor.publish_crash_snapshot();
	}

	Ok(())
}

#[cfg(test)]
mod cli_tests {
	use super::*;
	fn p(a: &[&str]) -> CliArgs {
		parse_args(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
	}

	#[test]
	fn flags_in_either_order() {
		let want = CliArgs { gui: true, read_only: true, file: Some("f.md".into()) };
		assert_eq!(p(&["--gui", "--read-only", "f.md"]), want);
		assert_eq!(p(&["--read-only", "--gui", "f.md"]), want);
	}

	#[test]
	fn plain_file_and_no_args() {
		assert_eq!(p(&["f.md"]), CliArgs { file: Some("f.md".into()), ..Default::default() });
		assert_eq!(p(&[]), CliArgs::default());
		assert_eq!(p(&["--read-only"]), CliArgs { read_only: true, ..Default::default() });
	}

	#[test]
	fn flags_after_the_file_still_count() {
		let want = CliArgs { gui: true, read_only: true, file: Some("f.md".into()) };
		assert_eq!(p(&["f.md", "--read-only", "--gui"]), want);
		assert_eq!(p(&["--gui", "f.md", "--read-only"]), want);
		// After `--` everything is a name, and only the first one is the file.
		assert_eq!(p(&["--", "f.md", "--read-only"]),
			CliArgs { file: Some("f.md".into()), ..Default::default() });
	}

	#[test]
	fn double_dash_ends_flags() {
		assert_eq!(p(&["--read-only", "--", "--notes"]),
			CliArgs { read_only: true, file: Some("--notes".into()), ..Default::default() });
	}

	#[test]
	fn read_only_missing_file_is_an_error() {
		let mut e = Editor::new();
		let cli = CliArgs { read_only: true, file: Some("/nonexistent/dan-ro-test.md".into()), ..Default::default() };
		let err = open_from_args(&mut e, &cli).unwrap_err();
		assert_eq!(err, "dan: Could not open '/nonexistent/dan-ro-test.md': no such file");
	}

	#[test]
	fn read_only_flag_reaches_the_editor() {
		let mut e = Editor::new();
		open_from_args(&mut e, &CliArgs { read_only: true, ..Default::default() }).unwrap();
		assert!(e.read_only);
	}
}
