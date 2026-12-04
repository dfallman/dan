//! Font loading, cell metrics, and a cache of rasterized glyphs.
//!
//! Every glyph is drawn into a fixed grid cell, so the font only needs to
//! answer two questions: how big is a cell, and what does this character look
//! like. cosmic-text supplies font fallback (emoji, CJK) and rasterization.

use std::collections::HashMap;

use cosmic_text::{
	Attrs, Buffer, Family, FontSystem, Metrics, Shaping, Style, SwashCache, SwashContent, Weight,
};

/// Monospace families tried, in order, when the config names none (or names
/// one that is not installed).
#[cfg(target_os = "macos")]
const DEFAULT_FAMILIES: &[&str] = &["Menlo", "Monaco", "SF Mono"];
#[cfg(target_os = "windows")]
const DEFAULT_FAMILIES: &[&str] = &["Cascadia Mono", "Consolas", "Courier New"];
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
const DEFAULT_FAMILIES: &[&str] = &["DejaVu Sans Mono", "Noto Sans Mono", "Liberation Mono"];

/// Line height as a multiple of the font size.
const LINE_HEIGHT: f32 = 1.3;

/// A rasterized glyph, positioned relative to its cell's top-left corner.
pub struct GlyphImage {
	pub left: i32,
	pub top: i32,
	pub width: u32,
	pub height: u32,
	/// True for colour bitmaps (emoji): `data` is RGBA. Otherwise it is an
	/// 8-bit coverage mask to tint with the cell's foreground.
	pub color: bool,
	pub data: Vec<u8>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct GlyphKey {
	ch: char,
	bold: bool,
	italic: bool,
}

pub struct Fonts {
	system: FontSystem,
	swash: SwashCache,
	/// A one-character layout buffer, reused to shape each new glyph.
	scratch: Buffer,
	/// The family cells are drawn in. Named explicitly: asking for generic
	/// "monospace" would let any installed monospace font cover a missing
	/// character first (a bitmap-only CJK font draws nothing), while a named
	/// family falls back per script (PingFang for Han, Apple Color Emoji).
	family: String,
	/// Font size in physical pixels (points × scale factor).
	px: f32,
	pub cell_w: u32,
	pub cell_h: u32,
	/// Baseline offset from the top of a cell, in pixels.
	pub baseline: i32,
	cache: HashMap<GlyphKey, Vec<GlyphImage>>,
}

impl Fonts {
	/// Load system fonts and size cells for `points` at `scale` (the
	/// window's scale factor). Loading fonts takes a moment; do it once.
	pub fn new(requested_family: &str, points: f32, scale: f64) -> Self {
		let mut system = FontSystem::new();
		let family = pick_family(&system, requested_family);
		let px = points * scale as f32;
		let metrics = Metrics::new(px, (px * LINE_HEIGHT).ceil());
		let scratch = Buffer::new(&mut system, metrics);
		let mut fonts = Self {
			system,
			swash: SwashCache::new(),
			scratch,
			family,
			px,
			cell_w: 1,
			cell_h: 1,
			baseline: 0,
			cache: HashMap::new(),
		};
		fonts.measure();
		fonts
	}

	/// Resize for a new font size or scale factor. Clears the glyph cache.
	pub fn set_size(&mut self, points: f32, scale: f64) {
		self.px = points * scale as f32;
		let metrics = Metrics::new(self.px, (self.px * LINE_HEIGHT).ceil());
		self.scratch.set_metrics(metrics);
		self.cache.clear();
		self.measure();
	}

	/// Cell size from the advance of 'M' and the line height; baseline from
	/// where cosmic-text puts it inside that line.
	fn measure(&mut self) {
		let attrs = attrs(&self.family, false, false);
		let mut buf = self.scratch.borrow_with(&mut self.system);
		buf.set_text("M", &attrs, Shaping::Advanced, None);
		let mut advance = self.px * 0.6;
		let mut baseline = self.px;
		let mut height = (self.px * LINE_HEIGHT).ceil();
		if let Some(run) = buf.layout_runs().next() {
			if let Some(g) = run.glyphs.first() {
				advance = g.w;
			}
			baseline = run.line_y - run.line_top;
			height = run.line_height;
		}
		self.cell_w = (advance.round() as u32).max(1);
		self.cell_h = (height.round() as u32).max(1);
		self.baseline = baseline.round() as i32;
	}

	/// The images that draw `ch` (usually one; none for blanks or when no
	/// font has the character).
	pub fn glyph(&mut self, ch: char, bold: bool, italic: bool) -> &[GlyphImage] {
		let key = GlyphKey { ch, bold, italic };
		if !self.cache.contains_key(&key) {
			let images = self.rasterize(key);
			self.cache.insert(key, images);
		}
		&self.cache[&key]
	}

	fn rasterize(&mut self, key: GlyphKey) -> Vec<GlyphImage> {
		if key.ch.is_whitespace() {
			return Vec::new();
		}
		let attrs = attrs(&self.family, key.bold, key.italic);
		let mut text = [0u8; 4];
		let text = key.ch.encode_utf8(&mut text);
		let mut buf = self.scratch.borrow_with(&mut self.system);
		buf.set_text(text, &attrs, Shaping::Advanced, None);

		// Collect glyph positions first: rasterizing needs the font system
		// that the layout borrow holds.
		let mut placed = Vec::new();
		for run in buf.layout_runs() {
			let baseline = (run.line_y - run.line_top).round() as i32;
			for g in run.glyphs {
				let phys = g.physical((0.0, 0.0), 1.0);
				placed.push((phys.cache_key, phys.x, phys.y + baseline));
			}
		}

		let mut images = Vec::new();
		for (cache_key, x, y) in placed {
			let Some(img) = self.swash.get_image_uncached(&mut self.system, cache_key) else {
				continue;
			};
			if img.placement.width == 0 || img.placement.height == 0 {
				continue;
			}
			let (color, data) = match img.content {
				SwashContent::Mask => (false, img.data),
				SwashContent::Color => (true, img.data),
				// Per-channel coverage; average it to a plain mask.
				SwashContent::SubpixelMask => (
					false,
					img.data
						.as_chunks::<4>()
						.0
						.iter()
						.map(|p| ((p[0] as u16 + p[1] as u16 + p[2] as u16) / 3) as u8)
						.collect(),
				),
			};
			images.push(GlyphImage {
				left: x + img.placement.left,
				top: y - img.placement.top,
				width: img.placement.width,
				height: img.placement.height,
				color,
				data,
			});
		}
		images
	}
}

fn attrs(family: &str, bold: bool, italic: bool) -> Attrs<'_> {
	Attrs::new()
		.family(Family::Name(family))
		.weight(if bold { Weight::BOLD } else { Weight::NORMAL })
		.style(if italic { Style::Italic } else { Style::Normal })
}

/// The requested family if installed, else the first installed default.
/// Returns the name as the font database spells it: a named family must
/// match exactly, and config values are compared ignoring case.
fn pick_family(system: &FontSystem, requested: &str) -> String {
	let installed = |name: &str| -> Option<String> {
		system.db().faces().find_map(|f| {
			f.families
				.iter()
				.find(|(fam, _)| fam.eq_ignore_ascii_case(name))
				.map(|(fam, _)| fam.clone())
		})
	};
	let requested = requested.trim();
	if !requested.is_empty() {
		if let Some(name) = installed(requested) {
			return name;
		}
	}
	DEFAULT_FAMILIES
		.iter()
		.find_map(|f| installed(f))
		.unwrap_or_else(|| DEFAULT_FAMILIES[0].to_string())
}

