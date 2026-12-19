use crate::frontend::Color;

// Colours are `crate::frontend::Color`: the 16 named ANSI colours, `Rgb`, or
// `AnsiValue` (an index into the 256-colour palette).
// Ansi values: https://www.ditig.com/256-colors-cheat-sheet

#[derive(Debug, Clone)]
pub struct Theme {
    pub toolbar_bg: Color,
    pub toolbar_fg: Color,
    pub toolbar_fg_dim: Color,
    /// Right-side toolbar info (^H Help · lang · encoding · Ln/Col).
    pub toolbar_info: Color,
    pub status_bg: Color,
    pub status_fg: Color,
    pub dirty_flag: Color,
    pub help_label: Color,
    pub prompt_bg: Color,
    pub prompt_fg: Color,
    pub active_row_bg: Color,
    pub mode_edit: Color,
    pub mode_select: Color,
    pub mode_search: Color,
    pub mode_goto: Color,
    pub mode_save: Color,
    pub mode_danger: Color,
    pub mode_replace: Color,
    /// The app's primary accent color: the ▌ glyphs throughout the app
    /// (status bar, palette, prompt, help) and the Edit/Sel mode label.
    /// `accent`, `status_bg`, `mode_edit`, and `mode_select` derive from it.
    pub primary: Color,
    pub accent: Color,
    pub warning: Color,
    pub error: Color,
    pub empty_space: Color,
    pub text_main: Color,
    // Text Rendering
    pub line_nr: Color,
    pub line_nr_active: Color,
    /// Gutter colours for lines changed on disk by another program.
    pub external_change_bg: Color,
    pub external_change_fg: Color,
    /// Gutter colours for lines where a disk change conflicted and the user
    /// deferred the choice.
    pub external_conflict_bg: Color,
    pub external_conflict_fg: Color,
    /// Background of lines a file was opened with highlighted
    /// (`dan +10-16 file`). Subtle, so syntax colours stay readable.
    pub highlight_bg: Color,
    pub eof_marker: Color,
    pub selection_bg: Color,
    pub selection_fg: Color,
    pub match_bg: Color,
    pub match_fg: Color,
    pub active_match_bg: Color,
    pub active_match_fg: Color,

    // Overlays & Prompts
    pub prompt_info: Color,
    pub prompt_warning_bg: Color,
    pub prompt_warning_fg: Color,
    pub prompt_danger_bg: Color,
    pub prompt_danger_fg: Color,
    pub hotkey: Color,

    /// Command-palette (Ctrl-P) chrome colours — kept separate from prompt
    /// colours so the modal can be retuned without affecting other overlays.
    pub palette: PaletteTheme,
}

/// Colours used exclusively by the command palette modal.
#[derive(Debug, Clone)]
pub struct PaletteTheme {
    pub bg: Color,
    pub fg: Color,
    pub border: Color,
    pub dim: Color,
    pub accent: Color,
    /// Action key hints (e.g. `⌃F`) in the result list.
    pub hint: Color,
    pub section_buffers: Color,
    pub section_files: Color,
    pub section_commands: Color,
    /// Foreground used when dimming the editor behind the open palette.
    pub backdrop_dim: Color,
}

impl PaletteTheme {
    pub fn section_fg(&self, group: u8) -> Color {
        match group {
            0 => self.section_buffers,
            1 => self.section_files,
            2 => self.section_commands,
            _ => self.dim,
        }
    }
}

impl Theme {
    pub fn default(is_light_bg: bool) -> Self {
        if is_light_bg {
            // Light theme
            Self {
                toolbar_bg: Color::AnsiValue(254),
                toolbar_fg: Color::AnsiValue(16),
                toolbar_fg_dim: Color::DarkGrey,
                toolbar_info: Color::DarkGrey,
                status_bg: Color::Blue,
                status_fg: Color::AnsiValue(16),
                dirty_flag: Color::Blue,
                help_label: Color::AnsiValue(16),
                prompt_bg: Color::White,
                prompt_fg: Color::AnsiValue(16),
                active_row_bg: Color::AnsiValue(254),
                mode_edit: Color::Blue,
                mode_select: Color::Blue,
                mode_search: Color::DarkYellow,
                mode_goto: Color::DarkCyan,
                mode_save: Color::DarkGreen,
                mode_danger: Color::DarkRed,
                mode_replace: Color::DarkMagenta,
                accent: Color::DarkMagenta,
                primary: Color::DarkMagenta,
                warning: Color::DarkYellow,
                error: Color::DarkRed,
                empty_space: Color::White,
                text_main: Color::AnsiValue(16),

                line_nr: Color::Grey,
                line_nr_active: Color::Blue,
                external_change_bg: Color::Yellow,
                external_change_fg: Color::AnsiValue(16),
                external_conflict_bg: Color::Red,
                external_conflict_fg: Color::AnsiValue(16),
                highlight_bg: Color::Rgb { r: 0xfb, g: 0xf3, b: 0xd0 }, // pale yellow
                eof_marker: Color::Grey,
                selection_bg: Color::Cyan,
                selection_fg: Color::AnsiValue(16),
                match_bg: Color::Yellow,
                match_fg: Color::AnsiValue(16),
                active_match_bg: Color::Rgb { r: 0xad, g: 0xd8, b: 0xe6 }, // light blue
                active_match_fg: Color::AnsiValue(16),

                prompt_info: Color::DarkGrey,
                prompt_warning_bg: Color::Yellow,
                prompt_warning_fg: Color::AnsiValue(16),
                prompt_danger_bg: Color::Red,
                prompt_danger_fg: Color::AnsiValue(16),
                hotkey: Color::Blue,
                palette: PaletteTheme {
                    bg: Color::White,
                    fg: Color::AnsiValue(16),
                    border: Color::DarkGrey,
                    dim: Color::DarkGrey,
                    accent: Color::DarkMagenta,
                    hint: Color::DarkGrey,
                    section_buffers: Color::DarkGrey,
                    section_files: Color::Blue,
                    section_commands: Color::DarkCyan,
                    backdrop_dim: Color::Grey,
                },
            }
        } else {
            // Dark theme. `primary` is the app accent (▌ glyphs + Edit/Sel
            // mode label); a warm yellow (#dbb86d), switched from the old
            // cyan/blue. Change it here to retint all primary chrome at once.
            let primary = Color::Rgb { r: 0xdb, g: 0xb8, b: 0x6d };
            // The ^S/^A key-hint accent, reused for the toolbar's right-side
            // info (^H Help · lang · encoding · Ln/Col).
            let key_hint = Color::Blue;
            Self {
                toolbar_bg: Color::AnsiValue(236),
                toolbar_fg: Color::White,
                // DarkGrey (ANSI bright-black) renders near-invisible on the
                // dark backgrounds of many terminals; use plain white for now.
                toolbar_fg_dim: Color::White,
                toolbar_info: key_hint,
                status_bg: primary,                     // fg of the ▌ status/help/prompt glyphs (misnomer)
                status_fg: Color::AnsiValue(16),
                dirty_flag: Color::Blue,                // dirty is file has been edited
                help_label: primary,
                prompt_bg: Color::AnsiValue(236),
                prompt_fg: Color::White,
                active_row_bg: Color::AnsiValue(236),
                mode_edit: primary,
                mode_select: primary,
                mode_search: Color::DarkYellow,
                mode_goto: Color::DarkCyan,
                mode_save: Color::DarkGreen,
                mode_danger: Color::DarkRed,
                mode_replace: Color::DarkMagenta,
                accent: primary,
                primary,
                warning: Color::Yellow,
                error: Color::Red,
                empty_space: Color::AnsiValue(236),
                text_main: Color::White,

                // Line numbers (and whitespace markers ·→↵, which reuse
                // line_nr) and the past-EOF ⋅ filler read better dim —
                // keep DarkGrey here.
                line_nr: Color::DarkGrey,
                line_nr_active: Color::White,
                external_change_bg: Color::Yellow,
                external_change_fg: Color::AnsiValue(16),
                external_conflict_bg: Color::Red,
                external_conflict_fg: Color::AnsiValue(16),
                highlight_bg: Color::Rgb { r: 0x3a, g: 0x35, b: 0x22 }, // dim amber
                eof_marker: Color::DarkGrey,
                selection_bg: Color::Cyan,
                selection_fg: Color::AnsiValue(16),
                match_bg: Color::Yellow,
                match_fg: Color::AnsiValue(16),
                active_match_bg: Color::Rgb { r: 0xad, g: 0xd8, b: 0xe6 }, // light blue
                active_match_fg: Color::AnsiValue(16),

                prompt_info: Color::White,
                prompt_warning_bg: Color::Yellow,
                prompt_warning_fg: Color::AnsiValue(16),
                prompt_danger_bg: Color::Red,
                prompt_danger_fg: Color::AnsiValue(16),
                hotkey: key_hint,
                palette: PaletteTheme {
                    bg: Color::AnsiValue(236),
                    fg: Color::White,
                    border: Color::AnsiValue(244), // mid-grey (#808080)
                    dim: Color::White,
                    accent: primary,
                    hint: Color::White,
                    section_buffers: Color::White,
                    section_files: key_hint,
                    section_commands: Color::DarkCyan,
                    backdrop_dim: Color::DarkGrey,
                },
            }
        }
    }
}
