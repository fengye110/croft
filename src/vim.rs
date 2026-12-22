//! Native modal (vim-style) editing for the editor pane.
//!
//! This module is a pure input state machine: it consumes [`KeyEvent`]s and
//! emits [`VimAction`]s describing the editing intent, without ever touching
//! an `Editor`. The application layer (`app::apply_vim_action`) maps those
//! intents onto the editor's existing primitives (`move_left`, `delete_lines`,
//! `yank_lines`, ...). Keeping the parser side-effect-free is what makes the
//! brittle parts — counts, operator-pending, text objects, `f`/`t`, search,
//! ex-commands — unit-testable in isolation.
//!
//! Scope is the practical daily-driver subset: Normal / Insert / Replace /
//! Visual (charwise, linewise, block) modes, full motions & text objects,
//! operators (`d y c > < gu gU g~ gc`), registers (`""`, `"0`–`"9`, `"a`–`"z`,
//! `"-`, `"_`, `"+`, `"*`), marks, `.` repeat, macros (`q`/`@`), `/ ? n N`
//! search with incsearch, and `:` ex-commands including `:s///`. It is an
//! emulation, not embedded neovim: plugins and `init.lua` are out of scope (a
//! real `nvim` still runs in croft's shell pane for that).
//!
//! When vim mode is disabled the machine reports [`VimKeyResult::PassThrough`]
//! for every key, so the editor behaves exactly as before.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// High-level mode shown in the status bar and used to decide whether keys
/// reach the underlying editor (Insert/Replace) or are interpreted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VimMode {
    Normal,
    Insert,
    /// `R` — replace characters as they are typed (backed by the editor's
    /// overwrite mode).
    Replace,
    Visual,
    VisualLine,
    VisualBlock,
    /// Typing an ex command after `:`.
    Command,
    /// Typing a search pattern after `/` or `?`.
    Search,
}

/// Which case transform an operator or visual command applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaseKind {
    Lower,
    Upper,
    Toggle,
}

/// A screen movement emitted as an action so the app can route it through
/// the shared scrolling commands while keeping Vim's selection invariants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageMove {
    PageUp,
    PageDown,
    HalfPageUp,
    HalfPageDown,
    ScrollLineUp,
    ScrollLineDown,
    RevealCenter,
    RevealTop,
    RevealBottom,
}

/// `za`/`zc`/`zo`/`zC`/`zO`/`zM`/`zR` folding commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FoldAction {
    Toggle,
    Close,
    Open,
    CloseRecursive,
    OpenRecursive,
    CloseAll,
    OpenAll,
}

/// The three operators in scope. Each combines with a motion, a text object,
/// or itself (the doubled linewise form `dd`/`yy`/`cc`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Delete,
    Yank,
    Change,
}

/// Direction of a character search (`f`/`t` family) within the current line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FindKind {
    /// `f` — land on the next occurrence to the right.
    CharForward,
    /// `t` — land just before the next occurrence to the right.
    TillForward,
    /// `F` — land on the previous occurrence to the left.
    CharBackward,
    /// `T` — land just after the previous occurrence to the left.
    TillBackward,
}

/// A cursor movement. Distances default to one cell; counts are carried
/// separately on the emitted action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    Left,
    Right,
    Up,
    Down,
    WordForward,
    WordBackward,
    WordEnd,
    /// `0` — first column.
    LineStart,
    /// `^` — first non-blank column.
    FirstNonBlank,
    /// `$` — end of line.
    LineEnd,
    /// `gg` with no count.
    FileStart,
    /// `G` with no count.
    FileEnd,
    /// `{n}G` or `{n}gg` — jump to an absolute 1-based line.
    GotoLine(usize),
    /// `f`/`t`/`F`/`T` with the resolved target character.
    Find(FindKind, char),
    /// `;` — repeat the last `f`/`t` in its original direction.
    RepeatFind,
    /// `,` — repeat the last `f`/`t` reversed.
    RepeatFindRev,
    /// `<CR>` / `+` — first non-blank of the next line.
    DownFirstNonBlank,
    /// `-` — first non-blank of the previous line.
    UpFirstNonBlank,
    /// `W` — next WORD (whitespace-delimited run).
    WordForwardBig,
    /// `B` — previous WORD.
    WordBackwardBig,
    /// `E` — end of next WORD.
    WordEndBig,
    /// `ge` — end of previous word.
    WordEndBackward,
    /// `gE` — end of previous WORD.
    WordEndBackwardBig,
    /// `}` / `{` — next / previous paragraph.
    ParagraphForward,
    ParagraphBackward,
    /// `)` / `(` — next / previous sentence.
    SentenceForward,
    SentenceBackward,
    /// `H` / `M` / `L` — top / middle / bottom of the viewport.
    ViewportTop,
    ViewportMiddle,
    ViewportBottom,
    /// `_` — linewise current line, first non-blank.
    LineUnderline,
    /// `g_` — last non-blank character of the line.
    LastNonBlank,
    /// `%` — matching bracket under or after the cursor.
    MatchingBracket,
    /// `{N}%` — jump to N percent of the file.
    BufferPercent(usize),
    /// `{N}|` — jump to the 1-based screen column N.
    GotoColumn(usize),
    /// `gj` / `gk` — down / up by visual row (logical line when wrap is off).
    VisualDown,
    VisualUp,
    /// `]]` / `[[` — next / previous top-level `{` section.
    SectionForward,
    SectionBackward,
    /// `])` / `[(` — next / previous unmatched `)` / `(`.
    UnmatchedParenForward,
    UnmatchedParenBackward,
    /// `]}` / `[{` — next / previous unmatched `}` / `{`.
    UnmatchedBraceForward,
    UnmatchedBraceBackward,
}

/// Text objects selected after an operator (or in Visual mode) by `i`/`a`
/// plus the object key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextObject {
    /// `iw` — the word under the cursor, no surrounding whitespace.
    InnerWord,
    /// `aw` — the word under the cursor plus trailing/leading whitespace.
    AWord,
    /// `iW` / `aW` — whitespace-delimited WORD.
    InnerBigWord,
    ABigWord,
    /// Quote-delimited string; the char is `"`, `'` or `` ` ``.
    InnerQuote(char),
    AQuote(char),
    /// Bracketed regions: `i(`/`ib`, `i[`, `i{`/`iB`, `i<`.
    InnerParen,
    AParen,
    InnerBracket,
    ABracket,
    InnerBrace,
    ABrace,
    InnerAngle,
    AAngle,
    /// Paragraphs and sentences.
    InnerParagraph,
    AParagraph,
    InnerSentence,
    ASentence,
    /// HTML/XML tag block (`it` / `at`).
    InnerTag,
    ATag,
}

/// What an operator acts on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Motion(Motion),
    /// The doubled-operator linewise form (`dd`, `yy`, `cc`).
    Lines,
    Object(TextObject),
}

/// Where `i a I A o O` place the cursor before entering Insert mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InsertAt {
    /// `i` — before the cursor.
    Cursor,
    /// `a` — after the cursor.
    After,
    /// `I` — first non-blank of the line.
    LineStart,
    /// `A` — end of the line.
    LineEnd,
    /// `o` — open a new line below.
    Below,
    /// `O` — open a new line above.
    Above,
}

/// Paste placement for `p` / `P`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasteAt {
    /// `p` — after the cursor / below the line.
    After,
    /// `P` — before the cursor / above the line.
    Before,
}

/// Search direction for `/` `?` and the `n` `N` repeats.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchDir {
    Forward,
    Backward,
}

impl SearchDir {
    fn reversed(self) -> Self {
        match self {
            SearchDir::Forward => SearchDir::Backward,
            SearchDir::Backward => SearchDir::Forward,
        }
    }
}

/// A resolved editing intent. The application layer translates each variant
/// into calls on the editor; the vim machine never mutates a buffer itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VimAction {
    Move(Motion, usize),
    Operate {
        op: Op,
        target: Target,
        count: usize,
    },
    /// `gu` / `gU` / `g~` applied to a motion, text object or doubled line.
    CaseOperate {
        kind: CaseKind,
        target: Target,
        count: usize,
    },
    /// `gc` comment operator applied to a motion, text object or `gcc`.
    CommentOperate {
        target: Target,
        count: usize,
    },
    /// `>>` / `<<` / `>{motion}` / `<{motion}`.
    IndentOperate {
        dedent: bool,
        target: Target,
        count: usize,
    },
    VisualIndent {
        dedent: bool,
        count: usize,
    },
    VisualCase(CaseKind),
    VisualComment,
    /// `viw` / `vaw` and friends in Visual mode.
    VisualTextObject {
        obj: TextObject,
        count: usize,
    },
    /// `o` / `O` in Visual mode: swap the selection anchor and cursor.
    VisualSwapEnds,
    /// `p` / `P` in Visual mode: replace the selection with the register.
    VisualPaste(PasteAt),
    /// `I` / `A` in Visual mode: insert at the start or end of the selection.
    VisualInsert {
        at_end: bool,
    },
    /// `r{char}` with a Visual selection: fill it with `char`.
    VisualReplaceChar(char),
    DeleteChar(usize),
    /// `r{char}` with a count: replace characters under the cursor.
    ReplaceChar(char, usize),
    /// `~` with a count: toggle the case of characters under the cursor.
    ToggleCase(usize),
    /// `J` / `gJ` with a count.
    JoinLines {
        count: usize,
        with_space: bool,
    },
    Insert(InsertAt),
    /// `{count}i` / `{count}a` / `{count}o` ...: the count is meaningful
    /// (insert repetition for i/a/I/A, opened lines for o/O).
    InsertCounted(InsertAt, usize),
    /// `Ctrl+v` in Insert mode followed by a literal character.
    InsertLiteral(char),
    EnterReplace,
    ExitReplace,
    /// Repeat the recorded Insert-mode keys `times` more times; `newline`
    /// separates repetitions with a line break (Vim's linewise `o`/`O`),
    /// and `above` places those new lines above the current one (`O`).
    RepeatInsert {
        keys: Vec<KeyEvent>,
        times: usize,
        newline: bool,
        above: bool,
    },
    Paste(PasteAt, usize),
    /// `gp` / `gP` — paste like `p`/`P`, leaving the cursor just after the
    /// pasted text.
    PasteCursorAfter(PasteAt, usize),
    /// `gv` — reselect the last visual selection.
    ReselectVisual {
        anchor: (usize, usize),
        cursor: (usize, usize),
        line: bool,
        block: bool,
    },
    /// `gi` — resume Insert mode at the last insert position.
    ResumeInsert,
    /// `K` — show hover documentation at the caret.
    ShowHover,
    /// `Tab` on the `:`/`/` line: ask the app to complete the current token.
    CompleteCmdline,
    /// `m{a-zA-Z}` — set a mark at the cursor.
    SetMark(char),
    /// `'{mark}` / `` `{mark} `` — jump to a mark, linewise to its first
    /// non-blank or to its exact row/column.
    JumpMark {
        mark: char,
        linewise: bool,
    },
    /// Insert-mode `Ctrl+h`: delete the character before the caret.
    InsertBackspace,
    /// Insert-mode `Ctrl+w`: delete the word before the caret.
    InsertDeleteWordLeft,
    /// Insert-mode `Ctrl+u`: delete back to the start of the line.
    InsertDeleteToLineStart,
    /// Insert-mode `Ctrl+r{reg}`: insert a register's text literally.
    InsertRegister(char),
    /// Insert-mode `Ctrl+o{cmd}`: run one Normal-mode command, then return
    /// to Insert mode at the cursor it left behind.
    OneShot(Vec<VimAction>),
    /// `.` — repeat the last change; `Some(n)` is a fresh count typed before
    /// the dot, overriding the recorded change's count.
    Repeat(Option<usize>),
    /// A `"{reg}` prefix wrapping the action that consumes or writes the
    /// selected register (`"ayy`, `"ap`, `"_dd`, `"+y`, ...).
    Register {
        reg: char,
        action: Box<VimAction>,
    },
    Undo,
    Redo,
    UndoCount(usize),
    RedoCount(usize),
    /// `Ctrl+a` / `Ctrl+x`: bump the number under the cursor.
    BumpNumber(i64),
    EnterVisual {
        line: bool,
    },
    ExitVisual,
    /// Apply an operator to the active visual selection, then leave Visual.
    VisualOperate(Op),
    /// Leave Insert mode; the app clamps the caret one cell left (vim style).
    ExitInsert,
    /// Run an ex command (text after `:`, without the colon).
    RunEx(String),
    /// Execute a search for `pattern` in `dir`, advancing `count` matches
    /// (default 1) and optionally applying `op` (`d/foo`, `c?bar`, `dn`) over
    /// the exclusive span to the landing match (#1043).
    Search {
        dir: SearchDir,
        pattern: String,
        count: usize,
        op: Option<Op>,
    },
    /// `*` / `#` / `g*` / `g#`: search for the word under the cursor.
    SearchWord {
        dir: SearchDir,
        whole: bool,
        count: usize,
        op: Option<Op>,
    },
    /// Scrolling / viewport command (`Ctrl+d`/`Ctrl+u`/`zz`/`zt`/`zb`/...).
    Page(PageMove),
    /// `:noh` / `Ctrl+l`.
    ClearSearchHighlight,
    /// `Ctrl+g`: show file name, line and progress.
    ShowInfo,
    GoToDefinition,
    GoToReferences,
    OpenLink,
    OpenFileUnderCursor {
        force: bool,
    },
    NextTab,
    PrevTab,
    GotoTab(usize),
    NavBack,
    NavForward,
    /// `ZZ` — save and close the current tab.
    SaveAndClose,
    /// `ZQ` — close the current tab discarding changes.
    DiscardAndClose,
    FocusGroupLeft,
    FocusGroupRight,
    FocusGroupUp,
    FocusGroupDown,
    FocusNextGroup,
    FocusPrevGroup,
    CloseOtherGroups,
    SplitEditor,
    VsplitEditor,
    CloseCurrentTab,
    /// `Ctrl+^` / `Ctrl+6` — switch to the alternate file.
    AlternateFile,
    /// `]d` / `[d` — next / previous diagnostic.
    NextDiagnostic,
    PrevDiagnostic,
    /// `]c` / `[c` — next / previous Git change hunk.
    NextChange,
    PrevChange,
    Fold(FoldAction),
    /// Clear any pending operator/count and drop the visual selection.
    ClearPending,
    /// `q{a-z}` — start recording into a register, or `q` while recording
    /// stops it. The app owns the recording; the machine only routes the key.
    MacroRecord(Option<char>),
    /// `@{a-z}` with a count; `@@` replays the last macro (`None`).
    MacroReplay(Option<char>, usize),
}

/// The outcome of feeding one key to the machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VimKeyResult {
    /// The key was interpreted; apply these actions and do not let the editor
    /// see the key. An empty vector means "consumed, nothing to do yet" (e.g.
    /// a pending operator or a digit of a count).
    Consumed(Vec<VimAction>),
    /// The key is not claimed by vim; the editor should handle it normally
    /// (Insert-mode typing, or any Cmd/Ctrl shortcut in Normal mode).
    PassThrough,
}

/// The operator awaiting a target. Delete/yank/change keep the public
/// [`Op`]; case, comment and indent operators have their own actions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Operator {
    Basic(Op),
    Lower,
    Upper,
    ToggleCase,
    Comment,
    Indent,
    Dedent,
}

impl Operator {
    /// The key that doubles this operator into its linewise form
    /// (`dd`, `yy`, `cc`, `guu`, `gcc`, `>>`, ...).
    fn double_char(self) -> char {
        match self {
            Operator::Basic(Op::Delete) => 'd',
            Operator::Basic(Op::Yank) => 'y',
            Operator::Basic(Op::Change) => 'c',
            Operator::Lower => 'u',
            Operator::Upper => 'U',
            Operator::ToggleCase => '~',
            Operator::Comment => 'c',
            Operator::Indent => '>',
            Operator::Dedent => '<',
        }
    }

    fn basic(self) -> Option<Op> {
        match self {
            Operator::Basic(op) => Some(op),
            _ => None,
        }
    }

    /// The `showcmd` spelling of this operator prefix.
    fn display(self) -> &'static str {
        match self {
            Operator::Basic(Op::Delete) => "d",
            Operator::Basic(Op::Yank) => "y",
            Operator::Basic(Op::Change) => "c",
            Operator::Lower => "gu",
            Operator::Upper => "gU",
            Operator::ToggleCase => "g~",
            Operator::Comment => "gc",
            Operator::Indent => ">",
            Operator::Dedent => "<",
        }
    }
}

/// Turn an armed operator plus its resolved target into its public action.
fn operator_action(op: Operator, target: Target, count: usize) -> VimAction {
    match op {
        Operator::Basic(op) => VimAction::Operate { op, target, count },
        Operator::Lower => VimAction::CaseOperate {
            kind: CaseKind::Lower,
            target,
            count,
        },
        Operator::Upper => VimAction::CaseOperate {
            kind: CaseKind::Upper,
            target,
            count,
        },
        Operator::ToggleCase => VimAction::CaseOperate {
            kind: CaseKind::Toggle,
            target,
            count,
        },
        Operator::Comment => VimAction::CommentOperate { target, count },
        Operator::Indent => VimAction::IndentOperate {
            dedent: false,
            target,
            count,
        },
        Operator::Dedent => VimAction::IndentOperate {
            dedent: true,
            target,
            count,
        },
    }
}

/// What a pending `m` / `'` / `` ` `` prefix will do with its mark character.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MarkPending {
    Set,
    JumpLine,
    JumpExact,
}

/// The modal editing state for the editor pane. One instance lives on `App`.
#[derive(Clone, Debug)]
pub struct VimState {
    pub enabled: bool,
    mode: VimMode,
    /// Count accumulated for the next motion/command (`None` = unset = 1).
    count: Option<usize>,
    /// Operator awaiting its target, set by `d`/`y`/`c`, `>`, `<`, `gu`... in
    /// Normal mode.
    pending_op: Option<Operator>,
    /// Count captured at the moment the operator was pressed.
    op_count: Option<usize>,
    /// `f`/`t`/`F`/`T` awaiting their target character.
    pending_find: Option<FindKind>,
    /// `r` pressed in Normal mode (with its count), awaiting the replacement
    /// character.
    pending_replace: Option<usize>,
    /// `r` pressed in Visual mode, awaiting the fill character.
    pending_visual_replace: bool,
    /// `"` pressed in Normal/Visual/Operator-Pending mode, awaiting the
    /// register name.
    pending_register_input: bool,
    /// Register selected by `"{reg}` for the command currently being typed.
    pending_register: Option<char>,
    /// `q` pressed in Normal mode, awaiting the register letter. Set only
    /// when not already recording — a second `q` stops instead.
    pending_record: bool,
    /// The APP's recording state, pushed in by [`VimState::set_recording`]
    /// after every change. Never written by the machine: `q` needs to know
    /// whether it starts or stops, and a copy the machine maintained itself
    /// drifted out of sync with the palette's recorder.
    app_recording: bool,
    /// `@` pressed, awaiting the register letter (or a second `@`).
    pending_replay: bool,
    /// After an operator, `i`/`a` was pressed and we await the object char.
    /// `Some(true)` = inner (`i`), `Some(false)` = around (`a`).
    pending_textobj: Option<bool>,
    /// `g` / `z` / `Z` prefixes awaiting their second key.
    pending_g: bool,
    pending_z: bool,
    pending_upper_z: bool,
    /// `m` / `'` / `` ` `` awaiting its mark character.
    pending_mark: Option<MarkPending>,
    /// `[` / `]` prefix awaiting its second key (`]d`, `[c`, `[[`, `[{`, ...).
    pending_bracket: Option<char>,
    /// `Ctrl+w` window-command prefix awaiting its second key.
    pending_window: bool,
    /// Insert-mode `Ctrl+r` awaiting the register name.
    pending_insert_register: bool,
    /// Insert-mode `Ctrl+o`: the next complete Normal command is wrapped in
    /// [`VimAction::OneShot`] so the app returns to Insert afterwards.
    insert_one_shot: bool,
    /// Buffer for the `:` / `/` / `?` line currently being typed.
    cmdline: String,
    /// Caret position in `cmdline`, in characters.
    cmdline_cursor: usize,
    /// Entered Ex command lines, oldest first (navigated with Up/Down).
    cmd_history: Vec<String>,
    /// Entered search patterns, oldest first (navigated with Up/Down).
    search_history: Vec<String>,
    /// Index into the active history while browsing, `None` when editing.
    history_index: Option<usize>,
    /// The line being edited when history browsing started.
    history_draft: String,
    /// Direction of the search line currently being typed.
    search_dir: SearchDir,
    /// Pending count captured when `/` or `?` opened (`3/self`, `2d3/foo`) (#1043).
    search_count: usize,
    /// Pending operator captured when `/` or `?` opened (`d/foo`, `c?bar`) (#1043).
    search_op: Option<Op>,
    /// Pending register captured when `/` or `?` opened (`"ad/foo`).
    search_register: Option<char>,
    /// Mode to return to when the search command line finishes or cancels
    /// (Normal, Visual, VisualLine, VisualBlock) (#1043).
    search_return_mode: VimMode,
    /// Last completed search, reused by `n` / `N`.
    last_search: Option<(SearchDir, String)>,
    /// Anchor of the active visual selection (row, col).
    visual_anchor: Option<(usize, usize)>,
    /// Cursor end of the active visual selection, pushed in by the app so
    /// `gv` can restore the whole rectangle/motion.
    visual_cursor: Option<(usize, usize)>,
    /// Last visual selection `(mode, anchor, cursor)` for `gv`.
    last_visual: Option<(VimMode, (usize, usize), (usize, usize))>,
    /// `Ctrl+v` pressed in Insert mode: the next key is inserted literally.
    pending_insert_literal: bool,
    /// Insert-mode count for `{count}i`, `{count}o`, ... and the keys typed
    /// while it is pending, so the insertion can be repeated on exit.
    insert_count: usize,
    insert_keys: Vec<KeyEvent>,
    insert_linewise: bool,
    insert_above: bool,
}

impl Default for VimState {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: VimMode::Normal,
            count: None,
            pending_op: None,
            op_count: None,
            pending_find: None,
            pending_replace: None,
            pending_visual_replace: false,
            pending_register_input: false,
            pending_register: None,
            pending_record: false,
            app_recording: false,
            pending_replay: false,
            pending_textobj: None,
            pending_g: false,
            pending_z: false,
            pending_upper_z: false,
            pending_mark: None,
            pending_bracket: None,
            pending_window: false,
            pending_insert_register: false,
            insert_one_shot: false,
            cmdline: String::new(),
            cmdline_cursor: 0,
            cmd_history: Vec::new(),
            search_history: Vec::new(),
            history_index: None,
            history_draft: String::new(),
            search_dir: SearchDir::Forward,
            search_count: 1,
            search_op: None,
            search_register: None,
            search_return_mode: VimMode::Normal,
            last_search: None,
            visual_anchor: None,
            visual_cursor: None,
            last_visual: None,
            pending_insert_literal: false,
            insert_count: 1,
            insert_keys: Vec::new(),
            insert_linewise: false,
            insert_above: false,
        }
    }
}

impl VimState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn mode(&self) -> VimMode {
        self.mode
    }

    /// Anchor used by the app to rebuild the visual selection after a motion.
    pub fn visual_anchor(&self) -> Option<(usize, usize)> {
        self.visual_anchor
    }

    /// Record where Visual mode started so motions can extend the selection.
    pub fn set_visual_anchor(&mut self, row: usize, col: usize) {
        self.visual_anchor = Some((row, col));
    }

    /// Record the moving end of the active visual selection (`gv`).
    pub fn set_visual_cursor(&mut self, row: usize, col: usize) {
        self.visual_cursor = Some((row, col));
    }

    /// The moving end of the active visual selection, if any.
    pub fn visual_cursor(&self) -> Option<(usize, usize)> {
        self.visual_cursor
    }

    /// Insert-mode `Ctrl+r` is waiting for its register name; that next key
    /// is a register selector, not text to record for `.` replay.
    pub fn is_pending_insert_register(&self) -> bool {
        self.pending_insert_register
    }

    /// `Ctrl+w` window prefix is waiting for its second key, so the next chord
    /// (such as `Ctrl+j`/`Ctrl+k`/`Ctrl+c`) belongs to Vim rather than the host.
    pub fn is_pending_window(&self) -> bool {
        self.pending_window
    }

    /// Drop an armed `Ctrl+w` prefix without ending the current mode, for a
    /// click or focus change that takes the next key away from Vim.
    pub fn cancel_pending_window(&mut self) {
        self.pending_window = false;
    }

    /// Whether `key` is an Insert/Replace-mode Ctrl editing chord Vim must
    /// claim ahead of host shortcuts (`Ctrl+W` would close the tab, `Ctrl+O`
    /// open a line, ...). `Ctrl+O` is Insert-only: Replace has no one-shot
    /// return mode yet.
    pub fn owns_editing_ctrl_key(&self, key: KeyEvent) -> bool {
        match self.mode {
            VimMode::Insert => {
                is_ctrl_char(key, 'h')
                    || is_ctrl_char(key, 'w')
                    || is_ctrl_char(key, 'u')
                    || is_ctrl_char(key, 'r')
                    || is_ctrl_char(key, 'o')
                    || is_ctrl_char(key, 'v')
            }
            VimMode::Replace => {
                is_ctrl_char(key, 'h')
                    || is_ctrl_char(key, 'w')
                    || is_ctrl_char(key, 'u')
                    || is_ctrl_char(key, 'r')
                    || is_ctrl_char(key, 'v')
            }
            _ => false,
        }
    }

    /// The bounds of the last visual selection as `(start, end)` in
    /// row-major order, used by the `'<` / `'>` marks and `:'<,'>` ranges.
    pub fn last_visual_bounds(&self) -> Option<((usize, usize), (usize, usize))> {
        let (_, anchor, cursor) = self.last_visual?;
        Some(if anchor <= cursor {
            (anchor, cursor)
        } else {
            (cursor, anchor)
        })
    }

    /// Remember the last search performed on the app's behalf (`*`, `#`) so
    /// `n` / `N` repeat it.
    pub fn set_last_search(&mut self, dir: SearchDir, pattern: String) {
        self.last_search = Some((dir, pattern));
    }

    /// The last completed search pattern and its direction (for `:s//...`
    /// and repeat substitutions).
    pub fn last_search_pattern(&self) -> Option<(SearchDir, &str)> {
        self.last_search
            .as_ref()
            .map(|(dir, pattern)| (*dir, pattern.as_str()))
    }

    /// A count, operator, or other prefix awaits its next key (an Esc in
    /// Normal mode cancels it).
    pub fn has_pending(&self) -> bool {
        self.count.is_some()
            || self.pending_register_input
            || self.pending_register.is_some()
            || self.pending_op.is_some()
            || self.pending_find.is_some()
            || self.pending_replace.is_some()
            || self.pending_visual_replace
            || self.pending_record
            || self.pending_replay
            || self.pending_textobj.is_some()
            || self.pending_g
            || self.pending_z
            || self.pending_upper_z
            || self.pending_mark.is_some()
            || self.pending_bracket.is_some()
            || self.pending_window
            || self.pending_insert_register
    }

    /// A command is half typed: a count, operator or other prefix awaits its
    /// next key, or the `:` / `/` / `?` line is open.
    pub fn has_half_typed_command(&self) -> bool {
        self.has_pending() || matches!(self.mode, VimMode::Command | VimMode::Search)
    }

    /// Whether an operator prefix (`d`, `c`, `y`, `>`, `gu`, ...) is armed.
    pub fn has_pending_operator(&self) -> bool {
        self.pending_op.is_some()
    }

    /// The `showcmd` text for the pending count/operator/prefix, or `None`
    /// when nothing is half typed. The status bar paints this beside the
    /// mode pill.
    pub fn pending_display(&self) -> Option<String> {
        if matches!(self.mode, VimMode::Command | VimMode::Search) {
            return None;
        }
        let mut out = String::new();
        // An operator moves the count typed before it into `op_count`; a
        // count typed after the operator stays in `count` and shows after it
        // (`2d3`), keeping both visible while the target waits.
        if self.pending_op.is_some() {
            if let Some(n) = self.op_count {
                out.push_str(&n.to_string());
            }
        } else if let Some(n) = self.count {
            out.push_str(&n.to_string());
        }
        if self.pending_window {
            out.push_str("<C-w>");
        }
        if self.pending_register_input {
            out.push('"');
        }
        if let Some(reg) = self.pending_register {
            out.push('"');
            out.push(reg);
        }
        if let Some(op) = self.pending_op {
            out.push_str(op.display());
            if let Some(n) = self.count {
                out.push_str(&n.to_string());
            }
        }
        if self.pending_g {
            out.push('g');
        }
        if self.pending_z {
            out.push('z');
        }
        if self.pending_upper_z {
            out.push('Z');
        }
        if let Some(op) = self.pending_mark {
            out.push(match op {
                MarkPending::Set => 'm',
                MarkPending::JumpLine => '\'',
                MarkPending::JumpExact => '`',
            });
        }
        if let Some(br) = self.pending_bracket {
            out.push(br);
        }
        if self.pending_insert_register {
            out.push_str("<C-r>");
        }
        if let Some(inner) = self.pending_textobj {
            out.push(if inner { 'i' } else { 'a' });
        }
        if let Some(kind) = self.pending_find {
            out.push(find_kind_leader(kind));
        }
        if self.pending_replace.is_some() || self.pending_visual_replace {
            out.push('r');
        }
        if self.pending_record {
            out.push('q');
        }
        if self.pending_replay {
            out.push('@');
        }
        if out.is_empty() { None } else { Some(out) }
    }

    /// Drop a half-typed command as Esc on it does: the `:` / `/` / `?` line
    /// closes back to the mode it was opened from, and a pending count or
    /// operator (the `d` of `d/foo`) is forgotten. The app also calls it when
    /// the active editor changes under the command (#1043), so the command
    /// never lands on a buffer it was not typed in.
    pub fn cancel_half_typed_command(&mut self) {
        match self.mode {
            VimMode::Search => self.mode = self.search_return_mode,
            VimMode::Command => self.mode = VimMode::Normal,
            _ => {}
        }
        self.search_return_mode = VimMode::Normal;
        self.cmdline.clear();
        self.cmdline_cursor = 0;
        self.history_index = None;
        self.history_draft.clear();
        self.clear_pending();
    }

    /// The raw command/search line without its leading sigil.
    pub fn cmdline_text(&self) -> &str {
        &self.cmdline
    }

    /// Replace the command/search line (used by Tab completion) and put the
    /// caret at its end.
    pub fn set_cmdline_text(&mut self, text: String) {
        self.cmdline = text;
        self.cmdline_cursor = self.cmdline.chars().count();
        self.history_index = None;
        self.history_draft.clear();
    }

    /// Direction and pattern while a `/`/`?` search line is being typed.
    pub fn search_input(&self) -> Option<(SearchDir, &str)> {
        (self.mode == VimMode::Search).then_some((self.search_dir, self.cmdline.as_str()))
    }

    /// Short uppercase label for the status bar, or `None` while typing a
    /// `:`/`/`/`?` line (the caller shows [`Self::command_line`] instead).
    pub fn mode_label(&self) -> Option<&'static str> {
        match self.mode {
            VimMode::Normal => Some("NORMAL"),
            VimMode::Insert => Some("INSERT"),
            VimMode::Replace => Some("REPLACE"),
            VimMode::Visual => Some("VISUAL"),
            VimMode::VisualLine => Some("V-LINE"),
            VimMode::VisualBlock => Some("V-BLOCK"),
            VimMode::Command | VimMode::Search => None,
        }
    }

    /// Tell the machine whether a macro recording is live. The app calls
    /// this after every start/stop from EITHER entry point (vim `q` or the
    /// palette), so `q` always branches on the real state instead of a copy
    /// the machine maintained for itself.
    pub fn set_recording(&mut self, recording: bool) {
        self.app_recording = recording;
        if !recording {
            self.pending_record = false;
        }
    }

    /// The full command/search line including its leading sigil, when one is
    /// being typed.
    pub fn command_line(&self) -> Option<String> {
        match self.mode {
            VimMode::Command => Some(format!(":{}", self.cmdline)),
            VimMode::Search => {
                let sigil = match self.search_dir {
                    SearchDir::Forward => '/',
                    SearchDir::Backward => '?',
                };
                Some(format!("{sigil}{}", self.cmdline))
            }
            _ => None,
        }
    }

    /// Toggle modal editing. Always resets to a clean Normal state so a
    /// half-typed command can't survive the flip.
    pub fn toggle(&mut self) {
        self.enabled = !self.enabled;
        self.reset_to_normal();
    }

    /// Enter Insert mode. Used by the app after a change operator (`cw`,
    /// `ciw`, `cc`) where the deletion happens app-side and the machine must
    /// then accept typed text.
    pub fn enter_insert_mode(&mut self) {
        self.clear_pending();
        self.mode = VimMode::Insert;
        self.insert_count = 1;
        self.insert_keys.clear();
        self.insert_linewise = false;
        self.insert_above = false;
        self.pending_insert_literal = false;
        self.pending_insert_register = false;
        self.insert_one_shot = false;
    }

    /// Force the machine back to a clean Normal state from any mode. The
    /// command palette's `vim_enter_normal_mode` uses this; it drops pending
    /// operators, counts, and half-typed search/ex lines.
    pub fn force_normal(&mut self) {
        self.reset_to_normal();
    }

    fn reset_to_normal(&mut self) {
        self.mode = VimMode::Normal;
        self.clear_pending();
        self.visual_anchor = None;
        self.visual_cursor = None;
        self.cmdline.clear();
        self.cmdline_cursor = 0;
        self.history_index = None;
        self.history_draft.clear();
        self.insert_count = 1;
        self.insert_keys.clear();
        self.insert_linewise = false;
        self.insert_above = false;
        self.pending_insert_literal = false;
        self.pending_insert_register = false;
        self.insert_one_shot = false;
    }

    fn clear_pending(&mut self) {
        self.count = None;
        self.pending_op = None;
        self.op_count = None;
        self.pending_find = None;
        self.pending_replace = None;
        self.pending_visual_replace = false;
        self.pending_register_input = false;
        self.pending_register = None;
        self.pending_textobj = None;
        self.pending_g = false;
        self.pending_z = false;
        self.pending_upper_z = false;
        self.pending_mark = None;
        self.pending_bracket = None;
        self.pending_window = false;
        self.pending_record = false;
        self.pending_replay = false;
        self.pending_insert_literal = false;
        self.pending_insert_register = false;
        self.search_count = 1;
        self.search_op = None;
        self.search_register = None;
    }

    fn take_count(&mut self) -> usize {
        self.count.take().unwrap_or(1)
    }

    /// Effective count for an operator+motion: the count before the operator
    /// multiplied by the count before the motion (vim's `2d3w` = 6 words).
    fn operator_eff(&mut self) -> usize {
        self.op_count
            .take()
            .unwrap_or(1)
            .saturating_mul(self.count.take().unwrap_or(1))
    }

    /// Append text inserted programmatically (e.g. Insert-mode `Ctrl+r{reg}`)
    /// to `{count}i`'s replay buffer so the insertion repeats cleanly on Esc.
    pub fn record_insert_text(&mut self, text: &str) {
        if self.insert_count <= 1 {
            return;
        }
        for ch in text.chars() {
            if self.insert_keys.len() >= 4096 {
                break;
            }
            let code = if ch == '\n' {
                KeyCode::Enter
            } else {
                KeyCode::Char(ch)
            };
            self.insert_keys.push(KeyEvent::new(code, KeyModifiers::NONE));
        }
    }

    /// Leave Visual mode (if active) before a navigation/tab/window jump,
    /// returning `VimAction::ExitVisual` so the app clears selection/carets.
    fn exit_visual_prefix(&mut self) -> Vec<VimAction> {
        if matches!(
            self.mode,
            VimMode::Visual | VimMode::VisualLine | VimMode::VisualBlock
        ) {
            self.exit_visual();
            vec![VimAction::ExitVisual]
        } else {
            self.clear_pending();
            Vec::new()
        }
    }

    /// Apply the resolved motion: as an operator target if one is pending,
    /// otherwise as a plain cursor move (which the app extends in Visual).
    fn resolve_motion(&mut self, motion: Motion) -> VimKeyResult {
        self.pending_g = false;
        if let Some(op) = self.pending_op.take() {
            let count = self.operator_eff();
            return VimKeyResult::Consumed(vec![operator_action(
                op,
                Target::Motion(motion),
                count,
            )]);
        }
        let count = self.take_count();
        VimKeyResult::Consumed(vec![VimAction::Move(motion, count)])
    }

    /// Remember the active visual selection for `gv` before the machine
    /// leaves Visual mode (or enters Insert from it).
    fn remember_visual_for_gv(&mut self) {
        if matches!(
            self.mode,
            VimMode::Visual | VimMode::VisualLine | VimMode::VisualBlock
        ) && let Some(anchor) = self.visual_anchor
        {
            let cursor = self.visual_cursor.unwrap_or(anchor);
            self.last_visual = Some((self.mode, anchor, cursor));
        }
    }

    fn exit_visual(&mut self) {
        self.remember_visual_for_gv();
        self.mode = VimMode::Normal;
        self.visual_anchor = None;
        self.visual_cursor = None;
        self.clear_pending();
    }

    /// `gv`: restore the last visual selection and its mode.
    fn reselect_visual(&mut self) -> VimKeyResult {
        self.clear_pending();
        let Some((mode, anchor, cursor)) = self.last_visual else {
            return VimKeyResult::Consumed(vec![]);
        };
        self.mode = mode;
        self.visual_anchor = Some(anchor);
        self.visual_cursor = Some(cursor);
        VimKeyResult::Consumed(vec![VimAction::ReselectVisual {
            anchor,
            cursor,
            line: mode == VimMode::VisualLine,
            block: mode == VimMode::VisualBlock,
        }])
    }

    /// Feed one key to the machine.
    pub fn on_key(&mut self, key: KeyEvent) -> VimKeyResult {
        if !self.enabled {
            return VimKeyResult::PassThrough;
        }
        // Ctrl+[ (as a Ctrl-modified '[' where the terminal reports it that
        // way) and Ctrl+c abort the current mode/gesture in every mode
        // (except `Ctrl+w Ctrl+c`, which closes the active window).
        if is_ctrl_char(key, '[') || (is_ctrl_char(key, 'c') && !self.pending_window) {
            return self.handle_interrupt();
        }
        let pending_reg = self.pending_register;
        let result = self.dispatch_key(key);
        let VimKeyResult::Consumed(actions) = result else {
            return result;
        };
        // Insert-mode `Ctrl+o` hands one complete Normal command to the app
        // wrapped in `OneShot`, which enters Insert again after applying it.
        // A command that changed mode itself (entered Visual or opened `:`)
        // drops the one-shot instead.
        if self.insert_one_shot && !self.has_pending() && self.mode != VimMode::Normal {
            self.insert_one_shot = false;
        }
        if actions.is_empty() {
            return VimKeyResult::Consumed(actions);
        }
        self.pending_register = None;
        let actions: Vec<VimAction> = match pending_reg {
            Some(reg) => actions
                .into_iter()
                .map(|action| wrap_register_action(reg, action))
                .collect(),
            None => actions,
        };
        if self.insert_one_shot && !self.has_pending() && self.mode == VimMode::Normal {
            self.insert_one_shot = false;
            return VimKeyResult::Consumed(vec![VimAction::OneShot(actions)]);
        }
        VimKeyResult::Consumed(actions)
    }

    fn dispatch_key(&mut self, key: KeyEvent) -> VimKeyResult {
        match self.mode {
            VimMode::Insert => self.on_key_insert(key),
            VimMode::Replace => self.on_key_replace(key),
            VimMode::Command => self.on_key_cmdline(key, false),
            VimMode::Search => self.on_key_cmdline(key, true),
            VimMode::Normal | VimMode::Visual | VimMode::VisualLine | VimMode::VisualBlock => {
                self.on_key_normal_like(key)
            }
        }
    }

    fn handle_interrupt(&mut self) -> VimKeyResult {
        match self.mode {
            VimMode::Insert => self.finish_insert(),
            VimMode::Replace => {
                self.mode = VimMode::Normal;
                self.clear_pending();
                VimKeyResult::Consumed(vec![VimAction::ExitReplace])
            }
            VimMode::Command | VimMode::Search => {
                self.cancel_half_typed_command();
                VimKeyResult::Consumed(vec![])
            }
            VimMode::Visual | VimMode::VisualLine | VimMode::VisualBlock => {
                self.exit_visual();
                VimKeyResult::Consumed(vec![VimAction::ExitVisual])
            }
            VimMode::Normal => {
                if self.insert_one_shot {
                    self.insert_one_shot = false;
                    self.clear_pending();
                    self.mode = VimMode::Insert;
                    return VimKeyResult::Consumed(vec![]);
                }
                self.clear_pending();
                VimKeyResult::Consumed(vec![VimAction::ClearPending])
            }
        }
    }

    fn record_insert_key(&mut self, key: KeyEvent) {
        if self.insert_count > 1 && self.insert_keys.len() < 4096 {
            self.insert_keys.push(key);
        }
    }

    fn finish_insert(&mut self) -> VimKeyResult {
        let times = self.insert_count.saturating_sub(1);
        let linewise = self.insert_linewise;
        let above = self.insert_above;
        let keys = std::mem::take(&mut self.insert_keys);
        self.insert_count = 1;
        self.insert_linewise = false;
        self.insert_above = false;
        self.pending_insert_literal = false;
        self.pending_insert_register = false;
        self.mode = VimMode::Normal;
        let mut actions = Vec::new();
        if times > 0 && (linewise || !keys.is_empty()) {
            actions.push(VimAction::RepeatInsert {
                keys,
                times,
                newline: linewise,
                above,
            });
        }
        actions.push(VimAction::ExitInsert);
        VimKeyResult::Consumed(actions)
    }

    /// The Ctrl editing chords and pending `Ctrl+r{reg}` / `Ctrl+v{char}`
    /// states shared by Insert and Replace. `None` leaves the key to the
    /// normal editor path.
    fn handle_editing_ctrl_key(&mut self, key: KeyEvent) -> Option<VimKeyResult> {
        if self.pending_insert_register {
            self.pending_insert_register = false;
            if let Some(c) = plain_char(key)
                && is_register_char(c)
            {
                return Some(VimKeyResult::Consumed(vec![VimAction::InsertRegister(c)]));
            }
            return Some(VimKeyResult::Consumed(vec![]));
        }
        let action = if is_ctrl_char(key, 'h') {
            Some(VimAction::InsertBackspace)
        } else if is_ctrl_char(key, 'w') {
            Some(VimAction::InsertDeleteWordLeft)
        } else if is_ctrl_char(key, 'u') {
            Some(VimAction::InsertDeleteToLineStart)
        } else {
            None
        };
        if let Some(action) = action {
            self.record_insert_key(key);
            return Some(VimKeyResult::Consumed(vec![action]));
        }
        if is_ctrl_char(key, 'r') {
            self.pending_insert_register = true;
            return Some(VimKeyResult::Consumed(vec![]));
        }
        if self.mode == VimMode::Insert && is_ctrl_char(key, 'o') {
            self.clear_pending();
            self.mode = VimMode::Normal;
            self.insert_one_shot = true;
            return Some(VimKeyResult::Consumed(vec![]));
        }
        if is_ctrl_char(key, 'v') {
            self.pending_insert_literal = true;
            return Some(VimKeyResult::Consumed(vec![]));
        }
        if self.pending_insert_literal {
            self.pending_insert_literal = false;
            if let Some(c) = literal_char(key) {
                self.record_insert_key(key);
                return Some(VimKeyResult::Consumed(vec![VimAction::InsertLiteral(c)]));
            }
            return Some(VimKeyResult::Consumed(vec![]));
        }
        None
    }

    fn on_key_insert(&mut self, key: KeyEvent) -> VimKeyResult {
        if key.code == KeyCode::Esc {
            return self.finish_insert();
        }
        if let Some(result) = self.handle_editing_ctrl_key(key) {
            return result;
        }
        self.record_insert_key(key);
        VimKeyResult::PassThrough
    }

    fn on_key_replace(&mut self, key: KeyEvent) -> VimKeyResult {
        if key.code == KeyCode::Esc {
            self.mode = VimMode::Normal;
            self.clear_pending();
            return VimKeyResult::Consumed(vec![VimAction::ExitReplace]);
        }
        if let Some(result) = self.handle_editing_ctrl_key(key) {
            return result;
        }
        VimKeyResult::PassThrough
    }

    fn on_key_cmdline(&mut self, key: KeyEvent, is_search: bool) -> VimKeyResult {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL)
            && !key
                .modifiers
                .intersects(KeyModifiers::ALT | KeyModifiers::SUPER);
        match key.code {
            KeyCode::Esc => {
                self.cancel_half_typed_command();
                VimKeyResult::Consumed(vec![])
            }
            KeyCode::Enter => {
                let text = std::mem::take(&mut self.cmdline);
                self.cmdline_cursor = 0;
                self.history_index = None;
                self.history_draft.clear();
                if is_search {
                    if !text.is_empty() && self.search_history.last() != Some(&text) {
                        self.search_history.push(text.clone());
                    }
                    let count = std::mem::replace(&mut self.search_count, 1);
                    let op = self.search_op.take();
                    let reg = self.search_register.take();
                    let dir = self.search_dir;
                    let return_mode = self.search_return_mode;
                    self.mode = return_mode;
                    self.search_return_mode = VimMode::Normal;
                    let pattern = if text.is_empty() {
                        // `/` + Enter repeats the last search pattern in
                        // the direction just typed.
                        match self.last_search.as_ref() {
                            Some((_, pattern)) => pattern.clone(),
                            None => return VimKeyResult::Consumed(vec![]),
                        }
                    } else {
                        text
                    };
                    self.last_search = Some((dir, pattern.clone()));
                    let action = VimAction::Search {
                        dir,
                        pattern,
                        count,
                        op,
                    };
                    let action = match reg {
                        Some(r) => wrap_register_action(r, action),
                        None => action,
                    };
                    VimKeyResult::Consumed(vec![action])
                } else {
                    if !text.is_empty() && self.cmd_history.last() != Some(&text) {
                        self.cmd_history.push(text.clone());
                    }
                    self.mode = VimMode::Normal;
                    self.search_return_mode = VimMode::Normal;
                    if text.is_empty() {
                        return VimKeyResult::Consumed(vec![]);
                    }
                    VimKeyResult::Consumed(vec![VimAction::RunEx(text)])
                }
            }
            KeyCode::Backspace => {
                self.cmdline_backspace_or_cancel();
                VimKeyResult::Consumed(vec![])
            }
            KeyCode::Delete => {
                self.cmdline_delete_at_cursor();
                VimKeyResult::Consumed(vec![])
            }
            KeyCode::Left => {
                self.cmdline_cursor = self.cmdline_cursor.saturating_sub(1);
                VimKeyResult::Consumed(vec![])
            }
            KeyCode::Right => {
                let len = self.cmdline.chars().count();
                self.cmdline_cursor = (self.cmdline_cursor + 1).min(len);
                VimKeyResult::Consumed(vec![])
            }
            KeyCode::Home => {
                self.cmdline_cursor = 0;
                VimKeyResult::Consumed(vec![])
            }
            KeyCode::End => {
                self.cmdline_cursor = self.cmdline.chars().count();
                VimKeyResult::Consumed(vec![])
            }
            KeyCode::Up => {
                self.cmdline_history_step(is_search, true);
                VimKeyResult::Consumed(vec![])
            }
            KeyCode::Down => {
                self.cmdline_history_step(is_search, false);
                VimKeyResult::Consumed(vec![])
            }
            KeyCode::Tab if !is_search => VimKeyResult::Consumed(vec![VimAction::CompleteCmdline]),
            KeyCode::Char('u') if ctrl => {
                self.cmdline_delete_to_start();
                VimKeyResult::Consumed(vec![])
            }
            KeyCode::Char('w') if ctrl => {
                self.cmdline_delete_word_before();
                VimKeyResult::Consumed(vec![])
            }
            KeyCode::Char('h') if ctrl => {
                self.cmdline_backspace_or_cancel();
                VimKeyResult::Consumed(vec![])
            }
            KeyCode::Char('a') if ctrl => {
                self.cmdline_cursor = 0;
                VimKeyResult::Consumed(vec![])
            }
            KeyCode::Char('e') if ctrl => {
                self.cmdline_cursor = self.cmdline.chars().count();
                VimKeyResult::Consumed(vec![])
            }
            KeyCode::Char('b') if ctrl => {
                self.cmdline_cursor = self.cmdline_cursor.saturating_sub(1);
                VimKeyResult::Consumed(vec![])
            }
            KeyCode::Char('f') if ctrl => {
                let len = self.cmdline.chars().count();
                self.cmdline_cursor = (self.cmdline_cursor + 1).min(len);
                VimKeyResult::Consumed(vec![])
            }
            KeyCode::Char(c)
                if !key.modifiers.intersects(
                    KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER,
                ) =>
            {
                self.cmdline_insert(c);
                VimKeyResult::Consumed(vec![])
            }
            _ => VimKeyResult::Consumed(vec![]),
        }
    }

    fn cmdline_byte_index(&self) -> usize {
        self.cmdline
            .char_indices()
            .nth(self.cmdline_cursor)
            .map(|(i, _)| i)
            .unwrap_or(self.cmdline.len())
    }

    fn cmdline_insert(&mut self, c: char) {
        let at = self.cmdline_byte_index();
        self.cmdline.insert(at, c);
        self.cmdline_cursor += 1;
        self.history_index = None;
    }

    fn cmdline_backspace_or_cancel(&mut self) {
        if self.cmdline_cursor == 0 {
            if self.cmdline.is_empty() {
                // Backspacing past the leading sigil on an empty line cancels it.
                self.cancel_half_typed_command();
            }
            return;
        }
        let end = self.cmdline_byte_index();
        self.cmdline_cursor -= 1;
        let start = self
            .cmdline
            .char_indices()
            .nth(self.cmdline_cursor)
            .map(|(i, _)| i)
            .unwrap_or(0);
        self.cmdline.replace_range(start..end, "");
        self.history_index = None;
    }

    fn cmdline_delete_at_cursor(&mut self) {
        let len = self.cmdline.chars().count();
        if self.cmdline_cursor >= len {
            return;
        }
        let start = self.cmdline_byte_index();
        let end = self
            .cmdline
            .char_indices()
            .nth(self.cmdline_cursor + 1)
            .map(|(i, _)| i)
            .unwrap_or(self.cmdline.len());
        self.cmdline.replace_range(start..end, "");
        self.history_index = None;
    }

    fn cmdline_delete_to_start(&mut self) {
        if self.cmdline_cursor == 0 {
            return;
        }
        let end = self.cmdline_byte_index();
        self.cmdline.replace_range(0..end, "");
        self.cmdline_cursor = 0;
        self.history_index = None;
    }

    fn cmdline_delete_word_before(&mut self) {
        if self.cmdline_cursor == 0 {
            return;
        }
        let chars: Vec<char> = self.cmdline.chars().collect();
        let mut start_idx = self.cmdline_cursor;
        while start_idx > 0 && chars[start_idx - 1].is_whitespace() {
            start_idx -= 1;
        }
        while start_idx > 0 && !chars[start_idx - 1].is_whitespace() {
            start_idx -= 1;
        }
        let start = self
            .cmdline
            .char_indices()
            .nth(start_idx)
            .map(|(i, _)| i)
            .unwrap_or(self.cmdline.len());
        let end = self.cmdline_byte_index();
        self.cmdline.replace_range(start..end, "");
        self.cmdline_cursor = start_idx;
        self.history_index = None;
    }

    fn cmdline_history_step(&mut self, is_search: bool, older: bool) {
        let len = if is_search {
            self.search_history.len()
        } else {
            self.cmd_history.len()
        };
        if len == 0 {
            return;
        }
        let next_index = match (older, self.history_index) {
            (true, None) => {
                self.history_draft = self.cmdline.clone();
                Some(len - 1)
            }
            (true, Some(i)) if i > 0 => Some(i - 1),
            (true, Some(_)) => return,
            (false, Some(i)) if i + 1 < len => Some(i + 1),
            (false, Some(_)) => None,
            (false, None) => return,
        };
        if let Some(i) = next_index {
            self.cmdline = if is_search {
                self.search_history[i].clone()
            } else {
                self.cmd_history[i].clone()
            };
        } else {
            self.cmdline = std::mem::take(&mut self.history_draft);
        }
        self.history_index = next_index;
        self.cmdline_cursor = self.cmdline.chars().count();
    }

    fn on_key_normal_like(&mut self, key: KeyEvent) -> VimKeyResult {
        // A pending `"` consumes the very next key as its register name.
        if self.pending_register_input {
            self.pending_register_input = false;
            if let Some(c) = plain_char(key)
                && is_register_char(c)
            {
                self.pending_register = Some(c);
                return VimKeyResult::Consumed(vec![]);
            }
            self.clear_pending();
            return VimKeyResult::Consumed(vec![]);
        }
        // A pending `m` / `'` / `` ` `` consumes the next key as its mark name.
        if let Some(op) = self.pending_mark.take() {
            if let Some(c) = plain_char(key)
                && is_mark_char(c)
            {
                return VimKeyResult::Consumed(vec![match op {
                    MarkPending::Set => VimAction::SetMark(c),
                    MarkPending::JumpLine => VimAction::JumpMark {
                        mark: c,
                        linewise: true,
                    },
                    MarkPending::JumpExact => VimAction::JumpMark {
                        mark: c,
                        linewise: false,
                    },
                }]);
            }
            self.clear_pending();
            return VimKeyResult::Consumed(vec![]);
        }
        // A pending `[` / `]` prefix consumes the next key.
        if let Some(br) = self.pending_bracket.take() {
            if let Some(c) = plain_char(key) {
                return self.handle_after_bracket(br, c);
            }
            self.clear_pending();
            return VimKeyResult::Consumed(vec![]);
        }
        // A pending f/t/F/T consumes the very next character as its target.
        if let Some(kind) = self.pending_find {
            self.pending_find = None;
            if let Some(c) = plain_char(key) {
                return self.resolve_motion(Motion::Find(kind, c));
            }
            self.clear_pending();
            return VimKeyResult::Consumed(vec![]);
        }
        // A pending r / Visual r consumes the very next character.
        if self.pending_replace.is_some() || self.pending_visual_replace {
            let count = self.pending_replace.take().unwrap_or(1).max(1);
            let visual = std::mem::take(&mut self.pending_visual_replace);
            if let Some(c) = plain_char(key) {
                if visual {
                    // Visual `r{char}` replaces the selection and returns to
                    // Normal mode, as in Vim.
                    self.exit_visual();
                    return VimKeyResult::Consumed(vec![VimAction::VisualReplaceChar(c)]);
                }
                return VimKeyResult::Consumed(vec![VimAction::ReplaceChar(c, count)]);
            }
            self.clear_pending();
            return VimKeyResult::Consumed(vec![]);
        }
        // A pending text object (after operator + i/a, or in Visual mode)
        // expects the object char.
        if let Some(inner) = self.pending_textobj {
            self.pending_textobj = None;
            if let Some(c) = plain_char(key)
                && let Some(obj) = parse_text_object(inner, c)
            {
                if let Some(op) = self.pending_op.take() {
                    let count = self.operator_eff();
                    return VimKeyResult::Consumed(vec![operator_action(
                        op,
                        Target::Object(obj),
                        count,
                    )]);
                }
                if matches!(
                    self.mode,
                    VimMode::Visual | VimMode::VisualLine | VimMode::VisualBlock
                ) {
                    let count = self.take_count().max(1);
                    // Vim's `iw`/`aw` in Visual linewise switches to
                    // characterwise selection.
                    if self.mode == VimMode::VisualLine {
                        self.mode = VimMode::Visual;
                    }
                    return VimKeyResult::Consumed(vec![VimAction::VisualTextObject {
                        obj,
                        count,
                    }]);
                }
            }
            if self.pending_op.take().is_some() {
                let _ = self.take_count();
            }
            self.clear_pending();
            return VimKeyResult::Consumed(vec![]);
        }

        // A pending register letter must consume the NEXT key whatever it is.
        if (self.pending_record || self.pending_replay) && !matches!(key.code, KeyCode::Char(_)) {
            self.pending_record = false;
            self.pending_replay = false;
            let _ = self.take_count();
            return VimKeyResult::Consumed(vec![]);
        }

        // A Ctrl+w window prefix owns the next key.
        if self.pending_window {
            self.pending_window = false;
            return self.handle_window_key(key);
        }

        // Arrow keys: bare arrows are Vim motions; modified arrows
        // (Alt+Up/Down line moves, Ctrl+Left/Right word moves, Shift+arrows
        // selection) stay with the editor instead of losing their modifier.
        if matches!(
            key.code,
            KeyCode::Up | KeyCode::Down | KeyCode::Left | KeyCode::Right
        ) {
            if key.modifiers != KeyModifiers::NONE {
                return VimKeyResult::PassThrough;
            }
            let motion = match key.code {
                KeyCode::Up => Motion::Up,
                KeyCode::Down => Motion::Down,
                KeyCode::Left => Motion::Left,
                KeyCode::Right => Motion::Right,
                _ => unreachable!(),
            };
            return self.resolve_motion(motion);
        }

        match key.code {
            KeyCode::Esc => {
                if self.insert_one_shot {
                    // `Ctrl+o` then Esc returns to Insert mode.
                    self.insert_one_shot = false;
                    self.clear_pending();
                    self.mode = VimMode::Insert;
                    return VimKeyResult::Consumed(vec![]);
                }
                if matches!(
                    self.mode,
                    VimMode::Visual | VimMode::VisualLine | VimMode::VisualBlock
                ) {
                    self.exit_visual();
                    return VimKeyResult::Consumed(vec![VimAction::ExitVisual]);
                }
                self.clear_pending();
                return VimKeyResult::Consumed(vec![VimAction::ClearPending]);
            }
            KeyCode::Enter => {
                if key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER)
                {
                    return VimKeyResult::PassThrough;
                }
                if self.pending_op.is_some() {
                    // <CR> in operator-pending is a linewise downward motion.
                    return self.resolve_motion(Motion::Down);
                }
                return self.resolve_motion(Motion::DownFirstNonBlank);
            }
            KeyCode::Backspace => {
                if key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER)
                {
                    return VimKeyResult::PassThrough;
                }
                return self.resolve_motion(Motion::Left);
            }
            KeyCode::Delete => {
                if key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER)
                {
                    return VimKeyResult::PassThrough;
                }
                if matches!(
                    self.mode,
                    VimMode::Visual | VimMode::VisualLine | VimMode::VisualBlock
                ) {
                    self.exit_visual();
                    return VimKeyResult::Consumed(vec![VimAction::VisualOperate(Op::Delete)]);
                }
                if self.pending_op.is_some() {
                    self.clear_pending();
                    return VimKeyResult::Consumed(vec![]);
                }
                let count = self.take_count();
                return VimKeyResult::Consumed(vec![VimAction::DeleteChar(count)]);
            }
            KeyCode::Insert => {
                if !key.modifiers.is_empty() {
                    return VimKeyResult::PassThrough;
                }
                if matches!(
                    self.mode,
                    VimMode::Visual | VimMode::VisualLine | VimMode::VisualBlock
                ) {
                    self.remember_visual_for_gv();
                    self.visual_anchor = None;
                    self.visual_cursor = None;
                    self.clear_pending();
                    self.mode = VimMode::Insert;
                    return VimKeyResult::Consumed(vec![VimAction::VisualOperate(Op::Change)]);
                }
                let count = self.take_count();
                return self.enter_insert(InsertAt::Cursor, count);
            }
            KeyCode::Tab => {
                if key.modifiers == KeyModifiers::SHIFT {
                    let mut actions = self.exit_visual_prefix();
                    actions.push(VimAction::NavBack);
                    return VimKeyResult::Consumed(actions);
                }
                if !key.modifiers.is_empty() {
                    return VimKeyResult::PassThrough;
                }
                let mut actions = self.exit_visual_prefix();
                actions.push(VimAction::NavForward);
                return VimKeyResult::Consumed(actions);
            }
            KeyCode::BackTab => {
                if key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER)
                {
                    return VimKeyResult::PassThrough;
                }
                let mut actions = self.exit_visual_prefix();
                actions.push(VimAction::NavBack);
                return VimKeyResult::Consumed(actions);
            }
            KeyCode::PageUp | KeyCode::PageDown | KeyCode::Home | KeyCode::End => {
                if key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER)
                {
                    return VimKeyResult::PassThrough;
                }
                if self.pending_op.is_some() {
                    // Not operator targets in this subset; cancel cleanly
                    // instead of feeding them to the editor.
                    self.clear_pending();
                    return VimKeyResult::Consumed(vec![]);
                }
                let _ = self.take_count();
                let action = match key.code {
                    KeyCode::PageUp => VimAction::Page(PageMove::PageUp),
                    KeyCode::PageDown => VimAction::Page(PageMove::PageDown),
                    KeyCode::Home => VimAction::Move(Motion::LineStart, 1),
                    KeyCode::End => VimAction::Move(Motion::LineEnd, 1),
                    _ => unreachable!(),
                };
                if matches!(action, VimAction::Page(_)) {
                    self.clear_pending();
                }
                return VimKeyResult::Consumed(vec![action]);
            }
            _ => {}
        }

        // Ctrl chords (redo, number bump, scroll, jumps, window prefix, ...).
        if key.modifiers.contains(KeyModifiers::CONTROL)
            && !key
                .modifiers
                .intersects(KeyModifiers::ALT | KeyModifiers::SUPER)
            && let KeyCode::Char(c) = key.code
            && (!key.modifiers.contains(KeyModifiers::SHIFT) || !c.is_ascii_alphabetic())
            && let Some(result) = self.on_ctrl_char(c)
        {
            return result;
        }

        let Some(c) = plain_char(key) else {
            // Cmd/Ctrl/Alt chords and unhandled special keys fall through so
            // the editor's own shortcuts (save, copy, undo) keep working.
            return VimKeyResult::PassThrough;
        };

        if self.pending_g {
            self.pending_g = false;
            return self.handle_after_g(c);
        }
        if self.pending_z {
            self.pending_z = false;
            return self.handle_after_z(c);
        }
        if self.pending_upper_z {
            self.pending_upper_z = false;
            return match c {
                'Z' => {
                    let mut actions = self.exit_visual_prefix();
                    actions.push(VimAction::SaveAndClose);
                    VimKeyResult::Consumed(actions)
                }
                'Q' => {
                    let mut actions = self.exit_visual_prefix();
                    actions.push(VimAction::DiscardAndClose);
                    VimKeyResult::Consumed(actions)
                }
                _ => {
                    self.clear_pending();
                    VimKeyResult::Consumed(vec![])
                }
            };
        }

        if self.pending_op.is_some() {
            return self.on_operator_pending_char(c);
        }

        if matches!(
            self.mode,
            VimMode::Visual | VimMode::VisualLine | VimMode::VisualBlock
        ) && let Some(result) = self.on_visual_char(c)
        {
            return result;
        }

        self.on_normal_char(c)
    }

    fn on_ctrl_char(&mut self, c: char) -> Option<VimKeyResult> {
        let visual = matches!(
            self.mode,
            VimMode::Visual | VimMode::VisualLine | VimMode::VisualBlock
        );
        match c.to_ascii_lowercase() {
            'r' if self.mode == VimMode::Normal && self.pending_op.is_none() && !self.pending_g => {
                let n = self.take_count().max(1);
                self.clear_pending();
                Some(VimKeyResult::Consumed(vec![if n == 1 {
                    VimAction::Redo
                } else {
                    VimAction::RedoCount(n)
                }]))
            }
            'a' if !visual => {
                if self.pending_op.is_some() {
                    self.clear_pending();
                    return Some(VimKeyResult::Consumed(vec![]));
                }
                let n = self.take_count().max(1) as i64;
                self.clear_pending();
                Some(VimKeyResult::Consumed(vec![VimAction::BumpNumber(n)]))
            }
            'x' if !visual => {
                if self.pending_op.is_some() {
                    self.clear_pending();
                    return Some(VimKeyResult::Consumed(vec![]));
                }
                let n = self.take_count().max(1) as i64;
                self.clear_pending();
                Some(VimKeyResult::Consumed(vec![VimAction::BumpNumber(-n)]))
            }
            'd' => {
                self.clear_pending();
                Some(VimKeyResult::Consumed(vec![VimAction::Page(
                    PageMove::HalfPageDown,
                )]))
            }
            'u' => {
                self.clear_pending();
                Some(VimKeyResult::Consumed(vec![VimAction::Page(
                    PageMove::HalfPageUp,
                )]))
            }
            'f' => {
                self.clear_pending();
                Some(VimKeyResult::Consumed(vec![VimAction::Page(
                    PageMove::PageDown,
                )]))
            }
            'b' => {
                self.clear_pending();
                Some(VimKeyResult::Consumed(vec![VimAction::Page(
                    PageMove::PageUp,
                )]))
            }
            'e' => {
                self.clear_pending();
                Some(VimKeyResult::Consumed(vec![VimAction::Page(
                    PageMove::ScrollLineDown,
                )]))
            }
            'y' => {
                self.clear_pending();
                Some(VimKeyResult::Consumed(vec![VimAction::Page(
                    PageMove::ScrollLineUp,
                )]))
            }
            'g' => {
                self.clear_pending();
                Some(VimKeyResult::Consumed(vec![VimAction::ShowInfo]))
            }
            'l' => {
                self.clear_pending();
                Some(VimKeyResult::Consumed(vec![
                    VimAction::ClearSearchHighlight,
                ]))
            }
            'v' if self.pending_op.is_none() => Some(self.enter_visual_block()),
            ']' => {
                let mut actions = self.exit_visual_prefix();
                actions.push(VimAction::GoToDefinition);
                Some(VimKeyResult::Consumed(actions))
            }
            't' | 'o' => {
                let mut actions = self.exit_visual_prefix();
                actions.push(VimAction::NavBack);
                Some(VimKeyResult::Consumed(actions))
            }
            'i' => {
                let mut actions = self.exit_visual_prefix();
                actions.push(VimAction::NavForward);
                Some(VimKeyResult::Consumed(actions))
            }
            'w' => {
                self.clear_pending();
                self.pending_window = true;
                Some(VimKeyResult::Consumed(vec![]))
            }
            '6' | '^' => {
                // Ctrl+^ / Ctrl+6 switches to the alternate file; the host's
                // tab-6 jump must not eat it.
                let mut actions = self.exit_visual_prefix();
                actions.push(VimAction::AlternateFile);
                Some(VimKeyResult::Consumed(actions))
            }
            _ => None,
        }
    }

    fn handle_window_key(&mut self, key: KeyEvent) -> VimKeyResult {
        if key
            .modifiers
            .intersects(KeyModifiers::ALT | KeyModifiers::SUPER)
        {
            return VimKeyResult::Consumed(vec![]);
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let code = match key.code {
            KeyCode::Char(c) if ctrl => KeyCode::Char(c.to_ascii_lowercase()),
            other => other,
        };
        let action = match code {
            KeyCode::Char('h') | KeyCode::Left => Some(VimAction::FocusGroupLeft),
            KeyCode::Char('l') | KeyCode::Right => Some(VimAction::FocusGroupRight),
            KeyCode::Char('k') | KeyCode::Up => Some(VimAction::FocusGroupUp),
            KeyCode::Char('j') | KeyCode::Down => Some(VimAction::FocusGroupDown),
            KeyCode::Char('s') => Some(VimAction::SplitEditor),
            KeyCode::Char('v') => Some(VimAction::VsplitEditor),
            KeyCode::Char('q') | KeyCode::Char('c') => Some(VimAction::CloseCurrentTab),
            KeyCode::Char('o') => Some(VimAction::CloseOtherGroups),
            KeyCode::Char('w') => Some(VimAction::FocusNextGroup),
            KeyCode::Char('W') => Some(VimAction::FocusPrevGroup),
            _ => None,
        };
        let Some(action) = action else {
            return VimKeyResult::Consumed(vec![]);
        };
        let mut actions = self.exit_visual_prefix();
        actions.push(action);
        VimKeyResult::Consumed(actions)
    }

    fn handle_after_bracket(&mut self, br: char, c: char) -> VimKeyResult {
        let forward = br == ']';
        match (br, c) {
            ('[', '[') => return self.resolve_motion(Motion::SectionBackward),
            (']', ']') => return self.resolve_motion(Motion::SectionForward),
            ('[', '(') => return self.resolve_motion(Motion::UnmatchedParenBackward),
            (']', ')') => return self.resolve_motion(Motion::UnmatchedParenForward),
            ('[', '{') => return self.resolve_motion(Motion::UnmatchedBraceBackward),
            (']', '}') => return self.resolve_motion(Motion::UnmatchedBraceForward),
            (_, 'd') if self.pending_op.is_none() => {
                let mut actions = self.exit_visual_prefix();
                actions.push(if forward {
                    VimAction::NextDiagnostic
                } else {
                    VimAction::PrevDiagnostic
                });
                return VimKeyResult::Consumed(actions);
            }
            (_, 'c') if self.pending_op.is_none() => {
                let mut actions = self.exit_visual_prefix();
                actions.push(if forward {
                    VimAction::NextChange
                } else {
                    VimAction::PrevChange
                });
                return VimKeyResult::Consumed(actions);
            }
            _ => {}
        }
        self.clear_pending();
        VimKeyResult::Consumed(vec![])
    }

    fn handle_after_g(&mut self, c: char) -> VimKeyResult {
        if self.pending_op.is_none() && c == 'v' {
            return self.reselect_visual();
        }
        let visual = matches!(
            self.mode,
            VimMode::Visual | VimMode::VisualLine | VimMode::VisualBlock
        );
        if visual {
            match c {
                'u' => {
                    let _ = self.take_count();
                    self.exit_visual();
                    return VimKeyResult::Consumed(vec![VimAction::VisualCase(CaseKind::Lower)]);
                }
                'U' => {
                    let _ = self.take_count();
                    self.exit_visual();
                    return VimKeyResult::Consumed(vec![VimAction::VisualCase(CaseKind::Upper)]);
                }
                '~' => {
                    let _ = self.take_count();
                    self.exit_visual();
                    return VimKeyResult::Consumed(vec![VimAction::VisualCase(CaseKind::Toggle)]);
                }
                'c' => {
                    let _ = self.take_count();
                    self.exit_visual();
                    return VimKeyResult::Consumed(vec![VimAction::VisualComment]);
                }
                'J' => {
                    let count = self.take_count().max(1);
                    self.exit_visual();
                    return VimKeyResult::Consumed(vec![VimAction::JoinLines {
                        count,
                        with_space: false,
                    }]);
                }
                _ => {}
            }
        }
        if self.pending_op.is_none() && !visual {
            match c {
                'i' => {
                    self.clear_pending();
                    return VimKeyResult::Consumed(vec![VimAction::ResumeInsert]);
                }
                'u' => return self.arm_operator(Operator::Lower),
                'U' => return self.arm_operator(Operator::Upper),
                '~' => return self.arm_operator(Operator::ToggleCase),
                'c' => return self.arm_operator(Operator::Comment),
                'J' => {
                    let count = self.take_count().max(1);
                    self.clear_pending();
                    return VimKeyResult::Consumed(vec![VimAction::JoinLines {
                        count,
                        with_space: false,
                    }]);
                }
                'd' | 'D' => {
                    self.clear_pending();
                    return VimKeyResult::Consumed(vec![VimAction::GoToDefinition]);
                }
                'r' => {
                    self.clear_pending();
                    return VimKeyResult::Consumed(vec![VimAction::GoToReferences]);
                }
                'x' => {
                    self.clear_pending();
                    return VimKeyResult::Consumed(vec![VimAction::OpenLink]);
                }
                'f' => {
                    self.clear_pending();
                    return VimKeyResult::Consumed(vec![VimAction::OpenFileUnderCursor {
                        force: false,
                    }]);
                }
                'F' => {
                    self.clear_pending();
                    return VimKeyResult::Consumed(vec![VimAction::OpenFileUnderCursor {
                        force: true,
                    }]);
                }
                _ => {}
            }
        }
        match c {
            'g' => {
                let m = match self.count.take() {
                    Some(n) => Motion::GotoLine(n),
                    None => Motion::FileStart,
                };
                return self.resolve_motion(m);
            }
            'j' => return self.resolve_motion(Motion::VisualDown),
            'k' => return self.resolve_motion(Motion::VisualUp),
            'e' => return self.resolve_motion(Motion::WordEndBackward),
            'E' => return self.resolve_motion(Motion::WordEndBackwardBig),
            '_' => return self.resolve_motion(Motion::LastNonBlank),
            '0' => return self.resolve_motion(Motion::LineStart),
            '^' => return self.resolve_motion(Motion::FirstNonBlank),
            '$' => return self.resolve_motion(Motion::LineEnd),
            '*' => {
                let count = self.take_count().max(1);
                self.clear_pending();
                return VimKeyResult::Consumed(vec![VimAction::SearchWord {
                    dir: SearchDir::Forward,
                    whole: false,
                    count,
                    op: None,
                }]);
            }
            '#' => {
                let count = self.take_count().max(1);
                self.clear_pending();
                return VimKeyResult::Consumed(vec![VimAction::SearchWord {
                    dir: SearchDir::Backward,
                    whole: false,
                    count,
                    op: None,
                }]);
            }
            't' => {
                let n = self.count.take();
                let mut actions = self.exit_visual_prefix();
                actions.push(match n {
                    Some(n) => VimAction::GotoTab(n),
                    None => VimAction::NextTab,
                });
                return VimKeyResult::Consumed(actions);
            }
            'T' => {
                let mut actions = self.exit_visual_prefix();
                actions.push(VimAction::PrevTab);
                return VimKeyResult::Consumed(actions);
            }
            'p' => {
                let count = self.take_count().max(1);
                self.clear_pending();
                return VimKeyResult::Consumed(vec![VimAction::PasteCursorAfter(
                    PasteAt::After,
                    count,
                )]);
            }
            'P' => {
                let count = self.take_count().max(1);
                self.clear_pending();
                return VimKeyResult::Consumed(vec![VimAction::PasteCursorAfter(
                    PasteAt::Before,
                    count,
                )]);
            }
            _ => {}
        }
        self.clear_pending();
        VimKeyResult::Consumed(vec![])
    }

    fn handle_after_z(&mut self, c: char) -> VimKeyResult {
        let action = match c {
            'z' => Some(VimAction::Page(PageMove::RevealCenter)),
            't' => Some(VimAction::Page(PageMove::RevealTop)),
            'b' => Some(VimAction::Page(PageMove::RevealBottom)),
            'a' => Some(VimAction::Fold(FoldAction::Toggle)),
            'c' => Some(VimAction::Fold(FoldAction::Close)),
            'o' => Some(VimAction::Fold(FoldAction::Open)),
            'C' => Some(VimAction::Fold(FoldAction::CloseRecursive)),
            'O' => Some(VimAction::Fold(FoldAction::OpenRecursive)),
            'M' => Some(VimAction::Fold(FoldAction::CloseAll)),
            'R' => Some(VimAction::Fold(FoldAction::OpenAll)),
            _ => None,
        };
        self.clear_pending();
        VimKeyResult::Consumed(action.into_iter().collect())
    }

    fn on_visual_char(&mut self, c: char) -> Option<VimKeyResult> {
        match c {
            'd' | 'x' => {
                self.exit_visual();
                Some(VimKeyResult::Consumed(vec![VimAction::VisualOperate(
                    Op::Delete,
                )]))
            }
            'y' => {
                self.exit_visual();
                Some(VimKeyResult::Consumed(vec![VimAction::VisualOperate(
                    Op::Yank,
                )]))
            }
            'c' | 's' => {
                self.remember_visual_for_gv();
                self.enter_insert_mode();
                self.visual_anchor = None;
                self.visual_cursor = None;
                Some(VimKeyResult::Consumed(vec![VimAction::VisualOperate(
                    Op::Change,
                )]))
            }
            'v' => {
                if self.mode == VimMode::Visual {
                    self.exit_visual();
                    Some(VimKeyResult::Consumed(vec![VimAction::ExitVisual]))
                } else {
                    self.mode = VimMode::Visual;
                    Some(VimKeyResult::Consumed(vec![VimAction::EnterVisual {
                        line: false,
                    }]))
                }
            }
            'V' => {
                if self.mode == VimMode::VisualLine {
                    self.exit_visual();
                    Some(VimKeyResult::Consumed(vec![VimAction::ExitVisual]))
                } else {
                    self.mode = VimMode::VisualLine;
                    Some(VimKeyResult::Consumed(vec![VimAction::EnterVisual {
                        line: true,
                    }]))
                }
            }
            'i' | 'a' => {
                self.pending_textobj = Some(c == 'i');
                Some(VimKeyResult::Consumed(vec![]))
            }
            'I' | 'A' => {
                let at_end = c == 'A';
                self.remember_visual_for_gv();
                self.enter_insert_mode();
                self.visual_anchor = None;
                self.visual_cursor = None;
                Some(VimKeyResult::Consumed(vec![VimAction::VisualInsert {
                    at_end,
                }]))
            }
            'o' | 'O' => Some(VimKeyResult::Consumed(vec![VimAction::VisualSwapEnds])),
            'p' | 'P' => {
                let at = if c == 'p' {
                    PasteAt::After
                } else {
                    PasteAt::Before
                };
                self.exit_visual();
                Some(VimKeyResult::Consumed(vec![VimAction::VisualPaste(at)]))
            }
            'u' => {
                let _ = self.take_count();
                self.exit_visual();
                Some(VimKeyResult::Consumed(vec![VimAction::VisualCase(
                    CaseKind::Lower,
                )]))
            }
            'U' => {
                let _ = self.take_count();
                self.exit_visual();
                Some(VimKeyResult::Consumed(vec![VimAction::VisualCase(
                    CaseKind::Upper,
                )]))
            }
            '~' => {
                let _ = self.take_count();
                self.exit_visual();
                Some(VimKeyResult::Consumed(vec![VimAction::VisualCase(
                    CaseKind::Toggle,
                )]))
            }
            ':' => {
                self.remember_visual_for_gv();
                self.clear_pending();
                self.cmdline = String::from("'<,'>");
                self.cmdline_cursor = self.cmdline.chars().count();
                self.history_index = None;
                self.history_draft.clear();
                self.mode = VimMode::Command;
                Some(VimKeyResult::Consumed(vec![]))
            }
            'r' => {
                self.pending_visual_replace = true;
                Some(VimKeyResult::Consumed(vec![]))
            }
            '>' | '<' => {
                let dedent = c == '<';
                let count = self.take_count().max(1);
                self.exit_visual();
                Some(VimKeyResult::Consumed(vec![VimAction::VisualIndent {
                    dedent,
                    count,
                }]))
            }
            'J' => {
                let count = self.take_count().max(1);
                self.exit_visual();
                Some(VimKeyResult::Consumed(vec![VimAction::JoinLines {
                    count,
                    with_space: true,
                }]))
            }
            _ => None,
        }
    }

    fn on_operator_pending_char(&mut self, c: char) -> VimKeyResult {
        if c == '"' {
            self.pending_register = None;
            self.pending_register_input = true;
            return VimKeyResult::Consumed(vec![]);
        }
        // Digit: `0` with no count is the line-start motion (d0); else count.
        if c.is_ascii_digit() {
            if c == '0' && self.count.is_none() {
                return self.resolve_motion(Motion::LineStart);
            }
            let d = c as usize - '0' as usize;
            self.count = Some(self.count.unwrap_or(0).saturating_mul(10).saturating_add(d));
            return VimKeyResult::Consumed(vec![]);
        }
        let op = match self.pending_op {
            Some(op) => op,
            None => return VimKeyResult::Consumed(vec![]),
        };
        // Doubled operator (dd / yy / cc / guu / gcc / >>) is linewise.
        if c == op.double_char() {
            self.pending_op = None;
            let count = self.operator_eff();
            return VimKeyResult::Consumed(vec![operator_action(op, Target::Lines, count)]);
        }
        match c {
            'i' => {
                self.pending_textobj = Some(true);
                VimKeyResult::Consumed(vec![])
            }
            'a' => {
                self.pending_textobj = Some(false);
                VimKeyResult::Consumed(vec![])
            }
            'g' => {
                self.pending_g = true;
                VimKeyResult::Consumed(vec![])
            }
            '[' | ']' => {
                self.pending_bracket = Some(c);
                VimKeyResult::Consumed(vec![])
            }
            'f' => self.arm_find(FindKind::CharForward),
            't' => self.arm_find(FindKind::TillForward),
            'F' => self.arm_find(FindKind::CharBackward),
            'T' => self.arm_find(FindKind::TillBackward),
            '%' => {
                if let Some(n) = self.count.take() {
                    self.resolve_motion(Motion::BufferPercent(n))
                } else {
                    self.resolve_motion(Motion::MatchingBracket)
                }
            }
            'G' => {
                let m = match self.count.take() {
                    Some(n) => Motion::GotoLine(n),
                    None => Motion::FileEnd,
                };
                self.resolve_motion(m)
            }
            ';' => self.resolve_motion(Motion::RepeatFind),
            ',' => self.resolve_motion(Motion::RepeatFindRev),
            '/' => self.enter_search(SearchDir::Forward),
            '?' => self.enter_search(SearchDir::Backward),
            'n' => self.repeat_search(false),
            'N' => self.repeat_search(true),
            ' ' => self.resolve_motion(Motion::Right),
            '|' => {
                let n = self.count.take().unwrap_or(1);
                self.resolve_motion(Motion::GotoColumn(n.max(1)))
            }
            '*' | '#' => {
                if let Some(basic) = op.basic() {
                    let count = self.operator_eff();
                    self.clear_pending();
                    return VimKeyResult::Consumed(vec![VimAction::SearchWord {
                        dir: if c == '*' {
                            SearchDir::Forward
                        } else {
                            SearchDir::Backward
                        },
                        whole: true,
                        count,
                        op: Some(basic),
                    }]);
                }
                self.clear_pending();
                VimKeyResult::Consumed(vec![])
            }
            _ => {
                if let Some(m) = simple_motion(c) {
                    return self.resolve_motion(m);
                }
                self.clear_pending();
                VimKeyResult::Consumed(vec![])
            }
        }
    }

    fn on_normal_char(&mut self, c: char) -> VimKeyResult {
        // A pending register letter consumes the NEXT key whatever it is, so
        // it must be read before digits and motions — `q1` names register
        // `1`, it does not start a count.
        if self.pending_record {
            self.pending_record = false;
            // Vim discards a count on `q`.
            let _ = self.take_count();
            if c.is_ascii_alphanumeric() {
                return VimKeyResult::Consumed(vec![VimAction::MacroRecord(Some(c))]);
            }
            return VimKeyResult::Consumed(vec![]);
        }
        if self.pending_replay {
            self.pending_replay = false;
            let count = self.take_count();
            if c == '@' {
                return VimKeyResult::Consumed(vec![VimAction::MacroReplay(None, count)]);
            }
            if c.is_ascii_alphanumeric() {
                return VimKeyResult::Consumed(vec![VimAction::MacroReplay(Some(c), count)]);
            }
            return VimKeyResult::Consumed(vec![]);
        }

        if c == '"' {
            self.pending_register = None;
            self.pending_register_input = true;
            return VimKeyResult::Consumed(vec![]);
        }
        match c {
            'm' => {
                let _ = self.take_count();
                self.pending_mark = Some(MarkPending::Set);
                return VimKeyResult::Consumed(vec![]);
            }
            '\'' => {
                let _ = self.take_count();
                self.pending_mark = Some(MarkPending::JumpLine);
                return VimKeyResult::Consumed(vec![]);
            }
            '`' => {
                let _ = self.take_count();
                self.pending_mark = Some(MarkPending::JumpExact);
                return VimKeyResult::Consumed(vec![]);
            }
            _ => {}
        }

        if c.is_ascii_digit() {
            if c == '0' && self.count.is_none() {
                return self.resolve_motion(Motion::LineStart);
            }
            let d = c as usize - '0' as usize;
            self.count = Some(self.count.unwrap_or(0).saturating_mul(10).saturating_add(d));
            return VimKeyResult::Consumed(vec![]);
        }

        if c == ' ' {
            // Croft customization: Space pages down in Normal and Visual
            // modes (same action as PageDown / Ctrl+f). Operator-pending
            // keeps its standard `Motion::Right` arm in
            // `on_operator_pending_char`; Insert/Command/Search own their
            // literal space handling.
            self.clear_pending();
            return VimKeyResult::Consumed(vec![VimAction::Page(PageMove::PageDown)]);
        }
        if c == '|' {
            let n = self.take_count().max(1);
            return self.resolve_motion(Motion::GotoColumn(n));
        }
        if c == '+' {
            return self.resolve_motion(Motion::DownFirstNonBlank);
        }
        if c == '-' {
            return self.resolve_motion(Motion::UpFirstNonBlank);
        }
        if let Some(m) = simple_motion(c) {
            return self.resolve_motion(m);
        }

        match c {
            'i' => {
                let count = self.take_count();
                self.enter_insert(InsertAt::Cursor, count)
            }
            'a' => {
                let count = self.take_count();
                self.enter_insert(InsertAt::After, count)
            }
            'I' => {
                let count = self.take_count();
                self.enter_insert(InsertAt::LineStart, count)
            }
            'A' => {
                let count = self.take_count();
                self.enter_insert(InsertAt::LineEnd, count)
            }
            'o' => {
                let count = self.take_count();
                self.enter_insert(InsertAt::Below, count)
            }
            'O' => {
                let count = self.take_count();
                self.enter_insert(InsertAt::Above, count)
            }
            'R' => {
                self.clear_pending();
                self.mode = VimMode::Replace;
                VimKeyResult::Consumed(vec![VimAction::EnterReplace])
            }
            'r' => {
                let count = self.take_count().max(1);
                self.pending_replace = Some(count);
                VimKeyResult::Consumed(vec![])
            }
            'G' => {
                let m = match self.count.take() {
                    Some(n) => Motion::GotoLine(n),
                    None => Motion::FileEnd,
                };
                self.resolve_motion(m)
            }
            '%' => {
                let m = match self.count.take() {
                    Some(n) => Motion::BufferPercent(n),
                    None => Motion::MatchingBracket,
                };
                self.resolve_motion(m)
            }
            '*' | '#' => {
                let count = self.take_count().max(1);
                self.clear_pending();
                VimKeyResult::Consumed(vec![VimAction::SearchWord {
                    dir: if c == '*' {
                        SearchDir::Forward
                    } else {
                        SearchDir::Backward
                    },
                    whole: true,
                    count,
                    op: None,
                }])
            }
            'K' => {
                self.clear_pending();
                VimKeyResult::Consumed(vec![VimAction::ShowHover])
            }
            'q' => {
                let _ = self.take_count();
                if self.app_recording {
                    VimKeyResult::Consumed(vec![VimAction::MacroRecord(None)])
                } else {
                    self.pending_record = true;
                    VimKeyResult::Consumed(vec![])
                }
            }
            '@' => {
                self.pending_replay = true;
                VimKeyResult::Consumed(vec![])
            }
            'g' => {
                self.pending_g = true;
                VimKeyResult::Consumed(vec![])
            }
            '[' | ']' => {
                self.pending_bracket = Some(c);
                VimKeyResult::Consumed(vec![])
            }
            'z' => {
                self.pending_z = true;
                VimKeyResult::Consumed(vec![])
            }
            'Z' => {
                self.pending_upper_z = true;
                VimKeyResult::Consumed(vec![])
            }
            'x' => {
                let count = self.take_count();
                VimKeyResult::Consumed(vec![VimAction::DeleteChar(count)])
            }
            'X' => {
                let count = self.take_count();
                VimKeyResult::Consumed(vec![VimAction::Operate {
                    op: Op::Delete,
                    target: Target::Motion(Motion::Left),
                    count,
                }])
            }
            'D' => {
                let count = self.take_count();
                VimKeyResult::Consumed(vec![VimAction::Operate {
                    op: Op::Delete,
                    target: Target::Motion(Motion::LineEnd),
                    count,
                }])
            }
            'C' => {
                let count = self.take_count();
                VimKeyResult::Consumed(vec![VimAction::Operate {
                    op: Op::Change,
                    target: Target::Motion(Motion::LineEnd),
                    count,
                }])
            }
            'Y' => {
                let count = self.take_count();
                VimKeyResult::Consumed(vec![VimAction::Operate {
                    op: Op::Yank,
                    target: Target::Lines,
                    count,
                }])
            }
            'S' => {
                let count = self.take_count();
                VimKeyResult::Consumed(vec![VimAction::Operate {
                    op: Op::Change,
                    target: Target::Lines,
                    count,
                }])
            }
            's' => {
                let count = self.take_count();
                VimKeyResult::Consumed(vec![VimAction::Operate {
                    op: Op::Change,
                    target: Target::Motion(Motion::Right),
                    count,
                }])
            }
            '~' => {
                let count = self.take_count();
                VimKeyResult::Consumed(vec![VimAction::ToggleCase(count)])
            }
            'J' => {
                let count = self.take_count();
                VimKeyResult::Consumed(vec![VimAction::JoinLines {
                    count,
                    with_space: true,
                }])
            }
            'd' => self.arm_operator(Operator::Basic(Op::Delete)),
            'y' => self.arm_operator(Operator::Basic(Op::Yank)),
            'c' => self.arm_operator(Operator::Basic(Op::Change)),
            '>' => self.arm_operator(Operator::Indent),
            '<' => self.arm_operator(Operator::Dedent),
            'p' => {
                let count = self.take_count();
                VimKeyResult::Consumed(vec![VimAction::Paste(PasteAt::After, count)])
            }
            'P' => {
                let count = self.take_count();
                VimKeyResult::Consumed(vec![VimAction::Paste(PasteAt::Before, count)])
            }
            'u' => {
                let n = self.take_count().max(1);
                self.clear_pending();
                VimKeyResult::Consumed(vec![if n == 1 {
                    VimAction::Undo
                } else {
                    VimAction::UndoCount(n)
                }])
            }
            'v' => {
                self.clear_pending();
                self.mode = VimMode::Visual;
                VimKeyResult::Consumed(vec![VimAction::EnterVisual { line: false }])
            }
            'V' => {
                self.clear_pending();
                self.mode = VimMode::VisualLine;
                VimKeyResult::Consumed(vec![VimAction::EnterVisual { line: true }])
            }
            'f' => self.arm_find(FindKind::CharForward),
            't' => self.arm_find(FindKind::TillForward),
            'F' => self.arm_find(FindKind::CharBackward),
            'T' => self.arm_find(FindKind::TillBackward),
            ';' => {
                let count = self.take_count();
                VimKeyResult::Consumed(vec![VimAction::Move(Motion::RepeatFind, count)])
            }
            ',' => {
                let count = self.take_count();
                VimKeyResult::Consumed(vec![VimAction::Move(Motion::RepeatFindRev, count)])
            }
            '/' => self.enter_search(SearchDir::Forward),
            '?' => self.enter_search(SearchDir::Backward),
            ':' => {
                self.clear_pending();
                self.cmdline.clear();
                self.cmdline_cursor = 0;
                self.history_index = None;
                self.history_draft.clear();
                self.mode = VimMode::Command;
                VimKeyResult::Consumed(vec![])
            }
            'n' => self.repeat_search(false),
            'N' => self.repeat_search(true),
            '.' => {
                let count = self.count.take();
                let visual = matches!(
                    self.mode,
                    VimMode::Visual | VimMode::VisualLine | VimMode::VisualBlock
                );
                let pending_op = self.pending_op.is_some();
                self.clear_pending();
                if pending_op {
                    return VimKeyResult::Consumed(vec![]);
                }
                if visual {
                    self.exit_visual();
                    return VimKeyResult::Consumed(vec![
                        VimAction::ExitVisual,
                        VimAction::Repeat(count),
                    ]);
                }
                VimKeyResult::Consumed(vec![VimAction::Repeat(count)])
            }
            _ => {
                // Unmapped printable key: swallow so it never lands in the
                // buffer while in Normal mode.
                self.clear_pending();
                VimKeyResult::Consumed(vec![])
            }
        }
    }

    fn enter_insert(&mut self, at: InsertAt, count: usize) -> VimKeyResult {
        self.clear_pending();
        self.mode = VimMode::Insert;
        let n = count.max(1);
        self.insert_count = n;
        self.insert_linewise = matches!(at, InsertAt::Below | InsertAt::Above);
        self.insert_above = matches!(at, InsertAt::Above);
        self.insert_keys.clear();
        self.pending_insert_literal = false;
        self.pending_insert_register = false;
        self.insert_one_shot = false;
        let action = if n > 1 {
            VimAction::InsertCounted(at, n)
        } else {
            VimAction::Insert(at)
        };
        VimKeyResult::Consumed(vec![action])
    }

    fn enter_visual_block(&mut self) -> VimKeyResult {
        if self.mode == VimMode::VisualBlock {
            self.exit_visual();
            return VimKeyResult::Consumed(vec![VimAction::ExitVisual]);
        }
        if !matches!(self.mode, VimMode::Visual | VimMode::VisualLine) {
            self.clear_pending();
        }
        self.mode = VimMode::VisualBlock;
        VimKeyResult::Consumed(vec![VimAction::EnterVisual { line: false }])
    }

    fn arm_operator(&mut self, op: Operator) -> VimKeyResult {
        self.op_count = self.count.take();
        self.pending_op = Some(op);
        VimKeyResult::Consumed(vec![])
    }

    fn arm_find(&mut self, kind: FindKind) -> VimKeyResult {
        self.pending_find = Some(kind);
        VimKeyResult::Consumed(vec![])
    }

    fn enter_search(&mut self, dir: SearchDir) -> VimKeyResult {
        let op = self.pending_op.take().and_then(Operator::basic);
        let reg = self.pending_register.take();
        let count = self.operator_eff();
        let return_mode = if matches!(
            self.mode,
            VimMode::Visual | VimMode::VisualLine | VimMode::VisualBlock
        ) {
            self.mode
        } else {
            VimMode::Normal
        };
        self.clear_pending();
        self.cmdline.clear();
        self.cmdline_cursor = 0;
        self.history_index = None;
        self.history_draft.clear();
        self.search_dir = dir;
        self.search_count = count;
        self.search_op = op;
        self.search_register = reg;
        self.search_return_mode = return_mode;
        self.mode = VimMode::Search;
        VimKeyResult::Consumed(vec![])
    }

    fn repeat_search(&mut self, reversed: bool) -> VimKeyResult {
        let op = self.pending_op.take().and_then(Operator::basic);
        let count = self.operator_eff();
        self.clear_pending();
        let Some((dir, pattern)) = self.last_search.clone() else {
            return VimKeyResult::Consumed(vec![]);
        };
        let dir = if reversed { dir.reversed() } else { dir };
        VimKeyResult::Consumed(vec![VimAction::Search {
            dir,
            pattern,
            count,
            op,
        }])
    }
}

/// Register names accepted after `"`: unnamed, numbered, named (append with
/// uppercase), small delete, clipboard and black hole.
fn is_register_char(c: char) -> bool {
    matches!(c, '"' | '-' | '+' | '*' | '_' | '0'..='9' | 'a'..='z' | 'A'..='Z')
}

/// Mark names accepted after `m` / `'` / `` ` ``: named marks plus the
/// special `''`, `'.`, `'^`, `'<` and `'>`.
fn is_mark_char(c: char) -> bool {
    c.is_ascii_alphabetic() || matches!(c, '\'' | '.' | '^' | '<' | '>')
}

/// Whether `action` reads or writes a Vim register, so a pending `"{reg}`
/// prefix should wrap it.
fn vim_action_uses_register(action: &VimAction) -> bool {
    matches!(
        action,
        VimAction::Operate {
            op: Op::Delete | Op::Yank | Op::Change,
            ..
        } | VimAction::DeleteChar(_)
            | VimAction::VisualOperate(Op::Delete | Op::Yank | Op::Change)
            | VimAction::Paste(..)
            | VimAction::PasteCursorAfter(..)
            | VimAction::VisualPaste(_)
            | VimAction::Search { op: Some(_), .. }
            | VimAction::SearchWord { op: Some(_), .. }
    )
}

fn wrap_register_action(reg: char, action: VimAction) -> VimAction {
    if vim_action_uses_register(&action) {
        VimAction::Register {
            reg,
            action: Box::new(action),
        }
    } else {
        action
    }
}

/// The `f`/`t`/`F`/`T` letter for `showcmd`.
fn find_kind_leader(kind: FindKind) -> char {
    match kind {
        FindKind::CharForward => 'f',
        FindKind::TillForward => 't',
        FindKind::CharBackward => 'F',
        FindKind::TillBackward => 'T',
    }
}

/// Whether `key` is Ctrl + the ASCII character `want` (case-insensitive),
/// rejecting Alt/Super and rejecting Shift on ASCII letters so Ctrl+Shift+C
/// is not misread as Ctrl+C.
fn is_ctrl_char(key: KeyEvent, want: char) -> bool {
    key.modifiers.contains(KeyModifiers::CONTROL)
        && !key
            .modifiers
            .intersects(KeyModifiers::ALT | KeyModifiers::SUPER)
        && (!key.modifiers.contains(KeyModifiers::SHIFT) || !want.is_ascii_alphabetic())
        && matches!(key.code, KeyCode::Char(c) if c.eq_ignore_ascii_case(&want))
}

/// The literal character a `Ctrl+v` in Insert mode inserts for `key`.
fn literal_char(key: KeyEvent) -> Option<char> {
    match key.code {
        KeyCode::Char(c) => Some(c),
        KeyCode::Tab => Some('\t'),
        KeyCode::Enter => Some('\n'),
        _ => None,
    }
}

/// Parse the key after `i`/`a` into a text object.
fn parse_text_object(inner: bool, c: char) -> Option<TextObject> {
    Some(match c {
        'w' => {
            if inner {
                TextObject::InnerWord
            } else {
                TextObject::AWord
            }
        }
        'W' => {
            if inner {
                TextObject::InnerBigWord
            } else {
                TextObject::ABigWord
            }
        }
        '"' | '\'' | '`' => {
            if inner {
                TextObject::InnerQuote(c)
            } else {
                TextObject::AQuote(c)
            }
        }
        '(' | ')' | 'b' => {
            if inner {
                TextObject::InnerParen
            } else {
                TextObject::AParen
            }
        }
        '[' | ']' => {
            if inner {
                TextObject::InnerBracket
            } else {
                TextObject::ABracket
            }
        }
        '{' | '}' | 'B' => {
            if inner {
                TextObject::InnerBrace
            } else {
                TextObject::ABrace
            }
        }
        '<' | '>' => {
            if inner {
                TextObject::InnerAngle
            } else {
                TextObject::AAngle
            }
        }
        'p' => {
            if inner {
                TextObject::InnerParagraph
            } else {
                TextObject::AParagraph
            }
        }
        's' => {
            if inner {
                TextObject::InnerSentence
            } else {
                TextObject::ASentence
            }
        }
        't' => {
            if inner {
                TextObject::InnerTag
            } else {
                TextObject::ATag
            }
        }
        _ => return None,
    })
}

/// A compiled Vim `/` / `?` search pattern (#1043).
pub struct CompiledVimSearch {
    pub regex: regex::Regex,
    /// Translated Rust-regex source passed to the editor's search highlighter.
    pub regex_source: String,
    pub case_sensitive: bool,
}

/// Compile a Vim search pattern (`/` / `?`) into a Rust regex, honouring
/// Vim's default magic mode (`\m`) as well as `\v` (very magic), `\M`
/// (nomagic), `\V` (very nomagic), `\c` / `\C` case flags, word boundaries
/// (`\<`, `\>`), alternation (`\|`), groups (`\(` `\)`), quantifiers (`\+`,
/// `\=`, `\?`, `\{n,m}`), and character classes (`[...]`) (#1043).
pub fn compile_vim_search(pattern: &str) -> Result<CompiledVimSearch, String> {
    compile_vim_search_with(pattern, false, false)
}

/// Whether `pattern` contains an unescaped uppercase character (ignoring Vim
/// backslash escapes like `\V`, `\M`, `\W`, `\D`, `\S` so `smartcase` is not
/// falsely triggered by magic flags or character-class escapes).
fn pattern_has_literal_uppercase(pattern: &str) -> bool {
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            let _ = chars.next();
            continue;
        }
        if c.is_uppercase() {
            return true;
        }
    }
    false
}

/// Compile a search or substitute pattern with the `vim.ignorecase` /
/// `vim.smartcase` defaults. An explicit `\c`/`\C` in the pattern always
/// wins; `force_ignore_case` (the `:s///i` flag) turns case off unless the
/// pattern explicitly asked for `\C`.
pub fn compile_vim_search_with(
    pattern: &str,
    ignorecase: bool,
    smartcase: bool,
) -> Result<CompiledVimSearch, String> {
    let (regex_source, mut case_sensitive) = translate_vim_pattern(pattern)?;
    let chars: Vec<char> = pattern.chars().collect();
    let explicit = chars.iter().enumerate().any(|(i, &c)| {
        if c != '\\' {
            return false;
        }
        // Count preceding backslashes: an odd number means this backslash
        // introduces `\c`/`\C`, an even number escapes it.
        let before = chars[..i].iter().rev().take_while(|&&b| b == '\\').count();
        before % 2 == 0 && matches!(chars.get(i + 1), Some('c' | 'C'))
    });
    if !explicit && ignorecase {
        if smartcase && pattern_has_literal_uppercase(pattern) {
            case_sensitive = true;
        } else {
            case_sensitive = false;
        }
    }
    let regex = regex::RegexBuilder::new(&regex_source)
        .case_insensitive(!case_sensitive)
        .size_limit(1 << 20)
        .build()
        .map_err(|e| e.to_string())?;
    Ok(CompiledVimSearch {
        regex,
        regex_source,
        case_sensitive,
    })
}

/// Where Vim's search for `re` lands from the caret at `from` (row, char
/// column) after `count` hops in `dir`, as `(row, char col, char len)`. A
/// forward hop goes to the first match after the caret, a backward one to
/// the last match before it, wrapping round the buffer as Vim's 'wrapscan'
/// does. Hops past a full round of the matches are counted off the round's
/// length instead of taken one by one, so `999999999n` in a buffer with one
/// match answers at once (#1043).
pub fn find_vim_match(
    lines: &[String],
    re: &regex::Regex,
    dir: SearchDir,
    from: (usize, usize),
    count: usize,
) -> Option<(usize, usize, usize)> {
    let row = from.0.min(lines.len().checked_sub(1)?);
    let line = &lines[row];
    let byte = line
        .char_indices()
        .nth(from.1)
        .map_or(line.len(), |(b, _)| b);
    let mut matches = LineMatches::new(lines, re);
    let mut at = (row, byte);
    let mut landed = None;
    let mut first = None;
    let mut since_first = 0;
    let mut hops = count.max(1);
    while hops > 0 {
        let (row, start, end) = matches.hop(dir, at)?;
        hops -= 1;
        at = (row, start);
        landed = Some((row, start, end));
        match first {
            None => first = Some(at),
            Some(first) => {
                since_first += 1;
                // Back on the first match landed on: from here the hops
                // repeat every `since_first`.
                if first == at {
                    hops %= since_first;
                }
            }
        }
    }
    let (row, start, end) = landed?;
    let line = &lines[row];
    Some((
        row,
        line[..start].chars().count(),
        line[start..end].chars().count(),
    ))
}

/// A search's matches on one line at a time, as byte spans, keeping the
/// last line asked for so hops along that line scan it once.
struct LineMatches<'a> {
    lines: &'a [String],
    re: &'a regex::Regex,
    row: Option<usize>,
    spans: Vec<(usize, usize)>,
}

impl<'a> LineMatches<'a> {
    fn new(lines: &'a [String], re: &'a regex::Regex) -> Self {
        Self {
            lines,
            re,
            row: None,
            spans: Vec::new(),
        }
    }

    /// The matches Vim visits on line `row`. The scan starts at the line
    /// start and resumes at the end of each match (one character past an
    /// empty one), as with Vim's default 'cpoptions' flag `c`, so no match
    /// starts inside the one before it: Vim's `/aa` on `aaa` finds column 0
    /// only. Matching the whole line keeps `^` and `\<` judged on the real
    /// text before each match.
    fn on(&mut self, row: usize) -> &[(usize, usize)] {
        if self.row != Some(row) {
            self.row = Some(row);
            self.spans.clear();
            let line = self.lines[row].as_str();
            let mut from = 0;
            while let Some(m) = self.re.find_at(line, from) {
                self.spans.push((m.start(), m.end()));
                from = if m.end() > m.start() {
                    m.end()
                } else {
                    match line[m.end()..].chars().next() {
                        Some(c) => m.end() + c.len_utf8(),
                        None => break,
                    }
                };
                if from >= line.len() {
                    break;
                }
            }
        }
        &self.spans
    }

    /// One hop in `dir` from byte `at.1` of row `at.0`, as `(row, start
    /// byte, end byte)`: the first match starting after it (backward, the
    /// last starting before it), else the first (last) match of each next
    /// row in turn, round to the start row again.
    fn hop(&mut self, dir: SearchDir, at: (usize, usize)) -> Option<(usize, usize, usize)> {
        let total = self.lines.len();
        for off in 0..=total {
            let row = match dir {
                SearchDir::Forward => (at.0 + off) % total,
                SearchDir::Backward => (at.0 + total - off % total) % total,
            };
            let spans = self.on(row);
            let hit = match dir {
                SearchDir::Forward if off == 0 => {
                    spans.get(spans.partition_point(|&(s, _)| s <= at.1))
                }
                SearchDir::Forward => spans.first(),
                SearchDir::Backward if off == 0 => spans
                    .partition_point(|&(s, _)| s < at.1)
                    .checked_sub(1)
                    .and_then(|i| spans.get(i)),
                SearchDir::Backward => spans.last(),
            };
            if let Some(&(start, end)) = hit {
                return Some((row, start, end));
            }
        }
        None
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[allow(clippy::enum_variant_names)]
enum Magic {
    VeryMagic,
    Magic,
    NoMagic,
    VeryNoMagic,
}

fn push_escaped_literal(out: &mut String, c: char) {
    if matches!(
        c,
        '\\' | '.' | '+' | '*' | '?' | '(' | ')' | '|' | '[' | ']' | '{' | '}' | '^' | '$' | '-'
    ) {
        out.push('\\');
    }
    out.push(c);
}

fn read_char_class(chars: &[char], i: &mut usize, out: &mut String) {
    out.push('[');
    if *i < chars.len() && chars[*i] == '^' {
        out.push('^');
        *i += 1;
    }
    if *i < chars.len() && chars[*i] == ']' {
        out.push_str("\\]");
        *i += 1;
    }
    while *i < chars.len() {
        let c = chars[*i];
        *i += 1;
        if c == '\\' && *i < chars.len() {
            let next = chars[*i];
            *i += 1;
            out.push('\\');
            out.push(next);
        } else if c == ']' {
            out.push(']');
            return;
        } else {
            out.push(c);
        }
    }
}

fn read_brace_quantifier(chars: &[char], i: &mut usize, out: &mut String) {
    let mut non_greedy = false;
    if *i < chars.len() && chars[*i] == '-' {
        non_greedy = true;
        *i += 1;
    }
    let mut inner = String::new();
    let mut closed = false;
    while *i < chars.len() {
        let c = chars[*i];
        if c == '}' {
            *i += 1;
            closed = true;
            break;
        }
        if c == '\\' && *i + 1 < chars.len() && chars[*i + 1] == '}' {
            *i += 2;
            closed = true;
            break;
        }
        inner.push(c);
        *i += 1;
    }
    if !closed {
        out.push_str("\\{");
        if non_greedy {
            out.push('-');
        }
        for c in inner.chars() {
            push_escaped_literal(out, c);
        }
        return;
    }
    if inner.is_empty() {
        out.push('*');
    } else if inner.starts_with(',') {
        out.push_str("{0");
        out.push_str(&inner);
        out.push('}');
    } else {
        out.push('{');
        out.push_str(&inner);
        out.push('}');
    }
    if non_greedy {
        out.push('?');
    }
}

/// The regex assertion for Vim's `\<` (a word starts here) or `\>` (a word
/// ends here). Each holds on its own side of a word only: a bare `\b` let
/// `\< ` match after `keep` in `keep this`, where Vim finds nothing.
fn word_edge(c: char) -> &'static str {
    if c == '<' { r"\b{start}" } else { r"\b{end}" }
}

fn translate_vim_pattern(pattern: &str) -> Result<(String, bool), String> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::with_capacity(pattern.len() + 8);
    let mut magic = Magic::Magic;
    let mut saw_icase = false;
    let mut saw_case = false;
    let mut i = 0;

    while i < chars.len() {
        let c = chars[i];
        i += 1;
        if c == '\\' {
            let Some(&next) = chars.get(i) else {
                return Err(String::from("trailing backslash"));
            };
            i += 1;
            match next {
                'v' => magic = Magic::VeryMagic,
                'm' => magic = Magic::Magic,
                'M' => magic = Magic::NoMagic,
                'V' => magic = Magic::VeryNoMagic,
                'c' => saw_icase = true,
                'C' => saw_case = true,
                '<' | '>' if magic != Magic::VeryMagic => out.push_str(word_edge(next)),
                'd' | 'D' | 'w' | 'W' | 's' | 'S' | 't' | 'r' | 'n' => {
                    out.push('\\');
                    out.push(next);
                }
                '|' | '(' | ')' | '+' if magic != Magic::VeryMagic => out.push(next),
                '=' | '?' if magic != Magic::VeryMagic => out.push('?'),
                '{' if magic != Magic::VeryMagic => read_brace_quantifier(&chars, &mut i, &mut out),
                '.' | '*' if matches!(magic, Magic::NoMagic | Magic::VeryNoMagic) => out.push(next),
                '^' | '$' if magic == Magic::VeryNoMagic => out.push(next),
                '[' if matches!(magic, Magic::NoMagic | Magic::VeryNoMagic) => {
                    read_char_class(&chars, &mut i, &mut out);
                }
                other => push_escaped_literal(&mut out, other),
            }
            continue;
        }
        match c {
            '[' if matches!(magic, Magic::VeryMagic | Magic::Magic) => {
                read_char_class(&chars, &mut i, &mut out);
            }
            '{' if magic == Magic::VeryMagic => {
                read_brace_quantifier(&chars, &mut i, &mut out);
            }
            '^' | '$' if magic != Magic::VeryNoMagic => out.push(c),
            '.' | '*' if matches!(magic, Magic::VeryMagic | Magic::Magic) => out.push(c),
            '+' | '?' | '(' | ')' | '|' | '}' if magic == Magic::VeryMagic => out.push(c),
            '=' if magic == Magic::VeryMagic => out.push('?'),
            '<' | '>' if magic == Magic::VeryMagic => out.push_str(word_edge(c)),
            other => push_escaped_literal(&mut out, other),
        }
    }
    // Vim's `\C` overrides `\c` if both appear in the pattern.
    let case_sensitive = !saw_icase || saw_case;
    Ok((out, case_sensitive))
}

/// The single-key motions shared by Normal and operator-pending dispatch.
/// `0` is handled separately because it doubles as a count digit.
fn simple_motion(c: char) -> Option<Motion> {
    Some(match c {
        'h' => Motion::Left,
        'l' => Motion::Right,
        'j' => Motion::Down,
        'k' => Motion::Up,
        'w' => Motion::WordForward,
        'b' => Motion::WordBackward,
        'e' => Motion::WordEnd,
        'W' => Motion::WordForwardBig,
        'B' => Motion::WordBackwardBig,
        'E' => Motion::WordEndBig,
        '$' => Motion::LineEnd,
        '^' => Motion::FirstNonBlank,
        '{' => Motion::ParagraphBackward,
        '}' => Motion::ParagraphForward,
        '(' => Motion::SentenceBackward,
        ')' => Motion::SentenceForward,
        'H' => Motion::ViewportTop,
        'M' => Motion::ViewportMiddle,
        'L' => Motion::ViewportBottom,
        '_' => Motion::LineUnderline,
        _ => return None,
    })
}

/// The char of an unmodified (or shift-only) key, or `None` for any key
/// carrying Ctrl/Alt/Cmd so those chords pass through to the editor.
fn plain_char(key: KeyEvent) -> Option<char> {
    if key
        .modifiers
        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER)
    {
        return None;
    }
    match key.code {
        KeyCode::Char(c) => Some(c),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ch(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)
    }

    fn shift(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::SHIFT)
    }

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn enabled() -> VimState {
        let mut v = VimState::new();
        v.enabled = true;
        v
    }

    /// Drive a sequence of plain-char keys and return the actions emitted by
    /// the final key (earlier keys are expected to be pending no-ops).
    fn last_actions(v: &mut VimState, keys: &str) -> Vec<VimAction> {
        let mut out = Vec::new();
        for c in keys.chars() {
            out = match v.on_key(ch(c)) {
                VimKeyResult::Consumed(a) => a,
                VimKeyResult::PassThrough => Vec::new(),
            };
        }
        out
    }

    /// Disabled machines pass keys through; enabled machines start in Normal,
    /// enter Insert via `i a I A o O` with the matching placement, pass typed
    /// keys through in Insert, and return to Normal on `Esc`.
    #[test]
    fn insert_mode_entry_variants_passthrough_and_exit() {
        let mut disabled = VimState::new();
        assert_eq!(disabled.on_key(ch('d')), VimKeyResult::PassThrough);
        assert_eq!(disabled.on_key(ch('i')), VimKeyResult::PassThrough);

        let mut v = enabled();
        assert_eq!(v.mode(), VimMode::Normal);
        assert_eq!(
            v.on_key(ch('i')),
            VimKeyResult::Consumed(vec![VimAction::Insert(InsertAt::Cursor)])
        );
        assert_eq!(v.mode(), VimMode::Insert);
        assert_eq!(v.on_key(ch('x')), VimKeyResult::PassThrough);
        assert_eq!(
            v.on_key(key(KeyCode::Esc)),
            VimKeyResult::Consumed(vec![VimAction::ExitInsert])
        );
        assert_eq!(v.mode(), VimMode::Normal);

        for (label, ev, at) in [
            ("a", ch('a'), InsertAt::After),
            ("o", ch('o'), InsertAt::Below),
            ("I", shift('I'), InsertAt::LineStart),
            ("A", shift('A'), InsertAt::LineEnd),
            ("O", shift('O'), InsertAt::Above),
        ] {
            let mut v = enabled();
            assert_eq!(
                v.on_key(ev),
                VimKeyResult::Consumed(vec![VimAction::Insert(at)]),
                "{label}"
            );
            assert_eq!(v.mode(), VimMode::Insert, "{label}");
        }
    }

    /// Single-step, word, line, file, and counted motions (including `0` as
    /// line-start vs count digit, `gg`, `G`, and `{n}G`).
    #[test]
    fn motions_and_counts_dispatch_expected_moves() {
        for (keys, motion, count) in [
            ("h", Motion::Left, 1),
            ("j", Motion::Down, 1),
            ("k", Motion::Up, 1),
            ("l", Motion::Right, 1),
            ("w", Motion::WordForward, 1),
            ("b", Motion::WordBackward, 1),
            ("e", Motion::WordEnd, 1),
            ("0", Motion::LineStart, 1),
            ("$", Motion::LineEnd, 1),
            ("^", Motion::FirstNonBlank, 1),
            ("gg", Motion::FileStart, 1),
            ("3j", Motion::Down, 3),
            ("12k", Motion::Up, 12),
            ("10j", Motion::Down, 10),
        ] {
            let mut v = enabled();
            assert_eq!(
                last_actions(&mut v, keys),
                vec![VimAction::Move(motion, count)],
                "{keys}"
            );
        }

        let mut v = enabled();
        assert_eq!(
            v.on_key(shift('G')),
            VimKeyResult::Consumed(vec![VimAction::Move(Motion::FileEnd, 1)])
        );
        assert_eq!(v.on_key(ch('5')), VimKeyResult::Consumed(vec![]));
        assert_eq!(
            v.on_key(shift('G')),
            VimKeyResult::Consumed(vec![VimAction::Move(Motion::GotoLine(5), 1)])
        );
    }

    /// Operators handle linewise doubles (`dd`/`yy`/`cc`), motions, multiplied
    /// operator+motion counts (`2d3w`), and inner/around word text objects.
    #[test]
    fn operators_linewise_motions_multiplied_counts_and_text_objects() {
        for (keys, op, target, count) in [
            ("dd", Op::Delete, Target::Lines, 1),
            ("yy", Op::Yank, Target::Lines, 1),
            ("cc", Op::Change, Target::Lines, 1),
            ("3dd", Op::Delete, Target::Lines, 3),
            ("dw", Op::Delete, Target::Motion(Motion::WordForward), 1),
            ("d$", Op::Delete, Target::Motion(Motion::LineEnd), 1),
            ("2d3w", Op::Delete, Target::Motion(Motion::WordForward), 6),
            ("diw", Op::Delete, Target::Object(TextObject::InnerWord), 1),
            ("ciw", Op::Change, Target::Object(TextObject::InnerWord), 1),
            ("daw", Op::Delete, Target::Object(TextObject::AWord), 1),
        ] {
            let mut v = enabled();
            assert_eq!(
                last_actions(&mut v, keys),
                vec![VimAction::Operate { op, target, count }],
                "{keys}"
            );
        }

        // Pressing `d` alone is pending (empty Consumed) until its motion arrives.
        let mut v = enabled();
        assert_eq!(v.on_key(ch('d')), VimKeyResult::Consumed(vec![]));
        assert_eq!(
            v.on_key(ch('$')),
            VimKeyResult::Consumed(vec![VimAction::Operate {
                op: Op::Delete,
                target: Target::Motion(Motion::LineEnd),
                count: 1,
            }])
        );
    }

    /// Single-key Normal edits: `x` with count, `p`/`P` with count, `u` undo,
    /// and `Ctrl+R` redo.
    #[test]
    fn single_key_edits_delete_char_paste_undo_and_redo() {
        let mut v = enabled();
        assert_eq!(
            v.on_key(ch('x')),
            VimKeyResult::Consumed(vec![VimAction::DeleteChar(1)])
        );
        assert_eq!(last_actions(&mut v, "3x"), vec![VimAction::DeleteChar(3)]);
        assert_eq!(
            v.on_key(ch('p')),
            VimKeyResult::Consumed(vec![VimAction::Paste(PasteAt::After, 1)])
        );
        assert_eq!(
            v.on_key(shift('P')),
            VimKeyResult::Consumed(vec![VimAction::Paste(PasteAt::Before, 1)])
        );
        assert_eq!(
            last_actions(&mut v, "2p"),
            vec![VimAction::Paste(PasteAt::After, 2)]
        );
        assert_eq!(
            v.on_key(ch('u')),
            VimKeyResult::Consumed(vec![VimAction::Undo])
        );
        assert_eq!(
            v.on_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL)),
            VimKeyResult::Consumed(vec![VimAction::Redo])
        );
    }

    /// Visual (`v`) extends with motions and operates via `d`, while
    /// VisualLine (`V`) enters linewise selection and exits on `Esc`.
    #[test]
    fn visual_and_visual_line_modes_move_operate_and_exit() {
        let mut v = enabled();
        assert_eq!(
            v.on_key(ch('v')),
            VimKeyResult::Consumed(vec![VimAction::EnterVisual { line: false }])
        );
        assert_eq!(v.mode(), VimMode::Visual);
        assert_eq!(
            v.on_key(ch('l')),
            VimKeyResult::Consumed(vec![VimAction::Move(Motion::Right, 1)])
        );
        assert_eq!(
            v.on_key(ch('d')),
            VimKeyResult::Consumed(vec![VimAction::VisualOperate(Op::Delete)])
        );
        assert_eq!(v.mode(), VimMode::Normal);

        assert_eq!(
            v.on_key(shift('V')),
            VimKeyResult::Consumed(vec![VimAction::EnterVisual { line: true }])
        );
        assert_eq!(v.mode(), VimMode::VisualLine);
        assert_eq!(
            v.on_key(key(KeyCode::Esc)),
            VimKeyResult::Consumed(vec![VimAction::ExitVisual])
        );
        assert_eq!(v.mode(), VimMode::Normal);
    }

    /// Character search (`f`/`t`), operator+find (`df;`), and `;`/`,` repeat
    /// motions.
    #[test]
    fn find_char_till_operator_and_repeat_motions() {
        let mut v = enabled();
        assert_eq!(v.on_key(ch('f')), VimKeyResult::Consumed(vec![]));
        assert_eq!(
            v.on_key(ch('x')),
            VimKeyResult::Consumed(vec![VimAction::Move(
                Motion::Find(FindKind::CharForward, 'x'),
                1,
            )])
        );
        assert_eq!(v.on_key(ch('t')), VimKeyResult::Consumed(vec![]));
        assert_eq!(
            v.on_key(ch(',')),
            VimKeyResult::Consumed(vec![VimAction::Move(
                Motion::Find(FindKind::TillForward, ','),
                1,
            )])
        );

        assert_eq!(v.on_key(ch('d')), VimKeyResult::Consumed(vec![]));
        assert_eq!(v.on_key(ch('f')), VimKeyResult::Consumed(vec![]));
        assert_eq!(
            v.on_key(ch(';')),
            VimKeyResult::Consumed(vec![VimAction::Operate {
                op: Op::Delete,
                target: Target::Motion(Motion::Find(FindKind::CharForward, ';')),
                count: 1,
            }])
        );

        v.on_key(ch('f'));
        v.on_key(ch('q'));
        assert_eq!(
            v.on_key(ch(';')),
            VimKeyResult::Consumed(vec![VimAction::Move(Motion::RepeatFind, 1)])
        );
        assert_eq!(
            v.on_key(ch(',')),
            VimKeyResult::Consumed(vec![VimAction::Move(Motion::RepeatFindRev, 1)])
        );
    }

    /// Search mode accumulates `/` and `?` patterns, runs on `Enter`, cancels
    /// on `Esc`, ignores `n` without a prior search, and repeats via `n`/`N`.
    #[test]
    fn search_forward_backward_cancel_and_repeat_directions() {
        let mut v = enabled();
        assert_eq!(v.on_key(ch('n')), VimKeyResult::Consumed(vec![]));

        assert_eq!(v.on_key(ch('/')), VimKeyResult::Consumed(vec![]));
        assert_eq!(v.mode(), VimMode::Search);
        for c in "foo".chars() {
            v.on_key(ch(c));
        }
        assert_eq!(v.command_line().as_deref(), Some("/foo"));
        assert_eq!(
            v.on_key(key(KeyCode::Enter)),
            VimKeyResult::Consumed(vec![VimAction::Search {
                dir: SearchDir::Forward,
                pattern: String::from("foo"),
                count: 1,
                op: None,
            }])
        );
        assert_eq!(v.mode(), VimMode::Normal);

        assert_eq!(
            v.on_key(ch('n')),
            VimKeyResult::Consumed(vec![VimAction::Search {
                dir: SearchDir::Forward,
                pattern: String::from("foo"),
                count: 1,
                op: None,
            }])
        );
        assert_eq!(
            v.on_key(shift('N')),
            VimKeyResult::Consumed(vec![VimAction::Search {
                dir: SearchDir::Backward,
                pattern: String::from("foo"),
                count: 1,
                op: None,
            }])
        );

        v.on_key(ch('?'));
        v.on_key(ch('a'));
        assert_eq!(v.command_line().as_deref(), Some("?a"));
        assert_eq!(
            v.on_key(key(KeyCode::Enter)),
            VimKeyResult::Consumed(vec![VimAction::Search {
                dir: SearchDir::Backward,
                pattern: String::from("a"),
                count: 1,
                op: None,
            }])
        );

        v.on_key(ch('/'));
        v.on_key(ch('z'));
        assert_eq!(v.on_key(key(KeyCode::Esc)), VimKeyResult::Consumed(vec![]));
        assert_eq!(v.mode(), VimMode::Normal);
    }

    /// #1043: counts on `/`, `?`, `n`, and `N` are consumed by the search
    /// action and never leak into the next command; operators (`d/foo`) carry
    /// onto the search and clear on Esc.
    #[test]
    fn search_and_repeat_consume_counts_and_operators_without_leaking() {
        let mut v = enabled();
        // `3/self<Enter>` emits count=3 and leaves count clean for `x`.
        v.on_key(ch('3'));
        v.on_key(ch('/'));
        for c in "self".chars() {
            v.on_key(ch(c));
        }
        assert_eq!(
            v.on_key(key(KeyCode::Enter)),
            VimKeyResult::Consumed(vec![VimAction::Search {
                dir: SearchDir::Forward,
                pattern: String::from("self"),
                count: 3,
                op: None,
            }])
        );
        assert!(!v.has_pending());
        assert_eq!(
            v.on_key(ch('x')),
            VimKeyResult::Consumed(vec![VimAction::DeleteChar(1)])
        );

        // `3n` consumes 3 so following `x` deletes 1 char, not 3.
        v.on_key(ch('3'));
        assert_eq!(
            v.on_key(ch('n')),
            VimKeyResult::Consumed(vec![VimAction::Search {
                dir: SearchDir::Forward,
                pattern: String::from("self"),
                count: 3,
                op: None,
            }])
        );
        assert!(!v.has_pending());
        assert_eq!(
            v.on_key(ch('x')),
            VimKeyResult::Consumed(vec![VimAction::DeleteChar(1)])
        );

        // `3n` with no prior search still clears the count.
        let mut fresh = enabled();
        fresh.on_key(ch('3'));
        assert_eq!(fresh.on_key(ch('n')), VimKeyResult::Consumed(vec![]));
        assert!(!fresh.has_pending());

        // `d/foo<Enter>` carries Op::Delete; `d/foo<Esc>` clears the operator.
        v.on_key(ch('d'));
        v.on_key(ch('/'));
        v.on_key(ch('f'));
        assert_eq!(v.on_key(key(KeyCode::Esc)), VimKeyResult::Consumed(vec![]));
        assert!(!v.has_pending());

        v.on_key(ch('d'));
        v.on_key(ch('2'));
        v.on_key(ch('/'));
        for c in "foo".chars() {
            v.on_key(ch(c));
        }
        assert_eq!(
            v.on_key(key(KeyCode::Enter)),
            VimKeyResult::Consumed(vec![VimAction::Search {
                dir: SearchDir::Forward,
                pattern: String::from("foo"),
                count: 2,
                op: Some(Op::Delete),
            }])
        );
        assert!(!v.has_pending());
    }

    /// #1043: Vim regex atoms (`^`, `$`, `\<`, `\>`, `\|`, `\.`, `\+`, `\=`,
    /// `\{n,m}`, `\v`, `\V`, `\c`, `\C`) compile cleanly to Rust regexes.
    #[test]
    fn compile_vim_search_translates_vim_regex_atoms() {
        let re = compile_vim_search("^class").unwrap().regex;
        assert!(re.is_match("class Cart:"));
        assert!(!re.is_match("  class Cart:"));

        let re = compile_vim_search("return$").unwrap().regex;
        assert!(re.is_match("  return"));
        assert!(!re.is_match("return 1"));

        let re = compile_vim_search(r"\<item\>").unwrap().regex;
        assert!(re.is_match("for item in items:"));
        assert!(!re.is_match("items"));
        assert!(!re.is_match("my_item"));

        let re = compile_vim_search(r"qty\|price").unwrap().regex;
        assert!(re.is_match("unit_price"));
        assert!(re.is_match("qty = 1"));
        assert!(!re.is_match("other"));

        let re = compile_vim_search(r"item\.qty").unwrap().regex;
        assert!(re.is_match("item.qty"));
        assert!(!re.is_match("itemXqty"));

        let re = compile_vim_search(r"\v(foo|bar)+").unwrap().regex;
        assert!(re.is_match("foobar"));

        let re = compile_vim_search(r"\Vitem.qty").unwrap().regex;
        assert!(re.is_match("item.qty"));
        assert!(!re.is_match("itemXqty"));

        let re = compile_vim_search(r"cart\c").unwrap().regex;
        assert!(re.is_match("Cart"));
        let re = compile_vim_search(r"cart\c\C").unwrap().regex;
        assert!(!re.is_match("Cart"));

        let re = compile_vim_search(r"a\{2,3}").unwrap().regex;
        assert!(re.is_match("aa"));
        assert!(!re.is_match("a"));
    }

    /// #1043: `\<` and `\>` each hold on their own side of a word, and very
    /// magic's bare `<`, `>` and `=` are the boundaries and the optional
    /// quantifier while its `\<` is the character.
    #[test]
    fn compile_vim_search_keeps_word_start_and_end_apart() {
        let re = compile_vim_search(r"\< ").unwrap().regex;
        assert!(!re.is_match("keep this"));
        let re = compile_vim_search(r" \>").unwrap().regex;
        assert!(!re.is_match("keep this"));
        let re = compile_vim_search(r"\<item\>").unwrap().regex;
        assert_eq!(re.find("items item").map(|m| m.start()), Some(6));

        let re = compile_vim_search(r"\v<item>").unwrap().regex;
        assert_eq!(re.find("keep item <item>").map(|m| m.start()), Some(5));
        let re = compile_vim_search(r"\v\<item").unwrap().regex;
        assert_eq!(re.find("keep item <item").map(|m| m.start()), Some(10));
        let re = compile_vim_search(r"\vab=").unwrap().regex;
        assert_eq!(
            re.find("keep a=b").map(|m| (m.start(), m.end())),
            Some((5, 6))
        );
        let re = compile_vim_search(r"a\=b").unwrap().regex;
        assert!(re.is_match("b"));
    }

    fn buffer(lines: &[&str]) -> Vec<String> {
        lines.iter().map(|l| l.to_string()).collect()
    }

    /// #1043: a search hop visits the matches Vim does: non-overlapping from
    /// each line's start ('cpoptions' flag `c`), past the caret forward and
    /// before it backward, wrapping round the buffer.
    #[test]
    fn find_vim_match_hops_like_vim() {
        let re = compile_vim_search("ana").unwrap().regex;
        let lines = buffer(&["banana"]);
        let fwd = |from, count| find_vim_match(&lines, &re, SearchDir::Forward, from, count);
        assert_eq!(fwd((0, 0), 1), Some((0, 1, 3)));
        // The match at column 3 starts inside the one under the caret.
        assert_eq!(fwd((0, 1), 1), Some((0, 1, 3)));

        let re = compile_vim_search("x").unwrap().regex;
        let lines = buffer(&["x1 x2", "none", "x3"]);
        let at = |dir, from, count| find_vim_match(&lines, &re, dir, from, count);
        assert_eq!(at(SearchDir::Forward, (0, 0), 1), Some((0, 3, 1)));
        assert_eq!(at(SearchDir::Forward, (0, 3), 1), Some((2, 0, 1)));
        assert_eq!(at(SearchDir::Forward, (2, 0), 1), Some((0, 0, 1)));
        assert_eq!(at(SearchDir::Forward, (0, 0), 2), Some((2, 0, 1)));
        assert_eq!(at(SearchDir::Backward, (0, 3), 1), Some((0, 0, 1)));
        assert_eq!(at(SearchDir::Backward, (0, 0), 1), Some((2, 0, 1)));
        assert_eq!(at(SearchDir::Backward, (2, 0), 2), Some((0, 0, 1)));

        // Multi-byte text before a match: columns are chars, not bytes.
        let re = compile_vim_search("b").unwrap().regex;
        let lines = buffer(&["ééb"]);
        assert_eq!(
            find_vim_match(&lines, &re, SearchDir::Forward, (0, 0), 1),
            Some((0, 2, 1))
        );
        // `^` only matches at the line start, even scanning past a match.
        let re = compile_vim_search("^a").unwrap().regex;
        let lines = buffer(&["aaa", "a"]);
        assert_eq!(
            find_vim_match(&lines, &re, SearchDir::Forward, (0, 0), 1),
            Some((1, 0, 1))
        );
        // No match anywhere.
        let re = compile_vim_search("zzz").unwrap().regex;
        assert_eq!(
            find_vim_match(&lines, &re, SearchDir::Backward, (0, 0), 3),
            None
        );
    }

    /// #1043: counts past a round of the matches are reduced arithmetically
    /// (no hop-by-hop loop for `999999999n`), and a long line of matches is
    /// searched backward without re-reading its prefix for every match.
    #[test]
    fn find_vim_match_handles_huge_counts_and_long_lines() {
        let re = compile_vim_search("needle").unwrap().regex;
        let lines = buffer(&["a needle", "b", "c needle"]);
        let fwd = |count| find_vim_match(&lines, &re, SearchDir::Forward, (0, 0), count);
        assert_eq!(fwd(usize::MAX), fwd(usize::MAX % 2));
        assert_eq!(fwd(4), Some((2, 2, 6)));
        assert_eq!(fwd(5), Some((0, 2, 6)));

        let re = compile_vim_search("x").unwrap().regex;
        let lines = vec!["x".repeat(1 << 20)];
        assert_eq!(
            find_vim_match(&lines, &re, SearchDir::Backward, (0, 1 << 20), 1),
            Some((0, (1 << 20) - 1, 1))
        );
        assert_eq!(
            find_vim_match(&lines, &re, SearchDir::Backward, (0, 1 << 20), usize::MAX),
            Some((0, (1 << 20) - 1 - (usize::MAX - 1) % (1 << 20), 1))
        );
    }

    /// #1043: the app's cancel drops a half-typed search with its operator
    /// and count, back to the mode the search was opened from.
    #[test]
    fn cancel_half_typed_command_closes_the_search_line() {
        let mut v = enabled();
        v.on_key(ch('2'));
        v.on_key(ch('d'));
        v.on_key(ch('/'));
        v.on_key(ch('z'));
        assert!(v.has_half_typed_command());
        v.cancel_half_typed_command();
        assert_eq!(v.mode(), VimMode::Normal);
        assert_eq!(v.command_line(), None);
        assert!(!v.has_half_typed_command());
        assert_eq!(
            v.on_key(ch('x')),
            VimKeyResult::Consumed(vec![VimAction::DeleteChar(1)])
        );

        v.on_key(ch('v'));
        v.on_key(ch('/'));
        v.cancel_half_typed_command();
        assert_eq!(v.mode(), VimMode::Visual);
    }

    /// Ex command mode accumulates text after `:`, runs on `Enter`, and exits
    /// to Normal when backspacing past the leading sigil.
    #[test]
    fn ex_command_line_runs_on_enter_and_cancels_on_backspace() {
        let mut v = enabled();
        assert_eq!(v.on_key(ch(':')), VimKeyResult::Consumed(vec![]));
        assert_eq!(v.mode(), VimMode::Command);
        v.on_key(ch('w'));
        v.on_key(ch('q'));
        assert_eq!(v.command_line().as_deref(), Some(":wq"));
        assert_eq!(
            v.on_key(key(KeyCode::Enter)),
            VimKeyResult::Consumed(vec![VimAction::RunEx(String::from("wq"))])
        );
        assert_eq!(v.mode(), VimMode::Normal);

        v.on_key(ch(':'));
        v.on_key(ch('w'));
        assert_eq!(
            v.on_key(key(KeyCode::Backspace)),
            VimKeyResult::Consumed(vec![])
        );
        assert_eq!(
            v.on_key(key(KeyCode::Backspace)),
            VimKeyResult::Consumed(vec![])
        );
        assert_eq!(v.mode(), VimMode::Normal);
    }

    /// Normal mode passes through modified shortcuts, swallows unmapped
    /// printables, reports unsupported `.` and `>`/`<` while dropping pending
    /// counts (#934), clears pending operators on `Esc`, and resets on `toggle`.
    #[test]
    fn normal_mode_passthrough_swallow_unsupported_esc_and_toggle() {
        let mut v = enabled();
        assert_eq!(
            v.on_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::SUPER)),
            VimKeyResult::PassThrough
        );
        // Ctrl+c interrupts/cancels in Normal mode.
        assert_eq!(
            v.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)),
            VimKeyResult::Consumed(vec![VimAction::ClearPending])
        );
        assert_eq!(v.on_key(ch('Q')), VimKeyResult::Consumed(vec![]));

        // Locked counts reach `.` as a fresh repeat count; `>` arms the
        // indent operator instead of refusing.
        assert_eq!(last_actions(&mut v, "3."), vec![VimAction::Repeat(Some(3))]);
        assert_eq!(last_actions(&mut v, ">"), Vec::<VimAction>::new());
        assert_eq!(
            v.on_key(key(KeyCode::Esc)),
            VimKeyResult::Consumed(vec![VimAction::ClearPending])
        );
        assert_eq!(
            last_actions(&mut v, "j"),
            vec![VimAction::Move(Motion::Down, 1)]
        );

        // Esc clears pending operator so a subsequent `dd` starts fresh.
        v.on_key(ch('d'));
        assert_eq!(
            v.on_key(key(KeyCode::Esc)),
            VimKeyResult::Consumed(vec![VimAction::ClearPending])
        );
        assert_eq!(
            last_actions(&mut v, "dd"),
            vec![VimAction::Operate {
                op: Op::Delete,
                target: Target::Lines,
                count: 1,
            }]
        );

        // Toggling off and back on resets any pending state.
        v.on_key(ch('d'));
        v.toggle();
        assert!(!v.enabled);
        v.toggle();
        assert!(v.enabled);
        assert_eq!(v.mode(), VimMode::Normal);
        assert_eq!(
            last_actions(&mut v, "dd"),
            vec![VimAction::Operate {
                op: Op::Delete,
                target: Target::Lines,
                count: 1,
            }]
        );
    }

    /// The `:`/`/` line supports a movable caret, history, line editing and
    /// Tab completion (returned as an action for the app).
    #[test]
    fn ex_command_line_cursor_history_editing_and_completion() {
        let mut v = enabled();
        assert_eq!(v.on_key(ch(':')), VimKeyResult::Consumed(vec![]));
        for c in "wq".chars() {
            assert_eq!(v.on_key(ch(c)), VimKeyResult::Consumed(vec![]));
        }
        assert_eq!(v.cmdline_text(), "wq");
        // Left + insert puts 'a' between w and q.
        assert_eq!(v.on_key(key(KeyCode::Left)), VimKeyResult::Consumed(vec![]));
        assert_eq!(v.on_key(ch('a')), VimKeyResult::Consumed(vec![]));
        assert_eq!(v.cmdline_text(), "waq");
        // Home + Delete removes the leading w; End + Backspace removes q.
        assert_eq!(v.on_key(key(KeyCode::Home)), VimKeyResult::Consumed(vec![]));
        assert_eq!(
            v.on_key(key(KeyCode::Delete)),
            VimKeyResult::Consumed(vec![])
        );
        assert_eq!(v.cmdline_text(), "aq");
        assert_eq!(v.on_key(key(KeyCode::End)), VimKeyResult::Consumed(vec![]));
        assert_eq!(
            v.on_key(key(KeyCode::Backspace)),
            VimKeyResult::Consumed(vec![])
        );
        assert_eq!(v.cmdline_text(), "a");
        assert_eq!(
            v.on_key(key(KeyCode::Enter)),
            VimKeyResult::Consumed(vec![VimAction::RunEx(String::from("a"))])
        );
        assert_eq!(v.mode(), VimMode::Normal);

        // Up recalls the last command; Down restores the empty draft; a
        // second Enter returns the same command.
        v.on_key(ch(':'));
        v.on_key(key(KeyCode::Up));
        assert_eq!(v.cmdline_text(), "a");
        v.on_key(key(KeyCode::Down));
        assert_eq!(v.cmdline_text(), "");
        v.on_key(key(KeyCode::Up));
        assert_eq!(
            v.on_key(key(KeyCode::Enter)),
            VimKeyResult::Consumed(vec![VimAction::RunEx(String::from("a"))])
        );

        // Tab asks the app to complete instead of editing the line.
        v.on_key(ch(':'));
        v.on_key(ch('s'));
        assert_eq!(
            v.on_key(key(KeyCode::Tab)),
            VimKeyResult::Consumed(vec![VimAction::CompleteCmdline])
        );
        // Ctrl+u clears before the caret; Ctrl+w deletes the previous word.
        let ctrl = |c: char| KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL);
        v.on_key(ctrl('u'));
        assert_eq!(v.cmdline_text(), "");
        for c in "e foo bar".chars() {
            v.on_key(ch(c));
        }
        v.on_key(ctrl('w'));
        assert_eq!(v.cmdline_text(), "e foo ");
        v.on_key(ctrl('u'));
        assert_eq!(v.cmdline_text(), "");

        // Search history is kept separately from Ex history.
        v.on_key(key(KeyCode::Esc));
        v.on_key(ch('/'));
        for c in "needle".chars() {
            v.on_key(ch(c));
        }
        v.on_key(key(KeyCode::Enter));
        v.on_key(ch('/'));
        v.on_key(key(KeyCode::Up));
        assert_eq!(v.cmdline_text(), "needle");
    }

    /// `vim.ignorecase` / `vim.smartcase` defaults, with explicit `\c`/`\C`
    /// always winning.
    #[test]
    fn search_compilation_honours_ignorecase_and_smartcase() {
        let insensitive = compile_vim_search_with("cart", true, false).unwrap();
        assert!(insensitive.regex.is_match("CART"));
        let smart_upper = compile_vim_search_with("Cart", true, true).unwrap();
        assert!(!smart_upper.regex.is_match("cart"));
        assert!(smart_upper.regex.is_match("Cart"));
        let smart_lower = compile_vim_search_with("cart", true, true).unwrap();
        assert!(smart_lower.regex.is_match("CART"));
        let explicit_upper = compile_vim_search_with(r"cart\C", true, false).unwrap();
        assert!(!explicit_upper.regex.is_match("CART"));
        let explicit_lower = compile_vim_search_with(r"Cart\c", false, true).unwrap();
        assert!(explicit_lower.regex.is_match("cart"));
    }

    /// `"{reg}` wraps only the actions that use a register, in Normal,
    /// Visual and Operator-Pending modes; pure motions and Esc drop it.
    #[test]
    fn register_prefix_wraps_register_actions_and_shows_in_showcmd() {
        let mut v = enabled();
        assert_eq!(v.on_key(ch('"')), VimKeyResult::Consumed(vec![]));
        assert_eq!(v.pending_display().as_deref(), Some("\""));
        assert_eq!(v.on_key(ch('a')), VimKeyResult::Consumed(vec![]));
        assert_eq!(v.pending_display().as_deref(), Some("\"a"));
        assert_eq!(v.on_key(ch('y')), VimKeyResult::Consumed(vec![]));
        assert_eq!(v.pending_display().as_deref(), Some("\"ay"));
        assert_eq!(
            v.on_key(ch('y')),
            VimKeyResult::Consumed(vec![VimAction::Register {
                reg: 'a',
                action: Box::new(VimAction::Operate {
                    op: Op::Yank,
                    target: Target::Lines,
                    count: 1,
                }),
            }])
        );
        assert_eq!(v.pending_display(), None);

        // `"a2d` then `iw`: the count and the register both survive the `d`.
        assert_eq!(last_actions(&mut v, "\"a2d"), Vec::<VimAction>::new());
        assert_eq!(v.pending_display().as_deref(), Some("2\"ad"));
        assert_eq!(v.on_key(ch('i')), VimKeyResult::Consumed(vec![]));
        assert_eq!(
            v.on_key(ch('w')),
            VimKeyResult::Consumed(vec![VimAction::Register {
                reg: 'a',
                action: Box::new(VimAction::Operate {
                    op: Op::Delete,
                    target: Target::Object(TextObject::InnerWord),
                    count: 2,
                }),
            }])
        );

        // A register prefix on a pure motion is discarded.
        assert_eq!(
            last_actions(&mut v, "\"aj"),
            vec![VimAction::Move(Motion::Down, 1)]
        );

        // `"a` then Esc clears the prefix.
        v.on_key(ch('"'));
        v.on_key(ch('a'));
        assert_eq!(
            v.on_key(key(KeyCode::Esc)),
            VimKeyResult::Consumed(vec![VimAction::ClearPending])
        );
        assert_eq!(v.pending_display(), None);
        assert_eq!(last_actions(&mut v, "x"), vec![VimAction::DeleteChar(1)]);

        // Visual `"ad` wraps the visual operator.
        v.on_key(ch('v'));
        assert_eq!(
            last_actions(&mut v, "\"ad"),
            vec![VimAction::Register {
                reg: 'a',
                action: Box::new(VimAction::VisualOperate(Op::Delete)),
            }]
        );

        // `"+p` in Normal.
        assert_eq!(
            last_actions(&mut v, "\"+p"),
            vec![VimAction::Register {
                reg: '+',
                action: Box::new(VimAction::Paste(PasteAt::After, 1)),
            }]
        );
    }
}
