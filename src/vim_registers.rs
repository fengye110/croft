//! Vim's register bank: the unnamed register `""`, the yank register `"0`,
//! the small-delete register `"-`, the numbered delete ring `"1`–`"9`, the
//! named registers `"a`–`"z` (with `"A`–`"Z` appending), the system
//! clipboard registers `"+` / `"*`, and the black-hole register `"_`.
//!
//! Each entry carries an explicit [`RegisterKind`] so a linewise yank stays
//! linewise through the bank instead of being guessed from a trailing `\n`.
//! This module is pure data; the application layer decides when the host
//! clipboard is written or read (see `vim.use_system_clipboard`).

use std::collections::HashMap;

/// How a register's text should be put back into the buffer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RegisterKind {
    /// Insert at the cursor (character after / before it).
    #[default]
    Charwise,
    /// Insert as whole lines below / above the cursor line.
    Linewise,
    /// Insert as a rectangular column block (`Ctrl+v`).
    Blockwise,
}

/// One register slot: its text and how it was captured.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RegisterEntry {
    pub text: String,
    pub kind: RegisterKind,
}

impl RegisterEntry {
    pub fn new(text: impl Into<String>, kind: RegisterKind) -> Self {
        Self {
            text: text.into(),
            kind,
        }
    }

    /// An entry read from outside (the system clipboard): guess linewise
    /// when the text ends in a newline, as Vim does for register contents
    /// with no local capture metadata.
    pub fn from_external(text: impl Into<String>) -> Self {
        let text = text.into();
        let kind = if text.ends_with('\n') {
            RegisterKind::Linewise
        } else {
            RegisterKind::Charwise
        };
        Self { text, kind }
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }
}

/// The bank of Vim registers that lives on `App`.
#[derive(Clone, Debug, Default)]
pub struct VimRegisters {
    unnamed: RegisterEntry,
    yank_zero: RegisterEntry,
    small_delete: RegisterEntry,
    /// `"1` is index 0 (most recent), `"9` is index 8 (oldest).
    delete_ring: [RegisterEntry; 9],
    named: HashMap<char, RegisterEntry>,
    /// Cached contents of the `"+` / `"*` clipboard registers for hosts
    /// whose clipboard can't be read back.
    plus: RegisterEntry,
}

impl VimRegisters {
    pub fn new() -> Self {
        Self::default()
    }

    /// Read one register; `None` (or `"`) is the unnamed register. Empty
    /// slots and the black hole read as `None`.
    pub fn get(&self, reg: Option<char>) -> Option<RegisterEntry> {
        let entry = match reg {
            None | Some('"') => &self.unnamed,
            Some('0') => &self.yank_zero,
            Some('-') => &self.small_delete,
            Some(c @ '1'..='9') => &self.delete_ring[(c as u8 - b'1') as usize],
            Some(c @ 'a'..='z') => self.named.get(&c)?,
            Some(c @ 'A'..='Z') => self.named.get(&c.to_ascii_lowercase())?,
            Some('+') | Some('*') => &self.plus,
            Some('_') => return None,
            Some(_) => &self.unnamed,
        };
        (!entry.is_empty()).then(|| entry.clone())
    }

    /// `"{reg}` names a register that accepts yanks (`""`, `"0`, letters,
    /// `+`, `*`, `_`). Numbered/small-delete slots are read-only in Vim and
    /// writes to them fall back to the unnamed register.
    pub fn record_yank(
        &mut self,
        reg: Option<char>,
        entry: RegisterEntry,
        mirror: bool,
    ) -> Option<RegisterEntry> {
        if entry.is_empty() {
            return None;
        }
        match reg {
            Some('_') => None,
            Some('+') | Some('*') => {
                self.plus = entry.clone();
                self.unnamed = entry.clone();
                Some(entry)
            }
            Some('0') => {
                self.yank_zero = entry.clone();
                self.unnamed = entry.clone();
                mirror.then_some(entry)
            }
            Some(c @ 'a'..='z') => {
                self.named.insert(c, entry.clone());
                self.unnamed = entry.clone();
                mirror.then_some(entry)
            }
            Some(c @ 'A'..='Z') => {
                let appended = self.append_named(c.to_ascii_lowercase(), entry);
                self.unnamed = appended.clone();
                mirror.then_some(appended)
            }
            // Unnamed, `"`, and Vim's read-only slots.
            _ => {
                self.yank_zero = entry.clone();
                self.unnamed = entry.clone();
                mirror.then_some(entry)
            }
        }
    }

    /// Record text removed by `d`/`c`/`x`. Linewise (or multi-line) deletes
    /// shift into the `"1`–`"9` ring; smaller charwise deletes go to `"-`.
    /// A named register keeps the delete out of both.
    pub fn record_delete(
        &mut self,
        reg: Option<char>,
        entry: RegisterEntry,
        mirror: bool,
    ) -> Option<RegisterEntry> {
        if entry.is_empty() {
            return None;
        }
        match reg {
            Some('_') => None,
            Some('+') | Some('*') => {
                self.plus = entry.clone();
                self.unnamed = entry.clone();
                Some(entry)
            }
            Some(c @ 'a'..='z') => {
                self.named.insert(c, entry.clone());
                self.unnamed = entry.clone();
                mirror.then_some(entry)
            }
            Some(c @ 'A'..='Z') => {
                let appended = self.append_named(c.to_ascii_lowercase(), entry);
                self.unnamed = appended.clone();
                mirror.then_some(appended)
            }
            _ => {
                let deleted = entry.clone();
                if entry.kind == RegisterKind::Linewise || entry.text.contains('\n') {
                    self.delete_ring.rotate_right(1);
                    self.delete_ring[0] = entry;
                } else {
                    self.small_delete = entry;
                }
                self.unnamed = deleted.clone();
                mirror.then_some(deleted)
            }
        }
    }

    fn append_named(&mut self, slot: char, addition: RegisterEntry) -> RegisterEntry {
        let merged = match self.named.get(&slot) {
            Some(existing) if !existing.is_empty() => append_entries(existing, &addition),
            _ => addition,
        };
        self.named.insert(slot, merged.clone());
        merged
    }
}

/// Append `addition` to `existing` the way `"Ayy` does: linewise blocks join
/// on a line boundary, blockwise blocks join per line, and charwise text is
/// concatenated directly.
fn append_entries(existing: &RegisterEntry, addition: &RegisterEntry) -> RegisterEntry {
    if existing.is_empty() {
        return addition.clone();
    }
    if addition.is_empty() {
        return existing.clone();
    }
    match (existing.kind, addition.kind) {
        (RegisterKind::Blockwise, RegisterKind::Blockwise) => {
            let left: Vec<&str> = existing.text.split('\n').collect();
            let right: Vec<&str> = addition.text.split('\n').collect();
            let rows = left.len().max(right.len());
            let mut out = Vec::with_capacity(rows);
            for i in 0..rows {
                let l = left.get(i).copied().unwrap_or("");
                let r = right.get(i).copied().unwrap_or("");
                out.push(format!("{l}{r}"));
            }
            RegisterEntry::new(out.join("\n"), RegisterKind::Blockwise)
        }
        (RegisterKind::Linewise, _) | (_, RegisterKind::Linewise) => {
            let mut text = existing.text.clone();
            if !text.ends_with('\n') {
                text.push('\n');
            }
            text.push_str(&addition.text);
            RegisterEntry::new(text, RegisterKind::Linewise)
        }
        _ => RegisterEntry::new(
            format!("{}{}", existing.text, addition.text),
            RegisterKind::Charwise,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(text: &str, kind: RegisterKind) -> RegisterEntry {
        RegisterEntry::new(text, kind)
    }

    #[test]
    fn unnamed_yank_writes_zero_and_unnamed() {
        let mut regs = VimRegisters::new();
        regs.record_yank(None, entry("one\n", RegisterKind::Linewise), false);
        assert_eq!(regs.get(None), Some(entry("one\n", RegisterKind::Linewise)));
        assert_eq!(
            regs.get(Some('0')),
            Some(entry("one\n", RegisterKind::Linewise))
        );
    }

    #[test]
    fn named_yank_leaves_zero_alone_and_mirrors_unnamed() {
        let mut regs = VimRegisters::new();
        regs.record_yank(None, entry("first\n", RegisterKind::Linewise), false);
        regs.record_yank(Some('a'), entry("second\n", RegisterKind::Linewise), false);
        assert_eq!(
            regs.get(Some('a')),
            Some(entry("second\n", RegisterKind::Linewise))
        );
        assert_eq!(
            regs.get(None),
            Some(entry("second\n", RegisterKind::Linewise))
        );
        assert_eq!(
            regs.get(Some('0')),
            Some(entry("first\n", RegisterKind::Linewise))
        );
    }

    #[test]
    fn uppercase_register_appends() {
        let mut regs = VimRegisters::new();
        regs.record_yank(Some('A'), entry("first\n", RegisterKind::Linewise), false);
        regs.record_yank(Some('A'), entry("second\n", RegisterKind::Linewise), false);
        assert_eq!(
            regs.get(Some('a')),
            Some(entry("first\nsecond\n", RegisterKind::Linewise))
        );
        assert_eq!(
            regs.get(None),
            Some(entry("first\nsecond\n", RegisterKind::Linewise))
        );
    }

    #[test]
    fn small_deletes_and_linewise_delete_ring() {
        let mut regs = VimRegisters::new();
        regs.record_delete(None, entry("one\n", RegisterKind::Linewise), false);
        regs.record_delete(None, entry("two\n", RegisterKind::Linewise), false);
        assert_eq!(
            regs.get(Some('1')),
            Some(entry("two\n", RegisterKind::Linewise))
        );
        assert_eq!(
            regs.get(Some('2')),
            Some(entry("one\n", RegisterKind::Linewise))
        );
        assert_eq!(regs.get(Some('-')), None);

        regs.record_delete(None, entry("abc", RegisterKind::Charwise), false);
        assert_eq!(
            regs.get(Some('-')),
            Some(entry("abc", RegisterKind::Charwise))
        );
        assert_eq!(regs.get(None), Some(entry("abc", RegisterKind::Charwise)));
        assert_eq!(
            regs.get(Some('1')),
            Some(entry("two\n", RegisterKind::Linewise))
        );
    }

    #[test]
    fn black_hole_and_named_delete_leave_other_registers() {
        let mut regs = VimRegisters::new();
        regs.record_yank(None, entry("keep\n", RegisterKind::Linewise), false);
        assert_eq!(
            regs.record_delete(Some('_'), entry("drop\n", RegisterKind::Linewise), true),
            None
        );
        assert_eq!(
            regs.get(None),
            Some(entry("keep\n", RegisterKind::Linewise))
        );
        assert_eq!(regs.get(Some('1')), None);

        regs.record_delete(Some('a'), entry("named", RegisterKind::Charwise), false);
        assert_eq!(
            regs.get(Some('a')),
            Some(entry("named", RegisterKind::Charwise))
        );
        assert_eq!(regs.get(None), Some(entry("named", RegisterKind::Charwise)));
        assert_eq!(regs.get(Some('-')), None);
        assert_eq!(regs.get(Some('1')), None);
    }

    #[test]
    fn mirror_returns_text_for_the_host_clipboard_only_when_needed() {
        let mut regs = VimRegisters::new();
        assert_eq!(
            regs.record_yank(None, entry("abc", RegisterKind::Charwise), false),
            None
        );
        assert_eq!(
            regs.record_yank(None, entry("abc", RegisterKind::Charwise), true),
            Some(entry("abc", RegisterKind::Charwise))
        );
        assert_eq!(
            regs.record_yank(Some('*'), entry("sys", RegisterKind::Charwise), false),
            Some(entry("sys", RegisterKind::Charwise))
        );
        assert_eq!(
            regs.record_yank(Some('a'), entry("a", RegisterKind::Charwise), false),
            None
        );
    }

    #[test]
    fn blockwise_append_merges_rows() {
        let mut regs = VimRegisters::new();
        regs.record_yank(Some('b'), entry("ab\ncd", RegisterKind::Blockwise), false);
        regs.record_yank(Some('B'), entry("XY\nZW", RegisterKind::Blockwise), false);
        assert_eq!(
            regs.get(Some('b')),
            Some(entry("abXY\ncdZW", RegisterKind::Blockwise))
        );
    }

    #[test]
    fn external_text_is_linewise_iff_it_ends_in_a_newline() {
        assert_eq!(
            RegisterEntry::from_external("a\nb\n"),
            entry("a\nb\n", RegisterKind::Linewise)
        );
        assert_eq!(
            RegisterEntry::from_external("a\nb"),
            entry("a\nb", RegisterKind::Charwise)
        );
    }
}
