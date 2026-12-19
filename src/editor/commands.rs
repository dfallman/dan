/// All editor commands — pico-style, no modal keybindings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
	// -- Motion --
	MoveLeft,
	MoveRight,
	MoveUp,
	MoveDown,
	MoveLineStart,
	MoveLineEnd,
	MoveLogicalLineStart,
	MoveLogicalLineEnd,
	MoveWordForward,
	MoveWordBackward,
	SwapLineUp,
	SwapLineDown,
	MoveBufferTop,
	MoveBufferBottom,
	PageUp,
	PageDown,
	ScrollViewportUp,
	ScrollViewportDown,
	MoveFastUp,
	MoveFastDown,

	// -- Selection (shift+arrows) --
	SelectLeft,
	SelectRight,
	SelectUp,
	SelectDown,
	SelectWordForward,
	SelectWordBackward,
	SelectLineStart,
	SelectLineEnd,
	SelectLogicalLineStart,
	SelectLogicalLineEnd,
	SelectAll,

	// -- Mouse --
	MouseDown { col: u16, row: u16, extend: bool },
	MouseDrag { col: u16, row: u16 },
	MouseUp { col: u16, row: u16 },
	/// Pointer moved with no button held (only reported while mouse capture is on).
	MouseMove { col: u16, row: u16 },

	// -- Editing --
	InsertChar(char),
	InsertString(String),
	InsertNewline,
	InsertTab,
	Dedent,
	DeleteBackward,
	DeleteForward,
	DeleteLine,
	DuplicateLineOrSelection,
	FormatDocument,

	// -- Undo / Redo --
	Undo,
	Redo,

	// -- Clipboard (GUI-style) --
	Copy,
	Cut,
	Paste,

	// -- Search --
	SearchForward,
	SearchNext,
	SearchPrev,
	SearchInsertChar(char),
	SearchDeleteChar,
	SearchConfirm,
	SearchCancel,
	SearchConvertToReplace,

	// -- Global Replace --
	ReplaceInsertChar(char),
	ReplaceDeleteChar,
	ReplaceWithConfirm,
	ReplaceActionYes,
	ReplaceActionNo,
	ReplaceActionAll,
	ReplaceCancel,

	// -- Go-to-line --
	GoToLineOpen,
	GoToLineInsertChar(char),
	GoToLineDeleteChar,
	GoToLineConfirm,
	GoToLineCancel,

	// -- Save As --
	SaveAsOpen,
	SaveAsInsertChar(char),
	SaveAsDeleteChar,
	PromptCursorLeft,
	PromptCursorRight,
	SaveAsConfirm,
	SaveAsCancel,

	// -- Overwrite confirmation --
	ConfirmOverwrite,
	CancelOverwrite,

	// -- File --
	Save,
	Quit,
	/// Discard the active buffer's dirty state and advance to the next dirty
	/// buffer in the quit cycle. Used by Ctrl-F in ConfirmQuit mode.
	ForceQuit,
	/// Unconditional immediate exit — the panic-button shortcut (Ctrl-Shift-C)
	/// and the recover-swap "give up" keys (Esc, Ctrl-Q).
	ForceQuitAll,
	SaveAndQuit,
	CancelQuit,
	OpenFilePicker,
	NewBuffer,
	ReloadBuffer,
	CloseBuffer,
	CloseOthers,
	CloseAll,
	SaveAll,

	RecoverSwapAccept,
	RecoverSwapDecline,
	RecoverSwapLater,
	ExternalKeepMine,
	ExternalTakeTheirs,
	ExternalDecideLater,

	// -- Palette --
	PaletteOpen,
	PaletteInsertChar(char),
	PaletteDeleteChar,
	PaletteUp,
	PaletteDown,
	PalettePageUp,
	PalettePageDown,
	PaletteConfirm,
	PaletteCancel,
	/// Left click at screen (col, row) while the palette is open.
	PaletteClick { col: u16, row: u16 },
	PaletteCloseBuffer,
	PaletteClosePromptSave,
	#[allow(dead_code)]
	PaletteClosePromptDiscard,
	#[allow(dead_code)]
	PaletteClosePromptCancel,

	// -- Path / Metadata --
	CopyPathAbs,
	CopyPathRel,
	RevealInFinder,
	OpenContainingFolder,
	ShowBufferInfo,
	ClearChangeMarks,
	/// Drop the highlight a file was opened with (Esc, or the palette).
	ClearHighlight,

	// -- Format / Encoding --
	IndentSpaces,
	IndentTabs,
	TabWidth(usize),
	LineEndingsLF,
	LineEndingsCRLF,
	TrimTrailingWhitespaceNow,
	ConvertTabsToSpaces,
	ConvertSpacesToTabs,

	// -- Text Transforms --
	SortLinesAsc,
	SortLinesDesc,
	DedupAdjacent,
	ConvertUpper,
	ConvertLower,
	ConvertTitle,
	ReverseSelection,

	// -- Misc --
	ToggleWrap,
	ToggleWhitespace,
	ToggleHelp,
	ToggleSyntax,
	ToggleComment,
	ToggleLineNumbers,
	ReloadConfiguration,
	ShowRecentFiles,
	ShowVersion,
	Noop,
}

impl Command {
	/// Changes a buffer's text or writes to disk; refused in read-only mode.
	/// Every variant is listed, with no `_` arm, so a new command has to be
	/// classified before it compiles.
	pub fn is_edit(&self) -> bool {
		use Command::*;
		match self {
			SwapLineUp | SwapLineDown
			| InsertChar(_) | InsertString(_) | InsertNewline | InsertTab | Dedent
			| DeleteBackward | DeleteForward | DeleteLine | DuplicateLineOrSelection
			| FormatDocument | Undo | Redo | Cut | Paste
			| SearchConvertToReplace | ReplaceWithConfirm | ReplaceActionYes | ReplaceActionAll
			| SaveAsOpen | SaveAsConfirm | ConfirmOverwrite
			| Save | SaveAndQuit | SaveAll | NewBuffer | PaletteClosePromptSave
			| RecoverSwapAccept
			| LineEndingsLF | LineEndingsCRLF | TrimTrailingWhitespaceNow
			| ConvertTabsToSpaces | ConvertSpacesToTabs
			| SortLinesAsc | SortLinesDesc | DedupAdjacent
			| ConvertUpper | ConvertLower | ConvertTitle | ReverseSelection
			| ToggleComment => true,

			MoveLeft | MoveRight | MoveUp | MoveDown | MoveLineStart | MoveLineEnd
			| MoveLogicalLineStart | MoveLogicalLineEnd | MoveWordForward | MoveWordBackward
			| MoveBufferTop | MoveBufferBottom | PageUp | PageDown
			| ScrollViewportUp | ScrollViewportDown | MoveFastUp | MoveFastDown
			| SelectLeft | SelectRight | SelectUp | SelectDown
			| SelectWordForward | SelectWordBackward | SelectLineStart | SelectLineEnd
			| SelectLogicalLineStart | SelectLogicalLineEnd | SelectAll
			| MouseDown { .. } | MouseDrag { .. } | MouseUp { .. } | MouseMove { .. }
			| Copy
			| SearchForward | SearchNext | SearchPrev | SearchInsertChar(_) | SearchDeleteChar
			| SearchConfirm | SearchCancel
			| ReplaceInsertChar(_) | ReplaceDeleteChar | ReplaceActionNo | ReplaceCancel
			| GoToLineOpen | GoToLineInsertChar(_) | GoToLineDeleteChar | GoToLineConfirm
			| GoToLineCancel
			| SaveAsInsertChar(_) | SaveAsDeleteChar | PromptCursorLeft | PromptCursorRight
			| SaveAsCancel | CancelOverwrite
			| Quit | ForceQuit | ForceQuitAll | CancelQuit
			| OpenFilePicker | ReloadBuffer | CloseBuffer | CloseOthers | CloseAll
			| RecoverSwapDecline | RecoverSwapLater
			| ExternalKeepMine | ExternalTakeTheirs | ExternalDecideLater
			| PaletteOpen | PaletteInsertChar(_) | PaletteDeleteChar | PaletteUp | PaletteDown
			| PalettePageUp | PalettePageDown | PaletteConfirm | PaletteCancel
			| PaletteClick { .. } | PaletteCloseBuffer
			| PaletteClosePromptDiscard | PaletteClosePromptCancel
			| CopyPathAbs | CopyPathRel | RevealInFinder | OpenContainingFolder
			| ShowBufferInfo | ClearChangeMarks | ClearHighlight
			| IndentSpaces | IndentTabs | TabWidth(_)
			| ToggleWrap | ToggleWhitespace | ToggleHelp | ToggleSyntax | ToggleLineNumbers
			| ReloadConfiguration | ShowRecentFiles | ShowVersion
			| Noop => false,
		}
	}
}

/// Categorises edits for undo grouping: consecutive same-kind edits collapse
/// into one undo step, kind-changes commit a snapshot.
#[derive(PartialEq, Clone, Copy, Debug)]
pub enum EditAction {
    Insert,
    Whitespace,
    Delete,
    Other,
}
