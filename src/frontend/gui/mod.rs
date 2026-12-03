//! The windowed frontend: `dan --gui [file]`.
//!
//! The same editor core as the terminal, drawn into a window. winit supplies
//! the window and input, cosmic-text the fonts, and softbuffer puts the pixels
//! on screen. The editor still thinks in cells: the window is a grid of
//! monospace cells, sized from the font.

mod boxdraw;
mod font;
mod input;
mod paint;

use std::io;
use std::num::NonZeroU32;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, Ime, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::ModifiersState;
use winit::window::{Theme, Window, WindowId};

use crate::editor::commands::Command;
use crate::editor::mode::Mode;
use crate::editor::Editor;
use crate::frontend::{
	InputEvent, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use crate::theme_detect::BgKind;

use font::Fonts;
use paint::{Canvas, Layout, Painter, Palette};

/// Blank margin around the text grid, in logical pixels.
const PAD: f64 = 6.0;

/// How long the cursor stays on, then off, when `cursor_blink` is set: the
/// macOS text-field rate.
const BLINK: Duration = Duration::from_millis(530);

/// Whether a blinking cursor is in its on half `elapsed` after it was last
/// reset, and how long until it flips.
fn blink_phase(elapsed: Duration) -> (bool, Duration) {
	let period = BLINK.as_millis();
	let ms = elapsed.as_millis();
	let on = (ms / period).is_multiple_of(2);
	let next = Duration::from_millis((period - ms % period) as u64);
	(on, next)
}

/// Open a window and run the editor in it until it quits. `file_args` are the
/// command-line arguments after `--gui`.
pub fn run(file_args: Vec<String>, shutdown: Arc<AtomicBool>) -> io::Result<()> {
	install_panic_hook();
	let mut builder = EventLoop::builder();
	// No default macOS menu: its Quit (⌘Q) terminates the process outright,
	// skipping the unsaved-changes prompt, and its Hide (⌘H) would swallow
	// Ctrl+H. Without it those keys reach dan as ⌘ → Ctrl shortcuts.
	#[cfg(target_os = "macos")]
	{
		use winit::platform::macos::EventLoopBuilderExtMacOS;
		builder.with_default_menu(false);
	}
	let event_loop = builder.build().map_err(io::Error::other)?;
	let mut app = App {
		file_args,
		shutdown,
		session: None,
		startup_error: None,
	};
	event_loop.run_app(&mut app).map_err(io::Error::other)?;

	if let Some(mut session) = app.session.take() {
		crate::finish_session(&mut session.editor);
	}
	if let Some(msg) = app.startup_error {
		eprintln!("{msg}");
		std::process::exit(1);
	}
	Ok(())
}

/// There is no terminal to restore after a panic, so only rescue unsaved
/// buffers before the default report.
fn install_panic_hook() {
	let default_hook = std::panic::take_hook();
	std::panic::set_hook(Box::new(move |info| {
		let rescued = crate::crash::dump();
		default_hook(info);
		if !rescued.is_empty() {
			eprintln!("\ndan: rescued {} unsaved buffer(s) before exiting:", rescued.len());
			for p in &rescued {
				eprintln!("  {}", p.display());
			}
			eprintln!("Reopen the affected file(s) to recover, or inspect the .swp directly.");
		}
	}));
}

struct App {
	file_args: Vec<String>,
	shutdown: Arc<AtomicBool>,
	/// Created once the platform lets us open a window.
	session: Option<Session>,
	startup_error: Option<String>,
}

/// One window and the editor drawn in it.
struct Session {
	window: Rc<Window>,
	surface: softbuffer::Surface<Rc<Window>, Rc<Window>>,
	editor: Editor,
	fonts: Fonts,
	palette: Palette,
	canvas: Canvas,
	painter: Painter,
	pad: u32,
	modifiers: ModifiersState,
	/// Last pointer position in physical pixels, and the cell under it.
	pointer: PhysicalPosition<f64>,
	pointer_cell: (u16, u16),
	left_down: bool,
	wheel: input::WheelAccumulator,
	focused: bool,
	title: String,
	/// When the blink cycle last restarted (on input), so the cursor shows
	/// steady while typing; and whether the last frame drew it.
	blink_epoch: Instant,
	cursor_drawn: bool,
	/// IME composition text not yet committed (CJK input, dead keys).
	preedit: String,
	/// Where the IME candidate window was last pointed, in cells.
	ime_cell: Option<(u16, u16)>,
}

impl ApplicationHandler for App {
	fn resumed(&mut self, event_loop: &ActiveEventLoop) {
		if self.session.is_some() {
			return;
		}
		match Session::open(event_loop, &self.file_args) {
			Ok(session) => self.session = Some(session),
			Err(msg) => {
				self.startup_error = Some(msg);
				event_loop.exit();
			}
		}
	}

	fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
		let Some(session) = self.session.as_mut() else {
			return;
		};
		session.handle_window_event(event);
		if session.editor.should_quit {
			event_loop.exit();
		}
	}

	/// The process may end right after this (macOS logout terminates the app
	/// without returning from the event loop), so get unsaved work into swap
	/// files now. The normal cleanup still runs if the loop does return.
	fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
		if let Some(session) = self.session.as_mut() {
			session.editor.flush_swaps_now();
		}
	}

	fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
		let Some(session) = self.session.as_mut() else {
			return;
		};
		// SIGTERM and friends: save swap files and leave, as the terminal does.
		if self.shutdown.load(Ordering::Relaxed) {
			session.editor.flush_swaps_now();
			session.editor.should_quit = true;
		}
		if session.editor.should_quit {
			event_loop.exit();
			return;
		}

		// Background work (formatter, project index, file watching, autosave)
		// reports in here, as in the terminal loop.
		let now = Instant::now();
		if session.editor.poll_async_tasks() || session.editor.scrollbar_needs_redraw(now) {
			session.window.request_redraw();
		}
		session.editor.publish_crash_snapshot();

		// A blinking cursor flips on a timer.
		let blink_wait = session.blinking().then(|| {
			let (on, next) = blink_phase(now - session.blink_epoch);
			if on != session.cursor_drawn {
				session.window.request_redraw();
			}
			next
		});

		// Wake often only while something is in flight, as the terminal does.
		let editor = &session.editor;
		let mut wait = if editor.buffers.iter().any(|b| b.fmt_rx.is_some()) {
			Duration::from_millis(25)
		} else if editor.project_index_rx.is_some() {
			Duration::from_millis(200)
		} else {
			Duration::from_millis(500)
		};
		if let Some(left) = editor.scrollbar_hide_in(now) {
			wait = wait.min(left.max(Duration::from_millis(10)));
		}
		if let Some(next) = blink_wait {
			wait = wait.min(next.max(Duration::from_millis(10)));
		}
		event_loop.set_control_flow(ControlFlow::WaitUntil(now + wait));
	}
}

impl Session {
	fn open(event_loop: &ActiveEventLoop, file_args: &[String]) -> Result<Session, String> {
		let attrs = Window::default_attributes()
			.with_title("dan")
			.with_inner_size(LogicalSize::new(960.0, 640.0))
			.with_min_inner_size(LogicalSize::new(240.0, 120.0));
		let window = Rc::new(
			event_loop
				.create_window(attrs)
				.map_err(|e| format!("dan: could not open a window: {e}"))?,
		);

		// The OS appearance decides light or dark, in place of asking a
		// terminal. Platforms that cannot tell get dark.
		let light = window.theme() == Some(Theme::Light);
		let editor = Editor::new_with_background(Some(if light { BgKind::Light } else { BgKind::Dark }));

		let scale = window.scale_factor();
		let fonts = Fonts::new(&editor.config.gui_font_family, editor.config.gui_font_size, scale);
		let context = softbuffer::Context::new(window.clone())
			.map_err(|e| format!("dan: could not draw to the window: {e}"))?;
		let surface = softbuffer::Surface::new(&context, window.clone())
			.map_err(|e| format!("dan: could not draw to the window: {e}"))?;

		let mut session = Session {
			window,
			surface,
			editor,
			fonts,
			palette: Palette::new(light),
			canvas: Canvas::new(1, 1),
			painter: Painter::default(),
			pad: (PAD * scale).round() as u32,
			modifiers: ModifiersState::empty(),
			pointer: PhysicalPosition::new(0.0, 0.0),
			pointer_cell: (0, 0),
			left_down: false,
			wheel: input::WheelAccumulator::default(),
			focused: true,
			title: String::new(),
			blink_epoch: Instant::now(),
			cursor_drawn: true,
			preedit: String::new(),
			ime_cell: None,
		};
		// Composed input (Pinyin, Kana, dead keys) arrives as IME events;
		// plain keys still come as key presses.
		session.window.set_ime_allowed(true);
		// Size the grid before opening files, as the terminal does.
		session.resize(session.window.inner_size());
		crate::open_from_args(&mut session.editor, file_args)?;
		session.window.request_redraw();
		Ok(session)
	}

	fn handle_window_event(&mut self, event: WindowEvent) {
		match event {
			WindowEvent::CloseRequested => {
				// Same as Ctrl+Q: quits, or asks first when there are unsaved
				// changes. While that question is up, the close button waits
				// for an answer.
				if self.editor.mode != Mode::ConfirmQuit {
					self.editor.execute(Command::Quit);
				}
				self.window.request_redraw();
			}
			WindowEvent::Resized(size) => {
				self.resize(size);
				self.window.request_redraw();
			}
			WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
				self.fonts.set_size(self.editor.config.gui_font_size, scale_factor);
				self.pad = (PAD * scale_factor).round() as u32;
				self.resize(self.window.inner_size());
				self.window.request_redraw();
			}
			WindowEvent::Focused(focused) => {
				self.focused = focused;
				self.reset_blink();
				self.window.request_redraw();
			}
			WindowEvent::ThemeChanged(theme) => {
				// The OS switched light/dark: follow it, as at startup.
				let light = theme == Theme::Light;
				self.palette = Palette::new(light);
				self.editor.set_background(if light { BgKind::Light } else { BgKind::Dark });
				self.painter.invalidate();
				self.window.request_redraw();
			}
			WindowEvent::Ime(ime) => {
				match ime {
					Ime::Preedit(text, _) => self.preedit = text,
					Ime::Commit(text) => {
						self.preedit.clear();
						// Typed text, one key per character, so it behaves
						// exactly like typing in every mode and prompt.
						for c in text.chars() {
							let ev = InputEvent::Key(KeyEvent::new_with_kind(
								KeyCode::Char(c),
								KeyModifiers::NONE,
								KeyEventKind::Press,
							));
							crate::input::handle_event(&mut self.editor, &ev);
						}
					}
					Ime::Disabled => self.preedit.clear(),
					Ime::Enabled => {}
				}
				// Composition text is painted over the grid; repaint all so
				// none of it lingers when it shrinks or ends.
				self.painter.invalidate();
				self.reset_blink();
				self.window.request_redraw();
			}
			WindowEvent::ModifiersChanged(m) => self.modifiers = m.state(),
			WindowEvent::KeyboardInput { event, .. } => {
				let events = input::convert_key(
					&event.logical_key,
					event.text.as_deref(),
					event.state,
					self.modifiers,
					cfg!(target_os = "macos"),
				);
				for ev in &events {
					crate::input::handle_event(&mut self.editor, ev);
				}
				if !events.is_empty() {
					self.reset_blink();
					self.window.request_redraw();
				}
			}
			WindowEvent::CursorMoved { position, .. } => {
				self.pointer = position;
				let cell = self.cell_at(position);
				if cell != self.pointer_cell {
					self.pointer_cell = cell;
					let kind = if self.left_down {
						MouseEventKind::Drag(MouseButton::Left)
					} else {
						MouseEventKind::Moved
					};
					self.send_mouse(kind);
				}
			}
			WindowEvent::MouseInput { state, button, .. } if input::is_left(button) => {
				self.left_down = state == ElementState::Pressed;
				self.pointer_cell = self.cell_at(self.pointer);
				let kind = if self.left_down {
					MouseEventKind::Down(MouseButton::Left)
				} else {
					MouseEventKind::Up(MouseButton::Left)
				};
				self.send_mouse(kind);
			}
			WindowEvent::MouseWheel { delta, .. } => {
				// A step scrolls a few lines, so a trackpad must travel about
				// that far to make one.
				let per_step = 3.0 * self.fonts.cell_h as f64;
				for kind in self.wheel.steps(delta, per_step) {
					self.send_mouse(kind);
				}
			}
			WindowEvent::RedrawRequested => self.draw(),
			_ => {}
		}
	}

	fn cell_at(&self, p: PhysicalPosition<f64>) -> (u16, u16) {
		input::pixel_to_cell(
			p.x,
			p.y,
			self.pad,
			self.fonts.cell_w,
			self.fonts.cell_h,
			self.editor.terminal_width,
			self.editor.terminal_height,
		)
	}

	fn send_mouse(&mut self, kind: MouseEventKind) {
		// `mouse = false` in the config turns pointer input off here too.
		if !self.editor.config.mouse {
			return;
		}
		if !matches!(kind, MouseEventKind::Moved) {
			self.reset_blink();
		}
		let (column, row) = self.pointer_cell;
		let ev = InputEvent::Mouse(MouseEvent {
			kind,
			column,
			row,
			modifiers: input::convert_modifiers(self.modifiers),
		});
		crate::input::handle_event(&mut self.editor, &ev);
		self.window.request_redraw();
	}

	/// Fit the grid to the window: as many whole cells as fit inside the
	/// margin, at least one of each.
	fn resize(&mut self, size: PhysicalSize<u32>) {
		let (w, h) = (size.width.max(1), size.height.max(1));
		if let (Some(nw), Some(nh)) = (NonZeroU32::new(w), NonZeroU32::new(h)) {
			let _ = self.surface.resize(nw, nh);
		}
		self.canvas = Canvas::new(w, h);
		self.painter.invalidate();
		self.ime_cell = None;
		let inner = |total: u32, cell: u32| ((total.saturating_sub(2 * self.pad)) / cell.max(1)).clamp(1, u16::MAX as u32) as u16;
		let cols = inner(w, self.fonts.cell_w);
		let rows = inner(h, self.fonts.cell_h);
		if (cols, rows) != (self.editor.terminal_width, self.editor.terminal_height) {
			crate::input::handle_event(&mut self.editor, &InputEvent::Resize(cols, rows));
		}
	}

	/// True when the cursor should blink: configured, and the window has the
	/// keyboard (an unfocused window shows a steady hollow cursor).
	fn blinking(&self) -> bool {
		self.focused && self.editor.config.cursor_blink
	}

	/// Show the cursor now and restart its blink cycle.
	fn reset_blink(&mut self) {
		self.blink_epoch = Instant::now();
	}

	fn draw(&mut self) {
		let previous = crate::render::compose_frame(&mut self.editor);
		let blink_on = !self.blinking() || blink_phase(self.blink_epoch.elapsed()).0;
		self.cursor_drawn = blink_on;
		let Some(screen) = self.editor.last_screen.as_ref() else {
			return;
		};
		let layout = Layout {
			pad: self.pad,
			cursor_color: self
				.editor
				.config
				.cursor_color_rgb()
				.map(|[r, g, b]| ((r as u32) << 16) | ((g as u32) << 8) | b as u32),
			focused: self.focused,
			cursor_on: blink_on && self.preedit.is_empty(),
		};
		self.painter.paint(
			&mut self.canvas,
			&mut self.fonts,
			&self.palette,
			&layout,
			screen,
			previous.as_ref(),
		);
		if !self.preedit.is_empty() && !screen.hide_cursor {
			paint::paint_preedit(&mut self.canvas, &mut self.fonts, &self.palette, &layout, screen, &self.preedit);
		}

		// Keep the IME candidate window next to the cursor.
		let cell = (screen.term_cursor_x, screen.term_cursor_y);
		if self.ime_cell != Some(cell) {
			self.ime_cell = Some(cell);
			let (cw, ch) = (self.fonts.cell_w, self.fonts.cell_h);
			let x = self.pad + cell.0 as u32 * cw;
			let y = self.pad + cell.1 as u32 * ch;
			self.window.set_ime_cursor_area(PhysicalPosition::new(x, y), PhysicalSize::new(cw, ch));
		}

		// softbuffer may hand back a buffer of another size mid-resize; skip
		// that frame rather than copy mismatched pixels.
		if let Ok(mut buffer) = self.surface.buffer_mut() {
			if buffer.len() == self.canvas.pixels.len() {
				buffer.copy_from_slice(&self.canvas.pixels);
				let _ = buffer.present();
			}
		}
		self.update_title();
	}

	fn update_title(&mut self) {
		let buf = self.editor.buffer();
		let title = format!("{}{} — dan", if buf.dirty { "● " } else { "" }, buf.display_name());
		if title != self.title {
			self.window.set_title(&title);
			self.title = title;
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn blink_starts_on_and_flips_each_period() {
		let ms = Duration::from_millis;
		assert_eq!(blink_phase(ms(0)), (true, BLINK));
		assert_eq!(blink_phase(ms(500)), (true, ms(30)));
		assert_eq!(blink_phase(ms(530)), (false, BLINK));
		assert_eq!(blink_phase(ms(1100)), (true, ms(1590 - 1100)));
	}
}
