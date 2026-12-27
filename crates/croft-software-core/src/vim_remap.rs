//! Vim-style key mapping: key-notation parsing, per-mode remap tries, and the
//! pending-sequence state machine (exact match, longer-prefix waiting,
//! timeout fallback, and lossless flush on mismatch).
//!
//! The engine is deliberately independent of `App`: it only decides what a
//! key sequence means. `App` feeds keys into it, executes the returned
//! [`RemapTarget`] (Vim keys, a croft [`Command`], or a mixed sequence) and
//! replays flushed keys through its normal dispatcher.
//!
//! Key notation follows Vim's `:map` syntax: plain characters (case
//! preserved), `<Esc>`, `<CR>`/`<Enter>`, `<Tab>`, `<S-Tab>`, `<BS>`,
//! `<Del>`, `<Space>`, `<Leader>`, arrows, `<PageUp>`/`<PageDown>`,
//! `<Home>`, `<End>`, `<Insert>`, `<F1>`-`<F24>`, and modifier combinations
//! such as `<C-d>`, `<A-x>`, `<M-x>`, `<S-h>`, `<D-x>` and stacked forms
//! like `<C-S-x>`. `<leader>` expands to the configured leader keys.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use std::collections::BTreeMap;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde::{Deserialize, Serialize};

use crate::command_registry::Command;
use crate::keymap::Chord;

/// Hard limit on nested recursive mappings, so a `recursive: true` cycle can
/// never spin forever.
pub const MAX_REMAP_DEPTH: usize = 100;

/// The default `timeoutlen` for multi-key mappings (milliseconds).
pub const DEFAULT_TIMEOUTLEN_MS: u64 = 500;

/// The default leader key (`\`).
pub const DEFAULT_LEADER: &str = "\\";

/// The Vim modes the remap engine keeps separate tries for. `Replace` is
/// folded into [`RemapMode::Insert`]; `OperatorPending` is Normal with an
/// armed operator.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RemapMode {
    Normal,
    Insert,
    Visual,
    VisualLine,
    VisualBlock,
    OperatorPending,
    Command,
    Search,
}

impl RemapMode {
    pub const ALL: [RemapMode; 8] = [
        RemapMode::Normal,
        RemapMode::Insert,
        RemapMode::Visual,
        RemapMode::VisualLine,
        RemapMode::VisualBlock,
        RemapMode::OperatorPending,
        RemapMode::Command,
        RemapMode::Search,
    ];

    pub fn index(self) -> usize {
        match self {
            RemapMode::Normal => 0,
            RemapMode::Insert => 1,
            RemapMode::Visual => 2,
            RemapMode::VisualLine => 3,
            RemapMode::VisualBlock => 4,
            RemapMode::OperatorPending => 5,
            RemapMode::Command => 6,
            RemapMode::Search => 7,
        }
    }
}

/// One step in a mapping target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemapStep {
    VimKeys {
        keys: Vec<KeyEvent>,
        recursive: bool,
    },
    Command(Command),
}

/// What a matched key sequence does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemapTarget {
    VimKeys {
        keys: Vec<KeyEvent>,
        recursive: bool,
    },
    Command(Command),
    Mixed {
        steps: Vec<RemapStep>,
    },
}

impl RemapTarget {
    /// Flatten the target into ordered steps.
    pub fn steps(&self) -> Vec<RemapStep> {
        match self {
            RemapTarget::VimKeys { keys, recursive } => vec![RemapStep::VimKeys {
                keys: keys.clone(),
                recursive: *recursive,
            }],
            RemapTarget::Command(cmd) => vec![RemapStep::Command(*cmd)],
            RemapTarget::Mixed { steps } => steps.clone(),
        }
    }
}

/// Where the caret/engine state is after feeding one key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemapFeed {
    /// This key does not start or extend any mapping in the current mode.
    Unmapped,
    /// The key matched a prefix; more keys may follow within `timeoutlen`.
    Buffered,
    /// A complete mapping was matched with no longer prefix; execute it.
    Apply(RemapTarget),
    /// A prefix failed without a shorter full match: replay these keys in
    /// order through the normal dispatcher, bypassing this remap layer.
    Flush(Vec<KeyEvent>),
    /// A shorter mapping was waiting while a longer prefix accumulated;
    /// execute `target` now, then replay `tail` bypassing this remap layer.
    CandidateThenReplay {
        target: RemapTarget,
        tail: Vec<KeyEvent>,
    },
}

/// Normalized key used inside [`VimRemapEngine`]'s per-mode tries.
///
/// Unlike [`Chord`], plain and Shift-only characters preserve their resolved
/// character case and strip redundant `SHIFT` flags so `'H'`, `<S-h>`, and
/// shifted punctuation (`':'`, `'>'`, `'$'`) match identically across legacy
/// terminals and CSI-u / Kitty keyboard protocols while keeping `'H'` distinct
/// from `'h'`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct RemapKey {
    code: KeyCode,
    mods: KeyModifiers,
}

impl RemapKey {
    fn from_event(key: KeyEvent) -> Self {
        let mut m = key.modifiers
            & (KeyModifiers::CONTROL
                | KeyModifiers::ALT
                | KeyModifiers::SHIFT
                | KeyModifiers::SUPER);
        match key.code {
            KeyCode::BackTab => {
                m.remove(KeyModifiers::SHIFT);
                Self {
                    code: KeyCode::BackTab,
                    mods: m,
                }
            }
            KeyCode::Tab if m.contains(KeyModifiers::SHIFT) => {
                m.remove(KeyModifiers::SHIFT);
                Self {
                    code: KeyCode::BackTab,
                    mods: m,
                }
            }
            KeyCode::Char(c)
                if !m.intersects(
                    KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER,
                ) =>
            {
                let ch = if m.contains(KeyModifiers::SHIFT) && c.is_lowercase() {
                    c.to_uppercase().next().unwrap_or(c)
                } else {
                    c
                };
                Self {
                    code: KeyCode::Char(ch),
                    mods: KeyModifiers::NONE,
                }
            }
            KeyCode::Char(c) => {
                if c.is_ascii_uppercase() {
                    m |= KeyModifiers::SHIFT;
                }
                Self {
                    code: KeyCode::Char(c.to_ascii_lowercase()),
                    mods: m,
                }
            }
            other => Self {
                code: other,
                mods: m,
            },
        }
    }
}

#[derive(Clone, Debug, Default)]
struct TrieNode {
    children: HashMap<RemapKey, TrieNode>,
    target: Option<RemapTarget>,
}

impl TrieNode {
    fn insert(&mut self, chords: &[RemapKey], target: RemapTarget) -> bool {
        if chords.is_empty() {
            return false;
        }
        let mut node = self;
        for &ch in chords {
            node = node.children.entry(ch).or_default();
        }
        let replaced = node.target.is_some();
        node.target = Some(target);
        !replaced
    }

    fn walk(&self, chords: &[RemapKey]) -> Option<&TrieNode> {
        let mut node = self;
        for &ch in chords {
            node = node.children.get(&ch)?;
        }
        Some(node)
    }
}

/// Per-mode remap tries plus the runtime buffer for a half-typed sequence.
#[derive(Clone, Debug)]
pub struct VimRemapEngine {
    tries: [TrieNode; 8],
    pending: Vec<KeyEvent>,
    pending_chords: Vec<RemapKey>,
    pending_mode: Option<RemapMode>,
    pending_since: Option<Instant>,
    exact: Option<RemapTarget>,
    /// Number of pending keys consumed by `exact` when it matched.
    exact_len: usize,
}

impl Default for VimRemapEngine {
    fn default() -> Self {
        Self {
            tries: std::array::from_fn(|_| TrieNode::default()),
            pending: Vec::new(),
            pending_chords: Vec::new(),
            pending_mode: None,
            pending_since: None,
            exact: None,
            exact_len: 0,
        }
    }
}

impl VimRemapEngine {
    pub fn new() -> Self {
        Self::default()
    }

    /// Insert (or replace) a mapping. Returns true when the slot was new.
    pub fn insert(&mut self, mode: RemapMode, keys: &[KeyEvent], target: RemapTarget) -> bool {
        if keys.is_empty() {
            return false;
        }
        let chords: Vec<RemapKey> = keys.iter().map(|&k| RemapKey::from_event(k)).collect();
        self.tries[mode.index()].insert(&chords, target)
    }

    /// True while a multi-key sequence is buffered.
    pub fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    /// The buffered keys in Vim notation for the status bar's `showcmd`.
    pub fn pending_display(&self) -> Option<String> {
        if self.pending.is_empty() {
            return None;
        }
        Some(
            self.pending
                .iter()
                .map(|&k| format_key_event(k))
                .collect::<String>(),
        )
    }

    /// The pending timeout budget, if a sequence is buffered.
    pub fn pending_since(&self) -> Option<Instant> {
        self.pending_since
    }

    /// Forget any buffered prefix and return it, so the caller can replay
    /// the keys through the normal dispatcher (used when leaving Vim or
    /// switching editors).
    pub fn take_pending(&mut self) -> Vec<KeyEvent> {
        let keys = std::mem::take(&mut self.pending);
        self.pending_chords.clear();
        self.pending_mode = None;
        self.pending_since = None;
        self.exact = None;
        self.exact_len = 0;
        keys
    }

    /// Drop any buffered prefix and the shorter-match candidate.
    pub fn clear_pending(&mut self) {
        self.pending.clear();
        self.pending_chords.clear();
        self.pending_mode = None;
        self.pending_since = None;
        self.exact = None;
        self.exact_len = 0;
    }

    /// Feed one key in `mode`. See [`RemapFeed`] for the outcomes.
    pub fn feed(&mut self, mode: RemapMode, key: KeyEvent) -> RemapFeed {
        if !self.pending.is_empty() && self.pending_mode != Some(mode) {
            self.clear_pending();
        }
        let chord = RemapKey::from_event(key);
        if self.pending.is_empty() {
            let (has_children, target) = match self.tries[mode.index()].children.get(&chord) {
                Some(child) => (!child.children.is_empty(), child.target.clone()),
                None => return RemapFeed::Unmapped,
            };
            self.pending.push(key);
            self.pending_chords.push(chord);
            self.pending_mode = Some(mode);
            self.pending_since = Some(Instant::now());
            if !has_children {
                if let Some(target) = target {
                    self.clear_pending();
                    return RemapFeed::Apply(target);
                }
                let keys = self.take_pending();
                return RemapFeed::Flush(keys);
            }
            if target.is_some() {
                self.exact = target;
                self.exact_len = self.pending.len();
            }
            return RemapFeed::Buffered;
        }
        self.pending.push(key);
        self.pending_chords.push(chord);
        let lookup = {
            let node = &self.tries[mode.index()];
            node.walk(&self.pending_chords)
                .map(|n| (!n.children.is_empty(), n.target.clone()))
        };
        match lookup {
            Some((has_children, target)) => {
                self.pending_since = Some(Instant::now());
                if !has_children {
                    if let Some(target) = target {
                        self.clear_pending();
                        return RemapFeed::Apply(target);
                    }
                    let keys = self.take_pending();
                    return RemapFeed::Flush(keys);
                }
                if target.is_some() {
                    self.exact = target;
                    self.exact_len = self.pending.len();
                }
                RemapFeed::Buffered
            }
            None => {
                let all = std::mem::take(&mut self.pending);
                self.pending_chords.clear();
                self.pending_mode = None;
                self.pending_since = None;
                let exact = self.exact.take();
                let exact_len = self.exact_len;
                self.exact_len = 0;
                if let Some(target) = exact {
                    let tail = all[exact_len.min(all.len())..].to_vec();
                    return RemapFeed::CandidateThenReplay { target, tail };
                }
                RemapFeed::Flush(all)
            }
        }
    }

    /// Called from the main-loop tick: when the pending sequence has waited
    /// at least `timeout`, resolve it (shorter candidate if one matched,
    /// otherwise flush the raw keys). Returns `None` while still waiting.
    pub fn tick(&mut self, now: Instant, timeout: Duration) -> Option<RemapFeed> {
        if self.pending.is_empty() {
            return None;
        }
        let since = self.pending_since?;
        if now.saturating_duration_since(since) < timeout {
            return None;
        }
        let all = std::mem::take(&mut self.pending);
        self.pending_chords.clear();
        self.pending_mode = None;
        self.pending_since = None;
        let exact = self.exact.take();
        let exact_len = self.exact_len;
        self.exact_len = 0;
        if let Some(target) = exact {
            Some(RemapFeed::CandidateThenReplay {
                target,
                tail: all[exact_len.min(all.len())..].to_vec(),
            })
        } else {
            Some(RemapFeed::Flush(all))
        }
    }
}

/// Parse a `keybindings.json` `key` field (or a config `before` array entry):
/// either chord spelling (`ctrl+d`), a whitespace-separated sequence
/// (`g d`, `<leader> w`, `space p`), or a Vim key stream (`<C-d>zz`).
pub fn parse_binding_sequence(input: &str, leader: &str) -> Result<Vec<KeyEvent>, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(String::from("empty key sequence"));
    }
    if !trimmed.contains('<')
        && !trimmed.chars().any(char::is_whitespace)
        && trimmed.contains('+')
        && let Some(chord) = Chord::parse(trimmed)
    {
        return Ok(vec![chord.to_key_event()]);
    }
    let leader_keys = parse_leader_keys(leader)?;
    let mut out = Vec::new();
    for token in trimmed.split_whitespace() {
        if !token.contains('<')
            && token.contains('+')
            && let Some(chord) = Chord::parse(token)
        {
            out.push(chord.to_key_event());
            continue;
        }
        if let Some(keys) = named_token(token, &leader_keys) {
            out.extend(keys);
            continue;
        }
        let mut keys = parse_vim_stream_with_leader(token, &leader_keys)?;
        out.append(&mut keys);
    }
    if out.is_empty() {
        return Err(format!("no keys in {input:?}"));
    }
    Ok(out)
}

/// Parse a Vim mapping stream (`vim` field, `after` entries, `before` array
/// entries): every character is a key (a space is `<Space>`); `<...>`
/// notation is recognised and `<leader>` expands to the leader keys.
pub fn parse_vim_keys(input: &str, leader: &str) -> Result<Vec<KeyEvent>, String> {
    let leader_keys = parse_leader_keys(leader)?;
    parse_vim_stream_with_leader(input, &leader_keys)
}

fn parse_leader_keys(leader: &str) -> Result<Vec<KeyEvent>, String> {
    let raw = if leader.is_empty() {
        DEFAULT_LEADER
    } else {
        leader
    };
    let keys = parse_vim_stream_with_leader(raw, &[])?;
    if keys.is_empty() {
        return Ok(vec![char_event('\\')]);
    }
    Ok(keys)
}

fn parse_vim_stream_with_leader(input: &str, leader: &[KeyEvent]) -> Result<Vec<KeyEvent>, String> {
    let chars: Vec<char> = input.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '<' {
            let close = chars[i + 1..].iter().position(|&c| c == '>');
            if let Some(rel) = close {
                let inner: String = chars[i + 1..i + 1 + rel].iter().collect();
                match parse_angle_token(&inner, leader) {
                    Ok(mut keys) => {
                        out.append(&mut keys);
                        i += rel + 2;
                        continue;
                    }
                    Err(e) => {
                        // A `<` followed by something that clearly is not a
                        // key notation (spaces, empty) is a literal `<`; an
                        // unrecognised single token is an error so a typo in
                        // `vim`/`key` surfaces as a load warning.
                        if inner.is_empty()
                            || inner.chars().any(char::is_whitespace)
                            || inner.contains('<')
                        {
                            out.push(char_event('<'));
                            i += 1;
                            continue;
                        }
                        return Err(e);
                    }
                }
            }
        }
        out.push(char_event(chars[i]));
        i += 1;
    }
    Ok(out)
}

fn named_token(token: &str, leader: &[KeyEvent]) -> Option<Vec<KeyEvent>> {
    let lower = token.to_ascii_lowercase();
    if lower == "leader" {
        return Some(leader.to_vec());
    }
    if lower.starts_with('<') || lower.contains('+') {
        return None;
    }
    let code = match lower.as_str() {
        "space" => KeyCode::Char(' '),
        "esc" | "escape" => KeyCode::Esc,
        "cr" | "enter" | "return" => KeyCode::Enter,
        "tab" => KeyCode::Tab,
        "backtab" | "s-tab" => KeyCode::BackTab,
        "bs" | "backspace" => KeyCode::Backspace,
        "del" | "delete" => KeyCode::Delete,
        "up" => KeyCode::Up,
        "down" => KeyCode::Down,
        "left" => KeyCode::Left,
        "right" => KeyCode::Right,
        "pageup" | "pgup" => KeyCode::PageUp,
        "pagedown" | "pgdn" => KeyCode::PageDown,
        "home" => KeyCode::Home,
        "end" => KeyCode::End,
        "insert" | "ins" => KeyCode::Insert,
        "lt" => KeyCode::Char('<'),
        other => {
            if let Some(n) = other.strip_prefix('f')
                && let Ok(num) = n.parse::<u8>()
                && (1..=24).contains(&num)
            {
                return Some(vec![KeyEvent::new(KeyCode::F(num), KeyModifiers::NONE)]);
            }
            return None;
        }
    };
    Some(vec![KeyEvent::new(code, KeyModifiers::NONE)])
}

fn parse_angle_token(inner: &str, leader: &[KeyEvent]) -> Result<Vec<KeyEvent>, String> {
    if inner.eq_ignore_ascii_case("leader") {
        if leader.is_empty() {
            return Err(String::from("<leader> used inside the leader definition"));
        }
        return Ok(leader.to_vec());
    }
    let mut rest = inner;
    let mut mods = KeyModifiers::NONE;
    loop {
        let Some(dash) = rest.find('-') else {
            break;
        };
        let prefix = &rest[..dash];
        let add = match prefix.to_ascii_lowercase().as_str() {
            "c" | "ctrl" | "control" => KeyModifiers::CONTROL,
            "a" | "alt" | "m" | "meta" | "option" | "opt" => KeyModifiers::ALT,
            "s" | "shift" => KeyModifiers::SHIFT,
            "d" | "cmd" | "command" | "super" | "win" => KeyModifiers::SUPER,
            _ => break,
        };
        mods |= add;
        rest = &rest[dash + 1..];
        if rest.is_empty() {
            break;
        }
    }
    let lower = rest.to_ascii_lowercase();
    let code = match lower.as_str() {
        "esc" | "escape" => KeyCode::Esc,
        "cr" | "enter" | "return" => KeyCode::Enter,
        "tab" => {
            if mods.contains(KeyModifiers::SHIFT) {
                KeyCode::BackTab
            } else {
                KeyCode::Tab
            }
        }
        "backtab" => KeyCode::BackTab,
        "bs" | "backspace" => KeyCode::Backspace,
        "del" | "delete" => KeyCode::Delete,
        "space" => KeyCode::Char(' '),
        "up" => KeyCode::Up,
        "down" => KeyCode::Down,
        "left" => KeyCode::Left,
        "right" => KeyCode::Right,
        "pageup" | "pgup" => KeyCode::PageUp,
        "pagedown" | "pgdn" => KeyCode::PageDown,
        "home" => KeyCode::Home,
        "end" => KeyCode::End,
        "insert" | "ins" => KeyCode::Insert,
        "lt" => KeyCode::Char('<'),
        "gt" => KeyCode::Char('>'),
        "bar" => KeyCode::Char('|'),
        "bslash" => KeyCode::Char('\\'),
        "nul" => KeyCode::Char('\0'),
        other => {
            if let Some(n) = other.strip_prefix('f')
                && let Ok(num) = n.parse::<u8>()
                && (1..=24).contains(&num)
            {
                KeyCode::F(num)
            } else {
                if mods.is_empty() {
                    return Err(format!("unknown key <{inner}>"));
                }
                let mut chars = rest.chars();
                let c = chars
                    .next()
                    .ok_or_else(|| format!("unknown key <{inner}>"))?;
                if chars.next().is_some() {
                    return Err(format!("unknown key <{inner}>"));
                }
                KeyCode::Char(c)
            }
        }
    };
    // `<S-h>` is the same as `H`: fold plain Shift+letter into the uppercase
    // character so Vim's case-sensitive keys keep their meaning, while keeping
    // SHIFT intact when combined with Ctrl/Alt/Super (e.g. `<C-S-x>`). An
    // unshifted `<C-D>` is Vim notation for `Ctrl+d` (no Shift).
    let code = match code {
        KeyCode::Char(c) if mods == KeyModifiers::SHIFT && c.is_ascii_alphabetic() => {
            mods.remove(KeyModifiers::SHIFT);
            KeyCode::Char(c.to_ascii_uppercase())
        }
        KeyCode::Char(c) if mods.contains(KeyModifiers::SHIFT) && c.is_ascii_alphabetic() => {
            KeyCode::Char(c.to_ascii_uppercase())
        }
        KeyCode::Char(c) if !mods.is_empty() && c.is_ascii_alphabetic() => {
            KeyCode::Char(c.to_ascii_lowercase())
        }
        other => other,
    };
    Ok(vec![KeyEvent::new(code, mods)])
}

fn char_event(c: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)
}

/// Render one key in Vim notation for `showcmd`.
pub fn format_key_event(key: KeyEvent) -> String {
    let m = key.modifiers;
    let mut prefix = String::new();
    if m.contains(KeyModifiers::CONTROL) {
        prefix.push_str("C-");
    }
    if m.contains(KeyModifiers::ALT) {
        prefix.push_str("A-");
    }
    if m.contains(KeyModifiers::SHIFT) {
        prefix.push_str("S-");
    }
    if m.contains(KeyModifiers::SUPER) {
        prefix.push_str("D-");
    }
    let named = match key.code {
        KeyCode::Char(' ') => Some(String::from("Space")),
        KeyCode::Char('<') => Some(String::from("lt")),
        KeyCode::Char('>') => Some(String::from("gt")),
        KeyCode::Char('|') => Some(String::from("Bar")),
        KeyCode::Esc => Some(String::from("Esc")),
        KeyCode::Enter => Some(String::from("CR")),
        KeyCode::Tab => Some(String::from("Tab")),
        KeyCode::BackTab => Some(String::from("S-Tab")),
        KeyCode::Backspace => Some(String::from("BS")),
        KeyCode::Delete => Some(String::from("Del")),
        KeyCode::Up => Some(String::from("Up")),
        KeyCode::Down => Some(String::from("Down")),
        KeyCode::Left => Some(String::from("Left")),
        KeyCode::Right => Some(String::from("Right")),
        KeyCode::PageUp => Some(String::from("PageUp")),
        KeyCode::PageDown => Some(String::from("PageDown")),
        KeyCode::Home => Some(String::from("Home")),
        KeyCode::End => Some(String::from("End")),
        KeyCode::Insert => Some(String::from("Insert")),
        KeyCode::F(n) => Some(format!("F{n}")),
        KeyCode::Char(c) if prefix.is_empty() => return c.to_string(),
        KeyCode::Char(c) => Some(c.to_string()),
        other => Some(format!("{other:?}")),
    };
    match named {
        Some(name) if prefix.is_empty() && name.chars().count() == 1 => name,
        Some(name) => format!("<{prefix}{name}>"),
        None => format!("<{prefix}>"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)
    }

    #[test]
    fn parses_vim_notation_special_keys_and_modifiers() {
        let keys = parse_vim_keys("<Esc><C-d>zz<Space><S-Tab><C-S-x><leader>w", " ").unwrap();
        assert_eq!(keys.len(), 9);
        assert_eq!(keys[0].code, KeyCode::Esc);
        assert_eq!(keys[1].code, KeyCode::Char('d'));
        assert_eq!(keys[1].modifiers, KeyModifiers::CONTROL);
        assert_eq!(keys[2], k('z'));
        assert_eq!(keys[3], k('z'));
        assert_eq!(keys[4].code, KeyCode::Char(' '));
        assert_eq!(keys[5].code, KeyCode::BackTab);
        assert_eq!(keys[6].code, KeyCode::Char('X'));
        assert!(keys[6].modifiers.contains(KeyModifiers::CONTROL));
        assert!(keys[6].modifiers.contains(KeyModifiers::SHIFT));
        assert_eq!(keys[7].code, KeyCode::Char(' '));
        assert_eq!(keys[8], k('w'));

        // Bare single-char angle tokens without modifiers are rejected.
        assert!(parse_vim_keys("f<f>", "\\").is_err());

        // Multi-key sequences containing `+` chords parse each chord.
        let multi = parse_binding_sequence("ctrl+k ctrl+d", "\\").unwrap();
        assert_eq!(
            multi,
            vec![
                KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL),
                KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL),
            ]
        );

        // Shift+Tab aliases normalize to the same Chord.
        let c1 = Chord::from_event(parse_vim_keys("<S-Tab>", "\\").unwrap()[0]);
        let c2 = Chord::from_event(parse_binding_sequence("s-tab", "\\").unwrap()[0]);
        let c3 = Chord::parse("shift+tab").unwrap();
        let c4 = Chord::from_event(KeyEvent::new(KeyCode::BackTab, KeyModifiers::NONE));
        assert_eq!(c1, c2);
        assert_eq!(c2, c3);
        assert_eq!(c3, c4);
    }

    #[test]
    fn parses_binding_sequences_whitespace_and_chords() {
        let seq = parse_binding_sequence("g d", "\\").unwrap();
        assert_eq!(seq, vec![k('g'), k('d')]);
        let leader = parse_binding_sequence("<leader> w", " ").unwrap();
        assert_eq!(leader, vec![k(' '), k('w')]);
        let chord = parse_binding_sequence("ctrl+d", "\\").unwrap();
        assert_eq!(chord.len(), 1);
        assert_eq!(chord[0].code, KeyCode::Char('d'));
        assert!(chord[0].modifiers.contains(KeyModifiers::CONTROL));
        let spaced = parse_binding_sequence("space p", "\\").unwrap();
        assert_eq!(spaced, vec![k(' '), k('p')]);
    }

    #[test]
    fn exact_match_applies_immediately() {
        let mut e = VimRemapEngine::new();
        let target = RemapTarget::VimKeys {
            keys: vec![k('^')],
            recursive: false,
        };
        e.insert(RemapMode::Normal, &[k('H')], target.clone());
        assert_eq!(e.feed(RemapMode::Normal, k('H')), RemapFeed::Apply(target));
        assert!(!e.has_pending());
    }

    #[test]
    fn prefix_waits_then_applies_or_flushes_on_mismatch() {
        let mut e = VimRemapEngine::new();
        let target = RemapTarget::VimKeys {
            keys: vec![k('a'), k('b')],
            recursive: false,
        };
        e.insert(RemapMode::Insert, &[k('j'), k('k')], target.clone());
        assert_eq!(e.feed(RemapMode::Insert, k('j')), RemapFeed::Buffered);
        assert_eq!(e.feed(RemapMode::Insert, k('k')), RemapFeed::Apply(target));
        assert!(!e.has_pending());

        assert_eq!(e.feed(RemapMode::Insert, k('j')), RemapFeed::Buffered);
        assert_eq!(
            e.feed(RemapMode::Insert, k('a')),
            RemapFeed::Flush(vec![k('j'), k('a')])
        );
        assert!(!e.has_pending());
    }

    #[test]
    fn shorter_candidate_wins_over_longer_prefix_on_mismatch_or_timeout() {
        let mut e = VimRemapEngine::new();
        let short = RemapTarget::Command(Command::SaveFile);
        let long = RemapTarget::VimKeys {
            keys: vec![k('x')],
            recursive: false,
        };
        e.insert(RemapMode::Normal, &[k('g'), k('f')], short.clone());
        e.insert(RemapMode::Normal, &[k('g'), k('f'), k('g')], long.clone());
        assert_eq!(e.feed(RemapMode::Normal, k('g')), RemapFeed::Buffered);
        assert_eq!(e.feed(RemapMode::Normal, k('f')), RemapFeed::Buffered);
        assert_eq!(
            e.feed(RemapMode::Normal, k('z')),
            RemapFeed::CandidateThenReplay {
                target: short.clone(),
                tail: vec![k('z')],
            }
        );

        assert_eq!(e.feed(RemapMode::Normal, k('g')), RemapFeed::Buffered);
        assert_eq!(e.feed(RemapMode::Normal, k('f')), RemapFeed::Buffered);
        assert_eq!(e.feed(RemapMode::Normal, k('g')), RemapFeed::Apply(long));
    }

    #[test]
    fn timeout_flushes_or_applies_candidate() {
        let mut e = VimRemapEngine::new();
        let short = RemapTarget::Command(Command::SaveFile);
        e.insert(RemapMode::Normal, &[k('g'), k('f')], short.clone());
        e.insert(
            RemapMode::Normal,
            &[k('g'), k('f'), k('x')],
            RemapTarget::Command(Command::PageDown),
        );
        let t0 = Instant::now();
        assert_eq!(e.feed(RemapMode::Normal, k('g')), RemapFeed::Buffered);
        assert_eq!(e.feed(RemapMode::Normal, k('f')), RemapFeed::Buffered);
        assert!(
            e.tick(t0 + Duration::from_millis(50), Duration::from_millis(500))
                .is_none()
        );
        let out = e
            .tick(t0 + Duration::from_secs(1), Duration::from_millis(500))
            .unwrap();
        assert_eq!(
            out,
            RemapFeed::CandidateThenReplay {
                target: short,
                tail: vec![],
            }
        );

        assert_eq!(e.feed(RemapMode::Normal, k('g')), RemapFeed::Buffered);
        let out = e
            .tick(
                Instant::now() + Duration::from_secs(1),
                Duration::from_millis(500),
            )
            .unwrap();
        assert_eq!(out, RemapFeed::Flush(vec![k('g')]));
    }

    #[test]
    fn modes_are_separate_and_leader_expands() {
        let mut e = VimRemapEngine::new();
        let target = RemapTarget::Command(Command::SaveFile);
        let keys = parse_binding_sequence("<leader> w", " ").unwrap();
        e.insert(RemapMode::Normal, &keys, target.clone());
        assert_eq!(e.feed(RemapMode::Normal, k(' ')), RemapFeed::Buffered);
        assert_eq!(e.feed(RemapMode::Normal, k('w')), RemapFeed::Apply(target));
        assert_eq!(e.feed(RemapMode::Insert, k(' ')), RemapFeed::Unmapped);
    }

    #[test]
    fn formats_pending_keys() {
        let mut e = VimRemapEngine::new();
        e.insert(
            RemapMode::Normal,
            &[k('g'), k('d')],
            RemapTarget::Command(Command::SaveFile),
        );
        e.feed(RemapMode::Normal, k('g'));
        assert_eq!(e.pending_display().as_deref(), Some("g"));
        let ctrl_d = KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL);
        assert_eq!(format_key_event(ctrl_d), "<C-d>");
        assert_eq!(
            format_key_event(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
            "<Esc>"
        );
    }

    #[test]
    fn shifted_punctuation_and_uppercase_ctrl_normalize_cleanly() {
        let mut e = VimRemapEngine::new();
        let target = RemapTarget::VimKeys {
            keys: vec![k(';')],
            recursive: false,
        };
        let colon = parse_binding_sequence(":", "\\").unwrap();
        e.insert(RemapMode::Normal, &colon, target.clone());
        // Matches whether the terminal sends `:` with NONE or SHIFT.
        assert_eq!(e.feed(RemapMode::Normal, k(':')), RemapFeed::Apply(target.clone()));
        assert_eq!(
            e.feed(
                RemapMode::Normal,
                KeyEvent::new(KeyCode::Char(':'), KeyModifiers::SHIFT),
            ),
            RemapFeed::Apply(target)
        );
        // `<C-D>` (uppercase letter without S-) means Ctrl+d, not Ctrl+Shift+d.
        let cd_upper = parse_vim_keys("<C-D>", "\\").unwrap();
        let cd_lower = parse_vim_keys("<C-d>", "\\").unwrap();
        assert_eq!(cd_upper, cd_lower);
    }
}

fn default_true() -> bool {
    true
}

fn default_vim_leader() -> String {
    String::from(crate::vim_remap::DEFAULT_LEADER)
}

fn default_vim_timeoutlen() -> u64 {
    crate::vim_remap::DEFAULT_TIMEOUTLEN_MS
}

/// One VSCodeVim-style mode mapping: `before` keys become `after` keys, then
/// any croft `commands` run in order. Every entry uses Vim key notation
/// (`<leader>`, `w`, `<C-d>`, `j k`, ...), matching `vim.*ModeKeyBindings*`
/// in VS Code's `settings.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VimModeKeyBinding {
    #[serde(default)]
    pub before: Vec<String>,
    #[serde(default)]
    pub after: Vec<String>,
    #[serde(default)]
    pub commands: Vec<String>,
}

/// Vim-mode settings under `config.json`'s `"vim"` object: the leader key,
/// mapping timeout, clipboard policy, conflicting-Ctrl ownership and the
/// VSCodeVim-compatible per-mode mapping lists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VimPrefs {
    #[serde(default = "default_vim_leader")]
    pub leader: String,
    #[serde(default = "default_vim_timeoutlen")]
    pub timeoutlen: u64,
    #[serde(default = "default_true")]
    pub use_system_clipboard: bool,
    /// Vim `'ignorecase'`: searches and substitutions ignore case unless the
    /// pattern contains `\C` (or `smartcase` sees an uppercase pattern char).
    #[serde(default)]
    pub ignorecase: bool,
    /// Vim `'smartcase'`: an uppercase letter in the pattern makes the search
    /// case-sensitive even when `ignorecase` is on.
    #[serde(default)]
    pub smartcase: bool,
    /// Override which conflicting Ctrl keys belong to Vim instead of croft's
    /// own shortcuts, keyed by Vim notation (`"<C-d>": true`) or a chord
    /// spelling (`"ctrl+d": false`).
    #[serde(default)]
    pub handle_keys: BTreeMap<String, bool>,
    #[serde(default)]
    pub normal_mode_key_bindings: Vec<VimModeKeyBinding>,
    #[serde(default)]
    pub normal_mode_key_bindings_non_recursive: Vec<VimModeKeyBinding>,
    #[serde(default)]
    pub insert_mode_key_bindings: Vec<VimModeKeyBinding>,
    #[serde(default)]
    pub insert_mode_key_bindings_non_recursive: Vec<VimModeKeyBinding>,
    #[serde(default)]
    pub visual_mode_key_bindings: Vec<VimModeKeyBinding>,
    #[serde(default)]
    pub visual_mode_key_bindings_non_recursive: Vec<VimModeKeyBinding>,
    #[serde(default)]
    pub operator_pending_mode_key_bindings: Vec<VimModeKeyBinding>,
    #[serde(default)]
    pub operator_pending_mode_key_bindings_non_recursive: Vec<VimModeKeyBinding>,
}

impl Default for VimPrefs {
    fn default() -> Self {
        Self {
            leader: default_vim_leader(),
            timeoutlen: default_vim_timeoutlen(),
            use_system_clipboard: true,
            ignorecase: false,
            smartcase: false,
            handle_keys: BTreeMap::new(),
            normal_mode_key_bindings: Vec::new(),
            normal_mode_key_bindings_non_recursive: Vec::new(),
            insert_mode_key_bindings: Vec::new(),
            insert_mode_key_bindings_non_recursive: Vec::new(),
            visual_mode_key_bindings: Vec::new(),
            visual_mode_key_bindings_non_recursive: Vec::new(),
            operator_pending_mode_key_bindings: Vec::new(),
            operator_pending_mode_key_bindings_non_recursive: Vec::new(),
        }
    }
}
