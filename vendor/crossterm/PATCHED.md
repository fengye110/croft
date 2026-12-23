# crossterm 0.29.0, patched for croft

This is the crates.io release of [crossterm](https://github.com/crossterm-rs/crossterm)
0.29.0, MIT, with two changes. croft builds it from here through
[patch.crates-io] in its own `Cargo.toml`.

Its `Cargo.toml`, `src/`, `examples/`, `README.md` and `LICENSE` are copied from
the published crate.

## The change: `CSI 1;<modifier> R` reaches the app as a modified F3

Terminals encode Shift+F3 (and the other modified F3 chords) as
`CSI 1;<modifier> R` — both the legacy xterm encoding and the kitty keyboard
protocol's `CSI 1; modifier R` form — and some send the kitty `CSI 57366;2 u`
form instead. Published crossterm routed every `CSI ... R` to
`parse_csi_cursor_position`, so the event reader filtered it out as an internal
cursor position report and the key vanished before `read()` returned it. The
kitty functional-key table also omitted F1–F12 (57364–57375), leaving them as
unmapped Private Use Area characters.

Now:

- `parse_csi` treats `CSI 1;<modifier>[:<kind>] R` with a real modifier value
  (2..=255) as `KeyCode::F(3)` plus those modifiers, and everything else
  ending in `R` as a cursor position report. The two encodings are inherently
  ambiguous when a real report is for row 1, column 2..=255; croft never asks
  for the cursor position inside its event loop, so the key reading wins.
- `translate_functional_key_code` maps kitty codepoints 57364..=57375 to
  `KeyCode::F(1)..=F(12)`.

## The second change: Meta ESC prefixes reach the app as Alt+key

Many terminals encode Alt+F1–F4 as a Meta ESC prefix followed by the SS3
function-key sequence, so Alt+F3 arrives as `ESC ESC O R` (and Alt plus a CSI
key as `ESC ESC [ ...`). Published crossterm split the two leading ESCs into
an Esc key and let the SS3 tail (`O`, `R`) fall through as typed characters,
which could insert literal `R`s into the editor. `parse_event` now treats a
second ESC before `O` or `[` as the ALT modifier on the sequence that follows,
and waits for the third byte when the buffer is only `ESC ESC` and more input
is available; a complete double-Esc alone still parses as Esc. The byte-fed
`Parser::advance` in both unix sources splits `ESC ESC <other key>` into Esc
plus that key, so the lookahead never swallows the key that follows.

A read boundary can split the Meta sequence itself: the first read ends at
`ESC ESC` with `more=false`, and `O R` arrives in the next read. The parser
now holds that pair for the next read (completing Alt+F3) or for a 50 ms
timeout, after which it falls back to one Esc. Both event sources include the
pending deadline in their poll timeout, so a normal split read does not lose
the prefix and an idle double-Esc still resolves promptly.

`cargo test --manifest-path vendor/crossterm/Cargo.toml --lib` runs the
patch's tests among the crate's own.

Drop this copy and the `[patch.crates-io]` entry once upstream crossterm parses
modified F3, the kitty F1–F12 functional codes, and Meta-prefixed SS3/CSI
Alt keys.
