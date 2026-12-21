//! User-defined key bindings, loaded from `~/.config/croft/keybindings.json`.
//!
//! croft's default chords are hand-wired in the app key router; this layer sits
//! *in front* of them so a VS Code refugee can carry their muscle memory over.
//! Each binding maps a chord string (`"ctrl+shift+p"`, `"cmd+,"`, `"f2"`) to a
//! palette [`Command`] id (the stable snake_case name from
//! [`Command::id`](crate::command_registry::Command::id)). A bound chord
//! wins over the built-in handler for the same chord; an unbound chord falls
//! through untouched.
//!
//! JSON shape mirrors VS Code's `keybindings.json`:
//! ```json
//! [
//!   { "key": "cmd+,",        "command": "open_settings" },
//!   { "key": "ctrl+shift+p", "command": "quick_open" }
//! ]
//! ```
//!
//! The app only consults the keymap when the terminal pane is not focused and
//! the chord carries a real modifier (or is a function key), which keeps plain
//! typing and raw terminal control keys untouched. A chord row may add
//! `"when": "editor"` or `"when": "file_tree"` (#1436), VS Code's
//! `editorTextFocus` and `filesExplorerFocus`: it then fires only while that
//! pane has focus, and wins there over an unscoped row for the same chord.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde::Deserialize;

use crate::command_registry::Command;

/// A normalized key chord: a base key plus the four modifier flags. Both the
/// parsed config side and the live-event side run through [`Chord::normalize`]
/// so the two always compare on the same footing (letter case folded into an
/// explicit `SHIFT`, only the four real modifiers retained).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Chord {
    code: KeyCode,
    mods: KeyModifiers,
}

impl Chord {
    /// Fold a raw `(code, mods)` into the canonical form used for comparison:
    /// lower-case letters (with the uppercasing re-expressed as `SHIFT`) and
    /// only the CONTROL/ALT/SHIFT/SUPER bits kept.
    fn normalize(code: KeyCode, mods: KeyModifiers) -> Self {
        let mut m = mods
            & (KeyModifiers::CONTROL
                | KeyModifiers::ALT
                | KeyModifiers::SHIFT
                | KeyModifiers::SUPER);
        let code = match code {
            KeyCode::Char(c) if c.is_ascii_uppercase() => {
                m |= KeyModifiers::SHIFT;
                KeyCode::Char(c.to_ascii_lowercase())
            }
            KeyCode::Char(c) => KeyCode::Char(c.to_ascii_lowercase()),
            KeyCode::BackTab => {
                m |= KeyModifiers::SHIFT;
                KeyCode::Tab
            }
            other => other,
        };
        Self { code, mods: m }
    }

    /// Build the chord an incoming event represents.
    pub fn from_event(key: KeyEvent) -> Self {
        Self::normalize(key.code, key.modifiers)
    }

    /// Build a key event that normalizes back to this chord. A plain shifted
    /// ASCII letter is re-expressed as its uppercase glyph without the SHIFT
    /// bit (matching how crossterm delivers typed capitals); when combined
    /// with Ctrl/Alt/Super, SHIFT is kept so shortcuts checking
    /// `modifiers.contains(SHIFT)` still match. Plain `Shift+Tab` is emitted
    /// as `BackTab`.
    pub fn to_key_event(self) -> KeyEvent {
        match self.code {
            KeyCode::Char(c)
                if self.mods == KeyModifiers::SHIFT && c.is_ascii_alphabetic() =>
            {
                KeyEvent::new(KeyCode::Char(c.to_ascii_uppercase()), KeyModifiers::NONE)
            }
            KeyCode::Char(c)
                if self.mods.contains(KeyModifiers::SHIFT) && c.is_ascii_alphabetic() =>
            {
                KeyEvent::new(KeyCode::Char(c.to_ascii_uppercase()), self.mods)
            }
            KeyCode::Tab if self.mods == KeyModifiers::SHIFT => {
                KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT)
            }
            other => KeyEvent::new(other, self.mods),
        }
    }

    /// The iTerm2 `GlobalKeyMap` forwarder for this chord as `(key, csi_u_hex)`,
    /// or `None` when no forwarding is needed or the chord can't be encoded.
    ///
    /// macOS reserves Cmd for its menus, so only Super chords are swallowed
    /// before reaching croft; Ctrl/Alt/function chords already arrive, so those
    /// return `None`. Forwarding re-emits the chord as the same CSI-u sequence
    /// the built-in chords use, which crossterm decodes straight back into the
    /// `KeyEvent` the keymap matches. The encoding reproduces the hand-written
    /// forwarders in `iterm2.rs` byte-for-byte (asserted by a round-trip test).
    ///
    /// ponytail: only `Char` keys, and shift only with letters — a shifted
    /// non-letter's glyph (Shift+/ = ?) is keyboard-layout dependent. Cmd chords
    /// on named/function keys are niche; add them if a user needs one.
    pub fn iterm2_forwarder(self) -> Option<(String, String)> {
        if !self.mods.contains(KeyModifiers::SUPER) {
            return None;
        }
        let KeyCode::Char(c) = self.code else {
            return None;
        };
        let shift = self.mods.contains(KeyModifiers::SHIFT);
        if shift && !c.is_ascii_alphabetic() {
            return None;
        }
        let vk = mac_ansi_keycode(c)?;
        let codepoint = if shift {
            c.to_ascii_uppercase() as u32
        } else {
            c as u32
        };
        let mut mask = 0x10_0000u32; // Cmd
        let mut modbyte = 1u32 + 8; // CSI-u base (1) + Super (8)
        if shift {
            mask |= 0x2_0000;
            modbyte += 1;
        }
        if self.mods.contains(KeyModifiers::ALT) {
            mask |= 0x8_0000;
            modbyte += 2;
        }
        if self.mods.contains(KeyModifiers::CONTROL) {
            mask |= 0x4_0000;
            modbyte += 4;
        }
        Some((
            format!("0x{codepoint:x}-0x{mask:x}-0x{vk:x}"),
            csi_u_hex(codepoint, modbyte),
        ))
    }

    /// The Ghostty keybind trigger string for this chord (e.g. `"cmd+shift+p"`),
    /// or `None` under the same conditions as [`Self::iterm2_forwarder`]. Ghostty
    /// re-emits the chord via its `csi:` action using that forwarder's payload,
    /// so the two must gate identically.
    pub fn ghostty_trigger(self) -> Option<String> {
        if !self.mods.contains(KeyModifiers::SUPER) {
            return None;
        }
        let KeyCode::Char(c) = self.code else {
            return None;
        };
        if self.mods.contains(KeyModifiers::SHIFT) && !c.is_ascii_alphabetic() {
            return None;
        }
        let mut t = String::from("cmd");
        if self.mods.contains(KeyModifiers::CONTROL) {
            t.push_str("+ctrl");
        }
        if self.mods.contains(KeyModifiers::ALT) {
            t.push_str("+alt");
        }
        if self.mods.contains(KeyModifiers::SHIFT) {
            t.push_str("+shift");
        }
        t.push('+');
        t.push(c.to_ascii_lowercase());
        Some(t)
    }

    /// The config spelling [`Chord::parse`] reads back (#612): modifiers in a
    /// fixed order, then the key, e.g. `ctrl+alt+j`, `cmd+shift+p`, `f6`.
    pub fn to_config_string(self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if self.mods.contains(KeyModifiers::CONTROL) {
            parts.push(String::from("ctrl"));
        }
        if self.mods.contains(KeyModifiers::ALT) {
            parts.push(String::from("alt"));
        }
        if self.mods.contains(KeyModifiers::SHIFT) {
            parts.push(String::from("shift"));
        }
        if self.mods.contains(KeyModifiers::SUPER) {
            parts.push(String::from("cmd"));
        }
        parts.push(match self.code {
            KeyCode::F(n) => format!("f{n}"),
            KeyCode::Char(' ') => String::from("space"),
            KeyCode::Char(c) => c.to_ascii_lowercase().to_string(),
            KeyCode::Enter => String::from("enter"),
            KeyCode::Tab => String::from("tab"),
            KeyCode::Esc => String::from("esc"),
            KeyCode::Up => String::from("up"),
            KeyCode::Down => String::from("down"),
            KeyCode::Left => String::from("left"),
            KeyCode::Right => String::from("right"),
            KeyCode::Backspace => String::from("backspace"),
            KeyCode::Delete => String::from("delete"),
            KeyCode::Home => String::from("home"),
            KeyCode::End => String::from("end"),
            KeyCode::PageUp => String::from("pageup"),
            KeyCode::PageDown => String::from("pagedown"),
            KeyCode::Insert => String::from("insert"),
            other => format!("{other:?}").to_ascii_lowercase(),
        });
        parts.join("+")
    }

    /// Parse a config string like `"cmd+shift+p"`, `"ctrl+/"`, `"f2"`. Returns
    /// `None` on an unrecognized token so one bad line is skipped, not fatal.
    pub fn parse(s: &str) -> Option<Chord> {
        if s.trim().is_empty() {
            return None;
        }
        let mut mods = KeyModifiers::empty();
        let mut code: Option<KeyCode> = None;
        for raw in s.split('+') {
            let tok = raw.trim().to_ascii_lowercase();
            if tok.is_empty() {
                // A literal "+" key: the split produced an empty token because
                // the key itself is '+'. Treat it as the base key.
                code = Some(KeyCode::Char('+'));
                continue;
            }
            match tok.as_str() {
                "ctrl" | "control" => mods |= KeyModifiers::CONTROL,
                "alt" | "opt" | "option" => mods |= KeyModifiers::ALT,
                "shift" => mods |= KeyModifiers::SHIFT,
                "cmd" | "command" | "super" | "meta" | "win" => mods |= KeyModifiers::SUPER,
                // "mod" is the portable modifier: Cmd on macOS, Ctrl elsewhere,
                // so one config drives both the local Mac and remote Linux
                // builds (the golden rule: identical behavior on both).
                "mod" => {
                    if cfg!(target_os = "macos") {
                        mods |= KeyModifiers::SUPER;
                    } else {
                        mods |= KeyModifiers::CONTROL;
                    }
                }
                other => code = Some(parse_key(other)?),
            }
        }
        code.map(|c| Chord::normalize(c, mods))
    }
}

/// The chord a built-in command's keybinding hint names (#1482), as this
/// platform spells it (`Cmd+/` is `Ctrl+/` off macOS). None for no hint, a
/// two-step chord (`Cmd+K A`) or a hint that only holds in one view
/// (`R in diff`).
pub fn hint_chord(hint: &str) -> Option<Chord> {
    let hint = crate::command_registry::platform_hint(hint);
    if hint.is_empty() || hint.contains(' ') {
        return None;
    }
    let spelled = hint
        .replace('\u{2191}', "up")
        .replace('\u{2193}', "down")
        .replace('\u{2190}', "left")
        .replace('\u{2192}', "right");
    Chord::parse(&spelled)
}

/// A config chord (`ctrl+alt+j`) as the palette spells shortcuts
/// (`Ctrl+Alt+J`, #1482).
pub fn display_chord(config: &str) -> String {
    let mut tokens: Vec<&str> = config.split('+').collect();
    // `ctrl++`: the key itself is `+`.
    if config.ends_with("++") {
        tokens.truncate(tokens.len() - 2);
        tokens.push("+");
    }
    tokens
        .into_iter()
        .map(|t| match t {
            "ctrl" => String::from("Ctrl"),
            "alt" => String::from(if cfg!(target_os = "macos") {
                "Opt"
            } else {
                "Alt"
            }),
            "shift" => String::from("Shift"),
            "cmd" => String::from("Cmd"),
            "up" => String::from("\u{2191}"),
            "down" => String::from("\u{2193}"),
            "left" => String::from("\u{2190}"),
            "right" => String::from("\u{2192}"),
            other => {
                let mut chars = other.chars();
                chars
                    .next()
                    .map(|c| c.to_uppercase().chain(chars).collect())
                    .unwrap_or_default()
            }
        })
        .collect::<Vec<_>>()
        .join("+")
}

/// The built-in commands whose own shortcut is `chord` (#1482).
pub fn builtin_commands_on(chord: Chord) -> Vec<Command> {
    crate::command_registry::ALL_COMMANDS
        .iter()
        .copied()
        .filter(|cmd| hint_chord(cmd.keybinding_hint()) == Some(chord))
        .collect()
}

/// What prose calls the portable `mod` modifier [`Chord::parse`] resolves:
/// `Cmd` on macOS, `Ctrl` elsewhere. Text that tells a user which chord to
/// press (the `croft demo` captions, #863) names the key they actually
/// hold, not the Mac's everywhere.
pub fn mod_key_name() -> &'static str {
    if cfg!(target_os = "macos") {
        "Cmd"
    } else {
        "Ctrl"
    }
}

/// The CSI-u escape `ESC [ <codepoint> ; <modbyte> u` as the space-separated
/// hex-byte string iTerm2's "Send Hex Code" action wants (each decimal digit
/// becomes its ASCII byte).
fn csi_u_hex(codepoint: u32, modbyte: u32) -> String {
    let mut parts = vec![String::from("0x1b"), String::from("0x5b")];
    parts.extend(codepoint.to_string().bytes().map(|b| format!("0x{b:x}")));
    parts.push(String::from("0x3b"));
    parts.extend(modbyte.to_string().bytes().map(|b| format!("0x{b:x}")));
    parts.push(String::from("0x75"));
    parts.join(" ")
}

/// The macOS ANSI virtual key code (`kVK_ANSI_*` from Carbon HIToolbox) for a
/// US-layout character. iTerm2's `GlobalKeyMap` key is `codepoint-mask-vkcode`,
/// so a forwarder can't be built without this. `None` for a key not on the
/// table (skip its forwarder rather than emit a wrong one).
fn mac_ansi_keycode(c: char) -> Option<u32> {
    Some(match c.to_ascii_lowercase() {
        'a' => 0x00,
        'b' => 0x0b,
        'c' => 0x08,
        'd' => 0x02,
        'e' => 0x0e,
        'f' => 0x03,
        'g' => 0x05,
        'h' => 0x04,
        'i' => 0x22,
        'j' => 0x26,
        'k' => 0x28,
        'l' => 0x25,
        'm' => 0x2e,
        'n' => 0x2d,
        'o' => 0x1f,
        'p' => 0x23,
        'q' => 0x0c,
        'r' => 0x0f,
        's' => 0x01,
        't' => 0x11,
        'u' => 0x20,
        'v' => 0x09,
        'w' => 0x0d,
        'x' => 0x07,
        'y' => 0x10,
        'z' => 0x06,
        '0' => 0x1d,
        '1' => 0x12,
        '2' => 0x13,
        '3' => 0x14,
        '4' => 0x15,
        '5' => 0x17,
        '6' => 0x16,
        '7' => 0x1a,
        '8' => 0x1c,
        '9' => 0x19,
        '-' => 0x1b,
        '=' => 0x18,
        '[' => 0x21,
        ']' => 0x1e,
        '\\' => 0x2a,
        ';' => 0x29,
        '\'' => 0x27,
        ',' => 0x2b,
        '.' => 0x2f,
        '/' => 0x2c,
        '`' => 0x32,
        ' ' => 0x31,
        _ => return None,
    })
}

fn parse_key(tok: &str) -> Option<KeyCode> {
    if let Some(n) = tok.strip_prefix('f')
        && let Ok(num) = n.parse::<u8>()
        && (1..=24).contains(&num)
    {
        return Some(KeyCode::F(num));
    }
    Some(match tok {
        "enter" | "return" | "cr" => KeyCode::Enter,
        "tab" => KeyCode::Tab,
        "esc" | "escape" => KeyCode::Esc,
        "space" => KeyCode::Char(' '),
        "up" => KeyCode::Up,
        "down" => KeyCode::Down,
        "left" => KeyCode::Left,
        "right" => KeyCode::Right,
        "backspace" | "bs" => KeyCode::Backspace,
        "delete" | "del" => KeyCode::Delete,
        "home" => KeyCode::Home,
        "end" => KeyCode::End,
        "pageup" | "pgup" => KeyCode::PageUp,
        "pagedown" | "pgdn" => KeyCode::PageDown,
        "insert" | "ins" => KeyCode::Insert,
        s => {
            let mut chars = s.chars();
            let c = chars.next()?;
            if chars.next().is_some() {
                return None; // multi-char token that is not a named key
            }
            KeyCode::Char(c)
        }
    })
}

/// A mouse gesture bindable in `keybindings.json` (#259).
///
/// Deliberately NOT expressed as a [`Chord`]: a chord is a `KeyCode` plus
/// modifiers, and a gesture has no key code. Keeping the two apart also keeps
/// gestures out of [`Keymap::chords`], which drives the iTerm2/Ghostty
/// forwarder pass — a terminal forwarder for a mouse gesture is meaningless.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GestureKind {
    Click,
    DoubleClick,
    MiddleClick,
    RightClick,
    WheelUp,
    WheelDown,
}

/// A gesture plus the modifiers held with it.
///
/// `cmd`/`super` parses but can never match: SGR mouse reporting carries no
/// Super bit, which is why croft's own go-to-definition rides Ctrl rather than
/// Cmd. Binding it produces a load warning instead of a binding that silently
/// never fires.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Gesture {
    pub kind: GestureKind,
    pub mods: KeyModifiers,
}

impl Gesture {
    /// Parse `"ctrl+click"`, `"middle_click"`, `"alt+wheel_up"`. Returns the
    /// gesture and, when the spelling parses but cannot ever match, a warning
    /// for the OUTPUT channel.
    /// `None` — not a gesture spelling; the caller should try it as a key
    /// chord. `Some((None, Some(reason)))` — a gesture croft understands but
    /// refuses to bind, with the reason. `Some((Some(g), warn))` — bind it.
    pub fn parse(s: &str) -> Option<(Option<Gesture>, Option<String>)> {
        let mut mods = KeyModifiers::NONE;
        let mut kind: Option<GestureKind> = None;
        let mut warn = None;
        let mut refused = false;
        for part in s.split('+') {
            let p = part.trim().to_ascii_lowercase();
            match p.as_str() {
                "ctrl" | "control" => mods |= KeyModifiers::CONTROL,
                "alt" | "opt" | "option" => mods |= KeyModifiers::ALT,
                "shift" => mods |= KeyModifiers::SHIFT,
                "cmd" | "command" | "super" | "meta" | "win" => {
                    // Warned AND refused: `gesture_for` masks Super off, so a
                    // bound entry could never be looked up, yet it would make
                    // `has_mouse_bindings()` true and let `cmd+click` dodge
                    // the reserved bare-click check by being a different key.
                    refused = true;
                    warn = Some(format!(
                        "{s}: terminals do not report Cmd/Super for mouse events, so this \
                         binding can never fire - use ctrl or alt instead"
                    ));
                }
                // `mod` is Cmd for KEYS on macOS, but no terminal reports Cmd
                // for mouse, so it resolves to Ctrl on every platform here
                // rather than becoming an unfirable binding.
                "mod" => mods |= KeyModifiers::CONTROL,
                other => {
                    let k = match other {
                        "click" => GestureKind::Click,
                        "double_click" => GestureKind::DoubleClick,
                        // Refused with its own reason. A bare `None` would
                        // fall through to `Chord::parse` and report "not a
                        // key chord or mouse gesture", which reads like a
                        // typo rather than a deliberate refusal.
                        "triple_click" => {
                            return Some((
                                None,
                                Some(String::from(
                                    "triple_click: croft's click tracker counts single and \
                                     double only, so a triple binding would fire on the second \
                                     click — refused",
                                )),
                            ));
                        }
                        "middle_click" => GestureKind::MiddleClick,
                        "right_click" => GestureKind::RightClick,
                        "wheel_up" => GestureKind::WheelUp,
                        "wheel_down" => GestureKind::WheelDown,
                        // An unknown token after a Cmd refusal keeps the
                        // refusal's reason ONLY if a gesture token has
                        // already been seen — `"cmd+double_click+bogus"` is
                        // a mouse row and deserves the Cmd explanation.
                        //
                        // `"cmd+j"` must NOT: Cmd is a real modifier for
                        // KEYS and only meaningless for mouse, so the row
                        // has to fall through to `Chord::parse` and bind as
                        // a chord. Refusing it here silently unbinds every
                        // user Cmd chord and breaks the iTerm2/Ghostty
                        // forwarders that read them back.
                        _ => {
                            return if refused && kind.is_some() {
                                Some((None, warn))
                            } else {
                                None
                            };
                        }
                    };
                    if kind.replace(k).is_some() {
                        return None;
                    }
                }
            }
        }
        // Checked BEFORE `kind?`: `"cmd"` or `"cmd+bogus"` has no gesture
        // token, so returning early here would drop the Cmd-is-unreportable
        // reason and fall through to a generic "not a key chord or mouse
        // gesture" — losing exactly the explanation this path exists for.
        if refused {
            return Some((None, warn));
        }
        let kind = kind?;
        Some((Some(Gesture { kind, mods }), warn))
    }

    /// True when this gesture would shadow primary selection. Binding these
    /// is refused at load: rebinding a bare click or drag in the editor or
    /// terminal leaves no way to place the caret or select text.
    pub fn is_reserved_in(&self, ctx: MouseContext) -> bool {
        self.mods.is_empty()
            // Click places the caret; DoubleClick selects a word. The
            // justification for reserving these names BOTH halves, and
            // `select_word_at` has exactly two production call sites (the
            // editor and terminal Down(Left) arms), both below the matched
            // dispatch's early return -- so a bound bare double-click removes
            // word-selection outright, with no way to get it back.
            && matches!(self.kind, GestureKind::Click | GestureKind::DoubleClick)
            && matches!(ctx, MouseContext::Editor | MouseContext::Terminal)
    }
}

/// Where a mouse binding applies. Omitted means the editor, which is where
/// nearly every gesture is wanted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MouseContext {
    #[default]
    Editor,
    Terminal,
    FileTree,
    TabStrip,
}

impl MouseContext {
    pub(crate) fn parse(s: &str) -> Option<Self> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "editor" => Self::Editor,
            "terminal" => Self::Terminal,
            "file_tree" | "filetree" => Self::FileTree,
            "tab_strip" | "tabstrip" => Self::TabStrip,
            _ => return None,
        })
    }
}

/// One boolean atom in a keybinding's `when` expression.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WhenAtom {
    Editor,
    FileTree,
    Vim,
    VimNormal,
    VimInsert,
    VimVisual,
    VimVisualLine,
    VimVisualBlock,
    VimAnyVisual,
    VimOperatorPending,
    VimCommand,
    VimSearch,
}

impl WhenAtom {
    fn parse(name: &str) -> Option<Self> {
        Some(match name.to_ascii_lowercase().as_str() {
            "editor" => Self::Editor,
            "file_tree" => Self::FileTree,
            "vim" => Self::Vim,
            "vim_normal" => Self::VimNormal,
            "vim_insert" => Self::VimInsert,
            "vim_visual" => Self::VimVisual,
            "vim_visual_line" => Self::VimVisualLine,
            "vim_visual_block" => Self::VimVisualBlock,
            "vim_any_visual" => Self::VimAnyVisual,
            "vim_operator_pending" => Self::VimOperatorPending,
            "vim_command" => Self::VimCommand,
            "vim_search" => Self::VimSearch,
            _ => return None,
        })
    }

    fn is_vim(self) -> bool {
        !matches!(self, WhenAtom::Editor | WhenAtom::FileTree)
    }
}

/// A parsed keybinding `when` expression: atoms joined by `!`, `&&` and `||`,
/// with parentheses for grouping.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyWhen {
    Atom(WhenAtom),
    Not(Box<KeyWhen>),
    And(Box<KeyWhen>, Box<KeyWhen>),
    Or(Box<KeyWhen>, Box<KeyWhen>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WhenParseError {
    Empty,
    UnknownAtom(String),
    Syntax(String),
}

impl std::fmt::Display for WhenParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WhenParseError::Empty => write!(f, "empty expression"),
            WhenParseError::UnknownAtom(name) => write!(f, "unknown atom `{name}`"),
            WhenParseError::Syntax(msg) => write!(f, "{msg}"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum WhenToken {
    Atom(WhenAtom),
    Not,
    And,
    Or,
    LParen,
    RParen,
}

fn tokenize_when(input: &str) -> Result<Vec<WhenToken>, WhenParseError> {
    let chars: Vec<char> = input.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        match c {
            '!' => {
                tokens.push(WhenToken::Not);
                i += 1;
            }
            '(' => {
                tokens.push(WhenToken::LParen);
                i += 1;
            }
            ')' => {
                tokens.push(WhenToken::RParen);
                i += 1;
            }
            '&' if chars.get(i + 1) == Some(&'&') => {
                tokens.push(WhenToken::And);
                i += 2;
            }
            '|' if chars.get(i + 1) == Some(&'|') => {
                tokens.push(WhenToken::Or);
                i += 2;
            }
            _ if c.is_ascii_alphanumeric() || c == '_' => {
                let start = i;
                while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                    i += 1;
                }
                let name: String = chars[start..i].iter().collect();
                match WhenAtom::parse(&name) {
                    Some(atom) => tokens.push(WhenToken::Atom(atom)),
                    None => return Err(WhenParseError::UnknownAtom(name)),
                }
            }
            other => {
                return Err(WhenParseError::Syntax(format!(
                    "unexpected `{other}` in `when` expression"
                )));
            }
        }
    }
    if tokens.is_empty() {
        return Err(WhenParseError::Empty);
    }
    Ok(tokens)
}

struct WhenParser<'a> {
    tokens: &'a [WhenToken],
    pos: usize,
}

impl<'a> WhenParser<'a> {
    fn parse_or(&mut self) -> Result<KeyWhen, WhenParseError> {
        let mut left = self.parse_and()?;
        while matches!(self.tokens.get(self.pos), Some(WhenToken::Or)) {
            self.pos += 1;
            let right = self.parse_and()?;
            left = KeyWhen::Or(Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn parse_and(&mut self) -> Result<KeyWhen, WhenParseError> {
        let mut left = self.parse_unary()?;
        while matches!(self.tokens.get(self.pos), Some(WhenToken::And)) {
            self.pos += 1;
            let right = self.parse_unary()?;
            left = KeyWhen::And(Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<KeyWhen, WhenParseError> {
        if matches!(self.tokens.get(self.pos), Some(WhenToken::Not)) {
            self.pos += 1;
            let inner = self.parse_unary()?;
            return Ok(KeyWhen::Not(Box::new(inner)));
        }
        self.parse_primary()
    }

    fn parse_primary(&mut self) -> Result<KeyWhen, WhenParseError> {
        match self.tokens.get(self.pos) {
            Some(WhenToken::Atom(atom)) => {
                self.pos += 1;
                Ok(KeyWhen::Atom(*atom))
            }
            Some(WhenToken::LParen) => {
                self.pos += 1;
                let inner = self.parse_or()?;
                if !matches!(self.tokens.get(self.pos), Some(WhenToken::RParen)) {
                    return Err(WhenParseError::Syntax(String::from(
                        "missing `)` in `when` expression",
                    )));
                }
                self.pos += 1;
                Ok(inner)
            }
            Some(_) => Err(WhenParseError::Syntax(String::from(
                "expected a `when` atom",
            ))),
            None => Err(WhenParseError::Syntax(String::from(
                "unexpected end of `when` expression",
            ))),
        }
    }
}

impl KeyWhen {
    pub fn parse(input: &str) -> Result<Self, WhenParseError> {
        let tokens = tokenize_when(input)?;
        let mut parser = WhenParser {
            tokens: &tokens,
            pos: 0,
        };
        let expr = parser.parse_or()?;
        if parser.pos < tokens.len() {
            return Err(WhenParseError::Syntax(String::from(
                "unexpected trailing tokens in `when` expression",
            )));
        }
        Ok(expr)
    }

    /// True when the expression mentions any Vim mode/focus atom; such rules
    /// belong to the Vim remap layer rather than the plain chord table.
    pub fn has_vim_atom(&self) -> bool {
        match self {
            KeyWhen::Atom(atom) => atom.is_vim(),
            KeyWhen::Not(inner) => inner.has_vim_atom(),
            KeyWhen::And(a, b) | KeyWhen::Or(a, b) => a.has_vim_atom() || b.has_vim_atom(),
        }
    }

    /// `Some(ctx)` only for the single-atom legacy scopes (`editor` or
    /// `file_tree`), which keep using the fast scoped chord table.
    pub fn simple_focus(&self) -> Option<MouseContext> {
        match self {
            KeyWhen::Atom(WhenAtom::Editor) => Some(MouseContext::Editor),
            KeyWhen::Atom(WhenAtom::FileTree) => Some(MouseContext::FileTree),
            _ => None,
        }
    }

    pub fn eval(&self, ctx: &KeyContext) -> bool {
        match self {
            KeyWhen::Atom(atom) => match atom {
                WhenAtom::Editor => ctx.focus == Some(MouseContext::Editor),
                WhenAtom::FileTree => ctx.focus == Some(MouseContext::FileTree),
                WhenAtom::Vim => ctx.vim_active,
                WhenAtom::VimNormal => {
                    ctx.vim_active && ctx.vim_mode == crate::vim_remap::RemapMode::Normal
                }
                WhenAtom::VimInsert => {
                    ctx.vim_active && ctx.vim_mode == crate::vim_remap::RemapMode::Insert
                }
                WhenAtom::VimVisual => {
                    ctx.vim_active && ctx.vim_mode == crate::vim_remap::RemapMode::Visual
                }
                WhenAtom::VimVisualLine => {
                    ctx.vim_active && ctx.vim_mode == crate::vim_remap::RemapMode::VisualLine
                }
                WhenAtom::VimVisualBlock => {
                    ctx.vim_active && ctx.vim_mode == crate::vim_remap::RemapMode::VisualBlock
                }
                WhenAtom::VimAnyVisual => {
                    ctx.vim_active
                        && matches!(
                            ctx.vim_mode,
                            crate::vim_remap::RemapMode::Visual
                                | crate::vim_remap::RemapMode::VisualLine
                                | crate::vim_remap::RemapMode::VisualBlock
                        )
                }
                WhenAtom::VimOperatorPending => {
                    ctx.vim_active && ctx.vim_mode == crate::vim_remap::RemapMode::OperatorPending
                }
                WhenAtom::VimCommand => {
                    ctx.vim_active && ctx.vim_mode == crate::vim_remap::RemapMode::Command
                }
                WhenAtom::VimSearch => {
                    ctx.vim_active && ctx.vim_mode == crate::vim_remap::RemapMode::Search
                }
            },
            KeyWhen::Not(inner) => !inner.eval(ctx),
            KeyWhen::And(a, b) => a.eval(ctx) && b.eval(ctx),
            KeyWhen::Or(a, b) => a.eval(ctx) || b.eval(ctx),
        }
    }
}

/// Runtime state a `when` expression is evaluated against.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyContext {
    /// Focused pane, matching the existing scoped-key context.
    pub focus: Option<MouseContext>,
    /// Vim modal editing is on and the editor holds the keyboard.
    pub vim_active: bool,
    /// Current Vim remap bucket; meaningful only while `vim_active`.
    pub vim_mode: crate::vim_remap::RemapMode,
}

impl KeyContext {
    pub fn plain(focus: Option<MouseContext>) -> Self {
        Self {
            focus,
            vim_active: false,
            vim_mode: crate::vim_remap::RemapMode::Normal,
        }
    }

    /// The context used to statically expand a `when` expression across Vim
    /// remap buckets: the editor has focus and Vim is active in `mode`.
    pub fn for_vim_mode(mode: crate::vim_remap::RemapMode) -> Self {
        Self {
            focus: Some(MouseContext::Editor),
            vim_active: true,
            vim_mode: mode,
        }
    }
}

/// A compiled `keybindings.json` row targeting Vim key sequences, a command,
/// or both. Keys stay in their source spelling until [`Keymap::compile_vim_remap`]
/// resolves `<leader>` against the user's configured leader.
#[derive(Debug, Clone)]
pub struct VimBindingSpec {
    pub key: String,
    pub when: Option<KeyWhen>,
    pub recursive: bool,
    pub vim: Option<String>,
    pub after: Vec<String>,
    pub commands: Vec<Command>,
}

/// A single chord gated by a full boolean `when` expression.
#[derive(Debug, Clone)]
struct KeyWhenRule {
    chord: Chord,
    when: KeyWhen,
    command: Command,
}

/// One `{ "key": ..., "command": ... }` row as written on disk. `when` scopes
/// a mouse binding to a region, and a key chord to the focused pane (#1436)
/// or a Vim mode/context expression.
#[derive(Debug, Deserialize)]
struct Binding {
    key: String,
    #[serde(default)]
    command: Option<String>,
    #[serde(default)]
    when: Option<String>,
    #[serde(default)]
    vim: Option<String>,
    #[serde(default)]
    recursive: bool,
    #[serde(default)]
    args: Option<serde_json::Value>,
}

/// The resolved user keymap: a chord table into [`Command`], a separate
/// mouse-gesture table keyed by gesture AND context, plus the Vim-aware rules
/// that compile into the [`crate::vim_remap::VimRemapEngine`].
#[derive(Debug, Clone, Default)]
pub struct Keymap {
    bindings: HashMap<Chord, Command>,
    /// Chords with a simple `when`: they fire only while that pane has focus.
    scoped: HashMap<(Chord, MouseContext), Command>,
    /// Chords gated by a compound `when` expression (evaluated last match
    /// wins, in file order).
    when_rules: Vec<KeyWhenRule>,
    mouse: HashMap<(Gesture, MouseContext), Command>,
    /// Rows that belong to the Vim remap layer (mode mappings, leader
    /// sequences, `vim.remap`).
    vim_rules: Vec<VimBindingSpec>,
}

impl Keymap {
    /// Load and resolve `keybindings.json`, ignoring unparsable chords and
    /// unknown command ids (a typo skips that one line, never blocks startup).
    /// A missing file yields an empty keymap.
    /// [`load`](Self::load) without the reporting, for the one caller that
    /// needs the warnings itself: the reload path summarises them in the
    /// status line as well as the OUTPUT channel, and reporting here too
    /// would print each one twice.
    pub fn load_with_warnings(path: &Path) -> (Self, Vec<String>) {
        let Ok(json) = std::fs::read_to_string(path) else {
            return (Self::default(), Vec::new());
        };
        Self::resolve(&json)
    }

    /// Load and resolve `keybindings.json`, reporting every row that binds
    /// nothing to OUTPUT · Keybindings (a typo skips that one row, never
    /// blocks startup). A missing file yields an empty keymap.
    pub fn load(path: &Path) -> Self {
        let Ok(json) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        let (map, warnings) = Self::resolve(&json);
        // Reported where every other refusal is reported, so a keybinding that
        // silently did nothing is findable in the same place the user already
        // looks (#315). Only on the real load path: `from_json` is also the
        // test and reload entry point, and neither should write to a global.
        for warning in warnings {
            crate::output::push(
                "Keybindings",
                crate::output::OutputLevel::Warn,
                &format!("{}: {warning}", path.display()),
            );
        }
        map
    }

    /// The keymap alone, discarding what [`resolve`](Self::resolve) had to say
    /// about the file. Test-only: the real load path reports those warnings
    /// rather than dropping them.
    #[cfg(test)]
    pub fn from_json(json: &str) -> Self {
        let (map, _) = Self::resolve(json);
        map
    }

    /// [`from_json`](Self::from_json), also returning what it had to say about
    /// the file. Split so the reporting can be tested without reading a global
    /// output buffer, and so the loaders stay one-liners.
    ///
    /// A row that does not do what it says must say so (#315). The ways a row
    /// can fail to bind, all of them once silent: the file does not parse at
    /// all, the command id is not one croft has, the key spelling is neither
    /// chord nor gesture, the gesture is reserved in that context, or an
    /// earlier row already bound it. That last one keeps VS Code's semantics -
    /// a later row deliberately overrides an earlier one - so it reports the
    /// override rather than refusing it, on the mouse surface as well as the
    /// key one.
    pub(crate) fn resolve(json: &str) -> (Self, Vec<String>) {
        let mut warnings = Vec::new();
        // A malformed file is the worst of the silent cases and the likeliest:
        // this is hand-edited JSON with no schema. It is read as JSONC, as VS
        // Code reads it, so comments and trailing commas are fine (#1191);
        // anything else costs the user EVERY binding, so it is reported
        // rather than swallowed - an empty file legitimately means no
        // bindings, but a broken one means bindings the user wrote that
        // vanished, and the two must not look alike.
        let rows: Vec<Binding> = match serde_json::from_str(&crate::jsonc::strip_jsonc(json)) {
            Ok(rows) => rows,
            Err(e) => {
                warnings.push(format!(
                    "the file does not parse ({e}); NO keybindings were loaded from it"
                ));
                Vec::new()
            }
        };
        let mut bindings: HashMap<Chord, Command> = HashMap::new();
        let mut mouse: HashMap<(Gesture, MouseContext), Command> = HashMap::new();
        // What each binding was last claimed by, so an override can name the
        // row that lost as well as the one that won (#315). Kept per surface:
        // a chord and a gesture cannot collide with each other.
        let mut key_sources: HashMap<(Chord, Option<MouseContext>), String> = HashMap::new();
        let mut scoped: HashMap<(Chord, MouseContext), Command> = HashMap::new();
        let mut mouse_sources: HashMap<(Gesture, MouseContext), String> = HashMap::new();
        let mut when_rules: Vec<KeyWhenRule> = Vec::new();
        let mut when_sources: HashMap<(Chord, String), String> = HashMap::new();
        let mut vim_rules: Vec<VimBindingSpec> = Vec::new();
        for row in rows {
            let is_vim_remap = row.command.as_deref() == Some("vim.remap");
            let single_command = match row.command.as_deref() {
                None | Some("vim.remap") => None,
                Some(id) => match Command::from_id(id) {
                    Some(cmd) => Some(cmd),
                    None => {
                        warnings.push(format!("{}: unknown command id \"{}\"", row.key, id));
                        continue;
                    }
                },
            };
            let cmd_text = row.command.clone().unwrap_or_default();
            // A gesture spelling wins over a chord spelling: `Gesture::parse`
            // only accepts the seven gesture names, so nothing a chord could
            // legitimately spell is captured here.
            if let Some((gesture, warn)) = Gesture::parse(&row.key) {
                if let Some(w) = warn {
                    warnings.push(w);
                }
                let Some(gesture) = gesture else {
                    continue;
                };
                let Some(cmd) = single_command else {
                    warnings.push(format!(
                        "{}: mouse gesture requires a \"command\" target; the row was skipped",
                        row.key
                    ));
                    continue;
                };
                let ctx = match row.when.as_deref() {
                    None => MouseContext::default(),
                    Some(w) => match MouseContext::parse(w) {
                        Some(c) => c,
                        None => {
                            warnings.push(format!("{}: unknown \"when\" context \"{w}\"", row.key));
                            continue;
                        }
                    },
                };
                if gesture.is_reserved_in(ctx) {
                    warnings.push(format!(
                        // Name the gesture that was actually refused and the
                        // one thing it does: saying "click ... caret or select
                        // text" for a refused double-click is the same
                        // prose-wider-than-predicate slip that let bare
                        // double-click through in the first place.
                        "{}: a bare {} is reserved in the {} - rebinding it would leave no \
                         way to {}",
                        row.key,
                        match gesture.kind {
                            GestureKind::DoubleClick => "double-click",
                            _ => "click",
                        },
                        match ctx {
                            MouseContext::Terminal => "terminal",
                            _ => "editor",
                        },
                        match gesture.kind {
                            GestureKind::DoubleClick => "select a word",
                            _ => "place the caret",
                        }
                    ));
                    continue;
                }
                // Same convention as the key path: the later row wins, and the
                // discarded one is named rather than vanishing.
                if let Some(previous) = mouse_sources.insert((gesture, ctx), cmd_text.clone()) {
                    warnings.push(format!(
                        "`{}` is bound more than once; the later row (`{}`) wins and the earlier one (`{}`) was discarded",
                        row.key, cmd_text, previous
                    ));
                }
                mouse.insert((gesture, ctx), cmd);
                continue;
            }
            let when_expr = match row.when.as_deref() {
                None => None,
                Some(w) => match KeyWhen::parse(w) {
                    Ok(expr) => Some(expr),
                    Err(WhenParseError::UnknownAtom(name))
                        if name.eq_ignore_ascii_case("terminal")
                            || name.eq_ignore_ascii_case("tab_strip") =>
                    {
                        warnings.push(format!(
                            "{}: \"when\": \"{w}\" never applies to a key chord (only \"editor\" and \"file_tree\" do); the row binding \"{}\" was skipped",
                            row.key, cmd_text
                        ));
                        continue;
                    }
                    Err(WhenParseError::UnknownAtom(name)) => {
                        warnings.push(format!("{}: unknown \"when\" context \"{name}\"", row.key));
                        continue;
                    }
                    Err(e) => {
                        warnings.push(format!(
                            "{}: invalid \"when\" expression \"{w}\": {e}",
                            row.key
                        ));
                        continue;
                    }
                },
            };
            let has_vim_target = row.vim.is_some() || is_vim_remap;
            let has_vim_when = when_expr.as_ref().is_some_and(KeyWhen::has_vim_atom);
            if has_vim_target || has_vim_when {
                if has_vim_target {
                    let (vim, after, commands) = if is_vim_remap {
                        let Some(args) = row.args.as_ref().and_then(|a| a.as_object()) else {
                            warnings.push(format!(
                                "{}: vim.remap needs an \"args\" object with \"after\" keys or \"commands\"; the row was skipped",
                                row.key
                            ));
                            continue;
                        };
                        match parse_vim_remap_args(args) {
                            Ok((after, commands)) => (None, after, commands),
                            Err(e) => {
                                warnings.push(format!("{}: {e}; the row was skipped", row.key));
                                continue;
                            }
                        }
                    } else {
                        let mut commands = Vec::new();
                        if let Some(cmd) = single_command {
                            commands.push(cmd);
                        }
                        (row.vim.clone(), Vec::new(), commands)
                    };
                    vim_rules.push(VimBindingSpec {
                        key: row.key,
                        when: when_expr,
                        recursive: row.recursive,
                        vim,
                        after,
                        commands,
                    });
                    continue;
                }
                let Some(cmd) = single_command else {
                    warnings.push(format!(
                        "{}: a Vim `when` row needs \"vim\" or \"command\" target; the row was skipped",
                        row.key
                    ));
                    continue;
                };
                let expr = when_expr.expect("has_vim_when implies Some");
                let matches_vim = crate::vim_remap::RemapMode::ALL
                    .iter()
                    .any(|&mode| expr.eval(&KeyContext::for_vim_mode(mode)));
                let matches_non_vim = [
                    KeyContext::plain(Some(MouseContext::Editor)),
                    KeyContext::plain(Some(MouseContext::FileTree)),
                    KeyContext::plain(None),
                ]
                .iter()
                .any(|ctx| expr.eval(ctx));
                if matches_non_vim {
                    if let Some(chord) = Chord::parse(&row.key) {
                        when_rules.push(KeyWhenRule {
                            chord,
                            when: expr.clone(),
                            command: cmd,
                        });
                    } else if !matches_vim {
                        warnings.push(format!(
                            "{}: not a key chord or mouse gesture; the row binding \"{}\" was skipped",
                            row.key, cmd_text
                        ));
                        continue;
                    }
                }
                if matches_vim || !matches_non_vim {
                    vim_rules.push(VimBindingSpec {
                        key: row.key,
                        when: Some(expr),
                        recursive: row.recursive,
                        vim: None,
                        after: Vec::new(),
                        commands: vec![cmd],
                    });
                }
                continue;
            }
            let Some(cmd) = single_command else {
                warnings.push(format!(
                    "{}: missing \"command\" or \"vim\" target; the row was skipped",
                    row.key
                ));
                continue;
            };
            match Chord::parse(&row.key) {
                Some(chord) => {
                    match when_expr {
                        None => {
                            if let Some(previous) =
                                key_sources.insert((chord, None), cmd_text.clone())
                            {
                                warnings.push(format!(
                                    "`{}` is bound more than once; the later row (`{}`) wins and the earlier one (`{}`) was discarded",
                                    row.key, cmd_text, previous
                                ));
                            }
                            bindings.insert(chord, cmd);
                        }
                        // A simple focused-pane scope keeps the fast table (#1436);
                        // compound expressions are evaluated against the live
                        // `KeyContext` in `command_for_context`.
                        Some(expr) => {
                            if let Some(ctx) = expr.simple_focus() {
                                if let Some(previous) =
                                    key_sources.insert((chord, Some(ctx)), cmd_text.clone())
                                {
                                    warnings.push(format!(
                                        "`{}` is bound more than once; the later row (`{}`) wins and the earlier one (`{}`) was discarded",
                                        row.key, cmd_text, previous
                                    ));
                                }
                                scoped.insert((chord, ctx), cmd);
                            } else {
                                let raw_when = row.when.clone().unwrap_or_default();
                                if let Some(previous) =
                                    when_sources.insert((chord, raw_when), cmd_text.clone())
                                {
                                    warnings.push(format!(
                                        "`{}` is bound more than once for the same `when`; the later row (`{}`) wins and the earlier one (`{}`) was discarded",
                                        row.key, cmd_text, previous
                                    ));
                                }
                                when_rules.push(KeyWhenRule {
                                    chord,
                                    when: expr,
                                    command: cmd,
                                });
                            }
                        }
                    }
                }
                None => warnings.push(format!(
                    "{}: not a key chord or mouse gesture; the row binding \"{}\" was skipped",
                    row.key, cmd_text
                )),
            }
        }
        (
            Self {
                bindings,
                scoped,
                when_rules,
                mouse,
                vim_rules,
            },
            warnings,
        )
    }

    /// The command a mouse gesture is bound to in `ctx`, if any.
    pub fn command_for_mouse(&self, gesture: Gesture, ctx: MouseContext) -> Option<Command> {
        self.mouse.get(&(gesture, ctx)).copied()
    }

    /// True when no mouse gesture is bound, so `handle_mouse` can skip the
    /// lookup entirely on the common path.
    pub fn has_mouse_bindings(&self) -> bool {
        !self.mouse.is_empty()
    }

    /// Whether this single click is the FIRST HALF of a bound double-click in
    /// `ctx` — i.e. the user bound `ctrl+double_click` but not `ctrl+click`.
    ///
    /// Such a click matches nothing by construction, so it used to fall
    /// straight through to the built-in that owns the same modifier: the first
    /// half of every `ctrl+double_click` in the editor fired go-to-definition,
    /// and the binding was unusable for the one gesture it was written for.
    /// The dispatch consults this to swallow the prefix click instead.
    ///
    /// Deliberately narrow. It answers only for a `Click` whose double IS
    /// bound, so an ordinary Ctrl+click with no double bound anywhere still
    /// reaches the built-in exactly as before.
    pub fn is_double_click_prefix(&self, gesture: Gesture, ctx: MouseContext) -> bool {
        if !matches!(gesture.kind, GestureKind::Click) {
            return false;
        }
        let double = Gesture {
            kind: GestureKind::DoubleClick,
            mods: gesture.mods,
        };
        // A click with its OWN binding is not the first half of anything:
        // it has a command, and swallowing it would eat that command. The
        // sole caller cannot reach this case, but the doc above promises it
        // to every future one.
        self.mouse.contains_key(&(double, ctx)) && !self.mouse.contains_key(&(gesture, ctx))
    }

    /// No KEY chords bound. Mouse gestures are asked about separately via
    /// [`Self::has_mouse_bindings`], because the key path's caller uses this
    /// to skip its lookup and must not be affected by mouse rows.
    pub fn is_empty(&self) -> bool {
        self.bindings.is_empty() && self.scoped.is_empty() && self.when_rules.is_empty()
    }

    /// Every bound chord, for the terminal-setup pass that installs forwarders.
    pub fn chords(&self) -> Vec<Chord> {
        let mut chords: Vec<Chord> = self.bindings.keys().copied().collect();
        for (chord, _) in self.scoped.keys() {
            if !chords.contains(chord) {
                chords.push(*chord);
            }
        }
        for rule in &self.when_rules {
            if !chords.contains(&rule.chord) {
                chords.push(rule.chord);
            }
        }
        chords
    }

    /// The command a live key event is bound to by an unscoped row, if any.
    /// Bare keys and modifier-less letters are never matched here (see the
    /// module note): the caller only asks for chords that carry a modifier or
    /// are function keys.
    pub fn command_for(&self, key: KeyEvent) -> Option<Command> {
        self.bindings.get(&Chord::from_event(key)).copied()
    }

    /// The command a live key event is bound to while `ctx` has focus: a row
    /// scoped to `ctx` first, then an unscoped one (#1436). A row scoped to
    /// another pane never answers here.
    pub fn command_in(&self, key: KeyEvent, ctx: MouseContext) -> Option<Command> {
        let chord = Chord::from_event(key);
        self.scoped
            .get(&(chord, ctx))
            .or_else(|| self.bindings.get(&chord))
            .copied()
    }

    /// The command a live key event is bound to in the full focus + Vim
    /// context. Compound `when` rules are checked in reverse file order (the
    /// later row wins), then the simple focused-pane table, then unscoped
    /// bindings.
    pub fn command_for_context(&self, key: KeyEvent, ctx: &KeyContext) -> Option<Command> {
        let chord = Chord::from_event(key);
        if let Some(rule) = self
            .when_rules
            .iter()
            .rev()
            .find(|rule| rule.chord == chord && rule.when.eval(ctx))
        {
            return Some(rule.command);
        }
        match ctx.focus {
            Some(focus) => self.command_in(key, focus),
            None => self.command_for(key),
        }
    }

    /// Whether any compound-`when` key rules exist (test/inspection helper).
    #[cfg(test)]
    pub fn has_when_rules(&self) -> bool {
        !self.when_rules.is_empty()
    }

    /// Compile `config.json`'s `vim.*_mode_key_bindings*` and the Vim-aware
    /// `keybindings.json` rows into one [`crate::vim_remap::VimRemapEngine`].
    /// Config mappings are inserted first so `keybindings.json` overrides a
    /// same-mode, same-sequence mapping.
    pub fn compile_vim_remap(
        &self,
        leader: &str,
        vim: &crate::prefs::VimPrefs,
    ) -> (crate::vim_remap::VimRemapEngine, Vec<String>) {
        use crate::prefs::VimModeKeyBinding;
        use crate::vim_remap::{
            RemapMode, RemapStep, VimRemapEngine, parse_binding_sequence, parse_vim_keys,
        };
        let mut engine = VimRemapEngine::new();
        let mut warnings = Vec::new();
        let visual = [
            RemapMode::Visual,
            RemapMode::VisualLine,
            RemapMode::VisualBlock,
        ];
        let groups: [(&str, &[RemapMode], bool, &[VimModeKeyBinding]); 8] = [
            (
                "normal_mode_key_bindings",
                &[RemapMode::Normal],
                true,
                &vim.normal_mode_key_bindings,
            ),
            (
                "normal_mode_key_bindings_non_recursive",
                &[RemapMode::Normal],
                false,
                &vim.normal_mode_key_bindings_non_recursive,
            ),
            (
                "insert_mode_key_bindings",
                &[RemapMode::Insert],
                true,
                &vim.insert_mode_key_bindings,
            ),
            (
                "insert_mode_key_bindings_non_recursive",
                &[RemapMode::Insert],
                false,
                &vim.insert_mode_key_bindings_non_recursive,
            ),
            (
                "visual_mode_key_bindings",
                &visual,
                true,
                &vim.visual_mode_key_bindings,
            ),
            (
                "visual_mode_key_bindings_non_recursive",
                &visual,
                false,
                &vim.visual_mode_key_bindings_non_recursive,
            ),
            (
                "operator_pending_mode_key_bindings",
                &[RemapMode::OperatorPending],
                true,
                &vim.operator_pending_mode_key_bindings,
            ),
            (
                "operator_pending_mode_key_bindings_non_recursive",
                &[RemapMode::OperatorPending],
                false,
                &vim.operator_pending_mode_key_bindings_non_recursive,
            ),
        ];
        for (section, modes, recursive, list) in groups {
            for (idx, row) in list.iter().enumerate() {
                let label = format!("vim.{section}[{idx}]");
                if row.before.is_empty() {
                    warnings.push(format!("{label}: empty \"before\"; the row was skipped"));
                    continue;
                }
                let keys = match parse_key_items(&row.before, leader) {
                    Ok(keys) if !keys.is_empty() => keys,
                    Ok(_) => {
                        warnings.push(format!(
                            "{label}: \"before\" parsed to no keys; the row was skipped"
                        ));
                        continue;
                    }
                    Err(e) => {
                        warnings.push(format!("{label}: {e}; the row was skipped"));
                        continue;
                    }
                };
                let after = match parse_key_items(&row.after, leader) {
                    Ok(keys) => keys,
                    Err(e) => {
                        warnings.push(format!("{label}: {e}; the row was skipped"));
                        continue;
                    }
                };
                let mut steps = Vec::new();
                if !after.is_empty() {
                    steps.push(RemapStep::VimKeys {
                        keys: after,
                        recursive,
                    });
                }
                for id in &row.commands {
                    match Command::from_id(id) {
                        Some(cmd) => steps.push(RemapStep::Command(cmd)),
                        None => warnings
                            .push(format!("{label}: unknown command id \"{id}\" was ignored")),
                    }
                }
                if steps.is_empty() {
                    warnings.push(format!(
                        "{label}: neither \"after\" keys nor known \"commands\"; the row was skipped"
                    ));
                    continue;
                }
                let target = target_from_steps(steps);
                for &mode in modes {
                    engine.insert(mode, &keys, target.clone());
                }
            }
        }
        for spec in &self.vim_rules {
            let keys = match parse_binding_sequence(&spec.key, leader) {
                Ok(keys) => keys,
                Err(e) => {
                    warnings.push(format!("{}: {e}; the row was skipped", spec.key));
                    continue;
                }
            };
            let mut steps = Vec::new();
            if let Some(raw) = spec.vim.as_deref() {
                match parse_vim_keys(raw, leader) {
                    Ok(keys) if !keys.is_empty() => steps.push(RemapStep::VimKeys {
                        keys,
                        recursive: spec.recursive,
                    }),
                    Ok(_) => {
                        warnings.push(format!(
                            "{}: empty \"vim\" target; the row was skipped",
                            spec.key
                        ));
                        continue;
                    }
                    Err(e) => {
                        warnings.push(format!("{}: {e}; the row was skipped", spec.key));
                        continue;
                    }
                }
            }
            if !spec.after.is_empty() {
                match parse_key_items(&spec.after, leader) {
                    Ok(keys) if !keys.is_empty() => steps.push(RemapStep::VimKeys {
                        keys,
                        recursive: spec.recursive,
                    }),
                    Ok(_) => {}
                    Err(e) => {
                        warnings.push(format!("{}: {e}; the row was skipped", spec.key));
                        continue;
                    }
                }
            }
            for &cmd in &spec.commands {
                steps.push(RemapStep::Command(cmd));
            }
            if steps.is_empty() {
                warnings.push(format!(
                    "{}: empty Vim remap target; the row was skipped",
                    spec.key
                ));
                continue;
            }
            let target = target_from_steps(steps);
            let mut matched_any = false;
            for mode in RemapMode::ALL {
                let matches = match &spec.when {
                    None => true,
                    Some(when) => when.eval(&KeyContext::for_vim_mode(mode)),
                };
                if matches {
                    matched_any = true;
                    engine.insert(mode, &keys, target.clone());
                }
            }
            if !matched_any {
                warnings.push(format!(
                    "{}: \"when\" never matches a Vim mode; the row was skipped",
                    spec.key
                ));
            }
        }
        (engine, warnings)
    }

    /// Whether a user binding gives `cmd`'s built-in chord to another
    /// command (#1482): that chord no longer reaches `cmd`, so its hint
    /// must not be shown next to it.
    pub fn shadows_builtin(&self, cmd: Command) -> bool {
        if self.bindings.is_empty() {
            return false;
        }
        hint_chord(cmd.keybinding_hint())
            .and_then(|chord| self.bindings.get(&chord))
            .is_some_and(|bound| *bound != cmd)
    }

    /// The user's chord for `cmd`, when `keybindings.json` binds one (#612).
    /// Several chords can name one command; the lowest-sorting spelling is
    /// returned so the display does not flicker between them.
    /// A chord scoped to one pane (#1436) is shown only when no unscoped
    /// chord names the command.
    pub fn chord_for(&self, cmd: Command) -> Option<String> {
        let unscoped = self
            .bindings
            .iter()
            .filter(|(_, c)| **c == cmd)
            .map(|(chord, _)| chord.to_config_string())
            .min();
        unscoped.or_else(|| {
            self.scoped
                .iter()
                .filter(|(_, c)| **c == cmd)
                .map(|((chord, _), _)| chord.to_config_string())
                .min()
        })
    }
}

fn target_from_steps(mut steps: Vec<crate::vim_remap::RemapStep>) -> crate::vim_remap::RemapTarget {
    use crate::vim_remap::{RemapStep, RemapTarget};
    if steps.len() == 1 {
        match steps.pop().expect("one step") {
            RemapStep::Command(cmd) => RemapTarget::Command(cmd),
            RemapStep::VimKeys { keys, recursive } => RemapTarget::VimKeys { keys, recursive },
        }
    } else {
        RemapTarget::Mixed { steps }
    }
}

/// Parse `vim.remap`'s `args` object: `after` key-notation entries and/or
/// `commands` (strings or `{ "command": "..." }` objects).
fn parse_vim_remap_args(
    args: &serde_json::Map<String, serde_json::Value>,
) -> Result<(Vec<String>, Vec<Command>), String> {
    let mut after = Vec::new();
    if let Some(value) = args.get("after") {
        let Some(items) = value.as_array() else {
            return Err(String::from(
                "\"args.after\" must be an array of key notation strings",
            ));
        };
        for item in items {
            let key = item
                .as_str()
                .or_else(|| item.get("key").and_then(|v| v.as_str()));
            let Some(key) = key else {
                return Err(String::from(
                    "\"args.after\" entries must be key notation strings",
                ));
            };
            after.push(key.to_string());
        }
    }
    let mut commands = Vec::new();
    if let Some(value) = args.get("commands") {
        let Some(items) = value.as_array() else {
            return Err(String::from("\"args.commands\" must be an array"));
        };
        for item in items {
            let id = item
                .as_str()
                .or_else(|| item.get("command").and_then(|v| v.as_str()));
            let Some(id) = id else {
                return Err(String::from(
                    "\"args.commands\" entries must be command id strings",
                ));
            };
            let Some(cmd) = Command::from_id(id) else {
                return Err(format!("unknown command id \"{id}\""));
            };
            commands.push(cmd);
        }
    }
    if after.is_empty() && commands.is_empty() {
        return Err(String::from(
            "\"args\" has neither \"after\" keys nor \"commands\"",
        ));
    }
    Ok((after, commands))
}

/// Parse an array of key-notation entries (`["<leader>", "w"]`,
/// `["<C-d>", "zz"]`, `["ctrl+d"]`) into one key stream. Each entry uses Vim
/// notation, except that a classic chord spelling (`ctrl+d`, `shift+left`)
/// is also accepted as one key.
fn parse_key_items(items: &[String], leader: &str) -> Result<Vec<KeyEvent>, String> {
    let mut out = Vec::new();
    for item in items {
        let trimmed = item.trim();
        let looks_like_chord = !trimmed.is_empty()
            && trimmed.chars().count() > 1
            && trimmed.contains('+')
            && !trimmed.contains('<');
        if looks_like_chord && let Some(chord) = Chord::parse(trimmed) {
            out.push(chord.to_key_event());
            continue;
        }
        let keys = crate::vim_remap::parse_vim_keys(item, leader)?;
        out.extend(keys);
    }
    Ok(out)
}

/// `keybindings.json` with `command` bound to `chord` (#612): the command's
/// earlier one-line key entries removed and the new entry added last, where
/// it wins over any other command's use of the same chord. Edited line by
/// line so the user's comments and layout survive; `src` of `None` (no file
/// yet) starts a fresh one. Falls back to a structured rewrite when the line
/// edit would not parse. None when `src` itself does not parse: a rewrite
/// from nothing would replace every binding the user wrote with this one.
pub fn rebind_text(src: Option<&str>, command: &str, chord: &str) -> Option<String> {
    let entry = format!("{{\"key\": \"{chord}\", \"command\": \"{command}\"}}");
    let Some(src) = src.filter(|s| !s.trim().is_empty()) else {
        return Some(format!("[\n  {entry}\n]\n"));
    };
    let quoted = format!("\"{command}\"");
    let names_command = |line: &str| {
        let t = line.trim();
        t.starts_with('{')
            && (t.ends_with('}') || t.ends_with("},"))
            && t.contains("\"command\"")
            && t.contains(&quoted)
            && !t.contains("\"gesture\"")
    };
    let kept: Vec<&str> = src.lines().filter(|l| !names_command(l)).collect();
    let mut text = kept.join("\n");
    let parsed_ok = |t: &str| {
        serde_json::from_str::<serde_json::Value>(&crate::jsonc::strip_jsonc(t))
            .is_ok_and(|v| v.is_array())
    };
    if let Some(close) = text.rfind(']') {
        // What precedes the new entry decides the comma: an element needs
        // one, an opening bracket or a trailing comma does not.
        let before = crate::jsonc::strip_jsonc(&text[..close]);
        let needs_comma = before.trim_end().ends_with('}');
        let insert = format!("{}  {entry}\n", if needs_comma { ",\n" } else { "\n" });
        let head = text[..close].trim_end().to_string();
        text = format!("{head}{insert}{}", &text[close..]);
        if !text.ends_with('\n') {
            text.push('\n');
        }
        if parsed_ok(&text) {
            return Some(text);
        }
    }
    // Structured fallback: comments are lost, the bindings are not.
    let mut rows: Vec<serde_json::Value> =
        serde_json::from_str(&crate::jsonc::strip_jsonc(src)).ok()?;
    rows.retain(|r| r.get("command").and_then(|c| c.as_str()) != Some(command));
    rows.push(serde_json::json!({ "key": chord, "command": command }));
    Some(serde_json::to_string_pretty(&rows).ok()? + "\n")
}

pub fn keybindings_path() -> PathBuf {
    crate::profiles::file("keybindings.json")
}

/// The starter file written on first "Open Keyboard Shortcuts (JSON)" so the
/// user lands on a working example rather than a blank buffer. Uses `mod` so the
/// same file behaves the same on macOS and Linux.
pub const TEMPLATE: &str = r#"// croft keyboard shortcuts. Rebind any palette command by its id.
// "mod" is Cmd on macOS, Ctrl on Linux. Modifiers: ctrl, alt/opt, shift, cmd/super, mod.
// Run "Preferences: Open Settings" to see command ids, or the command palette.
//
// In iTerm2, reserved Cmd chords must be forwarded first: run `croft setup-iterm2`.
// Ctrl / Alt / function-key bindings always reach croft.
[
  { "key": "mod+,", "command": "open_settings" }
]
"#;

#[cfg(test)]
mod tests {
    use super::*;

    /// keybindings.json the way VS Code users write it (#1191): a block
    /// comment and trailing commas.
    const JSONC_BINDINGS: &str = "/* mine */\n[\n  { \"key\": \"ctrl+alt+q\", \"command\": \"quick_open\" },\n  { \"key\": \"f7\", \"command\": \"toggle_word_wrap\", /* wrap */ },\n]\n";

    fn ev(code: KeyCode, mods: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, mods)
    }

    fn chord_event(spec: &str) -> KeyEvent {
        let c = Chord::parse(spec).unwrap();
        KeyEvent::new(c.code, c.mods)
    }

    /// #612, #863: chords parse modifiers, named/function/literal-plus keys,
    /// platform `mod` (matching `mod_key_name`), fold uppercase events to
    /// Shift, reject junk tokens, and round-trip through `to_config_string`.
    #[test]
    fn chord_parsing_normalization_and_round_trip() {
        let mod_expected = if cfg!(target_os = "macos") {
            KeyModifiers::SUPER
        } else {
            KeyModifiers::CONTROL
        };
        let cases = [
            (
                "modifier stack",
                "ctrl+shift+p",
                ev(
                    KeyCode::Char('p'),
                    KeyModifiers::CONTROL | KeyModifiers::SHIFT,
                ),
            ),
            (
                "uppercase event folds to shift",
                "cmd+shift+p",
                ev(KeyCode::Char('P'), KeyModifiers::SUPER),
            ),
            (
                "function key",
                "f2",
                ev(KeyCode::F(2), KeyModifiers::empty()),
            ),
            (
                "named key",
                "cmd+enter",
                ev(KeyCode::Enter, KeyModifiers::SUPER),
            ),
            (
                "literal plus key",
                "ctrl++",
                ev(KeyCode::Char('+'), KeyModifiers::CONTROL),
            ),
            (
                "portable mod",
                "mod+s",
                ev(KeyCode::Char('s'), mod_expected),
            ),
        ];
        for (label, spec, event) in cases {
            assert_eq!(
                Chord::parse(spec),
                Some(Chord::from_event(event)),
                "{label}: {spec}"
            );
        }
        assert_eq!(
            Chord::parse(&format!("{}+s", mod_key_name())),
            Chord::parse("mod+s"),
            "mod_key_name must parse back to the same chord as `mod`"
        );
        for junk in ["ctrl+notakey", ""] {
            assert_eq!(Chord::parse(junk), None, "invalid chord: {junk:?}");
        }
        for spec in ["ctrl+alt+j", "cmd+shift+p", "f6", "alt+space", "ctrl+/"] {
            let chord = Chord::parse(spec).unwrap();
            assert_eq!(
                Chord::parse(&chord.to_config_string()),
                Some(chord),
                "round-trip: {spec}"
            );
        }
    }

    /// Generated iTerm2 forwarders match the hand-written `iterm2.rs` constants
    /// byte-for-byte and skip chords that need no forwarding or cannot encode.
    #[test]
    fn iterm2_forwarder_encodes_cmd_chords_and_skips_others() {
        let encoded = [
            (
                "cmd+f",
                "0x66-0x100000-0x3",
                Some("0x1b 0x5b 0x31 0x30 0x32 0x3b 0x39 0x75"),
            ),
            (
                "cmd+shift+p",
                "0x50-0x120000-0x23",
                Some("0x1b 0x5b 0x38 0x30 0x3b 0x31 0x30 0x75"),
            ),
            (
                "cmd+.",
                "0x2e-0x100000-0x2f",
                Some("0x1b 0x5b 0x34 0x36 0x3b 0x39 0x75"),
            ),
            (
                "cmd+shift+z",
                "0x5a-0x120000-0x6",
                Some("0x1b 0x5b 0x39 0x30 0x3b 0x31 0x30 0x75"),
            ),
            ("cmd+0", "0x30-0x100000-0x1d", None),
        ];
        for (spec, want_key, want_hex) in encoded {
            let (k, h) = Chord::parse(spec)
                .unwrap()
                .iterm2_forwarder()
                .unwrap_or_else(|| panic!("{spec} should encode"));
            assert_eq!(k, want_key, "{spec} key");
            if let Some(hex) = want_hex {
                assert_eq!(h, hex, "{spec} hex");
            }
        }
        for skipped in ["ctrl+alt+g", "f2", "cmd+shift+/", "cmd+enter"] {
            assert_eq!(
                Chord::parse(skipped).unwrap().iterm2_forwarder(),
                None,
                "{skipped} should not forward"
            );
        }
    }

    /// #1482: built-in hints parse into platform chords, leader/view hints
    /// yield `None`, and `display_chord` renders palette shortcut spelling.
    #[test]
    fn hint_chord_builtin_lookup_and_display_chord() {
        let m = if cfg!(target_os = "macos") {
            "cmd"
        } else {
            "ctrl"
        };
        let a = if cfg!(target_os = "macos") {
            "opt"
        } else {
            "alt"
        };
        let alt_display = if cfg!(target_os = "macos") {
            "Opt"
        } else {
            "Alt"
        };

        assert_eq!(hint_chord("Cmd+/"), Chord::parse(&format!("{m}+/")));
        assert_eq!(hint_chord("Alt+\u{2191}"), Chord::parse("alt+up"));
        assert_eq!(
            hint_chord("Cmd+Opt+Shift+U"),
            Chord::parse(&format!("{m}+{a}+shift+u"))
        );
        assert_eq!(hint_chord("F12"), Chord::parse("f12"));
        for none_hint in ["Cmd+K A", "R in diff", ""] {
            assert_eq!(hint_chord(none_hint), None, "hint: {none_hint:?}");
        }

        let slash = Chord::parse(&format!("{m}+/")).unwrap();
        assert_eq!(builtin_commands_on(slash), vec![Command::ToggleLineComment]);
        assert!(builtin_commands_on(Chord::parse("ctrl+alt+j").unwrap()).is_empty());

        for (config, expected) in [
            ("ctrl+alt+j", format!("Ctrl+{alt_display}+J")),
            ("cmd+shift+p", String::from("Cmd+Shift+P")),
            ("ctrl++", String::from("Ctrl++")),
            ("f8", String::from("F8")),
            ("alt+up", format!("{alt_display}+\u{2191}")),
        ] {
            assert_eq!(display_chord(config), expected, "display: {config}");
        }
    }

    /// #259: mouse gestures parse modifiers (`mod` always resolves to Ctrl),
    /// reject non-gestures, and refuse `triple_click` / `cmd+click` with reasons.
    #[test]
    fn gesture_parsing_modifiers_and_refusals() {
        let valid = [
            ("ctrl+click", GestureKind::Click, KeyModifiers::CONTROL),
            ("middle_click", GestureKind::MiddleClick, KeyModifiers::NONE),
            (
                "alt+shift+wheel_up",
                GestureKind::WheelUp,
                KeyModifiers::ALT | KeyModifiers::SHIFT,
            ),
            ("mod+click", GestureKind::Click, KeyModifiers::CONTROL),
        ];
        for (spec, kind, mods) in valid {
            let (g, warn) = Gesture::parse(spec).unwrap_or_else(|| panic!("{spec} should parse"));
            let g = g.unwrap_or_else(|| panic!("{spec} should bind"));
            assert_eq!(g, Gesture { kind, mods }, "{spec}");
            assert!(warn.is_none(), "{spec}: unexpected warning {warn:?}");
        }

        for non_gesture in ["ctrl+f", "click+wheel_up"] {
            assert!(
                Gesture::parse(non_gesture).is_none(),
                "{non_gesture} is not a valid gesture"
            );
        }

        for (spec, expected_reason) in [
            ("triple_click", "second click"),
            ("cmd+click", "can never fire"),
        ] {
            let (g, warn) = Gesture::parse(spec).unwrap_or_else(|| panic!("{spec} is recognised"));
            assert!(g.is_none(), "{spec} must be refused, not bound");
            let warn = warn.unwrap_or_else(|| panic!("{spec} must include a reason"));
            assert!(
                warn.contains(expected_reason),
                "{spec}: expected {expected_reason:?} in {warn:?}"
            );
        }
    }

    /// #259: bare clicks and double-clicks are reserved in editor/terminal
    /// (but allowed modified or in `file_tree`), one gesture binds per context,
    /// and mouse-only rows leave the keymap `is_empty`.
    #[test]
    fn mouse_reserved_gestures_and_context_dispatch() {
        for ctx in [MouseContext::Editor, MouseContext::Terminal] {
            for kind in [GestureKind::Click, GestureKind::DoubleClick] {
                let bare = Gesture {
                    kind,
                    mods: KeyModifiers::NONE,
                };
                assert!(
                    bare.is_reserved_in(ctx),
                    "bare {kind:?} must be reserved in {ctx:?}"
                );
            }
        }
        let modified_double = Gesture {
            kind: GestureKind::DoubleClick,
            mods: KeyModifiers::CONTROL,
        };
        assert!(
            !modified_double.is_reserved_in(MouseContext::Editor),
            "only the bare double-click is reserved"
        );

        let (km, warnings) = Keymap::resolve(
            r#"[{"key": "click", "command": "save_file"},
                {"key": "click", "command": "save_file", "when": "terminal"},
                {"key": "double_click", "command": "toggle_word_wrap", "when": "editor"},
                {"key": "click", "command": "save_file", "when": "file_tree"}]"#,
        );
        assert_eq!(
            warnings.len(),
            3,
            "all three reserved rows warn: {warnings:?}"
        );
        assert!(
            warnings.iter().all(|w| w.contains("reserved")),
            "{warnings:?}"
        );
        assert!(
            warnings.iter().any(|w| w.contains("double_click")),
            "{warnings:?}"
        );
        let bare_double = Gesture {
            kind: GestureKind::DoubleClick,
            mods: KeyModifiers::NONE,
        };
        assert!(
            km.command_for_mouse(bare_double, MouseContext::Editor)
                .is_none()
        );
        let bare_click = Gesture::parse("click").unwrap().0.unwrap();
        assert!(
            km.command_for_mouse(bare_click, MouseContext::FileTree)
                .is_some(),
            "file-tree bare click survives"
        );

        let (ctx_km, ctx_warnings) = Keymap::resolve(
            r#"[{"key": "ctrl+click", "command": "save_file", "when": "editor"},
                {"key": "ctrl+click", "command": "quick_open", "when": "file_tree"}]"#,
        );
        assert!(ctx_warnings.is_empty(), "{ctx_warnings:?}");
        assert!(
            ctx_km.is_empty(),
            "mouse rows do not make key map non-empty"
        );
        assert!(ctx_km.has_mouse_bindings());
        let g = Gesture::parse("ctrl+click").unwrap().0.unwrap();
        assert_eq!(
            ctx_km
                .command_for_mouse(g, MouseContext::Editor)
                .map(Command::id),
            Some("save_file")
        );
        assert_eq!(
            ctx_km
                .command_for_mouse(g, MouseContext::FileTree)
                .map(Command::id),
            Some("quick_open")
        );
        assert!(
            ctx_km
                .command_for_mouse(g, MouseContext::Terminal)
                .is_none()
        );
    }

    /// #259: a single click is a double-click prefix only when the double is
    /// bound and the single click itself is not.
    #[test]
    fn a_bound_single_click_is_not_a_double_click_prefix() {
        let both = Keymap::from_json(
            r#"[{"key": "ctrl+click", "command": "quick_open", "when": "editor"},
                 {"key": "ctrl+double_click", "command": "toggle_word_wrap", "when": "editor"}]"#,
        );
        let click = Gesture {
            kind: GestureKind::Click,
            mods: KeyModifiers::CONTROL,
        };
        assert!(
            both.command_for_mouse(click, MouseContext::Editor)
                .is_some()
        );
        assert!(
            !both.is_double_click_prefix(click, MouseContext::Editor),
            "bound single click must not be swallowed as a prefix"
        );

        let double_only = Keymap::from_json(
            r#"[{"key": "ctrl+double_click", "command": "toggle_word_wrap", "when": "editor"}]"#,
        );
        assert!(
            double_only
                .command_for_mouse(click, MouseContext::Editor)
                .is_none()
        );
        assert!(
            double_only.is_double_click_prefix(click, MouseContext::Editor),
            "unbound single click with bound double IS a prefix"
        );
    }

    /// #1191: JSONC comments/trailing commas and `TEMPLATE` load cleanly;
    /// missing or empty files stay silent while malformed JSON warns once.
    #[test]
    fn keymap_loading_jsonc_template_and_malformed_files() {
        let (map, warnings) = Keymap::resolve(JSONC_BINDINGS);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(
            map.command_for(chord_event("ctrl+alt+q")),
            Some(Command::QuickOpen)
        );
        assert_eq!(
            map.command_for(chord_event("f7")),
            Some(Command::ToggleWordWrap)
        );

        let stripped = crate::jsonc::strip_jsonc(
            "// lead\n[{ \"key\": \"a//b\", \"command\": \"x\" }] // trailing",
        );
        assert!(!stripped.contains("lead") && !stripped.contains("trailing"));
        assert!(stripped.contains("a//b"), "// inside a string must survive");

        let (tpl, tpl_warnings) = Keymap::resolve(TEMPLATE);
        assert!(tpl_warnings.is_empty(), "{tpl_warnings:?}");
        let mod_bit = if cfg!(target_os = "macos") {
            KeyModifiers::SUPER
        } else {
            KeyModifiers::CONTROL
        };
        assert_eq!(
            tpl.command_for(ev(KeyCode::Char(','), mod_bit)),
            Some(Command::OpenSettings)
        );

        assert!(Keymap::from_json("").is_empty());
        assert!(Keymap::from_json("not json").is_empty());
        assert!(Keymap::load(Path::new("/no/such/keybindings.json")).is_empty());

        let (empty, empty_warnings) = Keymap::resolve("[]");
        assert!(empty.is_empty());
        assert!(empty_warnings.is_empty(), "{empty_warnings:?}");

        let broken = r#"[
            { "key": "cmd+1", "command": "save_file" }
            { "key": "cmd+2", "command": "save_file" }
        ]"#;
        let (bad_map, bad_warnings) = Keymap::resolve(broken);
        assert!(bad_map.is_empty());
        assert_eq!(bad_warnings.len(), 1, "{bad_warnings:?}");
        assert!(
            bad_warnings[0].contains("does not parse")
                && bad_warnings[0].contains("NO keybindings"),
            "{bad_warnings:?}"
        );
    }

    /// #315: valid rows bind while bad rows (unknown command, invalid `when`,
    /// unparseable chord) and duplicate overrides each report clear warnings.
    #[test]
    fn keymap_resolve_warnings_for_bad_rows_and_duplicates() {
        let json = r#"[
            { "key": "cmd+,", "command": "open_settings" },
            { "key": "ctrl+shift+p", "command": "quick_open" },
            { "key": "cmd+shift+not-a-key", "command": "save_file" },
            { "key": "cmd+2", "command": "definitely_not_a_command" },
            { "key": "ctrl+click", "command": "no_such_command" },
            { "key": "ctrl+click", "command": "save_file", "when": "nowhere" },
            { "key": "not-a-thing", "command": "save_file" }
        ]"#;
        let (km, warnings) = Keymap::resolve(json);
        assert_eq!(
            km.command_for(ev(KeyCode::Char(','), KeyModifiers::SUPER)),
            Some(Command::OpenSettings)
        );
        assert_eq!(
            km.command_for(ev(
                KeyCode::Char('p'),
                KeyModifiers::CONTROL | KeyModifiers::SHIFT
            )),
            Some(Command::QuickOpen)
        );
        assert_eq!(warnings.len(), 5, "{warnings:?}");
        assert!(
            warnings[0].contains("cmd+shift+not-a-key") && warnings[0].contains("save_file"),
            "{warnings:?}"
        );
        assert!(
            warnings[1].contains("definitely_not_a_command") && warnings[1].contains("cmd+2"),
            "{warnings:?}"
        );
        assert!(warnings[2].contains("unknown command id"), "{warnings:?}");
        assert!(warnings[3].contains("when"), "{warnings:?}");
        assert!(
            warnings[4].contains("not a key chord or mouse gesture"),
            "{warnings:?}"
        );

        let dup_json = r#"[
            { "key": "cmd+1", "command": "save_file" },
            { "key": "cmd+1", "command": "close_editor" }
        ]"#;
        let (dup_map, dup_warnings) = Keymap::resolve(dup_json);
        assert_eq!(
            dup_map.command_for(ev(KeyCode::Char('1'), KeyModifiers::SUPER)),
            Some(Command::CloseEditor),
            "later row wins"
        );
        assert_eq!(dup_warnings.len(), 1, "{dup_warnings:?}");
        let w = &dup_warnings[0];
        assert!(
            w.contains("cmd+1") && w.contains("close_editor") && w.contains("save_file"),
            "duplicate warning must name chord, winner, and discarded command: {w}"
        );
    }

    /// #1436: chord `when` scopes apply per pane without override warnings,
    /// deduplicate forwarder chords, and refuse `terminal`/`tab_strip`/unknown.
    #[test]
    fn scoped_chord_when_contexts_and_refusals() {
        let (bad, warnings) = Keymap::resolve(
            r#"[{"key": "ctrl+n", "command": "new_terminal", "when": "terminal"},
                {"key": "ctrl+alt+n", "command": "new_terminal", "when": "tab_strip"},
                {"key": "ctrl+alt+m", "command": "new_terminal", "when": "nowhere"}]"#,
        );
        assert!(bad.is_empty(), "none of the refused rows should bind");
        assert_eq!(warnings.len(), 3, "{warnings:?}");
        assert!(
            warnings[0].contains("ctrl+n") && warnings[0].contains("never applies to a key chord"),
            "{warnings:?}"
        );
        assert!(
            warnings[1].contains("never applies to a key chord"),
            "{warnings:?}"
        );
        assert!(
            warnings[2].contains("unknown \"when\" context"),
            "{warnings:?}"
        );

        let (km, ok_warnings) = Keymap::resolve(
            r#"[{"key": "ctrl+alt+j", "command": "quick_open"},
                {"key": "ctrl+alt+j", "command": "join_lines", "when": "editor"},
                {"key": "ctrl+alt+j", "command": "save_file", "when": "file_tree"}]"#,
        );
        assert!(ok_warnings.is_empty(), "{ok_warnings:?}");
        assert_eq!(km.chords().len(), 1);
        assert!(!km.is_empty());
        let key = chord_event("ctrl+alt+j");
        assert_eq!(
            km.command_in(key, MouseContext::Editor),
            Some(Command::JoinLines)
        );
        assert_eq!(
            km.command_in(key, MouseContext::FileTree),
            Some(Command::SaveFile)
        );
        assert_eq!(
            km.command_in(key, MouseContext::TabStrip),
            Some(Command::QuickOpen)
        );
    }

    /// #612, #1191: `rebind_text` preserves comments across plain and JSONC
    /// files, starts new/empty files, and returns `None` on unparseable JSON.
    #[test]
    fn rebind_text_preserves_comments_handles_jsonc_empty_and_invalid() {
        let src = "// my bindings\n[\n  {\"key\": \"alt+j\", \"command\": \"toggle_live_run\"},\n  // keep me\n  {\"key\": \"f7\", \"command\": \"toggle_word_wrap\"}\n]\n";
        let out = rebind_text(Some(src), "toggle_live_run", "ctrl+alt+l").unwrap();
        assert!(
            out.contains("// my bindings") && out.contains("// keep me"),
            "{out}"
        );
        assert!(!out.contains("alt+j"), "old chord removed: {out}");
        let map = Keymap::from_json(&out);
        assert_eq!(
            map.command_for(chord_event("ctrl+alt+l")),
            Some(Command::ToggleLiveRun)
        );
        assert_eq!(
            map.command_for(chord_event("f7")),
            Some(Command::ToggleWordWrap)
        );

        let jsonc_out = rebind_text(Some(JSONC_BINDINGS), "toggle_live_run", "f8").unwrap();
        assert!(jsonc_out.contains("/* mine */"), "{jsonc_out}");
        let (jsonc_map, jsonc_warnings) = Keymap::resolve(&jsonc_out);
        assert!(jsonc_warnings.is_empty(), "{jsonc_warnings:?}\n{jsonc_out}");
        assert_eq!(
            jsonc_map.chord_for(Command::ToggleLiveRun).as_deref(),
            Some("f8")
        );
        assert_eq!(
            jsonc_map.chord_for(Command::QuickOpen).as_deref(),
            Some("ctrl+alt+q")
        );

        for initial in [None, Some("[]\n")] {
            let fresh = rebind_text(initial, "toggle_live_run", "f8").unwrap();
            assert_eq!(
                Keymap::from_json(&fresh)
                    .chord_for(Command::ToggleLiveRun)
                    .as_deref(),
                Some("f8"),
                "initial={initial:?}"
            );
        }

        let broken = "[{\"key\":\"ctrl+a\" \"command\":\"save_file\"}]\n";
        assert_eq!(rebind_text(Some(broken), "close_tab", "ctrl+w"), None);
    }

    fn vk(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)
    }

    fn feed_apply(
        engine: &mut crate::vim_remap::VimRemapEngine,
        mode: crate::vim_remap::RemapMode,
        keys: &[KeyEvent],
    ) -> crate::vim_remap::RemapTarget {
        use crate::vim_remap::RemapFeed;
        let mut result = None;
        for (i, &key) in keys.iter().enumerate() {
            let feed = engine.feed(mode, key);
            if i + 1 == keys.len() {
                match feed {
                    RemapFeed::Apply(target) => result = Some(target),
                    other => panic!("expected Apply, got {other:?}"),
                }
            } else {
                assert_eq!(feed, RemapFeed::Buffered, "prefix key {i}");
            }
        }
        result.expect("a target")
    }

    #[test]
    fn when_expression_parses_evaluates_and_has_precedence() {
        use crate::vim_remap::RemapMode;
        let expr = KeyWhen::parse("vim_normal || vim_any_visual && !editor").unwrap();
        assert_eq!(
            expr,
            KeyWhen::Or(
                Box::new(KeyWhen::Atom(WhenAtom::VimNormal)),
                Box::new(KeyWhen::And(
                    Box::new(KeyWhen::Atom(WhenAtom::VimAnyVisual)),
                    Box::new(KeyWhen::Not(Box::new(KeyWhen::Atom(WhenAtom::Editor)))),
                )),
            )
        );
        let normal = KeyContext::for_vim_mode(RemapMode::Normal);
        let insert = KeyContext::for_vim_mode(RemapMode::Insert);
        let visual_line = KeyContext::for_vim_mode(RemapMode::VisualLine);
        assert!(expr.eval(&normal), "|| binds looser than &&");
        assert!(!expr.eval(&insert));
        assert!(
            !expr.eval(&visual_line),
            "the visual branch is negated by !editor"
        );
        assert!(expr.has_vim_atom());

        let grouped = KeyWhen::parse("vim_normal || (vim_any_visual && editor)").unwrap();
        assert!(grouped.eval(&normal));
        assert!(grouped.eval(&visual_line));
        assert!(!grouped.eval(&insert));

        // Every mode atom matches only its own bucket; Insert covers Replace;
        // `vim` is active across them all.
        for (text, mode) in [
            ("vim_insert", RemapMode::Insert),
            ("vim_visual", RemapMode::Visual),
            ("vim_visual_line", RemapMode::VisualLine),
            ("vim_visual_block", RemapMode::VisualBlock),
            ("vim_operator_pending", RemapMode::OperatorPending),
            ("vim_command", RemapMode::Command),
            ("vim_search", RemapMode::Search),
            ("vim_any_visual", RemapMode::VisualBlock),
        ] {
            let when = KeyWhen::parse(text).unwrap();
            assert!(when.eval(&KeyContext::for_vim_mode(mode)), "{text}");
            let other = RemapMode::ALL
                .into_iter()
                .find(|m| !when.eval(&KeyContext::for_vim_mode(*m)));
            assert!(other.is_some(), "{text} must not match every mode");
        }
        assert!(
            KeyWhen::parse("vim")
                .unwrap()
                .eval(&KeyContext::for_vim_mode(RemapMode::Search))
        );

        assert_eq!(
            KeyWhen::parse("editor").unwrap().simple_focus(),
            Some(MouseContext::Editor)
        );
        assert_eq!(
            KeyWhen::parse("file_tree").unwrap().simple_focus(),
            Some(MouseContext::FileTree)
        );
        assert!(
            KeyWhen::parse("editor && file_tree")
                .unwrap()
                .simple_focus()
                .is_none()
        );
        assert!(
            !KeyWhen::parse("editor && file_tree")
                .unwrap()
                .has_vim_atom()
        );
        assert!(matches!(
            KeyWhen::parse("terminal"),
            Err(WhenParseError::UnknownAtom(_))
        ));
        assert!(KeyWhen::parse("vim_normal &&").is_err());
        assert!(KeyWhen::parse("(vim_normal").is_err());
        assert!(KeyWhen::parse("").is_err());
    }

    #[test]
    fn vim_keybindings_compile_modes_leader_commands_and_vim_remap() {
        use crate::prefs::VimPrefs;
        use crate::vim_remap::{RemapMode, RemapStep, RemapTarget};
        let map = Keymap::from_json(
            r#"[
                {"key": "H", "vim": "^", "when": "vim_normal"},
                {"key": "L", "vim": "$", "when": "vim_normal || vim_any_visual"},
                {"key": "<leader> w", "command": "save_file", "when": "vim_normal"},
                {"key": "<leader> s", "vim": "<Esc>", "command": "save_file", "when": "vim_insert"},
                {"key": "j k", "vim": "<Esc>", "when": "vim_insert"},
                {"key": "Q", "vim": "H", "recursive": true, "when": "vim_normal"},
                {"key": "ctrl+j", "command": "vim.remap", "args": {"after": ["5", "j"]}, "when": "vim_normal"},
                {"key": "ctrl+u", "command": "half_page_up", "when": "vim_normal || vim_visual"}
            ]"#,
        );
        let vim = VimPrefs::default();
        let (mut engine, warnings) = map.compile_vim_remap("\\", &vim);
        assert!(warnings.is_empty(), "{warnings:?}");

        // H -> ^ applies immediately in Normal and only there.
        assert_eq!(
            feed_apply(&mut engine, RemapMode::Normal, &[vk('H')]),
            RemapTarget::VimKeys {
                keys: vec![vk('^')],
                recursive: false,
            }
        );
        assert_eq!(engine.feed(RemapMode::Insert, vk('H')), {
            use crate::vim_remap::RemapFeed;
            RemapFeed::Unmapped
        });

        // L applies in Normal and every Visual bucket.
        for mode in [
            RemapMode::Normal,
            RemapMode::Visual,
            RemapMode::VisualLine,
            RemapMode::VisualBlock,
        ] {
            assert_eq!(
                feed_apply(&mut engine, mode, &[vk('L')]),
                RemapTarget::VimKeys {
                    keys: vec![vk('$')],
                    recursive: false,
                },
                "{mode:?}"
            );
        }
        assert_eq!(
            engine.feed(RemapMode::OperatorPending, vk('L')),
            crate::vim_remap::RemapFeed::Unmapped
        );

        // <leader> w expands the default backslash leader to SaveFile.
        assert_eq!(
            feed_apply(&mut engine, RemapMode::Normal, &[vk('\\'), vk('w')]),
            RemapTarget::Command(Command::SaveFile)
        );

        // A row with both `vim` and `command` is a Mixed target, keys first.
        assert_eq!(
            feed_apply(&mut engine, RemapMode::Insert, &[vk('\\'), vk('s')]),
            RemapTarget::Mixed {
                steps: vec![
                    RemapStep::VimKeys {
                        keys: vec![KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)],
                        recursive: false,
                    },
                    RemapStep::Command(Command::SaveFile),
                ],
            }
        );

        // Multi-key Insert mapping and recursive flag.
        assert_eq!(
            feed_apply(&mut engine, RemapMode::Insert, &[vk('j'), vk('k')]),
            RemapTarget::VimKeys {
                keys: vec![KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)],
                recursive: false,
            }
        );
        assert_eq!(
            feed_apply(&mut engine, RemapMode::Normal, &[vk('Q')]),
            RemapTarget::VimKeys {
                keys: vec![vk('H')],
                recursive: true,
            }
        );

        // vim.remap's `after` array parses character entries as keys.
        assert_eq!(
            feed_apply(&mut engine, RemapMode::Normal, &[chord_event("ctrl+j")]),
            RemapTarget::VimKeys {
                keys: vec![vk('5'), vk('j')],
                recursive: false,
            }
        );

        // A `when`-gated croft Command lands in the listed mode buckets.
        assert_eq!(
            feed_apply(&mut engine, RemapMode::Normal, &[chord_event("ctrl+u")]),
            RemapTarget::Command(Command::HalfPageUp)
        );
        assert_eq!(
            feed_apply(&mut engine, RemapMode::Visual, &[chord_event("ctrl+u")]),
            RemapTarget::Command(Command::HalfPageUp)
        );
        assert_eq!(
            engine.feed(RemapMode::VisualLine, chord_event("ctrl+u")),
            crate::vim_remap::RemapFeed::Unmapped
        );
    }

    #[test]
    fn vim_config_mode_bindings_compile_and_keybindings_win() {
        use crate::prefs::{VimModeKeyBinding, VimPrefs};
        use crate::vim_remap::{RemapMode, RemapTarget};
        let vim = VimPrefs {
            normal_mode_key_bindings: vec![VimModeKeyBinding {
                before: vec![String::from("H")],
                after: vec![String::from("^")],
                commands: Vec::new(),
            }],
            normal_mode_key_bindings_non_recursive: vec![VimModeKeyBinding {
                before: vec![String::from("<leader>"), String::from("w")],
                after: Vec::new(),
                commands: vec![String::from("save_file")],
            }],
            insert_mode_key_bindings_non_recursive: vec![VimModeKeyBinding {
                before: vec![String::from("j"), String::from("k")],
                after: vec![String::from("<Esc>")],
                commands: Vec::new(),
            }],
            visual_mode_key_bindings: vec![VimModeKeyBinding {
                before: vec![String::from("ctrl+d")],
                after: vec![String::from("<C-d>")],
                commands: Vec::new(),
                ..Default::default()
            }],
            ..VimPrefs::default()
        };
        // keybindings.json's H overrides config's H mapping (later wins).
        let map = Keymap::from_json(r#"[{"key": "H", "vim": "h", "when": "vim_normal"}]"#);
        let (mut engine, warnings) = map.compile_vim_remap(" ", &vim);
        assert!(warnings.is_empty(), "{warnings:?}");

        assert_eq!(
            feed_apply(&mut engine, RemapMode::Normal, &[vk('H')]),
            RemapTarget::VimKeys {
                keys: vec![vk('h')],
                recursive: false,
            }
        );
        // Config leader is the configured space, not the default backslash.
        assert_eq!(
            feed_apply(&mut engine, RemapMode::Normal, &[vk(' '), vk('w')]),
            RemapTarget::Command(Command::SaveFile)
        );
        assert_eq!(
            feed_apply(&mut engine, RemapMode::Insert, &[vk('j'), vk('k')]),
            RemapTarget::VimKeys {
                keys: vec![KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)],
                recursive: false,
            }
        );
        // Visual mappings expand across all three visual buckets and the
        // plain (recursive) list marks its keys recursive.
        assert_eq!(
            feed_apply(
                &mut engine,
                RemapMode::VisualBlock,
                &[chord_event("ctrl+d")]
            ),
            RemapTarget::VimKeys {
                keys: vec![KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL)],
                recursive: true,
            }
        );
    }

    #[test]
    fn compound_when_rules_use_live_context_and_reject_bad_vim_rows() {
        let (map, warnings) = Keymap::resolve(
            r#"[
                {"key": "f6", "command": "save_file", "when": "editor && !file_tree"},
                {"key": "f7", "command": "toggle_word_wrap", "when": "!file_tree"},
                {"key": "f8", "command": "save_file", "when": "vim_normal || vim_any_visual"},
                {"key": "H", "vim": "<Bogus>", "when": "vim_normal"},
                {"key": "z", "vim": "x", "when": "file_tree"}
            ]"#,
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(map.has_when_rules());
        assert!(!map.is_empty());
        let editor = KeyContext::plain(Some(MouseContext::Editor));
        let tree = KeyContext::plain(Some(MouseContext::FileTree));
        let none = KeyContext::plain(None);
        assert_eq!(
            map.command_for_context(ev(KeyCode::F(6), KeyModifiers::NONE), &editor),
            Some(Command::SaveFile)
        );
        assert_eq!(
            map.command_for_context(ev(KeyCode::F(6), KeyModifiers::NONE), &tree),
            None
        );
        assert_eq!(
            map.command_for_context(ev(KeyCode::F(7), KeyModifiers::NONE), &tree),
            None
        );
        assert_eq!(
            map.command_for_context(ev(KeyCode::F(7), KeyModifiers::NONE), &none),
            Some(Command::ToggleWordWrap)
        );
        // Vim-gated rows are not part of the ordinary chord table.
        assert_eq!(
            map.command_for_context(ev(KeyCode::F(8), KeyModifiers::NONE), &editor),
            None
        );

        // Compile-time validation reports bad key notation and modes that can
        // never match.
        let (_, compile_warnings) = map.compile_vim_remap("\\", &crate::prefs::VimPrefs::default());
        assert_eq!(compile_warnings.len(), 2, "{compile_warnings:?}");
        assert!(
            compile_warnings[0].contains("H") && compile_warnings[0].contains("Bogus"),
            "{compile_warnings:?}"
        );
        assert!(
            compile_warnings[1].contains("z") && compile_warnings[1].contains("never matches"),
            "{compile_warnings:?}"
        );

        // Negated/mixed Vim `when` expressions (`editor && !vim`, `file_tree || vim_normal`)
        // route to `when_rules` for non-Vim contexts without false compile warnings.
        let (mixed, mixed_resolve_warnings) = Keymap::resolve(
            r#"[
                {"key": "f6", "command": "save_file", "when": "editor && !vim"},
                {"key": "f7", "command": "quick_open", "when": "file_tree || vim_normal"}
            ]"#,
        );
        assert!(mixed_resolve_warnings.is_empty(), "{mixed_resolve_warnings:?}");
        assert_eq!(
            mixed.command_for_context(ev(KeyCode::F(6), KeyModifiers::NONE), &editor),
            Some(Command::SaveFile)
        );
        assert_eq!(
            mixed.command_for_context(
                ev(KeyCode::F(6), KeyModifiers::NONE),
                &KeyContext::for_vim_mode(crate::vim_remap::RemapMode::Normal)
            ),
            None
        );
        assert_eq!(
            mixed.command_for_context(ev(KeyCode::F(7), KeyModifiers::NONE), &tree),
            Some(Command::QuickOpen)
        );
        assert!(mixed.chords().contains(&Chord::parse("f6").unwrap()));
        let (mut mixed_engine, mixed_compile_warnings) =
            mixed.compile_vim_remap("\\", &crate::prefs::VimPrefs::default());
        assert!(
            mixed_compile_warnings.is_empty(),
            "editor && !vim must not emit a bogus Vim compile warning: {mixed_compile_warnings:?}"
        );
        assert_eq!(
            mixed_engine.feed(
                crate::vim_remap::RemapMode::Normal,
                ev(KeyCode::F(7), KeyModifiers::NONE)
            ),
            crate::vim_remap::RemapFeed::Apply(crate::vim_remap::RemapTarget::Command(
                Command::QuickOpen
            ))
        );
    }
}
